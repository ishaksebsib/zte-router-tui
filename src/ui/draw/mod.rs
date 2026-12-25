//! Puts the app on the screen. Nothing here changes state, except that the clickable areas of the
//! frame are remembered.

mod codes;
mod devices;
mod line;
mod login;
mod overview;
mod sheets;
mod stops;

use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
};

use super::{
    app::{App, DEVICES, Item, Link, LoginPhase, STOPS, Screen, Sheet, Tone, items},
    canvas::{Canvas, Click},
    field::FieldId,
    text::{self, clip, rate},
    theme::Ink,
    ussd::Phase,
};
use crate::contract::{Charge, MobileData, RouterState};

/// When each stop appears after signing in: the router first, then outwards along the line.
const REVEAL_ORDER: [usize; 5] = [4, 3, 1, 2, 5];

/// Where things go. Everything hangs off the five stops of the line.
impl Canvas<'_> {
    fn is_wide(&self) -> bool {
        self.w >= 110
    }

    fn is_big(&self) -> bool {
        self.is_wide() && self.h >= 32
    }

    fn stop_x(&self, stop: usize) -> i32 {
        let (left, reserved) = if self.is_wide() { (4, 28) } else { (3, 20) };
        left + (self.w - reserved) / 4 * stop as i32
    }

    fn column_w(&self) -> i32 {
        let step = self.stop_x(1) - self.stop_x(0);
        (step - 2).min(self.w - self.stop_x(0) - self.stop_x(4))
    }

    /// Last row of the body, above the message and the key hints.
    fn bottom(&self) -> i32 {
        self.h - 4
    }

    fn spin(&mut self, app: &App, x: i32, y: i32) {
        const TURNS: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
        let symbol = if app.options.motion {
            TURNS[(app.frame / 2) as usize % TURNS.len()]
        } else {
            "…"
        };
        self.put(x, y, symbol, Ink::Live);
    }

    /// A spinner and what is happening.
    fn busy(&mut self, app: &App, x: i32, y: i32, what: &str) {
        self.spin(app, x, y);
        self.put(x + 2, y, what, Ink::Live);
    }

    /// Wrapped text, one line per row, at most `rows` of them.
    fn paragraph(&mut self, x: i32, y: i32, w: i32, rows: i32, text: &str, fg: Ink) {
        let lines = text::wrap(text, w.max(1) as usize);
        for (row, line) in (y..y + rows.max(0)).zip(lines) {
            self.put(x, row, &line, fg);
        }
    }
}

type Hint = (&'static str, String, KeyEvent);

fn hint(label: &'static str, does: impl Into<String>, code: KeyCode) -> Hint {
    (label, does.into(), KeyEvent::new(code, KeyModifiers::NONE))
}

fn ctrl_hint(label: &'static str, does: &str, letter: char) -> Hint {
    let key = KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL);
    (label, does.to_owned(), key)
}

impl App {
    pub fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        self.size = (i32::from(area.width), i32::from(area.height));
        let mut canvas = Canvas::new(frame.buffer_mut(), self.options.theme);
        self.paint(&mut canvas);
        self.hits = canvas.finish();
    }

    fn paint(&self, c: &mut Canvas) {
        if self.is_too_small() {
            let size = format!("This window is {} by {}", c.w, c.h);
            let middle = |text: &str| ((c.w - text.len() as i32) / 2).max(0);
            let first = "longwire needs 80 by 24";
            let (x1, x2) = (middle(first), middle(&size));
            c.bold(x1, c.h / 2 - 1, first, Ink::Live);
            c.put(x2, c.h / 2, &size, Ink::Dim);
            return;
        }
        if self.help {
            draw_help(c);
            self.draw_footer(c);
            return;
        }
        if self.screen == Screen::Login {
            self.draw_login(c);
        } else {
            self.draw_title(c);
            self.draw_summaries(c, 2);
            self.draw_line(c, 4);
            match self.screen {
                Screen::Overview => self.draw_overview(c),
                _ => self.draw_stop(c),
            }
            if let Some(sheet) = &self.sheet {
                self.draw_sheet(c, sheet);
            }
        }
        self.draw_footer(c);
        if let Some(selected) = self.palette {
            self.draw_palette(c, selected);
        }
    }

    fn draw_title(&self, c: &mut Canvas) {
        let x = c.stop_x(0);
        let end = c.w - x;
        c.bold(x, 0, "longwire", Ink::Live);
        let model = self.router.as_ref().map_or("", |r| &r.model);
        c.put(x + 10, 0, &clip(model, 16), Ink::Dim);
        match &self.link {
            Link::Lost { since, .. } => {
                let seconds = self.now.duration_since(*since).as_secs();
                let text = format!("× no contact for {seconds} s");
                c.right_bold(end, 0, &text, Ink::Bad);
            }
            Link::Renewing => c.busy(self, end - 23, 0, "signing you back in"),
            Link::Up => {
                let Some(router) = self.router.as_ref().filter(|_| self.reveal() >= 5) else {
                    return;
                };
                let down = format!("▼ {} Mbps", rate(router.down_rate));
                let up = format!("▲ {} Mbps", rate(router.up_rate));
                c.right(end - 19, 0, &down, Ink::Live);
                c.right(end - 6, 0, &up, Ink::Up);
                c.right(end, 0, &self.clock()[..5], Ink::Dim);
            }
            Link::Expired | Link::Restarting(_) => {}
        }
    }

    /// One short fact per stop, above the line.
    fn draw_summaries(&self, c: &mut Canvas, y: i32) {
        let w = c.column_w();
        for (i, name) in STOPS.iter().enumerate() {
            let x = c.stop_x(i);
            let label = format!("{} {name}", i + 1);
            if i == self.stop {
                let label = format!(" {label} ");
                c.text(x - 1, y, &label, Ink::OnLive, Some(Ink::Live), true);
            } else {
                c.bold(x, y, &label, Ink::Dim);
            }
            c.hit(x, y, w, 3, Click::Stop(i));

            let y = y + 1;
            let router = self.router.as_ref();
            let Some(router) = router.filter(|_| self.reveal() >= REVEAL_ORDER[i]) else {
                c.put(x, y, "········", Ink::Off);
                continue;
            };
            match i {
                0 => match self.ussd.phase {
                    Phase::Waiting => {
                        let seconds = self.now.duration_since(self.ussd.since).as_secs();
                        c.put(x, y, &format!("waiting {seconds} s"), Ink::Live);
                    }
                    Phase::Asking => {
                        c.bold(x, y, "needs answer", Ink::Live);
                    }
                    _ if self.ussd.unread => {
                        c.bold(x, y, "1 new reply", Ink::Live);
                    }
                    _ => {
                        c.put(x, y, "ready", Ink::Dim);
                    }
                },
                1 if router.sim_problem.is_some() => {
                    c.put(x, y, "SIM problem", Ink::Bad);
                }
                1 if !router.has_service => {
                    c.put(x, y, "no service", Ink::Bad);
                }
                1 => {
                    draw_bars(c, x, y, router.bars);
                    c.put(x + 6, y, &clip(&router.network, (w - 6) as usize), Ink::Fg);
                }
                2 => {
                    let (text, low) = short_battery(router);
                    c.put(x, y, &text, if low { Ink::Bad } else { Ink::Fg });
                }
                3 if router.wifi_on => {
                    c.put(x, y, &clip(wifi_name(router), w as usize), Ink::Fg);
                }
                3 => {
                    c.put(x, y, "off", Ink::Bad);
                }
                _ => {
                    let text = match self.connected().len() {
                        0 => "none".to_owned(),
                        n => format!("{n} connected"),
                    };
                    c.put(x, y, &text, Ink::Fg);
                }
            }
            if self.link != Link::Up && i > 0 {
                c.recolor(x, y, w, Ink::Dim);
            }
        }
    }

    // ───────── footer ─────────

    fn draw_footer(&self, c: &mut Canvas) {
        let (x, y) = (c.stop_x(0), c.h - 1);
        let end = c.w - x;
        let (mode, ink) = match (&self.field, &self.sheet) {
            (Some(_), _) => (" TYPE ", Ink::Live),
            (_, Some(Sheet::Confirm { .. } | Sheet::Mode { .. })) => (" CHOOSE ", Ink::Live),
            _ => (" NORMAL ", Ink::Dim),
        };
        let mut at = c.text(x, y, mode, Ink::OnLive, Some(ink), true) + 2;
        let offers_help = self.field.is_none();
        let limit = if offers_help { end - 8 } else { end };
        for (label, does, key) in self.hints() {
            let w = (text::width(label) + 1 + text::width(&does)) as i32;
            if at + w > limit {
                continue;
            }
            let after = c.bold(at, y, label, Ink::Fg) + 1;
            c.put(after, y, &does, Ink::Dim);
            c.hit(at, y, w, 1, Click::Key(key));
            at += w + 2;
        }
        if offers_help && !self.help {
            c.bold(end - 6, y, "?", Ink::Fg);
            c.put(end - 4, y, "help", Ink::Dim);
            let key = KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE);
            c.hit(end - 6, y, 6, 1, Click::Key(key));
        }
        if self.after_g {
            c.bold(limit - 2, y, "g", Ink::Live);
        }

        if let Some(message) = &self.message {
            let (sign, ink) = match message.tone {
                Tone::Ok => ("✓", Ink::Up),
                Tone::Bad => ("!", Ink::Bad),
                Tone::Info => ("▸", Ink::Live),
            };
            c.bold(x, y - 1, sign, ink);
            let ink = if message.tone == Tone::Bad {
                Ink::Bad
            } else {
                Ink::Fg
            };
            let text = clip(&message.text, (c.w - x - 6) as usize);
            c.put(x + 2, y - 1, &text, ink);
        } else if self.refreshing_until.is_some_and(|t| t > self.now) {
            c.spin(self, x, y - 1);
        }
    }

    /// The keys that work right now, most useful first.
    fn hints(&self) -> Vec<Hint> {
        use KeyCode::{Char, Down, Enter, Esc, Home, Tab};
        if self.help {
            return vec![hint("Esc", "close", Esc)];
        }
        let has_options = !self.ussd.options().is_empty();
        if let Some(field) = &self.field {
            let first = |does| hint("Enter", does, Enter);
            let last = |does| hint("Esc", does, Esc);
            let mut hints = match field.id {
                FieldId::Password => vec![first("sign in"), hint("Tab", "remember", Tab)],
                FieldId::Command => vec![first("run"), hint("↑↓", "choose", Down)],
                FieldId::Filter => vec![first("keep filter")],
                FieldId::Word => vec![first("confirm")],
                FieldId::Ussd if has_options => vec![first("send"), hint("↑↓", "pick", Down)],
                FieldId::Ussd => vec![first("send")],
                _ => vec![first("save")],
            };
            if field.can_mask {
                let does = if field.mask { "show" } else { "hide" };
                hints.push(ctrl_hint("^R", does, 'r'));
            }
            hints.extend(match field.id {
                FieldId::Password | FieldId::Ussd => vec![last("stop typing")],
                FieldId::Command => vec![last("close")],
                FieldId::Filter => vec![last("clear")],
                FieldId::Word => vec![last("cancel")],
                _ => vec![ctrl_hint("^U", "clear", 'u'), last("cancel")],
            });
            return hints;
        }
        let quit = || hint("q", "quit", Char('q'));
        if let Some(sheet) = &self.sheet {
            return match sheet {
                Sheet::Confirm { .. } => vec![
                    hint("y", "yes", Char('y')),
                    hint("n", "no", Char('n')),
                    hint("h l", "choose", Char('l')),
                    hint("Enter", "accept", Enter),
                    hint("Esc", "cancel", Esc),
                ],
                Sheet::Mode { .. } => vec![
                    hint("j k", "move", Char('j')),
                    hint("Enter", "choose", Enter),
                    hint("Esc", "cancel", Esc),
                ],
                Sheet::Log { .. } => vec![
                    hint("j k", "scroll", Char('j')),
                    hint("gg", "newest", Home),
                    hint("G", "oldest", Char('G')),
                    hint("Esc", "close", Esc),
                ],
                Sheet::Lost { .. } => vec![
                    hint("r", "try now", Char('r')),
                    hint("Esc", "look around", Esc),
                    quit(),
                ],
                Sheet::SignIn => self.login_hints(),
                Sheet::Restart | Sheet::Word { .. } => vec![quit()],
            };
        }
        if self.screen == Screen::Login {
            return self.login_hints();
        }

        let mut hints = Vec::new();
        if matches!(self.link, Link::Lost { .. }) {
            hints.push(hint("r", "try again", Char('r')));
        }
        if self.screen == Screen::Overview {
            hints.extend([
                hint("h l", "along the line", Char('l')),
                hint("Enter", "open", Enter),
                hint("*", "dial", Char('*')),
                hint("/", "find device", Char('/')),
                hint(":", "command", Char(':')),
                quit(),
            ]);
            return hints;
        }
        let along = || hint("h l", "along", Char('l'));
        let mut back = "back";
        match self.stop {
            0 => {
                match self.ussd.phase {
                    Phase::Waiting => hints.push(hint("x", "cancel", Char('x'))),
                    Phase::Asking => {
                        let does = match self.ussd.draft.as_str() {
                            "" => "answer".to_owned(),
                            _ if self.ussd.wants_secret() => "send".to_owned(),
                            draft => format!("send {}", clip(draft, 12)),
                        };
                        hints.push(hint("Enter", does, Enter));
                        if has_options {
                            hints.push(hint("j k", "pick", Char('j')));
                        }
                        hints.push(hint("x", "end", Char('x')));
                    }
                    _ => {
                        hints.push(hint("Enter", "dial", Enter));
                        if self.reply_scroll_max() > 0 {
                            hints.push(hint("j k", "scroll", Char('j')));
                        }
                    }
                }
                if !self.ussd.log.is_empty() {
                    hints.push(hint("e", "earlier", Char('e')));
                }
                hints.push(along());
            }
            DEVICES => {
                hints.push(hint("j k", "move", Char('j')));
                match self.devices().get(self.row()) {
                    Some(d) if d.blocked => hints.push(hint("b", "unblock", Char('b'))),
                    Some(d) if !d.is_me => hints.push(hint("b", "block", Char('b'))),
                    _ => {}
                }
                hints.extend([
                    hint("/", "filter", Char('/')),
                    hint("s", "sort", Char('s')),
                    along(),
                ]);
                if !self.filter.is_empty() {
                    back = "clear filter";
                }
            }
            _ => {
                hints.push(hint("j k", "move", Char('j')));
                if let Some(item) = items(self.stop).get(self.row())
                    && self.can_change(*item)
                {
                    hints.push(hint("Enter", self.what_enter_does(*item), Enter));
                }
                let password = self.router.as_ref().and_then(|r| r.wifi_password.as_ref());
                if self.stop == 3 && password.is_some_and(|p| !p.is_empty()) {
                    let does = if self.show_wifi_password {
                        "hide"
                    } else {
                        "show"
                    };
                    hints.push(hint("v", does, Char('v')));
                }
                hints.push(along());
            }
        }
        if self.undo.is_some() && self.stop != 0 {
            hints.push(hint("u", "undo", Char('u')));
        }
        hints.push(hint("Esc", back, Esc));
        hints
    }

    fn login_hints(&self) -> Vec<Hint> {
        use KeyCode::{Char, Tab};
        let mut hints = match self.login.phase {
            LoginPhase::Busy | LoginPhase::Seeking | LoginPhase::Locked { until: Some(_) } => {
                vec![]
            }
            LoginPhase::Unreachable => vec![hint("r", "try again", Char('r'))],
            _ => {
                let mut hints = vec![hint("i", "type", Char('i')), hint("Tab", "move", Tab)];
                if self.login.on_remember {
                    hints.insert(0, hint("Space", "tick", Char(' ')));
                }
                hints
            }
        };
        hints.push(hint("q", "quit", Char('q')));
        hints
    }

    /// False for settings whose present value or purpose the router leaves out.
    fn can_change(&self, item: Item) -> bool {
        let router = self.router.as_ref();
        match item {
            Item::Protect => router.is_some_and(|r| r.battery_protection.is_some()),
            Item::Warn => router.is_some_and(|r| r.limit_gb.is_some()),
            _ => true,
        }
    }

    fn what_enter_does(&self, item: Item) -> &'static str {
        let router = self.router.as_ref();
        let switch = |on: bool| if on { "turn off" } else { "turn on" };
        match item {
            Item::Data => switch(router.is_some_and(|r| r.mobile_data != MobileData::Off)),
            Item::Protect => switch(router.is_some_and(|r| r.battery_protection == Some(true))),
            Item::Wifi => switch(router.is_some_and(|r| r.wifi_on)),
            Item::Mode => "choose",
            Item::Limit | Item::Warn | Item::WifiName | Item::WifiPassword => "edit",
            Item::Restart => "restart",
            Item::SavePassword if self.password_saved => "forget",
            Item::SavePassword => "save",
            Item::SignOut => "sign out",
        }
    }

    // ───────── command list ─────────

    fn draw_palette(&self, c: &mut Canvas, selected: usize) {
        const ROWS: usize = 8;
        let found = self.found_commands();
        let rows = found.len().clamp(1, ROWS);
        let x = c.stop_x(0);
        let w = if c.is_wide() { 60 } else { c.w - 2 * x };
        let y = c.h - 4 - rows as i32;
        let first = (selected + 1).saturating_sub(rows);
        c.hits.clear();
        c.dim_rows(5, c.bottom());
        c.fill(x, y, w, rows as i32 + 2, Ink::Raise);
        for row in 0..rows as i32 + 2 {
            c.put(x, y + row, "▌", Ink::Live);
        }
        if found.is_empty() {
            c.put(x + 3, y + 1, "No command matches", Ink::Dim);
        }
        for (row, (index, entry)) in (y + 1..).zip(found.iter().enumerate().skip(first).take(rows))
        {
            let on = index == selected;
            if on {
                c.fill(x + 1, row, w - 1, 1, Ink::Sel);
            }
            c.text(x + 3, row, entry.0, Ink::Fg, None, on);
            c.put(x + 17, row, entry.1, Ink::Dim);
            c.hit(x, row, w, 1, Click::Command(index));
        }
        c.fill(x, c.h - 2, w, 1, Ink::Raise);
        c.bold(x, c.h - 2, ":", Ink::Live);
        if let Some(field) = &self.field {
            c.field(x + 1, c.h - 2, w - 1, field, true, Ink::Raise);
        }
        // Refusals from the text box share the row above the footer, so repeat them on the right.
        if let Some(message) = self.message.as_ref().filter(|m| m.tone == Tone::Bad) {
            let room = (w - 24).max(0) as usize;
            c.right(x + w - 1, c.h - 2, &clip(&message.text, room), Ink::Bad);
        }
    }
}

fn draw_bars(c: &mut Canvas, x: i32, y: i32, bars: u8) {
    for (i, symbol) in (0..).zip(["▂", "▃", "▅", "▆", "█"]) {
        if i < i32::from(bars) {
            c.put(x + i, y, symbol, Ink::Fg);
        } else {
            c.put(x + i, y, "·", Ink::Dim);
        }
    }
}

fn is_low(router: &RouterState) -> bool {
    router.charge == Charge::OnBattery && router.battery.is_some_and(|b| b <= 15)
}

/// Whether the battery is kept at the protection level instead of being charged further.
fn is_holding(router: &RouterState) -> bool {
    router.charge == Charge::Charging
        && router.battery_protection == Some(true)
        && router.battery.is_some_and(|b| b >= 80)
}

/// Battery in a few letters, and whether it is low.
fn short_battery(router: &RouterState) -> (String, bool) {
    let Some(level) = router.battery else {
        return ("unknown".into(), false);
    };
    let low = is_low(router);
    let state = match router.charge {
        Charge::Unknown => "",
        Charge::OnBattery => " battery",
        Charge::Charging if is_holding(router) => " holding",
        Charge::Charging => " charging",
        Charge::Full => " full",
    };
    let sign = if low { "! " } else { "" };
    (format!("{sign}{level}%{state}"), low)
}

fn wifi_name(router: &RouterState) -> &str {
    match router.wifi_name.as_str() {
        "" => "unknown",
        name => name,
    }
}

fn operator(router: &RouterState) -> &str {
    match router.operator.as_str() {
        "" => "Operator unknown",
        name => name,
    }
}

fn draw_help(c: &mut Canvas) {
    let x = c.stop_x(0);
    let second = if c.is_wide() { 62 } else { 42 };
    c.bold(x, 0, "longwire", Ink::Live);
    c.put(x + 10, 0, "keys", Ink::Dim);
    let mut column = |x: i32, mut y: i32, title: &str, rows: &[(&str, &str)]| {
        c.bold(x, y, title, Ink::Live);
        for (key, does) in rows {
            y += 1;
            c.bold(x, y, key, Ink::Fg);
            c.put(x + 12, y, does, Ink::Dim);
        }
        y + 2
    };
    let y = column(
        x,
        2,
        "Along the line",
        &[
            ("h l", "previous, next stop"),
            ("Tab", "same, also arrows"),
            ("1 to 5", "jump to a stop"),
            ("Esc or 0", "whole line"),
        ],
    );
    column(
        x,
        y,
        "Inside a stop",
        &[
            ("j k", "move, also arrows"),
            ("gg G", "first, last"),
            ("Enter", "change or open"),
            ("v", "show Wi-Fi password"),
            ("b", "block or unblock"),
            ("s", "sort devices"),
            ("x", "end a code session"),
            ("e", "earlier replies"),
        ],
    );
    let y = column(
        second,
        2,
        "From anywhere",
        &[
            ("* or #", "start dialling"),
            ("/", "find a device"),
            (":", "run a command"),
            ("u", "undo last change"),
            ("r", "refresh or retry"),
            ("q", "quit"),
        ],
    );
    column(
        second,
        y,
        "When the badge says TYPE",
        &[
            ("Keys", "go into the text box"),
            ("Enter", "accept"),
            ("Esc", "back to NORMAL"),
            ("Ctrl-R", "show or hide a secret"),
            ("Ctrl-U", "clear"),
            ("Ctrl-W", "delete a word"),
        ],
    );
    if c.h < 30 {
        return;
    }
    c.bold(x, 20, "Reading the line", Ink::Live);
    let signs = [
        ("━━▸", Ink::Live, "download, from the carrier to you"),
        ("◂━━", Ink::Up, "upload, from you to the carrier"),
        ("╸ × ╺", Ink::Bad, "the link is broken here"),
        ("◇──", Ink::Off, "state unknown"),
    ];
    for (y, (sign, ink, means)) in (21..).zip(signs) {
        c.put(x, y, sign, ink);
        c.put(x + 12, y, means, Ink::Dim);
    }
    let note = "Beams run closer together when more data is moving.";
    c.put(x, 26, note, Ink::Dim);
}
