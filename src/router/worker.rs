//! The router backend: one thread that owns the connection, polls it, and carries out commands.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use super::client::{Client, Error, Login, Result};
use super::keychain;
use super::parse::{
    AccessList, Fields, LIVE_FIELDS, SETTING_FIELDS, apply_live, apply_settings, mode_to_router,
    objects, parse_devices, text,
};
use super::ussd::{Pending, extend_code, is_delivered};
use crate::contract::{
    Action, Command, Event, MobileData, RouterState, SignInError, USSD_HOLD_SECS, UssdEvent,
    is_ussd_code,
};

const LIVE_EVERY: Duration = Duration::from_secs(1);
/// Settings, Wi-Fi and devices change rarely, so they are read on every fourth live poll.
const SLOW_EVERY: u32 = 4;
const USSD_EVERY: Duration = Duration::from_millis(400);
/// A cancel does not close the session on the network at once. A code sent before that lands in the
/// old menu as an answer, and on a PIN screen it could count as a wrong PIN. The router uses 3G for a
/// session and goes back to 4G or 5G when it is over, but reports the change late.
const CLOSING_MIN: Duration = Duration::from_secs(15);
/// After this long an old session is assumed to be over even if the router stays on 3G. Longer than
/// `HOLD_MAX`, so an answer that was turned into a code never relies on it.
const CLOSING_MAX: Duration = Duration::from_secs(300);
const HOLD_MAX: Duration = Duration::from_secs(USSD_HOLD_SECS);
const RETRY_FIRST: u64 = 3;
const RETRY_MAX: u64 = 10;
/// Failed polls in a row before the router counts as lost.
const MISSES_ALLOWED: u32 = 2;
/// A session that ends again this soon was taken by someone else, so do not fight over it.
const RENEW_PAUSE: Duration = Duration::from_secs(30);
/// Polls that may pass before a change that does not show up counts as failed.
const CONFIRM_POLLS: u32 = 20;
const MAX_BLOCKED: usize = 32;
/// How long one of our changes can explain a lost connection.
const CAUSE_LASTS: Duration = Duration::from_secs(60);

type Check = Box<dyn Fn(&RouterState) -> bool + Send>;

/// A change the router accepted but that has not shown up in its state yet.
struct Expected {
    action: Action,
    check: Check,
    polls_left: u32,
}

/// Where the password of a sign-in comes from.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    Typed,
    Keychain,
    /// The password that worked earlier in this run.
    Renewal,
}

/// What to do with the monthly limit when writing the data settings.
#[derive(Clone, Copy)]
enum Limit {
    Off,
    Gigabytes(u32),
    Unchanged,
}

/// A code that waits for the last session to close.
struct Held {
    code: String,
    since: Instant,
    /// 4G or 5G was already seen in the check before.
    seen_back: bool,
}

struct Lost {
    next_try: Instant,
    delay: u64,
    cause: Option<Action>,
}

enum Phase {
    SignedOut,
    Online,
    Lost(Lost),
}

/// The main access point, with what is needed to write it back.
#[derive(Clone, Default)]
struct AccessPoint {
    chip: String,
    fields: Fields,
}

pub struct Worker {
    client: Client,
    account: String,
    events: Sender<Event>,
    phase: Phase,
    password: Option<String>,
    password_saved: bool,
    renewed_at: Option<Instant>,
    state: RouterState,
    access_point: Option<AccessPoint>,
    next_poll: Instant,
    polls: u32,
    misses: u32,
    /// The change that will probably cut our own connection.
    cause: Option<(Action, Instant)>,
    expected: Vec<Expected>,
    ussd: Option<Pending>,
    /// The network is waiting for an answer to a menu.
    open_menu: bool,
    /// The code that leads to the current menu in one go. `None` if there is no such code.
    /// It can hold a PIN, so it is dropped with the session.
    route: Option<String>,
    held: Option<Held>,
    /// When we left a session that the network may still keep open.
    left_open_at: Option<Instant>,
    /// [`CLOSING_MIN`] and [`HOLD_MAX`], shorter in tests.
    pub(super) closing_min: Duration,
    pub(super) hold_max: Duration,
    ussd_sent_at: Option<Instant>,
    next_ussd_poll: Instant,
}

impl Worker {
    pub fn new(host: &str, events: Sender<Event>) -> Self {
        let now = Instant::now();
        Self {
            client: Client::new(host),
            account: host.to_owned(),
            events,
            phase: Phase::SignedOut,
            password: None,
            password_saved: false,
            renewed_at: None,
            state: RouterState::default(),
            access_point: None,
            next_poll: now,
            polls: 0,
            misses: 0,
            cause: None,
            expected: Vec::new(),
            ussd: None,
            open_menu: false,
            route: None,
            held: None,
            left_open_at: None,
            closing_min: CLOSING_MIN,
            hold_max: HOLD_MAX,
            ussd_sent_at: None,
            next_ussd_poll: now,
        }
    }

    pub fn run(mut self, commands: &Receiver<Command>) {
        match keychain::load(&self.account) {
            Some(password) => {
                self.password_saved = true;
                self.send(Event::SigningIn { saved: true });
                self.sign_in(password, Source::Keychain);
            }
            None => self.send(Event::NeedPassword),
        }
        loop {
            match commands.recv_timeout(self.time_to_next_job()) {
                Ok(Command::Quit) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(command) => self.handle(command),
                Err(RecvTimeoutError::Timeout) => self.run_due_jobs(),
            }
        }
        if self.ussd.is_some() || self.open_menu {
            let _ = self.cancel_ussd_on_router();
        }
    }

    fn send(&self, event: Event) {
        // The screen may already be gone while we shut down.
        let _ = self.events.send(event);
    }

    // ───────── schedule ─────────

    fn time_to_next_job(&self) -> Duration {
        let next = match &self.phase {
            Phase::SignedOut => return Duration::from_secs(3600),
            Phase::Lost(lost) => lost.next_try,
            Phase::Online if self.ussd.is_some() || self.held.is_some() => {
                self.next_poll.min(self.next_ussd_poll)
            }
            Phase::Online => self.next_poll,
        };
        next.saturating_duration_since(Instant::now())
    }

    fn run_due_jobs(&mut self) {
        let now = Instant::now();
        match &self.phase {
            Phase::SignedOut => {}
            Phase::Lost(lost) => {
                if now >= lost.next_try {
                    self.retry();
                }
            }
            Phase::Online => {
                if self.ussd.is_some() && now >= self.next_ussd_poll {
                    self.poll_ussd();
                } else if self.held.is_some() && now >= self.next_ussd_poll {
                    self.check_held();
                }
                if now >= self.next_poll && matches!(self.phase, Phase::Online) {
                    self.poll();
                }
            }
        }
    }

    // ───────── session ─────────

    fn sign_in(&mut self, password: String, source: Source) {
        match self.client.login(&password) {
            Ok(Login::Ok) => {
                self.password = Some(password);
                self.go_online();
                self.send(Event::SignedIn {
                    password_saved: self.password_saved,
                });
                self.poll();
            }
            Ok(Login::WrongPassword { tries_left }) => {
                // Trying a stale saved password at every start would lock the router.
                if self.password_saved && source != Source::Typed {
                    self.password_saved = keychain::delete(&self.account).is_err();
                }
                self.sign_in_failed(SignInError::WrongPassword { tries_left });
            }
            Ok(Login::Locked { seconds }) => self.sign_in_failed(SignInError::Locked { seconds }),
            Ok(Login::Other(why)) => self.sign_in_failed(SignInError::Other(why)),
            Err(Error::Unreachable) if source == Source::Renewal => {
                self.wait_for_retry(RETRY_FIRST, None);
            }
            Err(Error::Unreachable) => {
                // Kept so that `Retry` can use it.
                self.password = Some(password);
                self.phase = Phase::SignedOut;
                self.send(Event::SignInFailed(SignInError::Unreachable));
            }
            Err(e) => self.sign_in_failed(SignInError::Other(e.to_string())),
        }
    }

    fn sign_in_failed(&mut self, error: SignInError) {
        self.fail_ussd("The router ended the session before a reply came.");
        self.phase = Phase::SignedOut;
        self.password = None;
        self.send(Event::SignInFailed(error));
    }

    fn go_online(&mut self) {
        self.phase = Phase::Online;
        self.misses = 0;
        self.polls = 0;
        self.next_poll = Instant::now();
    }

    /// The router dropped the session. Signs in again once, unless it keeps happening.
    fn renew_session(&mut self) {
        let now = Instant::now();
        let too_soon = self
            .renewed_at
            .is_some_and(|at| now.duration_since(at) < RENEW_PAUSE);
        let password = match self.password.clone() {
            Some(password) if !too_soon => password,
            _ => {
                self.fail_ussd("The router ended the session before a reply came.");
                self.phase = Phase::SignedOut;
                self.send(Event::Expired { renewing: false });
                return;
            }
        };
        self.renewed_at = Some(now);
        self.send(Event::Expired { renewing: true });
        self.sign_in(password, Source::Renewal);
    }

    // ───────── losing and finding the router ─────────

    fn unreachable(&mut self) {
        self.misses += 1;
        let cause = self
            .cause
            .take_if(|(_, at)| at.elapsed() < CAUSE_LASTS)
            .map(|(action, _)| action);
        // After a change that cuts our link, the first miss is enough.
        if self.misses < MISSES_ALLOWED && cause.is_none() {
            self.next_poll = Instant::now() + LIVE_EVERY;
            return;
        }
        self.wait_for_retry(RETRY_FIRST, cause);
    }

    fn wait_for_retry(&mut self, delay: u64, cause: Option<Action>) {
        self.fail_ussd("The link to the router dropped before a reply came.");
        self.send(Event::Lost {
            retry_in: delay,
            cause: cause.clone(),
        });
        self.phase = Phase::Lost(Lost {
            next_try: Instant::now() + Duration::from_secs(delay),
            delay,
            cause,
        });
    }

    fn retry(&mut self) {
        let Phase::Lost(lost) = &self.phase else {
            return;
        };
        let (delay, cause) = (lost.delay, lost.cause.clone());
        self.send(Event::Retrying);
        match self.client.is_ready() {
            // While it starts, the router answers with errors before it can sign anyone in.
            Err(_) | Ok(None) => self.wait_for_retry((delay * 2).min(RETRY_MAX), cause),
            Ok(Some(signed_in)) => {
                self.go_online();
                self.send(Event::Back);
                if signed_in {
                    self.poll();
                } else {
                    // A session lost with the connection was not taken by someone else.
                    self.renewed_at = None;
                    self.renew_session();
                }
            }
        }
    }

    // ───────── polling ─────────

    fn poll(&mut self) {
        let slow = self.polls.is_multiple_of(SLOW_EVERY);
        self.next_poll = Instant::now() + LIVE_EVERY;
        match self.read_state(slow) {
            Ok(true) => {
                self.polls = self.polls.wrapping_add(1);
                self.misses = 0;
                self.send(Event::State(Box::new(self.state.clone())));
                if slow {
                    self.check_expected();
                }
            }
            Ok(false) => self.renew_session(),
            Err(Error::Unreachable) => self.unreachable(),
            Err(Error::SessionEnded) => self.renew_session(),
            // A strange answer once is not worth interrupting anyone; the next poll tries again.
            Err(Error::NoData | Error::Refused(_)) => {}
        }
    }

    /// `Ok(false)` means the session has ended.
    fn read_state(&mut self, slow: bool) -> Result<bool> {
        let live = self.client.read_many(LIVE_FIELDS)?;
        if text(&live, "loginfo") != "ok" {
            return Ok(false);
        }
        apply_live(&mut self.state, &live);
        if slow {
            let settings = self.client.read_many(SETTING_FIELDS)?;
            apply_settings(&mut self.state, &settings);
            self.read_wifi()?;
            let stations = self.optional("station_list")?;
            let names = self.optional("hostNameList")?;
            let me = self.optional("user_ip_addr")?;
            // The router often leaves its answer empty, so ask our own network stack too.
            let mut my_ips = vec![text(&me, "user_ip_addr")];
            my_ips.extend(self.client.local_ip());
            let access = AccessList::parse(&self.optional("queryDeviceAccessControlList")?);
            self.state.devices = parse_devices(&stations, &names, &access, &my_ips);
        }
        Ok(true)
    }

    /// Extra information that some firmware may not have.
    fn optional(&mut self, cmd: &str) -> Result<Fields> {
        match self.client.read(cmd) {
            Err(Error::NoData | Error::Refused(_)) => Ok(Fields::new()),
            other => other,
        }
    }

    fn read_wifi(&mut self) -> Result<()> {
        let switch = self.optional("queryWiFiModuleSwitch")?;
        self.state.wifi_on = text(&switch, "WiFiModuleSwitch") == "1";
        let list = self.optional("queryAccessPointInfo")?;
        let main: Vec<&Fields> = objects(&list, "ResponseList")
            .into_iter()
            .filter(|ap| text(ap, "AccessPointIndex") == "0")
            .collect();
        // The router runs one band at a time. With Wi-Fi off, stay with the band used last.
        let last_chip = self.access_point.as_ref().map(|ap| ap.chip.clone());
        let active = main
            .iter()
            .find(|ap| text(ap, "AccessPointSwitchStatus") == "1")
            .or_else(|| {
                main.iter()
                    .find(|ap| Some(text(ap, "ChipIndex")) == last_chip)
            })
            .or(main.first());
        if let Some(ap) = active {
            self.state.wifi_name = text(ap, "SSID");
            self.state.wifi_password = self
                .client
                .cipher()
                .and_then(|c| c.decrypt_b64(&text(ap, "Password")).ok());
            self.access_point = Some(AccessPoint {
                chip: text(ap, "ChipIndex"),
                fields: (*ap).clone(),
            });
        }
        Ok(())
    }

    fn check_expected(&mut self) {
        let mut still_waiting = Vec::new();
        for mut item in std::mem::take(&mut self.expected) {
            if (item.check)(&self.state) {
                self.send(Event::Done(item.action));
            } else if item.polls_left == 0 {
                self.send(Event::Failed {
                    action: item.action,
                    why: "The router accepted the change, but it did not take effect.".into(),
                });
            } else {
                item.polls_left -= 1;
                still_waiting.push(item);
            }
        }
        self.expected = still_waiting;
    }

    // ───────── commands ─────────

    fn handle(&mut self, command: Command) {
        match command {
            Command::SignIn { password, remember } => {
                self.send(Event::SigningIn { saved: false });
                self.sign_in(password, Source::Typed);
                if remember && matches!(self.phase, Phase::Online) {
                    self.save_password(true);
                }
            }
            Command::Retry => match self.phase {
                Phase::Lost(_) => self.retry(),
                Phase::SignedOut => {
                    if let Some(password) = self.password.clone() {
                        self.send(Event::SigningIn {
                            saved: self.password_saved,
                        });
                        // Reported as typed: it has not been wrong yet, so nothing is stale.
                        self.sign_in(password, Source::Typed);
                    } else {
                        self.send(Event::NeedPassword);
                    }
                }
                Phase::Online => self.next_poll = Instant::now(),
            },
            Command::SignOut => {
                self.held = None;
                self.leave_session();
                let _ = self.client.logout();
                self.password = None;
                self.expected.clear();
                self.cause = None;
                self.phase = Phase::SignedOut;
                self.send(Event::SignedOut);
            }
            Command::SavePassword(save) => self.save_password(save),
            Command::UssdSend(code) => {
                if is_ussd_code(&code) {
                    self.send_code(code);
                } else {
                    self.send(Event::Ussd(UssdEvent::Failed {
                        why: "A code starts with * or # and ends with #.".into(),
                    }));
                }
            }
            Command::UssdAnswer(answer) => {
                self.answer(&answer);
            }
            Command::UssdCancel => {
                if self.held.take().is_none() {
                    self.leave_session();
                }
                self.send(Event::Ussd(UssdEvent::Cancelled));
            }
            Command::Quit => {}
            change => self.change(change),
        }
    }

    fn save_password(&mut self, save: bool) {
        let action = Action::SavePassword(save);
        let result = match (&self.password, save) {
            (Some(password), true) => keychain::save(&self.account, password),
            (None, true) => Err("Sign in first.".into()),
            (_, false) => keychain::delete(&self.account),
        };
        match result {
            Ok(()) => {
                self.password_saved = save;
                self.send(Event::Done(action));
            }
            Err(why) => self.send(Event::Failed { action, why }),
        }
    }

    // ───────── USSD ─────────

    fn send_code(&mut self, code: String) {
        if self.ussd.is_some() || self.held.is_some() {
            // The screen does not offer this; two requests at once would confuse the network.
            return;
        }
        if self
            .left_open_at
            .is_some_and(|left| left.elapsed() < CLOSING_MAX)
        {
            self.hold(code);
        } else {
            self.dial(code);
        }
    }

    fn dial(&mut self, code: String) {
        self.left_open_at = None;
        self.route = Some(code.clone());
        self.start_ussd("ussd_send", "USSD_send_number", &code);
    }

    fn answer(&mut self, answer: &str) {
        if self.ussd.is_some() || self.held.is_some() {
            return;
        }
        let route = self.route.take();
        let longer = route.and_then(|code| extend_code(&code, answer));
        if is_delivered(answer) {
            self.route = longer;
            self.start_ussd("ussd_reply", "USSD_reply_number", answer);
            return;
        }
        // The router would lose this answer, so go there again with everything in one code.
        self.leave_session();
        match longer {
            Some(code) => self.hold(code),
            None => self.send(Event::Ussd(UssdEvent::Failed {
                why: "Nothing was sent. This router only passes on longer answers when they are \
                      digits."
                    .into(),
            })),
        }
    }

    /// Ends the session as far as we can. The network may keep it open for a while.
    fn leave_session(&mut self) {
        self.route = None;
        let was_open = std::mem::take(&mut self.open_menu);
        if self.ussd.take().is_some() || was_open {
            // The person has moved on, so a failed cancel is not worth an error.
            let _ = self.cancel_ussd_on_router();
            self.left_open_at = Some(Instant::now());
        }
    }

    fn hold(&mut self, code: String) {
        self.held = Some(Held {
            code,
            since: Instant::now(),
            seen_back: false,
        });
        self.next_ussd_poll = Instant::now() + LIVE_EVERY;
        self.send(Event::Ussd(UssdEvent::Held(true)));
    }

    /// Sends the held code once the last session is over, or gives it up.
    fn check_held(&mut self) {
        self.next_ussd_poll = Instant::now() + LIVE_EVERY;
        let is_back = self.with_session(|client| {
            let live = client.read_many(LIVE_FIELDS)?;
            let mut now = RouterState::default();
            apply_live(&mut now, &live);
            Ok(now.network.starts_with(['4', '5']))
        });
        let is_back = is_back.unwrap_or(false);
        let closing = self.left_open_at.map_or(CLOSING_MAX, |left| left.elapsed());
        let Some(held) = &mut self.held else {
            return;
        };
        let is_over = closing >= self.closing_min && is_back && held.seen_back;
        held.seen_back = is_back;
        if is_over || closing >= CLOSING_MAX {
            if let Some(held) = self.held.take() {
                self.send(Event::Ussd(UssdEvent::Held(false)));
                self.dial(held.code);
            }
        } else if held.since.elapsed() >= self.hold_max {
            self.held = None;
            self.send(Event::Ussd(UssdEvent::Failed {
                why: "Nothing was sent. The last session is still open on the network, and would \
                      have taken this as an answer. Try again in a few minutes, or restart the \
                      router."
                    .into(),
            }));
        }
    }

    fn start_ussd(&mut self, operator: &str, field: &str, value: &str) {
        let was_open = std::mem::take(&mut self.open_menu);
        let result = self.with_session(|client| {
            let before = client.stored_ussd_reply()?;
            let sent_at = Instant::now();
            client.write(
                "USSD_PROCESS",
                &[
                    ("USSD_operator", operator),
                    (field, value),
                    ("notCallback", "true"),
                ],
            )?;
            Ok((before, sent_at))
        });
        match result {
            Ok((before, sent_at)) => {
                self.ussd = Some(Pending::new(before, sent_at, self.ussd_sent_at));
                self.ussd_sent_at = Some(sent_at);
                self.next_ussd_poll = Instant::now() + USSD_EVERY;
            }
            Err(e) => {
                self.route = None;
                if was_open || matches!(e, Error::Unreachable) {
                    self.left_open_at = Some(Instant::now());
                }
                // A lost answer says nothing about whether the request got through.
                let why = if matches!(e, Error::Unreachable) {
                    "The router did not answer, so this may or may not have been sent.".into()
                } else {
                    format!("Nothing was sent. {e}")
                };
                self.send(Event::Ussd(UssdEvent::Failed { why }));
            }
        }
    }

    fn poll_ussd(&mut self) {
        self.next_ussd_poll = Instant::now() + USSD_EVERY;
        let Some(pending) = &mut self.ussd else {
            return;
        };
        // The data is read after the flag, so that a ready flag always comes with its own text.
        let polled = self
            .client
            .ussd_flag()
            .and_then(|flag| Ok((flag, self.client.stored_ussd_reply()?)));
        let now = Instant::now();
        let outcome = match polled {
            Ok((flag, data)) => pending.judge(flag, data, now),
            // The normal poll notices a lost router; here only the deadline matters.
            Err(_) => pending.check_deadline(now),
        };
        if let Some(event) = outcome {
            self.ussd = None;
            self.open_menu = matches!(
                event,
                UssdEvent::Reply {
                    needs_answer: true,
                    ..
                }
            );
            if event == UssdEvent::NoReply {
                let _ = self.cancel_ussd_on_router();
                self.left_open_at = Some(Instant::now());
            }
            if !self.open_menu {
                self.route = None;
            }
            self.send(Event::Ussd(event));
        }
    }

    fn fail_ussd(&mut self, why: &str) {
        self.route = None;
        let was_open = std::mem::take(&mut self.open_menu);
        let was_waiting = self.ussd.take().is_some();
        if was_open || was_waiting {
            self.left_open_at = Some(Instant::now());
        }
        if self.held.take().is_some() || was_waiting {
            self.send(Event::Ussd(UssdEvent::Failed { why: why.into() }));
        }
    }

    fn cancel_ussd_on_router(&mut self) -> Result<()> {
        self.client
            .write("USSD_PROCESS", &[("USSD_operator", "ussd_cancel")])
    }

    // ───────── changes ─────────

    /// Runs a write. If the session has quietly ended, signs in once more and repeats it, which is
    /// safe because the router ignored the first attempt.
    fn with_session<T>(&mut self, job: impl Fn(&mut Client) -> Result<T>) -> Result<T> {
        if !matches!(self.phase, Phase::Online) {
            return Err(Error::Unreachable);
        }
        match job(&mut self.client) {
            Err(Error::SessionEnded) => {
                let password = self.password.clone().ok_or(Error::SessionEnded)?;
                match self.client.login(&password)? {
                    Login::Ok => {
                        self.renewed_at = Some(Instant::now());
                        job(&mut self.client)
                    }
                    _ => {
                        // Never spend a second try on a password that stopped working.
                        self.password = None;
                        Err(Error::SessionEnded)
                    }
                }
            }
            result => result,
        }
    }

    /// Reports a write, and waits for the change to show up when it can be read back.
    fn report(&mut self, action: Action, result: Result<()>, check: Option<Check>) {
        match (result, check) {
            (Err(e), _) => self.send(Event::Failed {
                action,
                why: e.to_string(),
            }),
            (Ok(()), None) => self.send(Event::Done(action)),
            (Ok(()), Some(check)) => {
                self.expected.push(Expected {
                    action,
                    check,
                    polls_left: CONFIRM_POLLS / SLOW_EVERY,
                });
                // Read everything again right away.
                self.polls = 0;
                self.next_poll = Instant::now();
            }
        }
    }

    fn simple_write(&mut self, goform: &str, params: &[(&str, &str)]) -> Result<()> {
        self.with_session(|client| client.write(goform, params))
    }

    fn change(&mut self, command: Command) {
        match command {
            Command::SetMobileData(on) => {
                let goform = if on {
                    "CONNECT_NETWORK"
                } else {
                    "DISCONNECT_NETWORK"
                };
                let result = self.simple_write(goform, &[]);
                let wanted = if on { MobileData::On } else { MobileData::Off };
                self.report(
                    Action::MobileData(on),
                    result,
                    Some(Box::new(move |s| s.mobile_data == wanted)),
                );
            }
            Command::SetNetworkMode(mode) => {
                let result = self.simple_write(
                    "SET_BEARER_PREFERENCE",
                    &[("BearerPreference", mode_to_router(mode))],
                );
                self.report(
                    Action::NetworkMode(mode),
                    result,
                    Some(Box::new(move |s| s.mode == Some(mode))),
                );
            }
            Command::SetDataLimit(limit) => {
                let warn = self.state.warn_percent;
                let wanted = limit.map_or(Limit::Off, Limit::Gigabytes);
                let result = self.write_data_limit(wanted, warn);
                self.report(
                    Action::DataLimit(limit),
                    result,
                    Some(Box::new(move |s| s.limit_gb == limit.map(f64::from))),
                );
            }
            Command::SetDataWarning(percent) => {
                let action = Action::DataWarning(percent);
                if self.state.limit_gb.is_none() {
                    self.send(Event::Failed {
                        action,
                        why: "Set a monthly limit first. The warning is a share of it.".into(),
                    });
                    return;
                }
                let result = self.write_data_limit(Limit::Unchanged, percent);
                self.report(
                    action,
                    result,
                    Some(Box::new(move |s| s.warn_percent == percent)),
                );
            }
            Command::SetBatteryProtection(on) => {
                let result = self.simple_write(
                    "BATTERY_PROTECTION_SETTING",
                    &[("battery_protection", if on { "1" } else { "0" })],
                );
                self.report(
                    Action::BatteryProtection(on),
                    result,
                    Some(Box::new(move |s| s.battery_protection == Some(on))),
                );
            }
            Command::Restart => {
                let result = self.simple_write("REBOOT_DEVICE", &[]);
                self.expect_cut(&result, Action::Restart);
                self.report(Action::Restart, result, None);
            }
            Command::SetWifi(on) => self.set_wifi(on),
            Command::SetWifiName(name) => {
                let wanted = name.clone();
                let result = self.write_access_point(Some(&name), None);
                self.expect_cut(&result, Action::WifiName(name.clone()));
                self.report(
                    Action::WifiName(name),
                    result,
                    Some(Box::new(move |s| s.wifi_name == wanted)),
                );
            }
            Command::SetWifiPassword(password) => {
                let result = self.write_access_point(None, Some(&password));
                self.expect_cut(&result, Action::WifiPassword);
                self.report(
                    Action::WifiPassword,
                    result,
                    Some(Box::new(move |s| {
                        s.wifi_password.as_deref() == Some(password.as_str())
                    })),
                );
            }
            Command::SetBlocked { mac, name, blocked } => {
                let action = Action::Blocked {
                    name: name.clone(),
                    blocked,
                };
                let result = self.set_blocked(&mac, &name, blocked);
                self.report(
                    action,
                    result,
                    Some(Box::new(move |s| {
                        let listed = s
                            .devices
                            .iter()
                            .any(|d| d.blocked && d.mac.eq_ignore_ascii_case(&mac));
                        listed == blocked
                    })),
                );
            }
            _ => {}
        }
    }

    /// Remembers that losing the router next would be our own doing.
    fn expect_cut(&mut self, result: &Result<()>, action: Action) {
        if result.is_ok() {
            self.cause = Some((action, Instant::now()));
        }
    }

    /// The router replaces all of these together, so the ones we do not show are read and sent back.
    fn write_data_limit(&mut self, limit: Limit, warn: u8) -> Result<()> {
        self.with_session(|client| {
            let now = client.read_many(&[
                "flux_auto_clear_flow_data_switch",
                "flux_clear_date",
                "flux_limited_disconnect",
                "flux_data_volume_limit_size",
            ])?;
            let or = |key: &str, fallback: &str| {
                let value = text(&now, key);
                if value.is_empty() {
                    fallback.to_owned()
                } else {
                    value
                }
            };
            let auto_clear = or("flux_auto_clear_flow_data_switch", "off");
            let clear_date = or("flux_clear_date", "1");
            let disconnect = or("flux_limited_disconnect", "0");
            let size = match limit {
                Limit::Gigabytes(gb) => format!("{gb}_1024"),
                Limit::Off | Limit::Unchanged => text(&now, "flux_data_volume_limit_size"),
            };
            let limited = !matches!(limit, Limit::Off);
            let warn = warn.clamp(1, 100).to_string();
            let mut params = vec![
                (
                    "flux_data_volume_limit_switch",
                    if limited { "1" } else { "0" },
                ),
                ("flux_auto_clear_flow_data_switch", auto_clear.as_str()),
                ("flux_clear_date", clear_date.as_str()),
                ("flux_limited_disconnect", disconnect.as_str()),
                ("notify_deviceui_enable", "0"),
            ];
            if limited {
                params.extend([
                    ("flux_data_volume_limit_unit", "data"),
                    ("flux_data_volume_limit_size", size.as_str()),
                    ("flux_data_volume_alert_percent", warn.as_str()),
                ]);
            }
            client.write("DATA_LIMIT_SETTING", &params)
        })
    }

    fn set_wifi(&mut self, on: bool) {
        let action = Action::Wifi(on);
        if on {
            // The router turns Wi-Fi on by choosing a band: chip1 is 2.4 GHz, chip2 is 5 GHz.
            let chip = match &self.access_point {
                Some(ap) if ap.chip == "1" => "chip2",
                _ => "chip1",
            };
            let result = self.simple_write(
                "switchWiFiChip",
                &[("ChipEnum", chip), ("GuestEnable", "0")],
            );
            self.report(action, result, Some(Box::new(|s| s.wifi_on)));
        } else {
            let result = self.simple_write("switchWiFiModule", &[("SwitchOption", "0")]);
            self.expect_cut(&result, action.clone());
            self.report(action, result, None);
        }
    }

    /// Writes the access point the way the router's own page does: every field, always as chip 0.
    fn write_access_point(&mut self, name: Option<&str>, password: Option<&str>) -> Result<()> {
        let Some(ap) = self.access_point.clone() else {
            return Err(Error::Refused(
                "The Wi-Fi settings have not been read yet.".into(),
            ));
        };
        let name = name.map_or_else(|| self.state.wifi_name.clone(), str::to_owned);
        let auth = text(&ap.fields, "AuthMode");
        let open = auth == "OPEN";
        if open && password.is_some() {
            return Err(Error::Refused(
                "This Wi-Fi is open. Turn on its security on the router's web page first.".into(),
            ));
        }
        let password = match (password, open) {
            (_, true) => String::new(),
            (Some(new), false) => new.to_owned(),
            (None, false) => self.state.wifi_password.clone().ok_or_else(|| {
                Error::Refused("The current Wi-Fi password could not be read.".into())
            })?,
        };
        let or = |key: &str, fallback: &str| {
            let value = text(&ap.fields, key);
            if value.is_empty() {
                fallback.to_owned()
            } else {
                value
            }
        };
        let stations = or("ApMaxStationNumber", "16");
        let hidden = or("ApBroadcastDisabled", "0");
        self.with_session(|client| {
            let mut params = vec![
                ("ChipIndex", "0"),
                ("AccessPointIndex", "0"),
                ("SSID", name.as_str()),
                ("AuthMode", auth.as_str()),
                ("EncrypType", if open { "NONE" } else { "CCMP" }),
                ("ApMaxStationNumber", stations.as_str()),
                ("ApBroadcastDisabled", hidden.as_str()),
                ("ApIsolate", "0"),
                ("QrImageShow", ""),
                ("lan_sec_ssid_control", ""),
                ("wifi_syncparas_flag", ""),
            ];
            // Encrypted here because a renewed session has a new key.
            let sealed = match client.cipher() {
                Some(cipher) => cipher
                    .encrypt_b64(&password)
                    .map_err(|e| Error::Refused(e.to_string()))?,
                None => {
                    return Err(Error::Refused(
                        "This router does not offer the encryption that Wi-Fi changes need.".into(),
                    ));
                }
            };
            if !open {
                params.push(("Password", sealed.as_str()));
            }
            client.write("setAccessPointInfo", &params)
        })
    }

    fn set_blocked(&mut self, mac: &str, name: &str, blocked: bool) -> Result<()> {
        let is_me = self
            .state
            .devices
            .iter()
            .any(|d| d.is_me && d.mac.eq_ignore_ascii_case(mac));
        if blocked && is_me {
            return Err(Error::Refused(
                "This is the computer you are using, so blocking it would lock you out.".into(),
            ));
        }
        self.with_session(|client| {
            // Each write replaces every list, so start from what the router has now.
            let mut list = AccessList::parse(&client.read("queryDeviceAccessControlList")?);
            if list.mode == "1" {
                return Err(Error::Refused(
                    "The router only lets listed devices in. Change that on its web page first."
                        .into(),
                ));
            }
            list.blocked.retain(|(m, _)| !m.eq_ignore_ascii_case(mac));
            if blocked {
                if list.blocked.len() >= MAX_BLOCKED {
                    return Err(Error::Refused(
                        "The router can block 32 devices at most.".into(),
                    ));
                }
                list.blocked.push((mac.to_owned(), name.to_owned()));
            }
            client.write(
                "setDeviceAccessControlList",
                &[
                    ("AclMode", "2"),
                    ("WhiteMacList", &list.allowed_macs),
                    ("BlackMacList", &list.macs()),
                    ("WhiteNameList", &list.allowed_names),
                    ("BlackNameList", &list.names()),
                ],
            )
        })
    }
}
