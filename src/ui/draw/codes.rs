use super::{super::field::Field, *};
use crate::contract::{USSD_HOLD_SECS, USSD_TIMEOUT_SECS, is_ussd_code};

const REPLY_Y: i32 = 10;

/// Width of the reply, and how many of its lines fit.
fn reply_size((w, h): (i32, i32)) -> (i32, i32) {
    let bottom = h - 4;
    if w >= 110 {
        (62, bottom - REPLY_Y - 1)
    } else {
        (w - 9, bottom - REPLY_Y - 2)
    }
}

impl App {
    /// Wrapped lines of the reply, each with the line of the original text it came from.
    fn reply_lines(&self) -> Vec<(String, usize)> {
        let width = reply_size(self.size).0 as usize - 6;
        let source = self.ussd.text.split('\n').enumerate();
        source
            .flat_map(|(i, line)| text::wrap(line, width).into_iter().map(move |l| (l, i)))
            .collect()
    }

    pub fn reply_scroll_max(&self) -> usize {
        if matches!(self.ussd.phase, Phase::Idle | Phase::Waiting) {
            return 0;
        }
        let rows = reply_size(self.size).1 as usize;
        self.reply_lines().len().saturating_sub(rows)
    }

    /// Scrolls the reply just enough to show this line of it.
    pub fn scroll_to_line(&mut self, line: usize) {
        let rows = reply_size(self.size).1 as usize;
        let lines = self.reply_lines();
        let first = lines.iter().position(|(_, source)| *source == line);
        let last = lines.iter().rposition(|(_, source)| *source == line);
        if let (Some(first), Some(last)) = (first, last) {
            let lowest = (last + 1).saturating_sub(rows).min(first);
            self.ussd.scroll = self.ussd.scroll.clamp(lowest, first);
        }
    }

    pub(super) fn draw_codes(&self, c: &mut Canvas) {
        let left = c.stop_x(0);
        let x = left + 3;
        let w = reply_size(self.size).0;
        self.draw_code_box(c, x, w);
        match self.ussd.phase {
            Phase::Idle => {
                c.bold(x, REPLY_Y, "No replies yet", Ink::Fg);
                let text = "Dial a code to talk to your carrier: check a balance, buy data, or \
                            walk through a menu. Replies show up here.";
                c.paragraph(x, REPLY_Y + 1, w.min(62), 4, text, Ink::Dim);
            }
            Phase::Waiting => {
                let seconds = self.now.duration_since(self.ussd.since).as_secs_f64();
                let limit = if self.ussd.held {
                    USSD_HOLD_SECS
                } else {
                    USSD_TIMEOUT_SECS
                } as f64;
                let title = clip(&self.ussd.title(), w as usize - 24);
                let text = if self.ussd.held {
                    format!("Not sent yet: {title}")
                } else {
                    format!("Waiting for a reply to {title}")
                };
                c.bold(x, REPLY_Y, &text, Ink::Live);
                c.meter(x, REPLY_Y + 2, 40, seconds / limit, None, Ink::Live);
                let text = format!("{:.1} of {limit:.0} s", seconds.min(limit));
                c.put(x + 42, REPLY_Y + 2, &text, Ink::Dim);
                if self.ussd.held {
                    let why = if self.ussd.path.is_empty() {
                        ""
                    } else {
                        "The router loses longer answers, so all your choices will go out as one \
                         code. "
                    };
                    let text = format!(
                        "{why}First the last session has to close, or this would land in it. That \
                         usually takes up to a minute."
                    );
                    c.paragraph(x, REPLY_Y + 4, w.min(62), 5, &text, Ink::Dim);
                    return self.finish_codes(c, x);
                }
                let text = if seconds < 5.0 {
                    "Replies usually take 2 to 3 seconds."
                } else {
                    "Slower than usual. Still listening."
                };
                c.put(x, REPLY_Y + 4, text, Ink::Dim);
            }
            _ => self.draw_reply(c, x, w),
        }
        self.finish_codes(c, x);
    }

    fn finish_codes(&self, c: &mut Canvas, x: i32) {
        self.draw_earlier(c, x);
        self.draw_path(c, &[7], Some(0));
    }

    fn draw_code_box(&self, c: &mut Canvas, x: i32, w: i32) {
        let ussd = &self.ussd;
        let field = self.field.as_ref().filter(|f| f.id == FieldId::Ussd);
        let asking = ussd.phase == Phase::Asking;
        let bg = if field.is_some() { Ink::Bg } else { Ink::Sel };
        c.fill(x - 1, 7, w, 1, bg);
        c.bold(x, 7, if asking { "Answer" } else { "Dial" }, Ink::Fg);
        let secret = ussd.wants_secret();
        if ussd.phase == Phase::Waiting {
            let sent = ussd.path.last().unwrap_or(&ussd.code);
            let verb = if ussd.held { "holding" } else { "sent" };
            let text = format!("{verb} {}", clip(sent, w as usize - 16));
            c.put(x + 9, 7, &text, Ink::Dim);
        } else if let Some(field) = field {
            c.field(x + 8, 7, w - 9, field, true, Ink::Raise);
        } else {
            let mut idle = Field::new(FieldId::Ussd, &ussd.draft, 160);
            idle.mask = secret;
            c.field(x + 8, 7, w - 9, &idle, false, Ink::Raise);
        }
        c.hit(x - 3, 7, w + 2, 1, Click::CodeField);

        let draft = &ussd.draft;
        let hint = if ussd.phase == Phase::Waiting {
            "x cancels"
        } else if secret {
            "Hidden as you type. Ctrl-R shows it"
        } else if asking && !ussd.options().is_empty() {
            "Type a number, or pick one with the arrows"
        } else if asking {
            "Type your answer"
        } else if draft.is_empty() {
            "Starts with * or #, ends with #"
        } else if is_ussd_code(draft) {
            "Ready. Enter sends it"
        } else if draft.starts_with(['*', '#']) {
            "Needs a # at the end"
        } else {
            "Must start with * or #"
        };
        c.put(x + 9, 8, hint, Ink::Dim);
    }

    fn draw_reply(&self, c: &mut Canvas, x: i32, w: i32) {
        let ussd = &self.ussd;
        let phase = ussd.phase;
        let typing = self.field.as_ref().is_some_and(|f| f.id == FieldId::Ussd);
        // While a new code is typed, the last reply must not look like its answer.
        let stale = ussd.stale && typing && phase != Phase::Asking;
        let ink = if stale { Ink::Dim } else { phase.ink() };

        let lead = if stale {
            "Earlier reply to "
        } else if matches!(phase, Phase::Final | Phase::Asking) {
            "Reply to "
        } else {
            ""
        };
        let state = if stale { "old" } else { phase.label() };
        let state = format!("{state}, {}", ussd.at);
        let room = w as usize - 7 - lead.len() - state.len();
        let title = clip(&ussd.title(), room);
        let heading = format!("{} {lead}{title}", phase.sign());
        c.bold(x, REPLY_Y, &heading, ink);
        c.right(x + w - 2, REPLY_Y, &state, Ink::Dim);

        let options = ussd.options();
        let last = self.reply_scroll_max();
        let scroll = ussd.scroll.min(last);
        let rows = reply_size(self.size).1 as usize;
        let lines = self.reply_lines();
        for (y, (line, source)) in (REPLY_Y + 1..).zip(lines.iter().skip(scroll).take(rows)) {
            let option = options.iter().find(|o| o.line == *source);
            let on = option.is_some_and(|o| o.number == ussd.draft);
            c.put(x, y, "▌", if stale { Ink::Off } else { ink });
            if on {
                c.fill(x + 2, y, w - 4, 1, Ink::Sel);
            }
            let ink = if stale { Ink::Dim } else { Ink::Fg };
            c.text(x + 3, y, line, ink, None, on);
            if let Some(option) = option {
                c.hit(x, y, w, 1, Click::MenuOption(option.number.clone()));
            }
        }
        if last > 0 {
            let text = match (scroll < last, typing) {
                (false, _) => "End of reply",
                (true, true) => "More below. PgDn",
                (true, false) => "More below. j or PgDn",
            };
            c.put(x, REPLY_Y + 1 + rows as i32, text, Ink::Dim);
        }
    }

    fn draw_earlier(&self, c: &mut Canvas, x: i32) {
        let log = &self.ussd.log;
        if !c.is_wide() {
            if !log.is_empty() {
                let what = if log.len() > 1 { "them" } else { "it" };
                let text = format!("{} earlier. e opens {what}", log.len());
                c.put(x, c.bottom(), &text, Ink::Dim);
            }
            return;
        }
        let x = c.stop_x(3);
        let w = c.w - x - 4;
        c.bold(x, 7, "Earlier", Ink::Fg);
        if log.is_empty() {
            let text = "Replies move here when a new one starts.";
            c.paragraph(x, 9, w, 3, text, Ink::Dim);
            return;
        }
        c.right(x + w, 7, "e reads them in full", Ink::Dim);
        let room = (w - 7) as usize;
        for (y, entry) in (9..c.bottom()).step_by(3).zip(log) {
            c.put(x, y, &entry.at[..5.min(entry.at.len())], Ink::Dim);
            c.put(x + 7, y, &clip(&entry.title, room), Ink::Dim);
            let first = entry.text.split('\n').next().unwrap_or_default();
            let text = format!("{} {first}", entry.phase.sign());
            c.put(x + 7, y + 1, &clip(&text, room), Ink::Dim);
        }
    }
}
