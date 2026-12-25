//! The Codes stop: one USSD session at a time, and what came before it.

use std::time::{Duration, Instant};

use super::{
    app::{App, Screen, Tone},
    field::{Field, FieldId},
    text,
    theme::Ink,
};
use crate::contract::{Command, USSD_TIMEOUT_SECS, UssdEvent, is_ussd_code};

const LOG_LENGTH: usize = 30;
/// How long to hold back a new code while the end of the last session is not confirmed.
const CLOSING_TIME: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    Waiting,
    Asking,
    Final,
    Rejected,
    NoReply,
    Cancelled,
    Failed,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "",
            Self::Waiting => "waiting",
            Self::Asking => "needs an answer",
            Self::Final => "final reply",
            Self::Rejected => "rejected",
            Self::NoReply => "no reply",
            Self::Cancelled => "ended by you",
            Self::Failed => "failed",
        }
    }

    pub fn sign(self) -> &'static str {
        match self {
            Self::Idle | Self::Waiting => "",
            Self::Asking => "▸",
            Self::Final => "●",
            Self::Rejected | Self::Failed => "×",
            Self::NoReply => "!",
            Self::Cancelled => "○",
        }
    }

    pub fn ink(self) -> Ink {
        match self {
            Self::Idle | Self::Waiting | Self::Asking => Ink::Live,
            Self::Final => Ink::Up,
            Self::Rejected | Self::Failed => Ink::Bad,
            Self::NoReply => Ink::Warn,
            Self::Cancelled => Ink::Dim,
        }
    }
}

#[derive(Clone, Debug)]
pub struct LogEntry {
    pub title: String,
    pub at: String,
    pub text: String,
    pub phase: Phase,
}

#[derive(Debug)]
pub struct MenuOption {
    pub line: usize,
    pub number: String,
}

#[derive(Debug)]
pub struct Ussd {
    pub phase: Phase,
    pub code: String,
    /// Answers given so far. Secret ones are stored as dots only.
    pub path: Vec<String>,
    pub text: String,
    pub at: String,
    pub since: Instant,
    /// The request is held back until the last session is closed.
    pub held: bool,
    /// The last answer went out together with all earlier ones, as one code.
    in_one_code: bool,
    /// What is typed but not sent.
    pub draft: String,
    pub log: Vec<LogEntry>,
    pub scroll: usize,
    pub unread: bool,
    /// The reply on screen belongs to an earlier code than the one being typed.
    pub stale: bool,
    /// Set from our cancel until `Cancelled` confirms it. A reply that was already on its way
    /// belongs to the ended session, so everything before that is dropped.
    closing: Option<Instant>,
}

impl Ussd {
    pub fn new(now: Instant) -> Self {
        Self {
            phase: Phase::Idle,
            code: String::new(),
            path: Vec::new(),
            text: String::new(),
            at: String::new(),
            since: now,
            held: false,
            in_one_code: false,
            draft: String::new(),
            log: Vec::new(),
            scroll: 0,
            unread: false,
            stale: false,
            closing: None,
        }
    }

    pub fn title(&self) -> String {
        std::iter::once(&self.code)
            .chain(&self.path)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" › ")
    }

    /// Numbered lines of an open menu, such as `1. My balance`.
    pub fn options(&self) -> Vec<MenuOption> {
        if self.phase != Phase::Asking {
            return Vec::new();
        }
        self.text
            .split('\n')
            .enumerate()
            .filter_map(|(line, text)| {
                let text = text.trim_start();
                let digits = text.bytes().take_while(u8::is_ascii_digit).count();
                let rest = text[digits..].strip_prefix(['.', ')', ':'])?;
                // `1.50 a day` is a price, not an option.
                let is_option = digits > 0 && !rest.starts_with(|c: char| c.is_ascii_digit());
                is_option.then(|| MenuOption {
                    line,
                    number: text[..digits].to_owned(),
                })
            })
            .collect()
    }

    /// The draft, when it is one of the options on screen. Only this may be sent without the text
    /// box open, because there half-typed text is easy to overlook.
    pub fn picked(&self) -> Option<MenuOption> {
        if self.wants_secret() {
            return None;
        }
        self.options().into_iter().find(|o| o.number == self.draft)
    }

    pub fn wants_secret(&self) -> bool {
        let lower = self.text.to_lowercase();
        self.phase == Phase::Asking
            && (lower.contains("password")
                || lower.contains("passcode")
                || lower
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|word| word == "pin"))
    }

    /// Whether a reply is a menu from before the one that was answered. Then the service followed only
    /// the start of the code.
    fn stopped_early(&self, reply: &str) -> bool {
        // Newest first. The first entry is the menu that was answered: seeing that one again can just
        // mean that the answer was wrong.
        let earlier = self.log.iter().take(self.path.len()).skip(1);
        self.in_one_code && earlier.into_iter().any(|entry| entry.text == reply)
    }

    fn archive(&mut self) {
        if matches!(self.phase, Phase::Idle | Phase::Waiting) {
            return;
        }
        let entry = LogEntry {
            title: self.title(),
            at: self.at.clone(),
            text: self.text.clone(),
            phase: self.phase,
        };
        self.log.insert(0, entry);
        self.log.truncate(LOG_LENGTH);
    }

    fn wait(&mut self, now: Instant) {
        self.phase = Phase::Waiting;
        self.text.clear();
        self.draft.clear();
        self.scroll = 0;
        self.stale = false;
        self.held = false;
        self.in_one_code = false;
        self.since = now;
    }

    fn land(&mut self, phase: Phase, text: String, at: String) {
        self.phase = phase;
        self.text = text;
        self.at = at;
        self.scroll = 0;
        self.stale = false;
        self.draft.clear();
    }
}

impl App {
    /// Opens the box for a new code, or for the answer when a menu is open.
    pub fn dial(&mut self, start: Option<char>) {
        self.go(0, None);
        match self.ussd.phase {
            Phase::Waiting => {
                self.say("Still waiting for the last one. x cancels it", Tone::Info);
                return;
            }
            Phase::Asking => {
                self.say(
                    "This session is still open. Answer it, or x to end it",
                    Tone::Info,
                );
                self.type_answer();
                return;
            }
            _ => {}
        }
        if let Some(c) = start {
            self.ussd.draft = c.to_string();
        }
        self.ussd.stale = true;
        self.field = Some(Field::new(FieldId::Ussd, &self.ussd.draft, 40).only(
            |c| c.is_ascii_digit() || c == '*' || c == '#',
            "Codes only use digits, * and #",
        ));
    }

    pub fn type_answer(&mut self) {
        let field = Field::new(FieldId::Ussd, &self.ussd.draft, 160);
        self.field = Some(if self.ussd.wants_secret() {
            field.secret(true)
        } else {
            field
        });
    }

    pub fn submit_ussd(&mut self) {
        let value = self.ussd.draft.clone();
        if self.ussd.phase == Phase::Asking {
            if value.is_empty() {
                self.say_for("Type an answer first", Tone::Bad, 3);
            } else {
                self.answer(&value);
            }
        } else if is_ussd_code(&value) {
            self.send_code(value);
        } else {
            let problem = if value.is_empty() {
                "Type a code first, such as *100#"
            } else if !value.starts_with(['*', '#']) {
                "A code starts with * or #"
            } else if !value.ends_with('#') || value.len() < 2 {
                "A code ends with #"
            } else {
                "A code needs at least one digit"
            };
            self.say_for(problem, Tone::Bad, 4);
        }
    }

    fn send_code(&mut self, code: String) {
        if !self.guard() {
            return;
        }
        if self
            .ussd
            .closing
            .is_some_and(|since| self.now.duration_since(since) < CLOSING_TIME)
        {
            self.say(
                "Still ending the last session. Try again in a moment",
                Tone::Info,
            );
            return;
        }
        self.field = None;
        self.ussd.closing = None;
        self.ussd.archive();
        self.ussd.path.clear();
        self.ussd.code.clone_from(&code);
        if !self.router.as_ref().is_some_and(|r| r.has_service) {
            let why = "There is no mobile service, so nothing was sent.";
            let at = self.clock();
            self.ussd.land(Phase::Failed, why.into(), at);
            return;
        }
        self.message = None;
        self.ussd.wait(self.now);
        self.send(Command::UssdSend(code));
    }

    pub fn answer(&mut self, value: &str) {
        if self.ussd.phase != Phase::Asking || !self.guard() {
            return;
        }
        let shown = if self.ussd.wants_secret() {
            "••••".to_owned()
        } else {
            text::clean_line(value)
        };
        self.field = None;
        self.message = None;
        self.ussd.archive();
        self.ussd.path.push(shown);
        self.ussd.wait(self.now);
        self.send(Command::UssdAnswer(value.to_owned()));
    }

    pub fn end_ussd(&mut self) {
        if !matches!(self.ussd.phase, Phase::Waiting | Phase::Asking) {
            self.say_for("No open session to end", Tone::Info, 2);
            return;
        }
        self.ussd.closing = Some(self.now);
        self.send(Command::UssdCancel);
        self.ussd.archive();
        self.field = None;
        let at = self.clock();
        let text = "You ended this session.\nThe network can take a minute to close it. A new code \
                    waits for that.";
        self.ussd.land(Phase::Cancelled, text.into(), at);
        self.say_for("Session ended", Tone::Info, 3);
    }

    /// Picks the next or previous menu option without sending it.
    pub fn step_option(&mut self, step: isize) {
        let options = self.ussd.options();
        if options.is_empty() {
            return;
        }
        let count = options.len() as isize;
        let next = match options.iter().position(|o| o.number == self.ussd.draft) {
            Some(i) => (i as isize + step).rem_euclid(count),
            None if step > 0 => 0,
            None => count - 1,
        };
        self.ussd.draft.clone_from(&options[next as usize].number);
        if let Some(field) = self.field.as_mut().filter(|f| f.id == FieldId::Ussd) {
            field.set(&self.ussd.draft);
        }
        self.scroll_to_line(options[next as usize].line);
    }

    pub fn on_ussd(&mut self, event: UssdEvent) {
        if self.ussd.closing.is_some() {
            if event == UssdEvent::Cancelled {
                self.ussd.closing = None;
            }
            return;
        }
        if self.ussd.phase != Phase::Waiting {
            return;
        }
        let (phase, reply) = match event {
            UssdEvent::Held(held) => {
                self.ussd.held = held;
                self.ussd.in_one_code = !held && !self.ussd.path.is_empty();
                self.ussd.since = self.now;
                return;
            }
            UssdEvent::Reply { text, needs_answer } => {
                let reply = text::clean(&text).trim_end().to_owned();
                if self.ussd.stopped_early(&reply) {
                    // Its menu would look like the next step, so do not leave it open.
                    self.ussd.closing = Some(self.now);
                    self.send(Command::UssdCancel);
                    let why = "This service does not take all choices in one code. It went back to an \
                               earlier menu and ignored the rest, most likely also your last \
                               answer.\nThe router cannot send that answer in any other way, so this \
                               step needs a phone.";
                    (Phase::Failed, why.into())
                } else if needs_answer {
                    (Phase::Asking, reply)
                } else {
                    (Phase::Final, reply)
                }
            }
            UssdEvent::Rejected => (
                Phase::Rejected,
                "The network does not accept this code.\nCheck it and try again.".into(),
            ),
            UssdEvent::NoReply => (
                Phase::NoReply,
                format!(
                    "Nothing came back in {USSD_TIMEOUT_SECS} seconds.\nThe code may still have \
                     gone through, so check before you send it again."
                ),
            ),
            UssdEvent::Cancelled => (
                Phase::Failed,
                "The session ended before a reply came.".into(),
            ),
            UssdEvent::Failed { why } => (Phase::Failed, text::clean(&why)),
        };
        let at = self.clock();
        self.ussd.land(phase, reply, at);

        let on_codes = self.screen == Screen::Stop && self.stop == 0;
        if on_codes && self.sheet.is_none() && !self.help && self.field.is_none() {
            if phase == Phase::Asking {
                self.type_answer();
            }
            return;
        }
        self.ussd.unread = !on_codes;
        let code = &self.ussd.code;
        let (note, tone) = match phase {
            Phase::Asking => (
                format!("A reply to {code} needs an answer. 1 opens it"),
                Tone::Info,
            ),
            Phase::NoReply => (format!("No reply to {code}. 1 opens it"), Tone::Bad),
            _ => (format!("A reply to {code} arrived. 1 opens it"), Tone::Info),
        };
        self.say_for(note, tone, 9);
    }

    /// Earlier replies as lines for the log sheet, each with whether it is a heading.
    pub fn log_lines(&self) -> Vec<(String, bool)> {
        let width = if self.size.0 >= 110 { 70 } else { 62 };
        let mut lines = Vec::new();
        for entry in &self.ussd.log {
            if !lines.is_empty() {
                lines.push((String::new(), false));
            }
            let label = entry.phase.label();
            let title = text::clip(&entry.title, width - 12 - label.len());
            lines.push((format!("{}  {title}  {label}", entry.at), true));
            for line in text::wrap(&entry.text, width) {
                lines.push((format!("  {line}"), false));
            }
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asking(text: &str) -> Ussd {
        let mut ussd = Ussd::new(Instant::now());
        ussd.phase = Phase::Asking;
        ussd.text = text.into();
        ussd
    }

    #[test]
    fn menu_options_are_found_and_prices_are_not() {
        let numbers: Vec<_> = asking("Menu 5\n1. Data\n2) Voice\n3:SMS\n10.ሰላም\n1.50 a day\n4")
            .options()
            .into_iter()
            .map(|o| (o.line, o.number))
            .collect();
        let expected = [(1, "1"), (2, "2"), (3, "3"), (4, "10")];
        assert_eq!(numbers, expected.map(|(i, n)| (i, n.to_owned())));
    }

    #[test]
    fn secrets_are_recognised_as_whole_words() {
        assert!(asking("Enter your PIN.").wants_secret());
        assert!(asking("Enter password").wants_secret());
        assert!(!asking("Shopping spinner").wants_secret());
    }
}
