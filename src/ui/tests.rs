//! Drives the whole app with keys and scripted backend events, and reads what is on the screen.

use std::{
    sync::mpsc::{Receiver, channel},
    time::{Duration, Instant},
};

use ratatui::{
    Terminal,
    backend::TestBackend,
    crossterm::event::{
        KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    },
};

use super::{
    app::{App, Options},
    text::width,
    theme::Theme,
};
use crate::contract::*;

const GB: u64 = 1024 * 1024 * 1024;

struct Screen {
    app: App,
    commands: Receiver<Command>,
    terminal: Terminal<TestBackend>,
    now: Instant,
}

fn device(name: &str, last: u8) -> Device {
    Device {
        name: name.into(),
        ip: format!("192.168.0.{last}"),
        mac: format!("02:00:00:00:00:{last:02x}"),
        down_rate: Some(125_000.0 * f64::from(last % 7)),
        up_rate: Some(12_500.0),
        ..Device::default()
    }
}

fn state() -> RouterState {
    RouterState {
        model: "U30 Pro".into(),
        operator: "Example Mobile".into(),
        network: "4G+".into(),
        network_detail: "LTE".into(),
        has_service: true,
        bars: 4,
        signal_dbm: Some(-97),
        mobile_data: MobileData::On,
        mode: Some(NetworkMode::Auto),
        battery: Some(53),
        charge: Charge::Charging,
        battery_protection: Some(false),
        down_rate: 1_075_000.0,
        up_rate: 150_000.0,
        session_bytes: Some(GB),
        session_secs: 3960,
        month_down: 63 * GB,
        month_up: 5 * GB,
        limit_gb: Some(200.0),
        warn_percent: 80,
        wifi_on: true,
        wifi_name: "Example-5G".into(),
        wifi_password: Some("demo-pass-2468".into()),
        devices: vec![
            Device {
                is_me: true,
                ..device("Work laptop", 101)
            },
            device("Phone", 102),
            device("Tablet", 103),
        ],
        ..RouterState::default()
    }
}

/// What the owner's router reports.
fn bare_state() -> RouterState {
    let mut state = state();
    state.mode = None;
    state.signal_dbm = None;
    state.battery = None;
    state.charge = Charge::Unknown;
    state.battery_protection = None;
    state.session_bytes = None;
    state.limit_gb = None;
    state.wifi_password = None;
    for device in &mut state.devices {
        device.down_rate = None;
        device.up_rate = None;
    }
    state
}

impl Screen {
    fn new(w: u16, h: u16) -> Self {
        let (sender, commands) = channel();
        let now = Instant::now();
        let options = Options {
            theme: Theme::Dark,
            motion: false,
            host: "http://192.168.0.1".into(),
            utc_offset: 0,
        };
        let mut screen = Self {
            app: App::new(sender, options, now),
            commands,
            terminal: Terminal::new(TestBackend::new(w, h)).unwrap(),
            now,
        };
        screen.draw();
        screen
    }

    fn signed_in_with(w: u16, h: u16, state: RouterState) -> Self {
        let mut screen = Self::new(w, h);
        screen.event(Event::NeedPassword);
        screen.event(Event::SignedIn {
            password_saved: false,
        });
        screen.event(Event::State(Box::new(state)));
        screen.app.message = None;
        screen.draw();
        screen
    }

    fn signed_in() -> Self {
        Self::signed_in_with(120, 36, state())
    }

    fn draw(&mut self) {
        self.terminal.draw(|frame| self.app.draw(frame)).unwrap();
    }

    fn event(&mut self, event: Event) {
        self.app.on_event(event);
        self.draw();
    }

    fn reply(&mut self, text: &str, needs_answer: bool) {
        self.event(Event::Ussd(UssdEvent::Reply {
            text: text.into(),
            needs_answer,
        }));
    }

    fn wait(&mut self, seconds: u64) {
        self.now += Duration::from_secs(seconds);
        self.app.tick(self.now);
        self.draw();
    }

    fn press(&mut self, code: KeyCode) {
        self.app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
        self.draw();
    }

    fn ctrl(&mut self, letter: char) {
        let key = KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL);
        self.app.on_key(key);
        self.draw();
    }

    fn keys(&mut self, keys: &str) {
        for c in keys.chars() {
            self.press(match c {
                '\n' => KeyCode::Enter,
                c => KeyCode::Char(c),
            });
        }
    }

    fn command(&self) -> Option<Command> {
        self.commands.try_recv().ok()
    }

    /// The next command must be exactly this one, with nothing after it.
    #[track_caller]
    fn sent(&self, expected: Command) {
        assert!(self.command() == Some(expected), "a different command");
        self.sent_nothing();
    }

    #[track_caller]
    fn sent_nothing(&self) {
        assert!(self.command().is_none(), "an unexpected command");
    }

    fn rows(&self) -> Vec<String> {
        let buffer = self.terminal.backend().buffer();
        let w = usize::from(buffer.area.width);
        let mut rows = Vec::new();
        for cells in buffer.content.chunks(w) {
            let mut row = String::new();
            let mut skip = 0;
            for cell in cells {
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                skip = width(cell.symbol()).max(1) - 1;
                row.push_str(cell.symbol());
            }
            rows.push(row);
        }
        rows
    }

    fn screen(&self) -> String {
        self.rows().join("\n")
    }

    #[track_caller]
    fn shows(&self, text: &str) {
        assert!(
            self.screen().contains(text),
            "missing {text:?} in\n{}",
            self.screen()
        );
    }

    #[track_caller]
    fn hides(&self, text: &str) {
        assert!(
            !self.screen().contains(text),
            "unexpected {text:?} in\n{}",
            self.screen()
        );
    }

    fn click(&mut self, text: &str) {
        let (y, x) = self
            .rows()
            .iter()
            .enumerate()
            .find_map(|(y, row)| Some((y, width(&row[..row.find(text)?]))))
            .unwrap_or_else(|| panic!("{text:?} is not on the screen"));
        self.app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x as u16,
            row: y as u16,
            modifiers: KeyModifiers::NONE,
        });
        self.draw();
    }

    fn wheel(&mut self, kind: MouseEventKind) {
        self.app.on_mouse(MouseEvent {
            kind,
            column: 10,
            row: 10,
            modifiers: KeyModifiers::NONE,
        });
        self.draw();
    }
}

fn blocking(last: u8, name: &str, blocked: bool) -> Command {
    Command::SetBlocked {
        mac: format!("02:00:00:00:00:{last:02x}"),
        name: name.into(),
        blocked,
    }
}

// ───────── signing in ─────────

#[test]
fn signing_in_sends_the_password_and_choice() {
    let mut s = Screen::new(80, 24);
    s.shows("Looking for the router");
    s.event(Event::NeedPassword);
    s.keys("quiet?\t");
    s.hides("quiet");
    s.press(KeyCode::Backspace);
    s.press(KeyCode::Tab);
    s.keys(" ");
    s.shows("[x] Remember");
    s.press(KeyCode::Tab);
    s.keys("\n");
    s.sent(Command::SignIn {
        password: "quiet".into(),
        remember: true,
    });
    s.shows("Signing in");
    s.keys("\n");
    s.sent_nothing();
}

#[test]
fn an_empty_password_is_not_sent() {
    let mut s = Screen::new(80, 24);
    s.event(Event::NeedPassword);
    s.keys("\n");
    s.sent_nothing();
    s.shows("Type the router password first");
}

#[test]
fn failed_sign_ins_are_explained() {
    let mut s = Screen::new(80, 24);
    let mut fail = |error, text: &str| {
        s.event(Event::SignInFailed(error));
        s.shows(text);
    };
    fail(SignInError::WrongPassword { tries_left: 3 }, "3 tries left");
    fail(
        SignInError::WrongPassword { tries_left: 1 },
        "Last try before it locks",
    );
    fail(SignInError::Other("Busy.".into()), "× Busy.");
    fail(SignInError::Unreachable, "No answer from 192.168.0.1");
    fail(
        SignInError::Locked { seconds: Some(30) },
        "Try again in 30 s",
    );
    s.keys("i\n");
    s.sent_nothing();
    s.wait(31);
    s.hides("Locked");
    s.keys("x\n");
    assert!(s.command().is_some());
}

#[test]
fn an_unreachable_router_can_be_tried_again() {
    let mut s = Screen::new(80, 24);
    s.event(Event::SignInFailed(SignInError::Unreachable));
    s.keys("r");
    s.sent(Command::Retry);
    s.shows("Looking for the router");
}

#[test]
fn loading_ends_with_the_first_reading() {
    let mut s = Screen::new(120, 36);
    s.event(Event::SignedIn {
        password_saved: true,
    });
    s.shows("Reading usage and traffic");
    s.event(Event::State(Box::new(state())));
    s.shows("Signed in with the saved password");
    s.shows("68.0 of 200 GB, 34%");
}

// ───────── moving around ─────────

#[test]
fn every_stop_can_be_reached() {
    let mut s = Screen::signed_in();
    for (key, text) in [
        ("1", "No replies yet"),
        ("2", "Network mode"),
        ("3", "Restart router"),
        ("4", "Broadcasting"),
        ("5", "3 connected"),
        ("0", "Press * or #"),
        ("lll\n", "Restart router"),
        ("h", "Network mode"),
        ("hh", "3 connected"),
    ] {
        s.keys(key);
        s.shows(text);
    }
    s.press(KeyCode::Esc);
    s.shows("Press * or #");
    s.keys("?");
    s.shows("When the badge says TYPE");
    s.press(KeyCode::Esc);
    s.hides("When the badge says TYPE");
}

#[test]
fn rows_move_with_keys_and_wheel() {
    let mut s = Screen::signed_in();
    s.keys("2");
    assert_eq!(s.app.row(), 0);
    s.keys("jj");
    assert_eq!(s.app.row(), 2);
    s.keys("G");
    assert_eq!(s.app.row(), 3);
    s.keys("gg");
    assert_eq!(s.app.row(), 0);
    s.wheel(MouseEventKind::ScrollDown);
    assert_eq!(s.app.row(), 1);
    s.wheel(MouseEventKind::ScrollUp);
    s.wheel(MouseEventKind::ScrollUp);
    assert_eq!(s.app.row(), 0);
}

#[test]
fn the_mouse_reaches_stops_rows_and_buttons() {
    let mut s = Screen::signed_in();
    s.click("5 DEVICES");
    s.click("5 DEVICES");
    s.shows("3 connected");
    s.click("2 CARRIER");
    s.click("Network mode");
    assert_eq!(s.app.row(), 1);
    s.click("Mobile data");
    s.click("Mobile data");
    s.shows("Turn mobile data off?");
    s.click("Cancel");
    s.hides("Turn mobile data off?");
    s.sent_nothing();
    s.click("Mobile data");
    s.click("Turn data off  y");
    s.sent(Command::SetMobileData(false));
}

#[test]
fn q_quits_only_outside_text_boxes() {
    let mut s = Screen::signed_in();
    s.keys("/q");
    assert!(!s.app.quit);
    s.press(KeyCode::Esc);
    s.keys("q");
    assert!(s.app.quit);

    let mut s = Screen::signed_in();
    s.keys("/");
    s.ctrl('c');
    assert!(s.app.quit);
}

#[test]
fn key_releases_do_nothing() {
    let mut s = Screen::signed_in();
    let mut key = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE);
    key.kind = KeyEventKind::Release;
    s.app.on_key(key);
    assert!(!s.app.quit);
}

#[test]
fn commands_run_by_name() {
    let mut s = Screen::signed_in();
    s.keys(":");
    s.shows("See the whole line");
    s.keys("rest\n");
    s.shows("Restart the router?");
    s.press(KeyCode::Esc);
    s.keys(":light\n");
    assert_eq!(s.app.options.theme, Theme::Light);
    s.keys(":zzz\n");
    s.shows("No command");
    s.press(KeyCode::Esc);
    s.sent_nothing();
}

// ───────── changes ─────────

#[test]
fn mobile_data_asks_first_and_shows_only_what_is_true() {
    let mut s = Screen::signed_in();
    s.keys("2\n");
    s.shows("cuts here");
    s.keys("\n");
    s.sent_nothing();
    s.keys("\nn");
    s.sent_nothing();
    s.keys("\nl\n");
    s.sent(Command::SetMobileData(false));
    s.shows("●━━● on");
    s.shows("turning off");
    s.keys("\n");
    s.sent_nothing();
    s.shows("Still working on the last change");

    let mut off = state();
    off.mobile_data = MobileData::Off;
    s.event(Event::State(Box::new(off)));
    s.event(Event::Done(Action::MobileData(false)));
    s.shows("Mobile data is off");
    s.shows("data off");
    s.keys("\n");
    s.sent(Command::SetMobileData(true));
    s.shows("connecting");
}

#[test]
fn the_network_mode_is_chosen_from_a_list() {
    let mut s = Screen::signed_in();
    s.keys("2j\n");
    s.shows("Uses the best signal it can find");
    s.keys("\n");
    s.shows("Still on Auto 5G/4G/3G");
    s.keys("\njj\n");
    s.shows("Switch to 5G SA only?");
    s.keys("y");
    s.sent(Command::SetNetworkMode(NetworkMode::Sa5g));
    s.shows("switching");
    s.event(Event::Failed {
        action: Action::NetworkMode(NetworkMode::Sa5g),
        why: "The router refused.".into(),
    });
    s.shows("The router refused.");
    s.hides("switching");
}

#[test]
fn the_limit_can_be_changed_undone_and_turned_off() {
    let mut s = Screen::signed_in();
    s.keys("2jj\n");
    s.ctrl('u');
    s.keys("3x50\n");
    s.sent(Command::SetDataLimit(Some(350)));
    s.shows("200 GB");
    s.event(Event::Done(Action::DataLimit(Some(350))));
    s.shows("Monthly limit is 350 GB. u undoes it");
    s.keys("u");
    s.sent(Command::SetDataLimit(Some(200)));
    s.event(Event::Done(Action::DataLimit(Some(200))));
    s.shows("Put back to 200 GB");
    s.keys("u");
    s.sent_nothing();
    s.shows("Nothing to undo");

    s.keys("\n");
    s.ctrl('u');
    s.keys("0\n");
    s.sent(Command::SetDataLimit(None));
    s.event(Event::Done(Action::DataLimit(None)));
    s.event(Event::State(Box::new(bare_state())));
    s.shows("68.0 GB used, limit off");
    s.keys("j\n");
    s.shows("Set a monthly limit first");
    s.sent_nothing();
}

#[test]
fn the_warning_must_be_a_percentage() {
    let mut s = Screen::signed_in();
    s.keys("2G\n");
    s.ctrl('u');
    s.keys("101\n");
    s.sent_nothing();
    s.shows("Use 1 to 100 percent");
    s.ctrl('u');
    s.keys("90\n");
    s.sent(Command::SetDataWarning(90));
    s.keys("\n");
    s.sent_nothing();
}

#[test]
fn router_settings_send_their_commands() {
    let mut s = Screen::signed_in();
    s.keys("3\n");
    s.sent(Command::SetBatteryProtection(true));
    s.event(Event::Done(Action::BatteryProtection(true)));
    s.keys("u");
    s.sent(Command::SetBatteryProtection(false));
    s.keys("jj\n");
    s.sent(Command::SavePassword(true));
    s.shows("saving");
    s.event(Event::Done(Action::SavePassword(true)));
    s.shows("in the system keychain");
    s.keys("j\n");
    s.sent(Command::SignOut);
    s.event(Event::SignedOut);
    s.shows("for the U30 Pro");
    s.shows("Signed out");
}

#[test]
fn turning_wifi_off_needs_the_word() {
    let mut s = Screen::signed_in();
    s.keys("4\n");
    s.shows("Turn Wi-Fi off?");
    s.keys("\n");
    s.keys("yes\n");
    s.sent_nothing();
    s.press(KeyCode::Esc);
    s.hides("Turn Wi-Fi off?");
    s.keys("\nOFF\n");
    s.sent(Command::SetWifi(false));
    s.event(Event::Done(Action::Wifi(false)));
    s.event(Event::Lost {
        retry_in: 3,
        cause: Some(Action::Wifi(false)),
    });
    s.shows("You turned Wi-Fi off, so this computer lost its link.");
}

#[test]
fn wifi_name_and_password_ask_before_they_change() {
    let mut s = Screen::signed_in();
    s.keys("4j\n");
    s.ctrl('u');
    s.keys("\n");
    s.shows("The name cannot be empty");
    s.keys("Home q\n");
    s.shows("Rename Wi-Fi to “Home q”?");
    s.press(KeyCode::Esc);
    s.sent_nothing();
    s.keys("\n!\ny");
    s.sent(Command::SetWifiName("Example-5G!".into()));
    s.shows("renaming");
    s.event(Event::Lost {
        retry_in: 3,
        cause: Some(Action::WifiName("Example-5G!".into())),
    });
    s.shows("Wi-Fi is now “Example-5G!”. Join it");
    s.event(Event::Back);
    s.event(Event::Done(Action::WifiName("Example-5G!".into())));
    s.shows("Wi-Fi is now “Example-5G!”");

    s.keys("j\n");
    s.hides("demo-pass");
    s.ctrl('r');
    s.shows("demo-pass-2468");
    s.ctrl('u');
    s.keys("short\n");
    s.shows("Use at least 8 characters");
    s.keys("er-one\ny");
    s.sent(Command::SetWifiPassword("shorter-one".into()));
}

#[test]
fn the_wifi_password_is_hidden_until_asked() {
    let mut s = Screen::signed_in();
    s.keys("4");
    s.hides("demo-pass-2468");
    s.keys("v");
    s.shows("demo-pass-2468");
}

#[test]
fn devices_can_be_blocked_but_not_this_computer() {
    let mut s = Screen::signed_in();
    s.keys("5b");
    s.sent_nothing();
    s.shows("Blocking it would lock you out");
    s.keys("jb");
    s.sent(blocking(102, "Phone", true));
    s.shows("blocking");
    s.keys("b");
    s.sent_nothing();
    s.keys("jb");
    s.sent(blocking(103, "Tablet", true));
    s.event(Event::Done(Action::Blocked {
        name: "Phone".into(),
        blocked: true,
    }));
    s.shows("Phone is blocked. u undoes it");
    s.keys("u");
    s.sent(blocking(102, "Phone", false));
}

#[test]
fn the_selection_follows_the_device_when_the_list_moves() {
    let mut s = Screen::signed_in();
    s.keys("5sj");
    let before = s.app.device.clone();
    let mut moved = state();
    moved.devices.reverse();
    for (i, device) in moved.devices.iter_mut().enumerate() {
        device.down_rate = Some(1000.0 * i as f64);
    }
    s.event(Event::State(Box::new(moved)));
    let selected = s.app.devices()[s.app.row()].mac.clone();
    assert_eq!(Some(selected), before);
}

#[test]
fn the_filter_narrows_the_list() {
    let mut s = Screen::signed_in();
    s.keys("/pho");
    s.shows("1 of 3 shown");
    s.hides("Tablet");
    s.keys("\n");
    s.press(KeyCode::Esc);
    s.shows("Tablet");
    s.keys("/zzz");
    s.shows("No device matches “zzz”.");
}

// ───────── codes ─────────

#[test]
fn codes_are_checked_and_sent_once() {
    let mut s = Screen::signed_in();
    s.keys("*");
    s.keys("1a0\n");
    s.sent_nothing();
    s.shows("A code ends with #");
    s.keys("0#");
    s.sent_nothing();
    s.keys("\n");
    s.sent(Command::UssdSend("*100#".into()));
    s.shows("Waiting for a reply to *100#");
    s.keys("\n*");
    s.sent_nothing();
    s.shows("Still waiting for the last one");
}

#[test]
fn a_pasted_code_is_never_sent_by_itself() {
    let mut s = Screen::signed_in();
    s.keys("1\n");
    s.app.on_paste(" *101#\n");
    s.draw();
    s.sent_nothing();
    s.shows("*101#");
    s.keys("\n");
    s.sent(Command::UssdSend("*101#".into()));
}

#[test]
fn menus_are_answered_with_keys_or_a_click() {
    let mut s = Screen::signed_in();
    s.keys("*100#\n");
    s.command();
    s.reply("Menu\n1. Data\n2. Balance", true);
    s.shows("TYPE");
    s.keys("\n");
    s.sent_nothing();
    s.press(KeyCode::Down);
    s.press(KeyCode::Down);
    s.sent_nothing();
    s.keys("\n");
    s.sent(Command::UssdAnswer("2".into()));
    s.hides("1. Data");
    s.reply("More\n1. Yes\n2. No", true);
    s.shows("Reply to *100# › 2");
    s.click("1. Yes");
    s.sent(Command::UssdAnswer("1".into()));
    s.reply("Done.", false);
    s.shows("final reply");
}

#[test]
fn a_pin_is_never_shown() {
    let mut s = Screen::signed_in();
    s.keys("*100#\n");
    s.command();
    s.reply("Enter your PIN to send 5.", true);
    s.keys("4321");
    s.shows("••••");
    s.hides("4321");
    // Also not in the box or the hints after leaving it.
    s.press(KeyCode::Esc);
    s.hides("4321");
    // Enter first opens the box again, still hidden.
    s.keys("\n");
    s.sent_nothing();
    s.hides("4321");
    s.keys("\n");
    s.sent(Command::UssdAnswer("4321".into()));
    s.hides("4321");
    s.event(Event::Ussd(UssdEvent::Held(true)));
    s.shows("Not sent yet: *100# › ••••");
    s.shows("out as one code");
    s.hides("4321");
    s.event(Event::Ussd(UssdEvent::Held(false)));
    s.shows("Waiting for a reply to *100# › ••••");
    s.reply("Sent.", false);
    s.shows("*100# › ••••");
    s.keys("e");
    s.hides("4321");
}

#[test]
fn a_service_that_ignores_the_rest_of_a_code_is_noticed() {
    let mut s = Screen::signed_in();
    s.keys("*100#\n");
    s.command();
    for (reply, answer) in [
        ("Shop\n1. Data", "1"),
        ("Size\n1. Big", "1"),
        ("Enter PIN", "4321"),
    ] {
        s.reply(reply, true);
        s.keys(answer);
        s.keys("\n");
        s.sent(Command::UssdAnswer(answer.into()));
    }
    s.event(Event::Ussd(UssdEvent::Held(true)));
    s.event(Event::Ussd(UssdEvent::Held(false)));
    s.reply("Shop\n1. Data", true);
    s.sent(Command::UssdCancel);
    s.shows("This service does not take all choices in one code.");
    s.hides("needs an answer");
}

#[test]
fn the_same_menu_again_after_one_code_is_a_normal_reply() {
    let mut s = Screen::signed_in();
    s.keys("*100#\n");
    s.command();
    s.reply("Amount?", true);
    s.keys("500\n");
    s.command();
    s.event(Event::Ussd(UssdEvent::Held(true)));
    s.event(Event::Ussd(UssdEvent::Held(false)));
    s.reply("Amount?", true);
    s.sent_nothing();
    s.shows("needs an answer");
}

#[test]
fn an_old_reply_never_looks_like_the_current_one() {
    let mut s = Screen::signed_in();
    s.keys("*101#\n");
    s.command();
    s.reply("Balance 24.60", false);
    s.shows("● Reply to *101#");
    s.keys("*");
    s.shows("Earlier reply to *101#");
    s.keys("102#\n");
    s.command();
    s.shows("Waiting for a reply to *102#");
    s.event(Event::Ussd(UssdEvent::NoReply));
    s.shows("Nothing came back in 30 seconds.");
    s.shows("*102#");
}

#[test]
fn a_reply_to_a_cancelled_code_is_dropped() {
    let mut s = Screen::signed_in();
    s.keys("*101#\n");
    s.command();
    s.keys("x");
    s.sent(Command::UssdCancel);
    s.shows("You ended this session.");
    // The reply was already on its way when we cancelled.
    s.reply("Late balance", false);
    s.hides("Late balance");
    s.keys("*102#\n");
    s.sent_nothing();
    s.shows("Still ending the last session");
    s.event(Event::Ussd(UssdEvent::Cancelled));
    s.keys("\n");
    s.sent(Command::UssdSend("*102#".into()));
    s.reply("Services", false);
    s.shows("Services");
    s.hides("Late balance");
}

#[test]
fn a_reply_that_lands_elsewhere_is_announced() {
    let mut s = Screen::signed_in();
    s.keys("*100#\n2");
    s.command();
    s.reply("Menu\n1. Data", true);
    s.shows("A reply to *100# needs an answer. 1 opens it");
    s.keys("1");
    s.shows("1. Data");
    s.sent_nothing();
}

#[test]
fn rejected_and_failed_codes_are_explained() {
    let mut s = Screen::signed_in();
    for (event, text) in [
        (
            UssdEvent::Rejected,
            "The network does not accept this code.",
        ),
        (
            UssdEvent::Failed {
                why: "The router did not answer.".into(),
            },
            "The router did not answer.",
        ),
    ] {
        s.keys("*109#\n");
        s.command();
        s.event(Event::Ussd(event));
        s.shows(text);
    }
    let mut dead = state();
    dead.has_service = false;
    s.event(Event::State(Box::new(dead)));
    s.keys("*101#\n");
    s.sent_nothing();
    s.shows("There is no mobile service, so nothing was sent.");
}

#[test]
fn long_replies_scroll_and_the_log_keeps_them() {
    let mut s = Screen::signed_in_with(80, 24, state());
    s.keys("*102#\n");
    s.command();
    let long: Vec<String> = (1..=30).map(|i| format!("- line {i}")).collect();
    s.reply(&long.join("\n"), false);
    s.shows("More below");
    s.hides("- line 30");
    s.keys("G");
    s.shows("- line 30");
    s.shows("End of reply");
    s.keys("gg");
    s.shows("- line 1");
    s.keys("*101#\n");
    s.command();
    s.reply("Balance", false);
    s.keys("e");
    s.shows("Earlier replies, newest first");
    s.keys("G");
    s.shows("- line 30");
}

// ───────── losing the router and the session ─────────

#[test]
fn a_lost_router_stops_changes_but_not_looking_around() {
    let mut s = Screen::signed_in();
    let lost = || Event::Lost {
        retry_in: 6,
        cause: None,
    };
    s.event(lost());
    s.shows("Lost the router");
    s.shows("Trying again in 6 s");
    s.keys("r");
    s.sent(Command::Retry);
    s.event(Event::Retrying);
    s.shows("Trying now");
    s.keys("r");
    s.sent_nothing();
    s.event(lost());
    s.shows("Still no answer");
    s.press(KeyCode::Esc);
    s.hides("Lost the router");
    s.keys("2\n");
    s.shows("Not while the router is out of reach");
    s.sent_nothing();
    s.event(Event::Back);
    s.shows("Back in touch with the router");
}

#[test]
fn a_quiet_renewal_keeps_what_is_typed() {
    let mut s = Screen::signed_in();
    s.keys("4j\n!!");
    s.event(Event::Expired { renewing: true });
    s.shows("signing you back in");
    s.shows("Example-5G!!");
    s.event(Event::SignedIn {
        password_saved: false,
    });
    s.keys("?");
    s.shows("Example-5G!!?");
}

#[test]
fn an_ended_session_asks_again_and_carries_on() {
    let mut s = Screen::signed_in();
    s.keys("4j\n!!");
    s.event(Event::Expired { renewing: false });
    s.shows("Your session ended");
    s.keys("secret\n");
    s.sent(Command::SignIn {
        password: "secret".into(),
        remember: false,
    });
    s.event(Event::SigningIn { saved: false });
    s.event(Event::SignInFailed(SignInError::WrongPassword {
        tries_left: 4,
    }));
    s.shows("4 tries left");
    s.event(Event::SignedIn {
        password_saved: false,
    });
    s.hides("Your session ended");
    s.shows("Example-5G!!");
}

#[test]
fn a_restart_is_followed_until_the_router_is_back() {
    let mut s = Screen::signed_in();
    s.keys("3j\ny");
    s.sent(Command::Restart);
    s.shows("Restarting the router");
    s.event(Event::Done(Action::Restart));
    s.event(Event::State(Box::new(state())));
    s.shows("Restarting the router");
    s.event(Event::Lost {
        retry_in: 3,
        cause: Some(Action::Restart),
    });
    s.shows("✓ Shutting down");
    s.hides("Lost the router");
    s.event(Event::Retrying);
    s.event(Event::Back);
    s.event(Event::Expired { renewing: true });
    s.event(Event::SignedIn {
        password_saved: false,
    });
    let mut searching = state();
    searching.has_service = false;
    s.event(Event::State(Box::new(searching)));
    s.shows("✓ Starting up");
    s.event(Event::State(Box::new(state())));
    s.shows("The router is back");
    s.hides("Restarting the router");
}

#[test]
fn a_refused_restart_goes_back_to_normal() {
    let mut s = Screen::signed_in();
    s.keys("3j\ny");
    s.event(Event::Failed {
        action: Action::Restart,
        why: "The router refused.".into(),
    });
    s.hides("Restarting the router");
    s.shows("The router refused.");
}

// ───────── what the router does not say, and what it says oddly ─────────

#[test]
fn missing_values_are_never_invented() {
    for (w, h) in [(80, 24), (120, 36)] {
        let mut s = Screen::signed_in_with(w, h, bare_state());
        s.shows("68.0 GB used, limit off");
        s.shows("Mode unknown");
        s.keys("3");
        s.shows("online for 1h 06m");
        s.hides("this session");
        s.shows("unknown");
        s.keys("\n");
        s.sent_nothing();
        s.keys("4");
        s.shows("unknown");
        s.keys("5");
        s.shows("ADDRESS");
        s.hides("LAST 24 S");
        s.hides("Taking");
        for key in "12340".chars() {
            s.keys(&key.to_string());
            for lie in [" 0%", "NaN", "None", "0 dBm"] {
                s.hides(lie);
            }
        }
    }
}

#[test]
fn router_text_cannot_break_the_screen() {
    let mut odd = state();
    odd.operator = "ኢትዮ ሞባይል 家庭移动网络公司".into();
    odd.wifi_name = "家庭📶\x1b[2J\u{202e}ቤት".into();
    odd.devices = vec![
        device("家庭平板电脑家庭平板电脑家庭平板电脑", 101),
        device("\x1b]0;x\x07📱📱📱 ስልክ", 102),
        device("", 103),
    ];
    for (w, h) in [(80, 24), (100, 30), (120, 36), (200, 60)] {
        let mut s = Screen::signed_in_with(w, h, odd.clone());
        for key in "012345".chars() {
            s.keys(&key.to_string());
            assert!(!s.screen().contains(['\x1b', '\x07', '\u{202e}']));
            for row in s.rows() {
                assert_eq!(width(&row), usize::from(w), "{row:?}");
            }
        }
        // The columns after a wide name still line up.
        let rows = s.rows();
        let ip_at = |ip: &str| {
            let row = rows.iter().find(|row| row.contains(ip)).unwrap();
            width(&row[..row.find(ip).unwrap()])
        };
        assert_eq!(ip_at("192.168.0.101"), ip_at("192.168.0.103"));
        assert_eq!(ip_at("192.168.0.102"), ip_at("192.168.0.103"));
        s.keys("*1#\n");
        s.reply("1. 家庭网络\x1b[31m\n2. ሰላም", true);
        s.shows("1. 家庭网络[31m");
    }
}

#[test]
fn many_devices_scroll_and_stay_reachable() {
    let mut crowd = state();
    crowd.devices = (100..140)
        .map(|i| device(&format!("Device {i}"), i))
        .collect();
    for (w, h) in [(80, 24), (120, 36)] {
        let mut s = Screen::signed_in_with(w, h, crowd.clone());
        s.keys("5");
        s.shows("Device 100");
        s.hides("Device 139");
        s.keys("G");
        s.shows("Device 139");
        s.shows("of 40");
        s.shows("of the download right now");
    }
}

/// Walks through everything at one size. Drawing outside the grid would panic or cut a row short.
fn tour(w: u16, h: u16, theme: Theme, state: &RouterState) {
    let mut s = Screen::signed_in_with(w, h, state.clone());
    s.app.options.theme = theme;
    s.app.options.motion = true;
    let step = |s: &mut Screen, keys: &str| {
        s.keys(keys);
        for _ in 0..4 {
            s.app.frame += 7;
            s.draw();
        }
        let bottom = s.rows().pop().unwrap_or_default();
        assert_eq!(width(&bottom), usize::from(w));
    };
    for keys in [
        "?", "?", ":", "wi", "\n", "0", "2", "\n", "n", "j\n", "jj\n", "n", "jj\n", "9\n", "j\n",
        "8\n", "3", "jjj", "4", "v", "\n", "off", "\n", "j\n", "5", "/", "a\n", "s", "s", "1",
        "*100#", "\n",
    ] {
        step(&mut s, keys);
    }
    s.reply("Enter PIN\n1. a", true);
    step(&mut s, "12");
    s.event(Event::Expired { renewing: false });
    step(&mut s, "x\n");
    s.event(Event::SignInFailed(SignInError::Locked { seconds: None }));
    step(&mut s, "");
    s.event(Event::SignedIn {
        password_saved: true,
    });
    s.event(Event::Lost {
        retry_in: 9,
        cause: None,
    });
    step(&mut s, "5");
    s.event(Event::Back);
    s.app.sheet = None;
    s.app.field = None;
    step(&mut s, "3gg");
    step(&mut s, "j\ny");
}

#[test]
fn every_size_theme_and_state_draws() {
    for (w, h) in [
        (80, 24),
        (100, 30),
        (109, 24),
        (110, 31),
        (120, 36),
        (200, 60),
    ] {
        for theme in [Theme::Dark, Theme::Light, Theme::Sixteen, Theme::Mono] {
            tour(w, h, theme, &state());
            tour(w, h, theme, &bare_state());
        }
    }
}

#[test]
fn resizing_to_a_tiny_window_explains_itself_and_recovers() {
    let mut s = Screen::signed_in();
    for (w, h) in [(79, 24), (64, 20), (10, 3), (1, 1)] {
        s.terminal.backend_mut().resize(w, h);
        s.draw();
    }
    s.terminal.backend_mut().resize(64, 20);
    s.draw();
    s.shows("ZTE TUI needs 80 by 24");
    s.shows("This window is 64 by 20");
    s.keys("2\n");
    s.sent_nothing();
    s.terminal.backend_mut().resize(80, 24);
    s.draw();
    s.shows("Press * or #");
}

#[test]
fn half_typed_answers_are_not_sent_by_accident() {
    let mut s = Screen::signed_in();
    s.keys("*100#");
    s.press(KeyCode::Enter);
    s.sent(Command::UssdSend("*100#".into()));
    s.reply("Buy data?\n1. Yes\n2. No", true);
    s.keys("7");
    s.press(KeyCode::Esc);
    s.shows("Enter answer");
    s.press(KeyCode::Enter);
    s.sent_nothing();

    // An option that is picked, and so highlighted, does go out.
    s.press(KeyCode::Esc);
    s.press(KeyCode::Char('j'));
    s.shows("Enter send 1");
    s.press(KeyCode::Enter);
    s.sent(Command::UssdAnswer("1".into()));
}

#[test]
fn picking_from_a_long_menu_keeps_the_choice_in_sight() {
    let mut s = Screen::signed_in_with(80, 24, state());
    s.keys("*100#");
    s.press(KeyCode::Enter);
    let menu: Vec<_> = (1..=20).map(|n| format!("{n}. Choice {n}")).collect();
    s.reply(&menu.join("\n"), true);
    s.hides("Choice 20");
    s.press(KeyCode::Up);
    s.shows("20. Choice 20");
    s.press(KeyCode::Down);
    s.shows("1. Choice 1 ");
    for n in 2..=12 {
        s.press(KeyCode::Down);
        s.shows(&format!("{n}. Choice {n}"));
    }
}
