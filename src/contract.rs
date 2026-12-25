//! Everything the screen and the router code say to each other.
//!
//! The screen sends [`Command`]s and never blocks. A backend (the real router or the demo) answers
//! with [`Event`]s. Neither side knows how the other works.

use std::sync::mpsc::{Receiver, Sender};

/// A running backend, seen from the screen.
pub struct Backend {
    pub commands: Sender<Command>,
    pub events: Receiver<Event>,
}

#[derive(Clone, PartialEq, Eq)]
pub enum Command {
    SignIn {
        password: String,
        remember: bool,
    },
    SignOut,
    /// Try to reach the router now instead of waiting for the next automatic try.
    Retry,
    /// Save the current password in the system keychain, or remove it.
    SavePassword(bool),
    /// Start a USSD session. The code must pass [`is_ussd_code`].
    UssdSend(String),
    /// Answer the open USSD menu.
    UssdAnswer(String),
    UssdCancel,
    SetMobileData(bool),
    SetNetworkMode(NetworkMode),
    /// `None` turns the monthly limit off.
    SetDataLimit(Option<u32>),
    SetDataWarning(u8),
    SetBatteryProtection(bool),
    Restart,
    SetWifi(bool),
    SetWifiName(String),
    SetWifiPassword(String),
    SetBlocked {
        mac: String,
        name: String,
        blocked: bool,
    },
    /// Stop the backend. It closes an open USSD session first.
    Quit,
}

/// Names the change an [`Event::Done`] or [`Event::Failed`] is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    SavePassword(bool),
    MobileData(bool),
    NetworkMode(NetworkMode),
    DataLimit(Option<u32>),
    DataWarning(u8),
    BatteryProtection(bool),
    Restart,
    Wifi(bool),
    WifiName(String),
    WifiPassword,
    Blocked { name: String, blocked: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// No password is saved, so the person must type one. Sent once at start.
    NeedPassword,
    /// A sign-in is running. `saved` is true when it uses the keychain password.
    SigningIn {
        saved: bool,
    },
    SignedIn {
        password_saved: bool,
    },
    SignInFailed(SignInError),
    SignedOut,
    /// The router ended the session. When `renewing` is true the backend signs in again by itself
    /// and sends `SignedIn` or `SignInFailed`; otherwise it waits for `Command::SignIn`.
    Expired {
        renewing: bool,
    },
    /// Fresh values, about once a second. The first one after `SignedIn` ends the loading state.
    State(Box<RouterState>),
    /// The router stopped answering. The backend retries by itself in `retry_in` seconds. Sent
    /// again after every failed try. `cause` is set when one of our own changes explains it.
    Lost {
        retry_in: u64,
        cause: Option<Action>,
    },
    /// A retry is running.
    Retrying,
    /// The router answers again after `Lost`.
    Back,
    /// The router took the change and, where it can be read back, shows it.
    Done(Action),
    /// `why` is a full sentence for the person.
    Failed {
        action: Action,
        why: String,
    },
    Ussd(UssdEvent),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignInError {
    WrongPassword {
        tries_left: u32,
    },
    /// Too many wrong passwords. `seconds` is unknown on some firmware.
    Locked {
        seconds: Option<u64>,
    },
    Unreachable,
    Other(String),
}

/// How a USSD request ended. Exactly one is sent per `UssdSend` or `UssdAnswer`, apart from `Held`,
/// which may come before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UssdEvent {
    /// `true`: the request waits until the network has closed the last session. `false`: it was sent.
    Held(bool),
    /// `needs_answer` is true when the network keeps the session open for a reply.
    Reply {
        text: String,
        needs_answer: bool,
    },
    Rejected,
    /// Nothing arrived within [`USSD_TIMEOUT_SECS`].
    NoReply,
    Cancelled,
    /// `why` is a full sentence for the person.
    Failed {
        why: String,
    },
}

/// A service that has to do something first, such as a payment, answers more slowly than a menu.
pub const USSD_TIMEOUT_SECS: u64 = 30;
/// How long a request may be held back before it is given up. Seen live: about a minute.
pub const USSD_HOLD_SECS: u64 = 150;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkMode {
    Auto,
    Nsa5g,
    Sa5g,
    Lte3g,
    LteOnly,
}

impl NetworkMode {
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::Nsa5g,
        Self::Sa5g,
        Self::Lte3g,
        Self::LteOnly,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto 5G/4G/3G",
            Self::Nsa5g => "5G NSA",
            Self::Sa5g => "5G SA only",
            Self::Lte3g => "4G/3G",
            Self::LteOnly => "4G only",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Charge {
    #[default]
    Unknown,
    OnBattery,
    Charging,
    Full,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MobileData {
    #[default]
    Off,
    Connecting,
    On,
}

/// One reading of the router. `None` means the router did not say.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RouterState {
    pub model: String,

    pub operator: String,
    /// Short label such as `4G+`. Empty when there is no service.
    pub network: String,
    /// The router's own name for it, such as `LTE`.
    pub network_detail: String,
    pub has_service: bool,
    /// A sentence such as "No SIM card." when the SIM is not usable.
    pub sim_problem: Option<&'static str>,
    /// 0 to 5.
    pub bars: u8,
    pub signal_dbm: Option<i32>,
    pub mobile_data: MobileData,
    /// `None` also covers modes this app does not offer.
    pub mode: Option<NetworkMode>,

    pub battery: Option<u8>,
    pub charge: Charge,
    pub battery_warning: Option<&'static str>,
    pub battery_protection: Option<bool>,

    /// Bytes per second.
    pub down_rate: f64,
    pub up_rate: f64,
    /// Data used since the router connected. Some firmware does not count it.
    pub session_bytes: Option<u64>,
    pub session_secs: u64,
    pub month_down: u64,
    pub month_up: u64,
    /// Monthly limit in GB (1024 based, as the router counts). `None` when switched off.
    pub limit_gb: Option<f64>,
    pub warn_percent: u8,

    pub wifi_on: bool,
    pub wifi_name: String,
    pub wifi_password: Option<String>,

    pub devices: Vec<Device>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub name: String,
    pub ip: String,
    pub mac: String,
    /// Bytes per second. Some firmware does not report these.
    pub down_rate: Option<f64>,
    pub up_rate: Option<f64>,
    /// The computer running this app. The backend refuses to block it.
    pub is_me: bool,
    pub blocked: bool,
}

/// Only real codes may be sent, so that a plain number is never dialled as a call.
pub fn is_ussd_code(code: &str) -> bool {
    code.starts_with(['*', '#'])
        && code.len() > 1
        && code.ends_with('#')
        && code.contains(|c: char| c.is_ascii_digit())
        && code
            .chars()
            .all(|c| c.is_ascii_digit() || c == '*' || c == '#')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_numbers_are_not_codes() {
        for good in ["*100#", "*#43#", "*100*2*1#", "#31#"] {
            assert!(is_ussd_code(good), "{good}");
        }
        for bad in [
            "", "#", "##", "*#", "127", "911", "*123", "123#", "*1a#", "*1 2#",
        ] {
            assert!(!is_ussd_code(bad), "{bad}");
        }
    }
}
