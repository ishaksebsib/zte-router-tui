//! A pretend router for `--demo`: made-up data, and the same events in the same order as the real
//! one. It never touches the network.

use std::{
    sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    thread::JoinHandle,
    time::{Duration, Instant},
};

use crate::contract::{
    Action, Backend, Charge, Command, Device, Event, MobileData, NetworkMode, RouterState,
    SignInError, USSD_TIMEOUT_SECS, UssdEvent,
};

/// Names for `--demo=NAME`, each with what it shows.
pub const SCENES: [(&str, &str); 10] = [
    ("unreachable", "no router at first"),
    ("lost", "the router disappears after 10 seconds"),
    ("expired", "the session ends after 10 seconds"),
    ("renewed", "the same, with a saved password"),
    ("bare", "a router that reports as little as possible"),
    ("no-service", "no mobile signal"),
    ("no-devices", "nobody connected"),
    ("near-limit", "most of the monthly data used"),
    ("low-battery", "11% and not charging"),
    ("foreign", "names in other scripts, and long ones"),
];

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

pub fn start(scene: &str) -> (Backend, JoinHandle<()>) {
    let (commands, inbox) = channel();
    let (outbox, events) = channel();
    let demo = Demo::new(scene, outbox);
    let thread = std::thread::spawn(move || demo.run(&inbox));
    (Backend { commands, events }, thread)
}

/// Something that happens later.
enum Job {
    Check { password: String, remember: bool },
    Send(Event),
    Apply(Box<dyn FnOnce(&mut Demo) + Send>),
    Ussd(u64, UssdEvent, Option<Menu>),
    Lose { cause: Option<Action>, tries: u32 },
    Retry,
    Expire,
}

struct Lost {
    cause: Option<Action>,
    failures_left: u32,
}

struct Demo {
    events: Sender<Event>,
    scene: String,
    jobs: Vec<(Instant, Job)>,
    next_reading: Instant,
    online: bool,
    lost: Option<Lost>,
    unreachable: bool,
    tries_left: u32,
    locked_until: Option<Instant>,
    saved: bool,
    seconds: u32,
    down: f64,
    up: f64,
    state: RouterState,
    menu: Option<Menu>,
    /// Counts USSD requests, so that a cancelled one never answers.
    request: u64,
}

fn wave(i: f64) -> f64 {
    let s = (i * 127.1).sin() * 43_758.545;
    s - s.floor()
}

fn simulated_down(t: u32) -> f64 {
    let i = f64::from(t);
    let burst = if t % 83 < 7 { 4.0 } else { 0.0 };
    (8.6 + 2.2 * (i / 11.0).sin() + 1.6 * (i / 4.3).sin() + 2.4 * (wave(i) - 0.5) + burst).max(0.3)
}

fn simulated_up(t: u32) -> f64 {
    let i = f64::from(t);
    (1.2 + 0.4 * (i / 7.0).sin() + 0.6 * (wave(i + 999.0) - 0.5)).max(0.1)
}

/// Share of the download and upload each demo device takes, by position.
const SHARES: [(f64, f64); 6] = [
    (0.58, 0.5),
    (0.12, 0.22),
    (0.02, 0.04),
    (0.24, 0.06),
    (0.03, 0.15),
    (0.01, 0.03),
];

fn devices(scene: &str) -> Vec<Device> {
    let rows = [
        ("Work laptop", 101, "02:00:00:4a:1c:07"),
        ("Phone", 102, "02:00:00:b3:52:e9"),
        ("Tablet", 103, "02:00:00:0d:77:3f"),
        ("Living room TV", 104, "02:00:00:91:e8:20"),
        ("Game console", 107, "02:00:00:6c:05:da"),
        ("", 112, "02:00:00:f8:3b:61"),
    ];
    let foreign = [
        "Work laptop",
        "የሰላም ስልክ",
        "家庭平板电脑",
        "Television in the living room upstairs",
        "🎮 Konsole",
        "bad\x1b[31m\u{202e}name",
    ];
    rows.iter()
        .enumerate()
        .filter(|_| scene != "no-devices")
        .map(|(i, (name, ip, mac))| Device {
            name: if scene == "foreign" { foreign[i] } else { name }.to_owned(),
            ip: format!("192.168.0.{ip}"),
            mac: (*mac).to_owned(),
            is_me: i == 0,
            ..Device::default()
        })
        .collect()
}

fn first_state(scene: &str) -> RouterState {
    let mut state = RouterState {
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
        session_bytes: Some((1.4 * GB) as u64),
        session_secs: 3960,
        month_down: (62.8 * GB) as u64,
        month_up: (5.1 * GB) as u64,
        limit_gb: Some(200.0),
        warn_percent: 80,
        wifi_on: true,
        wifi_name: "Example-5G".into(),
        wifi_password: Some("demo-pass-2468".into()),
        devices: devices(scene),
        ..RouterState::default()
    };
    match scene {
        "bare" => {
            state.mode = None;
            state.signal_dbm = None;
            state.battery = None;
            state.charge = Charge::Unknown;
            state.battery_protection = None;
            state.session_bytes = None;
            state.limit_gb = None;
            state.wifi_password = None;
        }
        "no-service" => {
            state.has_service = false;
            state.bars = 0;
            state.signal_dbm = None;
            state.network.clear();
        }
        "near-limit" => {
            state.month_down = (158.4 * GB) as u64;
            state.month_up = (8.1 * GB) as u64;
        }
        "low-battery" => {
            state.battery = Some(11);
            state.charge = Charge::OnBattery;
        }
        "foreign" => {
            state.operator = "ኢትዮ ሞባይል 家庭".into();
            state.wifi_name = "ቤት 家庭 📶 wifi".into();
        }
        _ => {}
    }
    state
}

impl Demo {
    fn new(scene: &str, events: Sender<Event>) -> Self {
        Self {
            events,
            scene: scene.to_owned(),
            jobs: Vec::new(),
            next_reading: Instant::now(),
            online: false,
            lost: None,
            unreachable: scene == "unreachable",
            tries_left: 5,
            locked_until: None,
            saved: scene == "renewed",
            seconds: 240,
            down: 0.0,
            up: 0.0,
            state: first_state(scene),
            menu: None,
            request: 0,
        }
    }

    fn run(mut self, inbox: &Receiver<Command>) {
        self.send(Event::NeedPassword);
        loop {
            let mut wake = self.jobs.iter().map(|(at, _)| *at).min();
            if self.is_reading() {
                wake = Some(wake.map_or(self.next_reading, |at| at.min(self.next_reading)));
            }
            let wait = wake.map_or(Duration::from_secs(60), |at| {
                at.saturating_duration_since(Instant::now())
            });
            match inbox.recv_timeout(wait) {
                Ok(Command::Quit) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(command) => self.handle(command),
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.run_due();
        }
    }

    fn is_reading(&self) -> bool {
        self.online && self.lost.is_none()
    }

    fn send(&self, event: Event) {
        // The screen may already be gone while we shut down.
        let _ = self.events.send(event);
    }

    fn later(&mut self, ms: u64, job: Job) {
        self.jobs
            .push((Instant::now() + Duration::from_millis(ms), job));
    }

    fn run_due(&mut self) {
        let now = Instant::now();
        while let Some(i) = self.jobs.iter().position(|(at, _)| *at <= now) {
            let (_, job) = self.jobs.remove(i);
            self.run_job(job);
        }
        if self.is_reading() && now >= self.next_reading {
            self.next_reading = now + Duration::from_secs(1);
            self.read();
        }
    }

    fn run_job(&mut self, job: Job) {
        match job {
            Job::Check { password, remember } => self.check_password(&password, remember),
            Job::Send(event) => self.send(event),
            Job::Apply(change) => change(self),
            Job::Ussd(request, event, menu) => {
                if request == self.request {
                    self.menu = menu;
                    self.send(Event::Ussd(event));
                }
            }
            Job::Lose { cause, tries } => {
                if self.is_reading() {
                    self.request += 1;
                    self.lost = Some(Lost {
                        cause: cause.clone(),
                        failures_left: tries,
                    });
                    self.send(Event::Lost { retry_in: 6, cause });
                    self.later(6000, Job::Retry);
                }
            }
            Job::Retry => self.retry(),
            Job::Expire => {
                if self.is_reading() {
                    self.send(Event::Expired {
                        renewing: self.saved,
                    });
                    self.online = false;
                    if self.saved {
                        self.later(
                            2000,
                            Job::Apply(Box::new(|d| {
                                d.online = true;
                                d.send(Event::SignedIn {
                                    password_saved: true,
                                });
                            })),
                        );
                    }
                }
            }
        }
    }

    // ───────── session ─────────

    fn check_password(&mut self, password: &str, remember: bool) {
        if self.unreachable {
            self.send(Event::SignInFailed(SignInError::Unreachable));
            return;
        }
        if password == "wrong" {
            self.tries_left = self.tries_left.saturating_sub(1);
            let error = if self.tries_left == 0 {
                self.locked_until = Some(Instant::now() + Duration::from_secs(30));
                self.tries_left = 5;
                SignInError::Locked { seconds: Some(30) }
            } else {
                SignInError::WrongPassword {
                    tries_left: self.tries_left,
                }
            };
            self.send(Event::SignInFailed(error));
            return;
        }
        self.tries_left = 5;
        self.online = true;
        self.next_reading = Instant::now() + Duration::from_millis(350);
        self.send(Event::SignedIn {
            password_saved: self.saved,
        });
        if remember && !self.saved {
            self.saved = true;
            self.later(500, Job::Send(Event::Done(Action::SavePassword(true))));
        }
        match std::mem::take(&mut self.scene).as_str() {
            "lost" => self.later(
                10_000,
                Job::Lose {
                    cause: None,
                    tries: 1,
                },
            ),
            "expired" | "renewed" => self.later(10_000, Job::Expire),
            // Later readings need to know what this router leaves out.
            other => self.scene = other.to_owned(),
        }
    }

    fn retry(&mut self) {
        // A manual retry replaces the scheduled one.
        self.jobs.retain(|(_, job)| !matches!(job, Job::Retry));
        self.send(Event::Retrying);
        self.later(
            1400,
            Job::Apply(Box::new(|d| {
                let Some(lost) = &mut d.lost else {
                    return;
                };
                if lost.failures_left > 0 {
                    lost.failures_left -= 1;
                    let cause = lost.cause.clone();
                    d.send(Event::Lost { retry_in: 8, cause });
                    d.later(8000, Job::Retry);
                    return;
                }
                let cause = d.lost.take().and_then(|l| l.cause);
                d.next_reading = Instant::now();
                d.send(Event::Back);
                if let Some(action @ (Action::WifiName(_) | Action::WifiPassword)) = cause {
                    d.later(900, Job::Send(Event::Done(action)));
                }
            })),
        );
    }

    fn read(&mut self) {
        self.seconds += 1;
        let state = &mut self.state;
        let flows = state.mobile_data == MobileData::On && state.has_service;
        let active = |d: &Device| state.wifi_on && !d.blocked;
        let shares = || state.devices.iter().zip(SHARES).filter(|(d, _)| active(d));
        let down_share: f64 = shares().map(|(_, s)| s.0).sum();
        let up_share: f64 = shares().map(|(_, s)| s.1).sum();
        (self.down, self.up) = if flows && down_share > 0.0 {
            (
                simulated_down(self.seconds) * down_share,
                simulated_up(self.seconds) * up_share,
            )
        } else {
            (0.0, 0.0)
        };
        let bytes = |megabits: f64| megabits * 1_000_000.0 / 8.0;
        state.down_rate = bytes(self.down);
        state.up_rate = bytes(self.up);
        state.month_down += state.down_rate as u64;
        state.month_up += state.up_rate as u64;
        if let Some(total) = &mut state.session_bytes {
            *total += (state.down_rate + state.up_rate) as u64;
        }
        state.session_secs += 1;

        let mut shown = state.clone();
        if !shown.wifi_on {
            shown.devices.retain(|d| d.blocked);
        }
        for (i, (device, share)) in shown.devices.iter_mut().zip(SHARES).enumerate() {
            if self.scene == "bare" || device.blocked {
                continue;
            }
            let jitter = 0.85 + 0.3 * wave(f64::from(self.seconds * 7 + i as u32));
            let (down, up) = if flows {
                (
                    self.down * share.0 / down_share.max(0.01) * jitter,
                    self.up * share.1,
                )
            } else {
                (0.0, 0.0)
            };
            device.down_rate = Some(bytes(down));
            device.up_rate = Some(bytes(up));
        }
        self.send(Event::State(Box::new(shown)));
    }

    // ───────── commands ─────────

    fn handle(&mut self, command: Command) {
        match command {
            Command::SignIn { password, remember } => {
                let now = Instant::now();
                if let Some(until) = self.locked_until.filter(|until| *until > now) {
                    let seconds = until.duration_since(now).as_secs() + 1;
                    self.send(Event::SignInFailed(SignInError::Locked {
                        seconds: Some(seconds),
                    }));
                    return;
                }
                self.send(Event::SigningIn { saved: false });
                self.later(1500, Job::Check { password, remember });
            }
            Command::SignOut => {
                self.online = false;
                self.lost = None;
                self.jobs.clear();
                self.request += 1;
                self.send(Event::SignedOut);
            }
            Command::Retry => {
                if self.lost.is_some() {
                    self.retry();
                } else if self.unreachable {
                    self.unreachable = false;
                    self.later(1600, Job::Send(Event::NeedPassword));
                } else {
                    self.next_reading = Instant::now();
                }
            }
            Command::UssdSend(code) => self.start_code(&code),
            Command::UssdAnswer(answer) => self.answer(&answer),
            Command::UssdCancel => {
                self.request += 1;
                self.menu = None;
                self.send(Event::Ussd(UssdEvent::Cancelled));
            }
            Command::Quit => {}
            change => self.change(change),
        }
    }

    /// Applies a setting after a while, shows it in the next reading, then confirms it.
    fn settle(
        &mut self,
        ms: u64,
        action: Action,
        apply: impl FnOnce(&mut RouterState) + Send + 'static,
    ) {
        self.later(
            ms,
            Job::Apply(Box::new(move |d| {
                apply(&mut d.state);
                d.next_reading = Instant::now() + Duration::from_secs(1);
                d.read();
                d.send(Event::Done(action));
            })),
        );
    }

    fn change(&mut self, command: Command) {
        match command {
            Command::SavePassword(save) => {
                self.saved = save;
                self.later(300, Job::Send(Event::Done(Action::SavePassword(save))));
            }
            Command::SetMobileData(on) => {
                if on {
                    self.state.mobile_data = MobileData::Connecting;
                }
                let wanted = if on { MobileData::On } else { MobileData::Off };
                self.settle(
                    if on { 2200 } else { 700 },
                    Action::MobileData(on),
                    move |s| s.mobile_data = wanted,
                );
            }
            Command::SetNetworkMode(mode) => {
                self.state.mobile_data = MobileData::Connecting;
                self.settle(4200, Action::NetworkMode(mode), move |s| {
                    let is_5g = matches!(mode, NetworkMode::Nsa5g | NetworkMode::Sa5g);
                    s.mode = Some(mode);
                    s.mobile_data = MobileData::On;
                    s.network = if is_5g { "5G" } else { "4G+" }.into();
                    s.network_detail = if is_5g { "5G" } else { "LTE" }.into();
                });
            }
            Command::SetDataLimit(limit) => {
                self.settle(900, Action::DataLimit(limit), move |s| {
                    s.limit_gb = limit.map(f64::from);
                });
            }
            Command::SetDataWarning(percent) => {
                self.settle(900, Action::DataWarning(percent), move |s| {
                    s.warn_percent = percent;
                });
            }
            Command::SetBatteryProtection(on) => {
                self.settle(900, Action::BatteryProtection(on), move |s| {
                    s.battery_protection = Some(on);
                });
            }
            Command::SetWifi(true) => {
                self.settle(1800, Action::Wifi(true), |s| s.wifi_on = true);
            }
            Command::SetWifi(false) => {
                self.state.wifi_on = false;
                self.send(Event::Done(Action::Wifi(false)));
                self.lose_soon(Action::Wifi(false), 1);
            }
            Command::SetWifiName(name) => {
                self.state.wifi_name.clone_from(&name);
                self.lose_soon(Action::WifiName(name), 1);
            }
            Command::SetWifiPassword(password) => {
                self.state.wifi_password = Some(password);
                self.lose_soon(Action::WifiPassword, 1);
            }
            Command::Restart => {
                self.send(Event::Done(Action::Restart));
                self.state.session_secs = 0;
                self.state.session_bytes = self.state.session_bytes.map(|_| 0);
                self.lose_soon(Action::Restart, 0);
                self.later(
                    8500,
                    Job::Apply(Box::new(|d| {
                        d.state.has_service = d.scene != "no-service";
                    })),
                );
                self.state.has_service = false;
            }
            Command::SetBlocked { mac, name, blocked } => {
                let action = Action::Blocked { name, blocked };
                self.settle(900, action, move |s| {
                    for device in s.devices.iter_mut().filter(|d| d.mac == mac) {
                        device.blocked = blocked;
                    }
                });
            }
            _ => {}
        }
    }

    fn lose_soon(&mut self, action: Action, tries: u32) {
        self.later(
            700,
            Job::Lose {
                cause: Some(action),
                tries,
            },
        );
    }

    // ───────── USSD ─────────

    fn reply_later(&mut self, reply: Option<Menu>) {
        self.request += 1;
        let request = self.request;
        let (event, menu) = match reply {
            None => (UssdEvent::Rejected, None),
            Some(menu) => {
                let event = UssdEvent::Reply {
                    text: menu.text(),
                    needs_answer: menu.needs_answer(),
                };
                (event, Some(menu))
            }
        };
        let ms = 2000 + (wave(self.request as f64) * 900.0) as u64;
        self.later(ms, Job::Ussd(request, event, menu));
    }

    fn start_code(&mut self, code: &str) {
        let reply = match code {
            "*100#" => Some(Menu::Main),
            "*101#" => Some(Menu::End(
                "Your balance is 24.60.\nData left: 137.2 GB.\nBoth are valid for 30 more days."
                    .into(),
            )),
            "*102#" => Some(Menu::End(SERVICES.into())),
            "*108#" => {
                self.request += 1;
                self.later(
                    USSD_TIMEOUT_SECS * 1000,
                    Job::Ussd(self.request, UssdEvent::NoReply, None),
                );
                return;
            }
            _ => None,
        };
        self.reply_later(reply);
    }

    fn answer(&mut self, answer: &str) {
        let next = match self.menu.take() {
            Some(menu) => menu.answer(answer),
            None => Menu::End("This session has already ended.".into()),
        };
        self.reply_later(Some(next));
    }
}

const SERVICES: &str = "Your active services
- Data bundle, 200 GB
- Night data, 20 GB
- Voice, 300 minutes
- Call waiting
- Caller ID
- Voicemail
- Missed call alerts
- Roaming, off
- Spend cap, 50.00
- Auto renew, on
- Paper bill, off
- Loyalty points, 1240
End of list.";

const DAILY: [(&str, &str); 2] = [("1 GB for 1 day", "2.00"), ("3 GB for 1 day", "4.50")];
const WEEKLY: [(&str, &str); 2] = [("5 GB for 7 days", "8.00"), ("12 GB for 7 days", "15.00")];
const MONTHLY: [(&str, &str); 2] = [
    ("50 GB for 30 days", "30.00"),
    ("200 GB for 30 days", "80.00"),
];

/// Where a `*100#` session is.
#[derive(Clone)]
enum Menu {
    Main,
    Bundles,
    Offers(&'static str, [(&'static str, &'static str); 2]),
    Buy(&'static str, &'static str),
    Language,
    Amount,
    Pin(String),
    /// The same menu again, after an answer it did not have.
    Again(Box<Menu>),
    End(String),
}

impl Menu {
    fn needs_answer(&self) -> bool {
        !matches!(self, Self::End(_))
    }

    fn text(&self) -> String {
        match self {
            Self::Main => "Example Mobile\n1. Data bundles\n2. My balance\n3. Transfer credit\n4. Language\n0. Exit".into(),
            Self::Bundles => "Data bundles\n1. Daily\n2. Weekly\n3. Monthly\n0. Back".into(),
            Self::Offers(name, offers) => {
                let lines: Vec<String> = offers
                    .iter()
                    .enumerate()
                    .map(|(i, (what, price))| {
                        format!("{}. {}, {price}", i + 1, what.replace(" for", ","))
                    })
                    .collect();
                format!("{name} bundles\n{}\n0. Back", lines.join("\n"))
            }
            Self::Buy(what, price) => format!("Buy {what} for {price}?\n1. Confirm\n2. Cancel"),
            Self::Language => {
                "Choose a language\n1. English\n2. French\n3. Swahili\n0. Back".into()
            }
            Self::Amount => "How much do you want to send?".into(),
            Self::Pin(amount) => format!("Enter your PIN to send {amount}."),
            Self::Again(menu) => format!("Not an option. Try again.\n{}", menu.text()),
            Self::End(text) => text.clone(),
        }
    }

    fn answer(self, answer: &str) -> Self {
        let end = |text: &str| Self::End(text.to_owned());
        match (self, answer) {
            (Self::Again(menu), _) => menu.answer(answer),
            (Self::Main, "1") => Self::Bundles,
            (Self::Main, "2") => end("Your balance is 24.60.\nIt is valid for 30 more days."),
            (Self::Main, "3") => Self::Amount,
            (Self::Main, "4") => Self::Language,
            (Self::Main, "0") => end("Goodbye."),
            (Self::Bundles, "1") => Self::Offers("Daily", DAILY),
            (Self::Bundles, "2") => Self::Offers("Weekly", WEEKLY),
            (Self::Bundles, "3") => Self::Offers("Monthly", MONTHLY),
            (Self::Offers(..), "0") => Self::Bundles,
            (Self::Offers(_, [(what, price), _]), "1")
            | (Self::Offers(_, [_, (what, price)]), "2") => Self::Buy(what, price),
            (Self::Buy(what, _), "1") => {
                Self::End(format!("Done. {what} has been added.\nIt starts now."))
            }
            (Self::Buy(..), "2") => end("Nothing was bought."),
            (Self::Language, "1") => end("Language set to English."),
            (Self::Language, "2") => end("Language set to French."),
            (Self::Language, "3") => end("Language set to Swahili."),
            (Self::Bundles | Self::Language, "0") => Self::Main,
            (Self::Amount, amount) => {
                let valid = amount.starts_with(|c: char| c.is_ascii_digit())
                    && amount.ends_with(|c: char| c.is_ascii_digit())
                    && amount.parse::<f64>().is_ok();
                if valid {
                    Self::Pin(amount.to_owned())
                } else {
                    end("That is not an amount.\nNothing was sent.")
                }
            }
            (Self::Pin(amount), pin) if pin.len() >= 4 => Self::End(format!(
                "Sent {amount}.\nThank you for using Example Mobile."
            )),
            (Self::Pin(_), _) => end("That PIN is not right.\nNothing was sent."),
            (menu, _) => Self::Again(Box::new(menu)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next(backend: &Backend) -> Event {
        backend
            .events
            .recv_timeout(Duration::from_secs(5))
            .expect("the demo went quiet")
    }

    #[test]
    fn signing_in_starts_the_readings_and_quit_stops_the_thread() {
        let (backend, thread) = start("");
        assert_eq!(next(&backend), Event::NeedPassword);
        let sign_in = Command::SignIn {
            password: "x".into(),
            remember: false,
        };
        backend.commands.send(sign_in).unwrap();
        assert_eq!(next(&backend), Event::SigningIn { saved: false });
        assert_eq!(
            next(&backend),
            Event::SignedIn {
                password_saved: false
            }
        );
        let Event::State(state) = next(&backend) else {
            panic!("expected a reading");
        };
        assert_eq!(state.devices.len(), 6);
        assert!(state.down_rate > 0.0);
        backend.commands.send(Command::Quit).unwrap();
        thread.join().unwrap();
    }

    #[test]
    fn the_menu_goes_four_levels_deep_and_back() {
        let menu = Menu::Main.answer("1").answer("2").answer("1");
        assert_eq!(
            menu.text(),
            "Buy 5 GB for 7 days for 8.00?\n1. Confirm\n2. Cancel"
        );
        assert!(!menu.answer("1").needs_answer());
        let back = Menu::Main.answer("1").answer("2").answer("0").answer("0");
        assert_eq!(back.text(), Menu::Main.text());
        let odd = Menu::Main.answer("9");
        assert!(odd.text().starts_with("Not an option. Try again.\nExample"));
        assert_eq!(odd.answer("9").text().matches("Not an option").count(), 1);
    }
}
