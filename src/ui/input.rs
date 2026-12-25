//! Keyboard, mouse and paste.

use std::time::Duration;

use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

use super::{
    app::{App, DEVICES, Item, Link, LoginPhase, Screen, Sheet, Sort, Tone, items},
    canvas::Click,
    field::{Field, FieldId},
    text,
    theme::Theme,
    ussd::Phase,
};
use crate::contract::{Command, MobileData, NetworkMode};

/// Command list entries: name, explanation, what it does.
pub type Entry = (&'static str, &'static str, fn(&mut App));

const COMMANDS: [Entry; 20] = [
    ("overview", "See the whole line", |a| {
        a.screen = Screen::Overview;
    }),
    ("dial", "Dial a code", |a| {
        if a.guard() {
            a.dial(None);
        }
    }),
    ("codes", "Go to Codes", |a| a.go(0, None)),
    ("carrier", "Go to Carrier", |a| a.go(1, None)),
    ("router", "Go to Router", |a| a.go(2, None)),
    ("wifi", "Go to Wi-Fi", |a| a.go(3, None)),
    ("devices", "Go to Devices", |a| a.go(DEVICES, None)),
    ("data", "Mobile data on or off", |a| a.run(1, 0)),
    ("mode", "Choose the network mode", |a| a.run(1, 1)),
    ("limit", "Set the monthly limit", |a| a.run(1, 2)),
    ("warn", "Set the usage warning", |a| a.run(1, 3)),
    ("protect", "Battery protection on or off", |a| a.run(2, 0)),
    ("restart", "Restart the router", |a| a.run(2, 1)),
    ("wifi-power", "Wi-Fi on or off", |a| a.run(3, 0)),
    ("rename", "Rename the Wi-Fi network", |a| a.run(3, 1)),
    ("password", "Change the Wi-Fi password", |a| a.run(3, 2)),
    ("light", "Light colours", |a| {
        a.options.theme = Theme::Light;
    }),
    ("dark", "Dark colours", |a| a.options.theme = Theme::Dark),
    ("sign-out", "Sign out", |a| a.run(2, 3)),
    ("quit", "Leave Longwire", |a| a.quit = true),
];

fn step_of(code: KeyCode) -> isize {
    match code {
        KeyCode::Char('j') | KeyCode::Down => 1,
        KeyCode::Char('k') | KeyCode::Up => -1,
        _ => 0,
    }
}

fn is_accept(code: KeyCode) -> bool {
    matches!(code, KeyCode::Enter | KeyCode::Char(' '))
}

impl App {
    pub fn on_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        if key
            .modifiers
            .intersects(KeyModifiers::ALT | KeyModifiers::SUPER | KeyModifiers::META)
        {
            return;
        }
        if self.is_too_small() {
            if key.code == KeyCode::Char('q') && self.field.is_none() {
                self.quit = true;
            }
        } else if self.help {
            if matches!(
                key.code,
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('?' | 'q')
            ) {
                self.help = false;
            }
        } else if self.field.is_some() {
            self.field_key(key.code, ctrl);
        } else if ctrl {
            // Ctrl combinations only mean something inside a text box.
        } else if self.sheet.is_some() {
            self.sheet_key(key.code);
        } else if self.screen == Screen::Login {
            self.login_key(key.code);
        } else {
            self.normal_key(key.code);
        }
    }

    pub fn on_paste(&mut self, pasted: &str) {
        let Some(field) = self.field.as_mut().filter(|_| !self.help) else {
            return;
        };
        // Only the text is taken. A line break in it must never submit anything.
        let result = field.insert(&text::clean_line(pasted));
        self.field_edited();
        if let Err(why) = result {
            self.say_for(why, Tone::Bad, 3);
        }
    }

    pub fn on_mouse(&mut self, mouse: MouseEvent) {
        if self.is_too_small() {
            return;
        }
        let scrolls = self.field.is_none()
            && !self.help
            && (self.screen == Screen::Stop || self.sheet.is_some());
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        match mouse.kind {
            MouseEventKind::ScrollDown if scrolls => self.on_key(key(KeyCode::Down)),
            MouseEventKind::ScrollUp if scrolls => self.on_key(key(KeyCode::Up)),
            MouseEventKind::Down(MouseButton::Left) => {
                if self.help {
                    self.help = false;
                    return;
                }
                let (column, row) = (i32::from(mouse.column), i32::from(mouse.row));
                let clicked = self.hits.iter().rev().find(|hit| {
                    let (x, y, w, h) = hit.area;
                    (x..x + w).contains(&column) && (y..y + h).contains(&row)
                });
                if let Some(click) = clicked.map(|hit| hit.click.clone()) {
                    self.on_click(click);
                }
            }
            _ => {}
        }
    }

    fn on_click(&mut self, click: Click) {
        match click {
            Click::Stop(stop) if self.screen == Screen::Overview && self.stop != stop => {
                self.stop = stop;
            }
            Click::Stop(stop) | Click::Open(stop) => {
                self.field = None;
                self.go(stop, None);
            }
            Click::Row(row) => {
                if self.field.is_some() {
                    return;
                }
                if self.row() != row {
                    self.set_row(row);
                } else if let Some(item) = items(self.stop).get(row) {
                    self.act(*item);
                }
            }
            Click::Device(mac) => {
                if self.field.is_some() {
                    return;
                }
                let Some(row) = self.devices().iter().position(|d| d.mac == mac) else {
                    return;
                };
                if self.row() == row {
                    self.device = Some(mac);
                    self.toggle_block();
                } else {
                    self.set_row(row);
                }
            }
            Click::CodeField => {
                if self.field.is_none() && self.ussd.phase != Phase::Waiting && self.guard() {
                    self.dial(None);
                }
            }
            Click::MenuOption(number) => self.answer(&number),
            Click::PasswordField => {
                if self.can_sign_in() {
                    self.type_password();
                }
            }
            Click::Remember => {
                if self.can_sign_in() {
                    self.field = None;
                    self.login.on_remember = true;
                    self.login.remember = !self.login.remember;
                }
            }
            Click::Cancel => self.close_sheet(),
            Click::Accept => self.accept_sheet(),
            Click::Mode(index) => self.pick_mode(index),
            Click::Command(index) => {
                self.palette = Some(index);
                self.run_command();
            }
            Click::Key(key) => self.on_key(key),
        }
    }

    // ───────── text boxes ─────────

    fn field_key(&mut self, code: KeyCode, ctrl: bool) {
        let Some(field) = &mut self.field else {
            return;
        };
        let id = field.id;
        if ctrl {
            match code {
                KeyCode::Char('u') => field.clear_before(),
                KeyCode::Char('w') => field.delete_word(),
                KeyCode::Char('a') => field.home(),
                KeyCode::Char('e') => field.end(),
                KeyCode::Char('r') if field.can_mask => field.mask = !field.mask,
                _ => return,
            }
            self.field_edited();
            return;
        }
        match code {
            KeyCode::Enter => return self.submit(id),
            KeyCode::Esc => return self.leave_field(id),
            KeyCode::Tab => return self.tab_in_field(id, 1),
            KeyCode::BackTab => return self.tab_in_field(id, -1),
            KeyCode::Up => return self.vertical_in_field(id, -1),
            KeyCode::Down => return self.vertical_in_field(id, 1),
            KeyCode::PageUp if id == FieldId::Ussd => return self.scroll_reply(-6),
            KeyCode::PageDown if id == FieldId::Ussd => return self.scroll_reply(6),
            KeyCode::Left => return field.left(),
            KeyCode::Right => return field.right(),
            KeyCode::Home => return field.home(),
            KeyCode::End => return field.end(),
            KeyCode::Backspace => field.backspace(),
            KeyCode::Delete => field.delete(),
            KeyCode::Char(c) => {
                if let Err(why) = field.insert(c.encode_utf8(&mut [0; 4])) {
                    self.say_for(why, Tone::Bad, 3);
                }
            }
            _ => return,
        }
        self.field_edited();
    }

    /// Mirrors what is typed into the state that outlives the text box.
    fn field_edited(&mut self) {
        let Some(field) = &self.field else {
            return;
        };
        let value = field.value().to_owned();
        match field.id {
            FieldId::Password => {
                if value != self.login.password
                    && matches!(self.login.phase, LoginPhase::Wrong | LoginPhase::Failed(_))
                {
                    self.login.phase = LoginPhase::Idle;
                }
                self.login.password = value;
            }
            FieldId::Ussd => self.ussd.draft = value,
            FieldId::Filter if value != self.filter => {
                self.filter = value;
                self.device = None;
                self.go(DEVICES, Some(0));
            }
            FieldId::Command => self.palette = Some(0),
            _ => {}
        }
    }

    fn submit(&mut self, id: FieldId) {
        let value = match &self.field {
            Some(field) => field.value().to_owned(),
            None => return,
        };
        match id {
            FieldId::Password => self.sign_in(),
            FieldId::Ussd => self.submit_ussd(),
            FieldId::Filter => self.field = None,
            FieldId::Command => self.run_command(),
            FieldId::Limit => self.submit_limit(&value),
            FieldId::Warn => self.submit_warning(&value),
            FieldId::WifiName => self.submit_wifi_name(value.trim()),
            FieldId::WifiPassword => self.submit_wifi_password(value),
            FieldId::Word => {
                let Some(Sheet::Word { word, .. }) = &self.sheet else {
                    return;
                };
                if value.trim().eq_ignore_ascii_case(word) {
                    self.accept_sheet();
                } else {
                    let said =
                        format!("Type {word} to go ahead, or Esc to keep things as they are");
                    self.say_for(said, Tone::Bad, 4);
                }
            }
        }
    }

    fn leave_field(&mut self, id: FieldId) {
        self.field = None;
        match id {
            FieldId::Password | FieldId::Ussd => {}
            FieldId::Filter => self.clear_filter(),
            FieldId::Command => self.palette = None,
            FieldId::Word => self.sheet = None,
            _ => self.say_for("Not changed", Tone::Info, 2),
        }
    }

    fn tab_in_field(&mut self, id: FieldId, step: isize) {
        match id {
            FieldId::Password => {
                self.field = None;
                self.login.on_remember = true;
            }
            FieldId::Ussd => {
                self.field = None;
                self.go(if step > 0 { 1 } else { DEVICES }, None);
            }
            FieldId::Filter => self.field = None,
            FieldId::Command => self.step_command(step),
            _ => {}
        }
    }

    fn vertical_in_field(&mut self, id: FieldId, step: isize) {
        match id {
            FieldId::Password if step > 0 => self.tab_in_field(id, step),
            FieldId::Ussd => self.step_option(step),
            FieldId::Filter => {
                self.field = None;
                self.move_row(step);
            }
            FieldId::Command => self.step_command(step),
            _ => {}
        }
    }

    // ───────── signing in ─────────

    fn can_sign_in(&self) -> bool {
        !matches!(
            self.login.phase,
            LoginPhase::Busy
                | LoginPhase::Seeking
                | LoginPhase::Unreachable
                | LoginPhase::Locked { until: Some(_) }
        )
    }

    fn sign_in(&mut self) {
        if self.login.password.is_empty() {
            self.say_for("Type the router password first", Tone::Bad, 3);
        } else if self.can_sign_in() {
            self.field = None;
            self.message = None;
            self.login.phase = LoginPhase::Busy;
            self.send(Command::SignIn {
                password: self.login.password.clone(),
                remember: self.login.remember,
            });
        }
    }

    fn login_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('?') => self.help = true,
            KeyCode::Char('r') | KeyCode::Enter if self.login.phase == LoginPhase::Unreachable => {
                self.login.phase = LoginPhase::Seeking;
                self.send(Command::Retry);
            }
            _ if !self.can_sign_in() => {}
            code if is_accept(code) && self.login.on_remember => {
                self.login.remember = !self.login.remember;
            }
            KeyCode::Tab
            | KeyCode::BackTab
            | KeyCode::Down
            | KeyCode::Up
            | KeyCode::Char('j' | 'k' | 'G') => {
                if self.login.on_remember {
                    self.type_password();
                } else {
                    self.login.on_remember = true;
                }
            }
            KeyCode::Enter | KeyCode::Char('i' | 'a') => self.type_password(),
            _ => {}
        }
    }

    // ───────── sheets ─────────

    fn close_sheet(&mut self) {
        self.sheet = None;
        self.field = None;
    }

    fn accept_sheet(&mut self) {
        if let Some(Sheet::Confirm { command, .. } | Sheet::Word { command, .. }) =
            self.sheet.take()
        {
            self.field = None;
            if command == Command::SetWifi(false) {
                self.show_wifi_password = false;
            }
            self.change(command, None);
        }
    }

    fn sheet_key(&mut self, code: KeyCode) {
        if code == KeyCode::Char('?') {
            self.help = true;
            return;
        }
        let page = self.log_height();
        let log_length = self.log_lines().len();
        let after_g = std::mem::take(&mut self.after_g);
        let Some(sheet) = &mut self.sheet else {
            return;
        };
        match sheet {
            Sheet::Confirm { accept, .. } => match code {
                KeyCode::Char('y') => self.accept_sheet(),
                KeyCode::Char('n' | 'q') | KeyCode::Esc => self.close_sheet(),
                code if is_accept(code) => {
                    if *accept {
                        self.accept_sheet();
                    } else {
                        self.close_sheet();
                    }
                }
                KeyCode::Tab
                | KeyCode::BackTab
                | KeyCode::Left
                | KeyCode::Right
                | KeyCode::Up
                | KeyCode::Down
                | KeyCode::Char('h' | 'j' | 'k' | 'l') => *accept = !*accept,
                _ => {}
            },
            Sheet::Mode { selected } => {
                let count = NetworkMode::ALL.len();
                match code {
                    KeyCode::Char('j') | KeyCode::Down | KeyCode::Tab => {
                        *selected = (*selected + 1) % count;
                    }
                    KeyCode::Char('k') | KeyCode::Up | KeyCode::BackTab => {
                        *selected = (*selected + count - 1) % count;
                    }
                    KeyCode::Char('G') | KeyCode::End => *selected = count - 1,
                    KeyCode::Home => *selected = 0,
                    KeyCode::Char('g') if after_g => *selected = 0,
                    KeyCode::Char('g') => self.after_g = true,
                    KeyCode::Esc | KeyCode::Char('q') => self.close_sheet(),
                    code if is_accept(code) => {
                        let index = *selected;
                        self.pick_mode(index);
                    }
                    _ => {}
                }
            }
            Sheet::Log { top } => {
                let last = log_length.saturating_sub(page);
                let old = (*top).min(last);
                *top = match code {
                    KeyCode::Char('j') | KeyCode::Down => old + 1,
                    KeyCode::Char('k') | KeyCode::Up => old.saturating_sub(1),
                    KeyCode::Char('G') | KeyCode::End => last,
                    KeyCode::Char('g') | KeyCode::Home => 0,
                    KeyCode::PageDown => old + page,
                    KeyCode::PageUp => old.saturating_sub(page),
                    KeyCode::Esc | KeyCode::Enter | KeyCode::Char('e' | 'q') => {
                        self.close_sheet();
                        return;
                    }
                    _ => old,
                }
                .min(last);
            }
            Sheet::SignIn => self.login_key(code),
            Sheet::Lost { .. } => match code {
                KeyCode::Char('r') | KeyCode::Enter => self.retry(),
                KeyCode::Esc => {
                    self.sheet = None;
                    self.say("Showing the last known values. r tries again", Tone::Info);
                }
                KeyCode::Char('q') => self.quit = true,
                _ => {}
            },
            Sheet::Restart | Sheet::Word { .. } => {
                if code == KeyCode::Char('q') {
                    self.quit = true;
                }
            }
        }
    }

    fn pick_mode(&mut self, index: usize) {
        self.sheet = None;
        let Some(&mode) = NetworkMode::ALL.get(index) else {
            return;
        };
        if self.router.as_ref().and_then(|r| r.mode) == Some(mode) {
            self.say(format!("Still on {}", mode.label()), Tone::Info);
            return;
        }
        let risk = if mode == NetworkMode::Sa5g {
            "If there is no 5G SA signal here you will have no internet until you switch back. \
             You can still do that from here."
        } else {
            "Wi-Fi stays up."
        };
        self.sheet = Some(Sheet::Confirm {
            title: format!("Switch to {}?", mode.label()),
            lines: vec![
                "The internet drops for up to half a minute while the router finds the network \
                 again."
                    .into(),
                risk.into(),
            ],
            yes: "Switch",
            cuts: &[1],
            accept: false,
            command: Command::SetNetworkMode(mode),
        });
    }

    // ───────── NORMAL mode ─────────

    fn retry(&mut self) {
        if matches!(self.link, Link::Lost { trying: false, .. }) {
            self.send(Command::Retry);
        }
    }

    fn refresh(&mut self) {
        if matches!(self.link, Link::Lost { .. }) {
            self.retry();
            return;
        }
        self.send(Command::Retry);
        self.refreshing_until = Some(self.now + Duration::from_millis(700));
        if self.has_fresh_values() {
            self.say_for("Up to date", Tone::Ok, 2);
        } else {
            self.say_for("Asking the router again", Tone::Info, 3);
        }
    }

    fn normal_key(&mut self, code: KeyCode) {
        let after_g = std::mem::take(&mut self.after_g);
        let on_overview = self.screen == Screen::Overview;
        let along = match code {
            KeyCode::Char('l') | KeyCode::Right | KeyCode::Tab => 1,
            KeyCode::Char('h') | KeyCode::Left | KeyCode::BackTab => 4,
            _ => 0,
        };
        match code {
            KeyCode::Char('g') if !after_g => self.after_g = true,
            KeyCode::Char('g') | KeyCode::Home if on_overview => self.stop = 0,
            KeyCode::Char('g') | KeyCode::Home if self.stop == 0 => self.ussd.scroll = 0,
            KeyCode::Char('g') | KeyCode::Home => self.set_row(0),
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('?') => self.help = true,
            KeyCode::Char(':') => {
                self.palette = Some(0);
                self.field = Some(Field::new(FieldId::Command, "", 20));
            }
            KeyCode::Char('/') => {
                if self.screen != Screen::Stop || self.stop != DEVICES {
                    self.go(DEVICES, Some(0));
                }
                self.field = Some(Field::new(FieldId::Filter, &self.filter, 30));
            }
            KeyCode::Char('u') => self.undo_last(),
            KeyCode::Char('r') => self.refresh(),
            KeyCode::Char(c @ '1'..='5') => self.go(c as usize - '1' as usize, None),
            KeyCode::Char(c @ ('*' | '#')) => {
                if self.guard() {
                    self.dial(Some(c));
                }
            }
            KeyCode::Char('0') => self.screen = Screen::Overview,
            _ if along != 0 => {
                let next = (self.stop + along) % 5;
                if on_overview {
                    self.stop = next;
                } else {
                    self.go(next, None);
                }
            }
            code if on_overview => match code {
                KeyCode::Enter | KeyCode::Char(' ' | 'j') | KeyCode::Down => {
                    self.go(self.stop, None);
                }
                KeyCode::Char('G') | KeyCode::End => self.stop = DEVICES,
                _ => {}
            },
            KeyCode::Esc if self.stop == DEVICES && !self.filter.is_empty() => self.clear_filter(),
            KeyCode::Esc => self.screen = Screen::Overview,
            code if self.stop == 0 => self.codes_key(code),
            code => self.stop_key(code),
        }
    }

    fn codes_key(&mut self, code: KeyCode) {
        let has_options = !self.ussd.options().is_empty();
        match code {
            code if step_of(code) != 0 && has_options => self.step_option(step_of(code)),
            code if step_of(code) != 0 => self.scroll_reply(step_of(code)),
            KeyCode::PageDown => self.scroll_reply(6),
            KeyCode::PageUp => self.scroll_reply(-6),
            KeyCode::Char('G') | KeyCode::End => self.scroll_reply(isize::MAX),
            KeyCode::Char('x') => self.end_ussd(),
            KeyCode::Char('e') => {
                if self.ussd.log.is_empty() {
                    self.say_for("No earlier replies yet", Tone::Info, 3);
                } else {
                    self.sheet = Some(Sheet::Log { top: 0 });
                }
            }
            KeyCode::Enter | KeyCode::Char('i') if self.guard() => {
                if code == KeyCode::Enter && self.ussd.picked().is_some() {
                    self.submit_ussd();
                } else {
                    self.dial(None);
                }
            }
            _ => {}
        }
    }

    fn scroll_reply(&mut self, step: isize) {
        let last = self.reply_scroll_max();
        self.ussd.scroll = self
            .ussd
            .scroll
            .min(last)
            .saturating_add_signed(step)
            .min(last);
    }

    fn move_row(&mut self, step: isize) {
        self.set_row(self.row().saturating_add_signed(step));
    }

    fn stop_key(&mut self, code: KeyCode) {
        match code {
            code if step_of(code) != 0 => self.move_row(step_of(code)),
            KeyCode::Char('G') | KeyCode::End => self.set_row(usize::MAX),
            KeyCode::Char('b' | ' ') | KeyCode::Enter if self.stop == DEVICES => {
                self.toggle_block();
            }
            KeyCode::Char('s') if self.stop == DEVICES => {
                let (sort, by) = match self.sort {
                    Sort::Joined if self.has_speeds() => (Sort::Speed, "download speed"),
                    Sort::Joined | Sort::Speed => (Sort::Name, "name"),
                    Sort::Name => (Sort::Joined, "when they joined"),
                };
                // Keep the same device selected while the list moves around it.
                let row = self.row();
                self.device = self.devices().get(row).map(|d| d.mac.clone());
                self.sort = sort;
                self.say_for(format!("Sorted by {by}"), Tone::Info, 2);
            }
            KeyCode::Char('v') if self.stop == 3 => {
                self.show_wifi_password = !self.show_wifi_password;
            }
            KeyCode::Enter | KeyCode::Char(' ' | 'i') => {
                if let Some(item) = items(self.stop).get(self.row()) {
                    self.act(*item);
                }
            }
            _ => {}
        }
    }

    fn clear_filter(&mut self) {
        self.filter.clear();
        self.go(DEVICES, Some(0));
    }

    // ───────── command list ─────────

    /// Entries that match what is typed, best first.
    pub fn found_commands(&self) -> Vec<&'static Entry> {
        let query = match &self.field {
            Some(field) if field.id == FieldId::Command => field.value().to_lowercase(),
            _ => String::new(),
        };
        let starts = |e: &&Entry| e.0.starts_with(&query);
        let contains =
            |e: &&Entry| !starts(e) && format!("{} {}", e.0, e.1).to_lowercase().contains(&query);
        COMMANDS
            .iter()
            .filter(starts)
            .chain(COMMANDS.iter().filter(contains))
            .collect()
    }

    fn step_command(&mut self, step: isize) {
        let count = self.found_commands().len() as isize;
        if let Some(selected) = self.palette.filter(|_| count > 0) {
            self.palette = Some((selected as isize + step).rem_euclid(count) as usize);
        }
    }

    fn run_command(&mut self) {
        let found = self.found_commands();
        let Some(entry) = self.palette.and_then(|i| found.get(i)) else {
            let query = self.field.as_ref().map_or("", Field::value);
            self.say_for(format!("No command called {query}"), Tone::Bad, 3);
            return;
        };
        let run = entry.2;
        self.palette = None;
        self.field = None;
        run(self);
    }

    fn run(&mut self, stop: usize, row: usize) {
        self.go(stop, Some(row));
        if let Some(item) = items(stop).get(row) {
            self.act(*item);
        }
    }

    // ───────── changing settings ─────────

    /// What Enter does on a row.
    fn act(&mut self, item: Item) {
        if !self.guard() {
            return;
        }
        let Some(router) = self.router.clone() else {
            return;
        };
        match item {
            Item::Data => {
                let off = Command::SetMobileData(false);
                if self.refuse_repeat(&off) {
                    return;
                }
                if router.mobile_data == MobileData::Off {
                    self.change(Command::SetMobileData(true), None);
                    return;
                }
                self.sheet = Some(Sheet::Confirm {
                    title: "Turn mobile data off?".into(),
                    lines: vec![
                        "Every device loses the internet until you turn it back on.".into(),
                        "Wi-Fi stays up, so you can still reach the router from here.".into(),
                    ],
                    yes: "Turn data off",
                    cuts: &[1],
                    accept: false,
                    command: off,
                });
            }
            Item::Mode => {
                if self.refuse_repeat(&Command::SetNetworkMode(NetworkMode::Auto)) {
                    return;
                }
                let current = NetworkMode::ALL
                    .iter()
                    .position(|m| router.mode == Some(*m));
                self.sheet = Some(Sheet::Mode {
                    selected: current.unwrap_or(0),
                });
            }
            Item::Limit => {
                if self.refuse_repeat(&Command::SetDataLimit(None)) {
                    return;
                }
                let value = router.limit_gb.map(text::limit).unwrap_or_default();
                self.type_number(FieldId::Limit, &value, 5);
            }
            Item::Warn => {
                if router.limit_gb.is_none() {
                    self.say(
                        "Set a monthly limit first. The warning is a share of it",
                        Tone::Info,
                    );
                } else if !self.refuse_repeat(&Command::SetDataWarning(0)) {
                    self.type_number(FieldId::Warn, &router.warn_percent.to_string(), 3);
                }
            }
            Item::Protect => match router.battery_protection {
                Some(on) => self.change(
                    Command::SetBatteryProtection(!on),
                    Some(Command::SetBatteryProtection(on)),
                ),
                None => self.say(
                    "The router does not say whether protection is on",
                    Tone::Bad,
                ),
            },
            Item::Restart => {
                self.sheet = Some(Sheet::Confirm {
                    title: "Restart the router?".into(),
                    lines: vec![
                        "Everything goes offline for a minute or two, this computer included."
                            .into(),
                        "Longwire waits and reconnects by itself.".into(),
                    ],
                    yes: "Restart",
                    cuts: &[1, 2, 3],
                    accept: false,
                    command: Command::Restart,
                });
            }
            Item::SavePassword => self.change(Command::SavePassword(!self.password_saved), None),
            Item::SignOut => {
                self.say("Signing out", Tone::Info);
                self.send(Command::SignOut);
            }
            Item::Wifi => {
                let off = Command::SetWifi(false);
                if self.refuse_repeat(&off) {
                    return;
                }
                if !router.wifi_on {
                    self.change(Command::SetWifi(true), None);
                    return;
                }
                let first = match self.connected().len() {
                    0 | 1 => "This computer may lose its link at once.".to_owned(),
                    n => format!("All {n} devices disconnect, and so does this computer."),
                };
                self.sheet = Some(Sheet::Word {
                    title: "Turn Wi-Fi off?".into(),
                    lines: vec![
                        first,
                        "You will not be able to turn it back on from here. You will need \
                         another way in, such as a USB cable."
                            .into(),
                    ],
                    word: "off",
                    cuts: &[2],
                    command: off,
                });
                self.field = Some(Field::new(FieldId::Word, "", 12));
            }
            Item::WifiName => {
                if !self.refuse_repeat(&Command::SetWifiName(String::new())) {
                    // Wi-Fi names hold 32 bytes, not 32 characters.
                    self.field = Some(Field::new(FieldId::WifiName, &router.wifi_name, 32));
                }
            }
            Item::WifiPassword => {
                if !self.refuse_repeat(&Command::SetWifiPassword(String::new())) {
                    let value = router.wifi_password.as_deref().unwrap_or_default();
                    self.field = Some(
                        Field::new(FieldId::WifiPassword, value, 63)
                            .only(
                                |c| c == ' ' || c.is_ascii_graphic(),
                                "Only plain letters, digits and signs work here",
                            )
                            .secret(!self.show_wifi_password),
                    );
                }
            }
        }
    }

    fn type_number(&mut self, id: FieldId, value: &str, max: usize) {
        self.field = Some(Field::new(id, value, max).only(|c| c.is_ascii_digit(), "Numbers only"));
    }

    fn submit_limit(&mut self, value: &str) {
        let Ok(gb) = value.parse::<u32>() else {
            self.say("Use 1 to 99999 GB, or 0 for no limit", Tone::Bad);
            return;
        };
        self.field = None;
        let old = self.router.as_ref().and_then(|r| r.limit_gb);
        let new = (gb > 0).then_some(gb);
        if new.map(f64::from) == old {
            self.say_for("Not changed", Tone::Info, 2);
            return;
        }
        // The command takes whole GB, so a limit like 1.5 GB could not be put back.
        let undo = match old {
            None => Some(None),
            Some(gb) if gb.fract() == 0.0 && (1.0..=99_999.0).contains(&gb) => {
                Some(Some(gb as u32))
            }
            Some(_) => None,
        };
        self.change(Command::SetDataLimit(new), undo.map(Command::SetDataLimit));
    }

    fn submit_warning(&mut self, value: &str) {
        let Some(percent) = value.parse().ok().filter(|n| (1..=100).contains(n)) else {
            self.say("Use 1 to 100 percent", Tone::Bad);
            return;
        };
        self.field = None;
        let old = self.router.as_ref().map(|r| r.warn_percent);
        if old == Some(percent) {
            self.say_for("Not changed", Tone::Info, 2);
            return;
        }
        let undo = old.filter(|n| (1..=100).contains(n));
        self.change(
            Command::SetDataWarning(percent),
            undo.map(Command::SetDataWarning),
        );
    }

    fn submit_wifi_name(&mut self, name: &str) {
        if name.is_empty() {
            self.say("The name cannot be empty", Tone::Bad);
            return;
        }
        self.field = None;
        if self.router.as_ref().is_some_and(|r| r.wifi_name == name) {
            self.say_for("Not changed", Tone::Info, 2);
            return;
        }
        self.sheet = Some(Sheet::Confirm {
            title: format!("Rename Wi-Fi to “{name}”?"),
            lines: vec![
                "Every device disconnects, this computer included.".into(),
                format!("Each one must join “{name}” before it is back online."),
            ],
            yes: "Rename",
            cuts: &[3],
            accept: false,
            command: Command::SetWifiName(name.to_owned()),
        });
    }

    fn submit_wifi_password(&mut self, password: String) {
        if password.len() < 8 {
            self.say("Use at least 8 characters", Tone::Bad);
            return;
        }
        self.field = None;
        let old = self.router.as_ref().and_then(|r| r.wifi_password.as_ref());
        if old == Some(&password) {
            self.say_for("Not changed", Tone::Info, 2);
            return;
        }
        self.sheet = Some(Sheet::Confirm {
            title: "Change the Wi-Fi password?".into(),
            lines: vec![
                "Every device disconnects, this computer included.".into(),
                "Each one needs the new password to rejoin.".into(),
            ],
            yes: "Change it",
            cuts: &[3],
            accept: false,
            command: Command::SetWifiPassword(password),
        });
    }

    fn toggle_block(&mut self) {
        let Some(device) = self.devices().get(self.row()).map(|d| (*d).clone()) else {
            return;
        };
        if !self.guard() {
            return;
        }
        if device.is_me && !device.blocked {
            self.say(
                "This is the computer you are using. Blocking it would lock you out",
                Tone::Bad,
            );
            return;
        }
        let set = |blocked| Command::SetBlocked {
            mac: device.mac.clone(),
            name: device.name.clone(),
            blocked,
        };
        self.change(set(!device.blocked), Some(set(device.blocked)));
    }
}
