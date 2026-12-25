//! What the app knows, and how backend events change it. Drawing lives in `draw`, input in `input`.

use std::{
    collections::HashMap,
    sync::mpsc::{Sender, channel},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use super::{
    canvas::Hit,
    field::{Field, FieldId},
    history::History,
    text,
    theme::Theme,
    ussd::{Phase, Ussd},
};
use crate::contract::{Action, Command, Device, Event, RouterState, SignInError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Login,
    Overview,
    /// One of [`STOPS`], see `App::stop`.
    Stop,
}

/// The five stops along the line, left to right.
pub const STOPS: [&str; 5] = ["CODES", "CARRIER", "ROUTER", "WI-FI", "DEVICES"];
pub const DEVICES: usize = 4;

/// A row that can be changed inside a stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Data,
    Mode,
    Limit,
    Warn,
    Protect,
    Restart,
    SavePassword,
    SignOut,
    Wifi,
    WifiName,
    WifiPassword,
}

pub fn items(stop: usize) -> &'static [Item] {
    match stop {
        1 => &[Item::Data, Item::Mode, Item::Limit, Item::Warn],
        2 => &[
            Item::Protect,
            Item::Restart,
            Item::SavePassword,
            Item::SignOut,
        ],
        3 => &[Item::Wifi, Item::WifiName, Item::WifiPassword],
        _ => &[],
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Ok,
    Bad,
    Info,
}

#[derive(Debug)]
pub struct Message {
    pub text: String,
    pub tone: Tone,
    pub until: Instant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoginPhase {
    /// Before the backend said anything, and while it looks for the router again.
    Seeking,
    Idle,
    Busy,
    Wrong,
    Locked {
        until: Option<Instant>,
    },
    Unreachable,
    Failed(String),
}

#[derive(Debug)]
pub struct Login {
    pub phase: LoginPhase,
    pub password: String,
    pub remember: bool,
    /// The "remember" box has the focus, not the password.
    pub on_remember: bool,
    pub tries_left: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
    Up,
    Lost {
        since: Instant,
        retry_at: Instant,
        trying: bool,
        /// The session had already ended, so signing in comes next.
        signed_out: bool,
    },
    /// The backend signs in again by itself.
    Renewing,
    /// The person must sign in again.
    Expired,
    Restarting(Restart),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Restart {
    pub since: Instant,
    went_away: bool,
    back_at: Option<Instant>,
    accepted_at: Option<Instant>,
    wifi_was_on: bool,
    has_service: bool,
}

impl Restart {
    pub const PHASES: [&'static str; 4] = [
        "Shutting down",
        "Starting up",
        "Finding a signal",
        "Starting Wi-Fi",
    ];

    /// How far it is, judged only by what the router shows.
    pub fn phase(&self) -> usize {
        match (self.went_away, self.back_at, self.has_service) {
            (false, ..) => 0,
            (true, None, _) => 1,
            (true, Some(_), false) => 2,
            (true, Some(_), true) => 3,
        }
    }
}

#[derive(Clone, PartialEq)]
pub enum Sheet {
    Confirm {
        title: String,
        lines: Vec<String>,
        yes: &'static str,
        /// Stretches of the line that will break.
        cuts: &'static [usize],
        accept: bool,
        command: Command,
    },
    /// Needs a typed word, for changes that cannot be undone from here.
    Word {
        title: String,
        lines: Vec<String>,
        word: &'static str,
        cuts: &'static [usize],
        command: Command,
    },
    Mode {
        selected: usize,
    },
    Log {
        top: usize,
    },
    SignIn,
    Lost {
        why: String,
    },
    Restart,
}

/// A change the router has not confirmed yet.
pub struct Change {
    pub command: Command,
    action: Action,
    undo: Option<Command>,
    undoing: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Joined,
    Speed,
    Name,
}

/// A bright front that runs along the line to the selected row.
#[derive(Clone, Copy, Debug)]
pub struct Pulse {
    pub start: u64,
    /// Old and new row, or `None` when it starts at the stop itself.
    pub rows: Option<(usize, usize)>,
}

const PULSE_FRAMES: u64 = 24;
const REVEAL_STEP: Duration = Duration::from_millis(280);

#[derive(Clone)]
pub struct Options {
    pub theme: Theme,
    pub motion: bool,
    pub host: String,
    /// Seconds to add to UTC for the clock.
    pub utc_offset: i64,
}

pub struct App {
    commands: Sender<Command>,
    pub options: Options,
    pub now: Instant,
    pub frame: u64,
    pub size: (i32, i32),

    pub screen: Screen,
    pub stop: usize,
    rows: [usize; 5],
    /// MAC of the selected device, so that a reordered list never moves the selection.
    pub device: Option<String>,
    /// While this is set, keys go into the text box.
    pub field: Option<Field>,
    pub sheet: Option<Sheet>,
    pub help: bool,
    /// Selected entry of the command list, when it is open.
    pub palette: Option<usize>,
    pub after_g: bool,
    pub message: Option<Message>,
    pub pulse: Option<Pulse>,
    pub filter: String,
    pub sort: Sort,
    pub show_wifi_password: bool,
    pub refreshing_until: Option<Instant>,

    pub login: Login,
    pub link: Link,
    pub password_saved: bool,
    /// What was open when the session ended, put back after signing in.
    set_aside: Option<(Option<Field>, Option<Sheet>)>,
    pub router: Option<RouterState>,
    loaded_at: Option<Instant>,
    read_at: Option<Instant>,
    pub ussd: Ussd,
    changes: Vec<Change>,
    pub undo: Option<Command>,

    pub down: History,
    pub up: History,
    pub battery: History,
    pub speeds: HashMap<String, History>,

    pub hits: Vec<Hit>,
    pub quit: bool,
}

/// Battery readings are kept this far apart, for up to three hours.
pub const BATTERY_STEP: u64 = 10;
pub const BATTERY_KEEP: usize = 3 * 3600 / BATTERY_STEP as usize;

impl App {
    pub fn new(commands: Sender<Command>, options: Options, now: Instant) -> Self {
        let second = Duration::from_secs(1);
        Self {
            commands,
            options,
            now,
            frame: 0,
            size: (0, 0),
            screen: Screen::Login,
            stop: 1,
            rows: [0; 5],
            device: None,
            field: None,
            sheet: None,
            help: false,
            palette: None,
            after_g: false,
            message: None,
            pulse: None,
            filter: String::new(),
            sort: Sort::default(),
            show_wifi_password: false,
            refreshing_until: None,
            login: Login {
                phase: LoginPhase::Seeking,
                password: String::new(),
                remember: false,
                on_remember: false,
                tries_left: None,
            },
            link: Link::Up,
            password_saved: false,
            set_aside: None,
            router: None,
            loaded_at: None,
            read_at: None,
            ussd: Ussd::new(now),
            changes: Vec::new(),
            undo: None,
            down: History::new(second, 1200),
            up: History::new(second, 1200),
            battery: History::new(second * BATTERY_STEP as u32, BATTERY_KEEP),
            speeds: HashMap::new(),
            hits: Vec::new(),
            quit: false,
        }
    }

    pub fn send(&mut self, command: Command) {
        if self.commands.send(command).is_err() {
            self.backend_stopped();
        }
    }

    pub fn backend_stopped(&mut self) {
        self.say_for(
            "The part that talks to the router stopped. Quit and start again",
            Tone::Bad,
            3600,
        );
    }

    pub fn say(&mut self, text: impl Into<String>, tone: Tone) {
        self.say_for(text, tone, 6);
    }

    pub fn say_for(&mut self, text: impl Into<String>, tone: Tone, seconds: u64) {
        self.message = Some(Message {
            text: text.into(),
            tone,
            until: self.now + Duration::from_secs(seconds),
        });
    }

    /// Wall-clock time as `HH:MM:SS`.
    pub fn clock(&self) -> String {
        let utc = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let s = (utc + self.options.utc_offset).rem_euclid(86_400);
        format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    }

    /// Moves time forward. Call before handling input, events and drawing.
    pub fn tick(&mut self, now: Instant) {
        self.now = now;
        if self.message.as_ref().is_some_and(|m| now > m.until) {
            self.message = None;
        }
        if self
            .pulse
            .is_some_and(|p| self.frame.saturating_sub(p.start) > PULSE_FRAMES)
        {
            self.pulse = None;
        }
        if let LoginPhase::Locked { until: Some(until) } = self.login.phase
            && now >= until
        {
            self.login.tries_left = None;
            self.login.phase = LoginPhase::Idle;
            self.type_password();
        }
        self.check_restart();
    }

    /// Whether something on screen moves by itself right now.
    pub fn is_animating(&self) -> bool {
        if !self.options.motion || self.is_too_small() || self.help {
            return false;
        }
        let signing_in = matches!(self.login.phase, LoginPhase::Busy | LoginPhase::Seeking);
        if self.screen == Screen::Login {
            return signing_in;
        }
        let link_moves = match self.link {
            Link::Up => self
                .router
                .as_ref()
                .is_some_and(|r| text::megabits(r.down_rate.max(r.up_rate)) >= 0.02),
            Link::Lost { trying, .. } => trying,
            Link::Renewing | Link::Restarting(_) => true,
            Link::Expired => signing_in,
        };
        link_moves
            || self.ussd.phase == Phase::Waiting
            || !self.changes.is_empty()
            || self.reveal() < 5
            || self.pulse.is_some()
            || self.refreshing_until.is_some_and(|t| t > self.now)
            || matches!(self.sheet, Some(Sheet::Confirm { .. } | Sheet::Word { .. }))
    }

    pub fn is_too_small(&self) -> bool {
        self.size.0 < 80 || self.size.1 < 24
    }

    /// How much of the line is lit after signing in, 0 to 5.
    pub fn reveal(&self) -> usize {
        match self.loaded_at {
            None => 0,
            Some(_) if !self.options.motion => 5,
            Some(at) => {
                let steps = self.now.duration_since(at).as_millis() / REVEAL_STEP.as_millis();
                (1 + steps).min(5) as usize
            }
        }
    }

    // ───────── moving around ─────────

    pub fn go(&mut self, stop: usize, row: Option<usize>) {
        if self.stop != stop || self.screen != Screen::Stop {
            self.pulse = Some(Pulse {
                start: self.frame,
                rows: None,
            });
        }
        self.screen = Screen::Stop;
        self.stop = stop;
        if stop == 0 {
            self.ussd.unread = false;
        }
        if let Some(row) = row {
            self.rows[stop] = row;
            self.device = None;
        }
    }

    pub fn row_count(&self) -> usize {
        match self.stop {
            0 => 1,
            DEVICES => self.devices().len(),
            stop => items(stop).len(),
        }
    }

    /// The selected row, inside the list as it is now.
    pub fn row(&self) -> usize {
        if self.stop == DEVICES
            && let Some(mac) = &self.device
            && let Some(row) = self.devices().iter().position(|d| d.mac == *mac)
        {
            return row;
        }
        self.rows[self.stop].min(self.row_count().saturating_sub(1))
    }

    pub fn set_row(&mut self, row: usize) {
        let Some(last) = self.row_count().checked_sub(1) else {
            return;
        };
        let (old, new) = (self.row(), row.min(last));
        if self.stop == DEVICES {
            self.device = self.devices().get(new).map(|d| d.mac.clone());
        }
        self.rows[self.stop] = new;
        if old != new {
            self.pulse = Some(Pulse {
                start: self.frame,
                rows: Some((old, new)),
            });
        }
    }

    /// Devices as listed: filtered, then sorted.
    pub fn devices(&self) -> Vec<&Device> {
        let query = self.filter.to_lowercase();
        let matches = |d: &&Device| {
            let blocked = if d.blocked { " blocked" } else { "" };
            let me = if d.is_me { " this device" } else { "" };
            format!("{} {} {}{blocked}{me}", d.name, d.ip, d.mac)
                .to_lowercase()
                .contains(&query)
        };
        let all = self.router.iter().flat_map(|r| &r.devices);
        let mut list: Vec<&Device> = all.filter(matches).collect();
        match self.sort {
            Sort::Joined => {}
            Sort::Speed => sort_by_speed(&mut list),
            Sort::Name => list.sort_by_key(|d| d.name.to_lowercase()),
        }
        list
    }

    pub fn connected(&self) -> Vec<&Device> {
        let all = self.router.iter().flat_map(|r| &r.devices);
        all.filter(|d| !d.blocked).collect()
    }

    /// Whether the router reports speeds per device.
    pub fn has_speeds(&self) -> bool {
        self.connected().iter().any(|d| d.down_rate.is_some())
    }

    // ───────── changing things ─────────

    /// False, with an explanation, when the router cannot take a change right now.
    pub fn guard(&mut self) -> bool {
        match self.link {
            Link::Up => true,
            Link::Lost { .. } => {
                self.say(
                    "Not while the router is out of reach. r tries again",
                    Tone::Bad,
                );
                false
            }
            _ => {
                self.say("Signing you back in. Try again in a moment", Tone::Info);
                false
            }
        }
    }

    /// The first unconfirmed change that `is_it` accepts.
    pub fn pending(&self, is_it: impl Fn(&Command) -> bool) -> Option<&Command> {
        self.changes.iter().map(|c| &c.command).find(|c| is_it(c))
    }

    /// True, with an explanation, when the same setting is still being changed.
    pub fn refuse_repeat(&mut self, command: &Command) -> bool {
        let busy = self.pending(|other| same_setting(command, other)).is_some();
        if busy {
            self.say_for("Still working on the last change", Tone::Info, 3);
        }
        busy
    }

    /// Sends a change. `undo` is the command that puts the old value back.
    pub fn change(&mut self, command: Command, undo: Option<Command>) {
        self.start_change(command, undo, false);
    }

    pub fn undo_last(&mut self) {
        let Some(command) = self.undo.clone() else {
            self.say_for("Nothing to undo", Tone::Info, 2);
            return;
        };
        if self.start_change(command, None, true) {
            self.undo = None;
        }
    }

    fn start_change(&mut self, command: Command, undo: Option<Command>, undoing: bool) -> bool {
        let Some(action) = action_of(&command) else {
            return false;
        };
        if !self.guard() || self.refuse_repeat(&command) {
            return false;
        }
        match &command {
            Command::Restart => self.begin_restart(),
            Command::SetMobileData(true) => self.say("Connecting", Tone::Info),
            Command::SetNetworkMode(_) => self.say("Looking for the network", Tone::Info),
            _ => {}
        }
        self.changes.push(Change {
            command: command.clone(),
            action,
            undo,
            undoing,
        });
        self.send(command);
        true
    }

    fn take_change(&mut self, action: &Action) -> Option<Change> {
        let index = self.changes.iter().position(|c| c.action == *action)?;
        Some(self.changes.remove(index))
    }

    fn done(&mut self, action: Action) {
        let change = self.take_change(&action);
        match &action {
            Action::SavePassword(saved) => {
                self.password_saved = *saved;
                if *saved && change.is_none() {
                    // The "remember" box on the sign-in screen asked for it.
                    self.say("Signed in. Password saved in the system keychain", Tone::Ok);
                }
            }
            Action::Restart => {
                // The router only agreed to restart. `Lost` and `Back` tell the rest.
                if let Link::Restarting(restart) = &mut self.link {
                    restart.accepted_at = Some(self.now);
                }
                return;
            }
            _ => {}
        }
        let Some(change) = change else {
            return;
        };
        let mut said = done_text(&action, change.undoing);
        if change.undo.is_some() {
            said.push_str(". u undoes it");
            self.undo = change.undo;
        }
        self.say(said, Tone::Ok);
    }

    fn failed(&mut self, action: &Action, why: &str) {
        self.take_change(action);
        if *action == Action::Restart {
            self.link = Link::Up;
            self.close_sheet_if(|s| *s == Sheet::Restart);
        }
        self.say_for(text::clean_line(why), Tone::Bad, 10);
    }

    fn close_sheet_if(&mut self, matches: impl Fn(&Sheet) -> bool) {
        if self.sheet.as_ref().is_some_and(matches) {
            self.sheet = None;
        }
    }

    // ───────── restarting ─────────

    fn begin_restart(&mut self) {
        self.field = None;
        self.palette = None;
        self.sheet = Some(Sheet::Restart);
        self.link = Link::Restarting(Restart {
            since: self.now,
            went_away: false,
            back_at: None,
            accepted_at: None,
            wifi_was_on: self.router.as_ref().is_none_or(|r| r.wifi_on),
            has_service: false,
        });
    }

    fn end_restart(&mut self, said: &str, tone: Tone) {
        self.link = Link::Up;
        self.close_sheet_if(|s| *s == Sheet::Restart);
        self.take_change(&Action::Restart);
        self.say(said, tone);
    }

    /// Ends the restart view when the usual signs never come.
    fn check_restart(&mut self) {
        let Link::Restarting(restart) = &self.link else {
            return;
        };
        let older = |at: Instant, seconds| {
            self.now.saturating_duration_since(at) > Duration::from_secs(seconds)
        };
        if restart.back_at.is_some_and(|at| older(at, 60)) {
            self.end_restart("The router is back", Tone::Ok);
        } else if !restart.went_away && restart.accepted_at.is_some_and(|at| older(at, 90)) {
            self.end_restart(
                "The router never went away, so it may not have restarted",
                Tone::Bad,
            );
        }
    }

    // ───────── backend events ─────────

    pub fn on_event(&mut self, event: Event) {
        match event {
            Event::NeedPassword | Event::Expired { renewing: false } => {
                self.login.phase = LoginPhase::Idle;
                self.ask_for_password();
            }
            Event::SigningIn { .. } => {
                if self.screen == Screen::Login || self.sheet == Some(Sheet::SignIn) {
                    self.field = None;
                    self.login.phase = LoginPhase::Busy;
                }
            }
            Event::SignedIn { password_saved } => self.signed_in(password_saved),
            Event::SignInFailed(error) => self.sign_in_failed(error),
            Event::SignedOut => self.signed_out(),
            Event::Expired { renewing: true } => {
                if matches!(self.link, Link::Up | Link::Lost { .. }) {
                    self.close_sheet_if(|s| matches!(s, Sheet::Lost { .. }));
                    self.link = Link::Renewing;
                }
            }
            Event::State(state) => self.read(*state),
            Event::Lost { retry_in, cause } => self.lost(retry_in, cause),
            Event::Retrying => {
                if let Link::Lost { trying, .. } = &mut self.link {
                    *trying = true;
                } else if self.screen == Screen::Login {
                    self.login.phase = LoginPhase::Seeking;
                }
            }
            Event::Back => self.back(),
            Event::Done(action) => self.done(action),
            Event::Failed { action, why } => self.failed(&action, &why),
            Event::Ussd(event) => self.on_ussd(event),
        }
    }

    pub fn type_password(&mut self) {
        self.login.on_remember = false;
        self.field = Some(Field::new(FieldId::Password, &self.login.password, 64).secret(true));
    }

    /// Opens the password box: on the sign-in screen, or in a sheet over what was open.
    fn ask_for_password(&mut self) {
        if self.screen != Screen::Login && self.sheet != Some(Sheet::SignIn) {
            let sheet = self.sheet.take();
            let keep = sheet.filter(|s| !matches!(s, Sheet::Lost { .. } | Sheet::Restart));
            let field = self.field.take();
            self.set_aside.get_or_insert((field, keep));
            self.help = false;
            self.sheet = Some(Sheet::SignIn);
            self.link = Link::Expired;
        }
        self.type_password();
    }

    fn signed_in(&mut self, password_saved: bool) {
        self.password_saved = password_saved;
        self.login.phase = LoginPhase::Idle;
        self.login.password.clear();
        self.login.tries_left = None;
        if self.screen == Screen::Login {
            self.field = None;
            self.message = None;
            self.screen = Screen::Overview;
            return;
        }
        match self.link {
            Link::Renewing => {
                self.link = Link::Up;
                let said = if password_saved {
                    "Signed back in with the saved password"
                } else {
                    "Signed back in"
                };
                self.say(said, Tone::Ok);
            }
            Link::Expired | Link::Lost { .. } => {
                self.link = Link::Up;
                self.close_sheet_if(|s| matches!(s, Sheet::SignIn | Sheet::Lost { .. }));
                if let Some((field, sheet)) = self.set_aside.take() {
                    self.field = field;
                    self.sheet = sheet;
                }
                self.say("Signed back in", Tone::Ok);
            }
            Link::Up | Link::Restarting(_) => {}
        }
    }

    fn sign_in_failed(&mut self, error: SignInError) {
        self.login.password.clear();
        self.login.tries_left = None;
        self.login.phase = match error {
            SignInError::WrongPassword { tries_left } => {
                self.login.tries_left = Some(tries_left);
                LoginPhase::Wrong
            }
            SignInError::Locked { seconds } => {
                self.login.tries_left = Some(0);
                LoginPhase::Locked {
                    until: seconds.map(|s| self.now + Duration::from_secs(s)),
                }
            }
            SignInError::Unreachable => LoginPhase::Unreachable,
            SignInError::Other(why) => LoginPhase::Failed(text::clean_line(&why)),
        };
        self.ask_for_password();
        if matches!(
            self.login.phase,
            LoginPhase::Locked { .. } | LoginPhase::Unreachable
        ) {
            self.field = None;
        }
    }

    fn signed_out(&mut self) {
        let commands = std::mem::replace(&mut self.commands, channel().0);
        let mut fresh = Self::new(commands, self.options.clone(), self.now);
        fresh.frame = self.frame;
        fresh.size = self.size;
        fresh.login.phase = LoginPhase::Idle;
        *self = fresh;
        self.type_password();
        self.say("Signed out", Tone::Ok);
    }

    fn read(&mut self, mut state: RouterState) {
        clean_state(&mut state);
        self.down.push(self.now, state.down_rate);
        self.up.push(self.now, state.up_rate);
        if let Some(battery) = state.battery {
            self.battery.push(self.now, f64::from(battery));
        }
        self.speeds
            .retain(|mac, _| state.devices.iter().any(|d| d.mac == *mac));
        for device in &state.devices {
            if let Some(rate) = device.down_rate {
                self.speeds
                    .entry(device.mac.clone())
                    .or_insert_with(|| History::new(Duration::from_secs(1), 24))
                    .push(self.now, rate);
            }
        }

        if self.loaded_at.is_none() {
            self.loaded_at = Some(self.now);
            let said = if self.password_saved {
                "Signed in with the saved password"
            } else {
                "Signed in"
            };
            self.say(said, Tone::Ok);
        }
        self.read_at = Some(self.now);

        let mut restarted = false;
        if let Link::Restarting(restart) = &mut self.link
            && restart.back_at.is_some()
        {
            restart.has_service = state.has_service || state.sim_problem.is_some();
            restarted = restart.has_service && state.wifi_on == restart.wifi_was_on;
        }
        self.router = Some(state);
        if restarted {
            self.end_restart("The router is back", Tone::Ok);
        }
    }

    pub fn has_fresh_values(&self) -> bool {
        self.read_at
            .is_some_and(|at| self.now.duration_since(at) < Duration::from_secs(4))
    }

    fn lost(&mut self, retry_in: u64, cause: Option<Action>) {
        if self.screen == Screen::Login {
            self.login.phase = LoginPhase::Unreachable;
            self.field = None;
            return;
        }
        if cause == Some(Action::Restart) && self.link == Link::Up {
            self.begin_restart();
        }
        let next_try = self.now + Duration::from_secs(retry_in);
        match &mut self.link {
            Link::Restarting(restart) => {
                restart.went_away = true;
                restart.back_at = None;
            }
            Link::Lost {
                retry_at, trying, ..
            } => {
                *retry_at = next_try;
                *trying = false;
                self.say_for("Still no answer", Tone::Bad, 3);
            }
            link => {
                let signed_out = *link == Link::Expired;
                *link = Link::Lost {
                    since: self.now,
                    retry_at: next_try,
                    trying: false,
                    signed_out,
                };
                self.field = None;
                self.palette = None;
                self.message = None;
                self.sheet = Some(Sheet::Lost {
                    why: self.why_lost(cause),
                });
            }
        }
    }

    fn why_lost(&self, cause: Option<Action>) -> String {
        match cause {
            Some(Action::Wifi(false)) => "You turned Wi-Fi off, so this computer lost its link. \
                 Connect another way, such as a USB cable."
                .into(),
            Some(Action::WifiName(name)) => format!(
                "Wi-Fi is now “{}”. Join it on this computer and Longwire carries on.",
                text::clean_line(&name)
            ),
            Some(Action::WifiPassword) => format!(
                "The Wi-Fi password changed. Rejoin “{}” with the new one and Longwire carries on.",
                self.router.as_ref().map_or("", |r| &r.wifi_name)
            ),
            _ => "It stopped answering. It may be off, out of range, or this computer may have \
                 left its Wi-Fi."
                .into(),
        }
    }

    fn back(&mut self) {
        if self.screen == Screen::Login {
            if matches!(
                self.login.phase,
                LoginPhase::Unreachable | LoginPhase::Seeking
            ) {
                self.login.phase = LoginPhase::Idle;
                self.type_password();
                self.say("Found the router", Tone::Ok);
            }
            return;
        }
        match &mut self.link {
            Link::Restarting(restart) => {
                restart.went_away = true;
                restart.back_at = Some(self.now);
            }
            Link::Lost { signed_out, .. } => {
                let signed_out = *signed_out;
                self.link = Link::Up;
                self.close_sheet_if(|s| matches!(s, Sheet::Lost { .. }));
                if signed_out {
                    self.login.phase = LoginPhase::Idle;
                    self.ask_for_password();
                }
                self.say("Back in touch with the router", Tone::Ok);
            }
            _ => {}
        }
    }
}

/// Router text is untrusted, so it is cleaned once, here, before anything can show it.
fn clean_state(state: &mut RouterState) {
    for text in [
        &mut state.model,
        &mut state.operator,
        &mut state.network,
        &mut state.network_detail,
        &mut state.wifi_name,
    ] {
        *text = text::clean_line(text);
    }
    state.wifi_password = state.wifi_password.take().map(|p| text::clean(&p));
    for device in &mut state.devices {
        for text in [&mut device.name, &mut device.ip, &mut device.mac] {
            *text = text::clean_line(text);
        }
        if device.name.is_empty() {
            device.name = "Unknown".into();
        }
    }
}

pub fn sort_by_speed(list: &mut [&Device]) {
    let rate = |d: &Device| d.down_rate.unwrap_or(0.0);
    list.sort_by(|a, b| rate(b).total_cmp(&rate(a)));
}

fn done_text(action: &Action, undoing: bool) -> String {
    match action {
        Action::SavePassword(true) => "Password saved in the system keychain".into(),
        Action::SavePassword(false) => "Password removed from the system keychain".into(),
        Action::MobileData(true) => "Mobile data is on".into(),
        Action::MobileData(false) => "Mobile data is off".into(),
        Action::NetworkMode(mode) => format!("Now on {}", mode.label()),
        Action::DataLimit(Some(n)) if undoing => format!("Put back to {n} GB"),
        Action::DataLimit(Some(n)) => format!("Monthly limit is {n} GB"),
        Action::DataLimit(None) => "Monthly limit is off".into(),
        Action::DataWarning(n) if undoing => format!("Put back to {n}%"),
        Action::DataWarning(n) => format!("You will be warned at {n}%"),
        Action::BatteryProtection(true) => "Charging will stop at about 80%".into(),
        Action::BatteryProtection(false) => "Charging will go to 100%".into(),
        Action::Restart => "The router is restarting".into(),
        Action::Wifi(true) => "Wi-Fi is on. Devices will rejoin by themselves".into(),
        Action::Wifi(false) => "Wi-Fi is off".into(),
        Action::WifiName(name) => format!("Wi-Fi is now “{}”", text::clean_line(name)),
        Action::WifiPassword => "The new Wi-Fi password is in use".into(),
        Action::Blocked { name, blocked } => {
            let now = if *blocked { "blocked" } else { "allowed again" };
            format!("{} is {now}", text::clean_line(name))
        }
    }
}

fn action_of(command: &Command) -> Option<Action> {
    Some(match command {
        Command::SavePassword(on) => Action::SavePassword(*on),
        Command::SetMobileData(on) => Action::MobileData(*on),
        Command::SetNetworkMode(mode) => Action::NetworkMode(*mode),
        Command::SetDataLimit(limit) => Action::DataLimit(*limit),
        Command::SetDataWarning(percent) => Action::DataWarning(*percent),
        Command::SetBatteryProtection(on) => Action::BatteryProtection(*on),
        Command::Restart => Action::Restart,
        Command::SetWifi(on) => Action::Wifi(*on),
        Command::SetWifiName(name) => Action::WifiName(name.clone()),
        Command::SetWifiPassword(_) => Action::WifiPassword,
        Command::SetBlocked { name, blocked, .. } => Action::Blocked {
            name: name.clone(),
            blocked: *blocked,
        },
        _ => return None,
    })
}

fn same_setting(a: &Command, b: &Command) -> bool {
    match (a, b) {
        (Command::SetBlocked { mac: a, .. }, Command::SetBlocked { mac: b, .. }) => a == b,
        _ => std::mem::discriminant(a) == std::mem::discriminant(b),
    }
}
