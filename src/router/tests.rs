//! Runs the real backend against a small fake router that behaves like the one in `docs/`.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use base64::{Engine, engine::general_purpose::STANDARD as B64};
use rsa::pkcs8::EncodePublicKey;
use rsa::{Pkcs1v15Encrypt, RsaPrivateKey};
use serde_json::{Map, Value, json};

use super::crypto::{FieldCipher, login_hash, write_token};
use crate::contract::*;

const PASSWORD: &str = "correct horse";
const LD: &str = "5f13-ld";
const SESSION: &str = "session1";

type Form = HashMap<String, String>;

struct Fake {
    fields: Map<String, Value>,
    signed_in: bool,
    tries_left: i64,
    cipher: Option<FieldCipher>,
    wifi_password: String,
    writes: Vec<(String, Form)>,
    logins: u32,
    /// Accept connections but never answer, like a router that is gone.
    down: bool,
    /// Answer every read with HTTP 500, like a router that is still starting.
    starting: bool,
    ussd: Vec<(Duration, i64, Option<Value>)>,
    ussd_started: Instant,
    ussd_stored: Option<Value>,
    laptop_ip: String,
    password: String,
    auth: String,
}

fn private_key() -> &'static RsaPrivateKey {
    static KEY: OnceLock<RsaPrivateKey> = OnceLock::new();
    KEY.get_or_init(|| RsaPrivateKey::new(&mut rand::rngs::OsRng, 1024).unwrap())
}

fn utf16_reply(text: &str, action: i64) -> Value {
    let hex: String = text.encode_utf16().map(|u| format!("{u:04X}")).collect();
    json!({"ussd_action": action, "ussd_dcs": "72", "ussd_data": hex})
}

impl Fake {
    fn new() -> Self {
        let fields = json!({
            "wa_inner_version": "Inner1", "cr_version": "Cr1", "mc_modem_main_state": "modem_init_complete",
            "network_type": "LTE", "network_provider_fullname": "Example", "network_signalbar": 4,
            "network_lte_rsrp": "-97", "ppp_status": "ipv4_ipv6_connected", "battery_vol_percent": "53",
            "battery_charging": "1", "net_select": "WL_AND_5G", "battery_protection": "0",
            "flux_data_volume_limit_switch": 0, "flux_data_volume_limit_unit": "data",
            "flux_data_volume_limit_size": "200_1024", "flux_data_volume_alert_percent": "80",
            "flux_auto_clear_flow_data_switch": "on", "flux_clear_date": "7",
            "flux_limited_disconnect": "", "market_name": "U30 Pro", "user_ip_addr": "192.168.0.10",
            "ssid": "Example-5G", "wifi": "1",
            "AclMode": "2", "BlackMacList": "AA:09;", "BlackNameList": "Old phone;",
            "WhiteMacList": "AA:01;", "WhiteNameList": "Laptop;"
        });
        Self {
            fields: fields.as_object().unwrap().clone(),
            signed_in: false,
            tries_left: 5,
            cipher: None,
            wifi_password: "old-password".into(),
            writes: Vec::new(),
            logins: 0,
            down: false,
            starting: false,
            ussd: Vec::new(),
            ussd_started: Instant::now(),
            ussd_stored: None,
            laptop_ip: "192.168.0.10".into(),
            password: PASSWORD.into(),
            auth: "WPA2PSKWPA3PSK".into(),
        }
    }

    fn field(&self, key: &str) -> Value {
        self.fields.get(key).cloned().unwrap_or(json!(""))
    }

    /// `None` is HTTP 500.
    fn read(&mut self, query: &Form) -> Option<Value> {
        if self.starting {
            return None;
        }
        let cmd = query["cmd"].as_str();
        let elapsed = self.ussd_started.elapsed();
        let step = self
            .ussd
            .iter()
            .rev()
            .find(|(at, ..)| elapsed >= *at)
            .cloned();
        if let Some((_, 4, _)) = step {
            self.ussd_stored = None;
        } else if let Some((_, _, Some(data))) = &step {
            self.ussd_stored = Some(data.clone());
        }
        Some(match cmd {
            "LD" => json!({"LD": LD}),
            "RD" => json!({"RD": SESSION}),
            "loginfo" => json!({"loginfo": if self.signed_in { "ok" } else { "no" }}),
            "web_crt_get" => {
                let der = private_key().to_public_key().to_public_key_der().unwrap();
                let body = B64.encode(der.as_bytes());
                json!({"result": format!("-----BEGIN PUBLIC KEY-----{body}-----END PUBLIC KEY-----")})
            }
            "ussd_write_flag" => json!({"ussd_write_flag": step.map_or(4, |(_, flag, _)| flag)}),
            "ussd_data_info" => return self.ussd_stored.clone(),
            "station_list" => json!({"station_list": [
                {"mac_addr": "AA:01", "hostname": "Laptop", "ip_addr": self.laptop_ip},
                {"mac_addr": "AA:02", "hostname": "Phone", "ip_addr": "192.168.0.11"}]}),
            "hostNameList" => json!({"devices": []}),
            "queryWiFiModuleSwitch" => json!({"WiFiModuleSwitch": self.field("wifi")}),
            "queryAccessPointInfo" => {
                let sealed = self
                    .cipher
                    .as_ref()
                    .map(|c| c.encrypt_b64(&self.wifi_password).unwrap());
                let ap = |chip: &str, on: &str| {
                    json!({
                    "ChipIndex": chip, "AccessPointIndex": "0", "AccessPointSwitchStatus": on,
                    "SSID": self.field("ssid"), "AuthMode": self.auth, "Password": sealed,
                    "ApMaxStationNumber": 16, "ApBroadcastDisabled": "0"})
                };
                json!({"ResponseList": [ap("0", "0"), ap("1", "1")]})
            }
            "queryDeviceAccessControlList" => {
                let keys = [
                    "AclMode",
                    "BlackMacList",
                    "BlackNameList",
                    "WhiteMacList",
                    "WhiteNameList",
                ];
                Value::Object(keys.iter().map(|k| ((*k).into(), self.field(k))).collect())
            }
            names => {
                let mut out = Map::new();
                for name in names.split(',') {
                    let value = match name {
                        // This one breaks every batch it is in, as seen on the real router.
                        "wan_lte_ca" => return None,
                        "loginfo" => json!(if self.signed_in { "ok" } else { "no" }),
                        "psw_fail_num_str" => json!(self.tries_left.to_string()),
                        "login_lock_time" => json!(if self.tries_left == 0 { "300" } else { "0" }),
                        other => self.field(other),
                    };
                    out.insert(name.into(), value);
                }
                Value::Object(out)
            }
        })
    }

    /// `None` is an empty body: not signed in, or a bad `AD`.
    fn write(&mut self, form: Form) -> Option<Value> {
        let goform = form["goformId"].clone();
        if goform == "LOGIN" {
            self.logins += 1;
            if form["password"] == login_hash(&self.password, LD) {
                self.signed_in = true;
                self.tries_left = 5;
                return Some(json!({"result": 0}));
            }
            self.tries_left -= 1;
            return Some(json!({"result": "3"}));
        }
        let expected = write_token("Inner1", "Cr1", SESSION);
        if !self.signed_in || form.get("AD") != Some(&expected) {
            return None;
        }
        let mut set = |field: &str, value: &str| {
            self.fields.insert(field.into(), json!(value));
        };
        match goform.as_str() {
            "web_http_enstr_set" => {
                let wrapped = B64.decode(&form["web_enstr"]).unwrap();
                let hex_key = private_key().decrypt(Pkcs1v15Encrypt, &wrapped).unwrap();
                let key = hex::decode(hex_key).unwrap().try_into().unwrap();
                self.cipher = Some(FieldCipher::from_key(key));
                return Some(json!({"result": "success"}));
            }
            "SET_BEARER_PREFERENCE" => set("net_select", &form["BearerPreference"]),
            "BATTERY_PROTECTION_SETTING" => set("battery_protection", &form["battery_protection"]),
            "CONNECT_NETWORK" => set("ppp_status", "ppp_connected"),
            "DISCONNECT_NETWORK" => set("ppp_status", "ppp_disconnected"),
            "DATA_LIMIT_SETTING" | "setDeviceAccessControlList" => {
                for (key, value) in &form {
                    set(key, value);
                }
            }
            "setAccessPointInfo" => {
                set("ssid", &form["SSID"]);
                let cipher = self.cipher.as_ref().unwrap();
                self.wifi_password = cipher.decrypt_b64(&form["Password"]).unwrap();
            }
            "switchWiFiModule" => set("wifi", &form["SwitchOption"]),
            "switchWiFiChip" => set("wifi", "1"),
            "REBOOT_DEVICE" => self.down = true,
            "LOGOUT" => self.signed_in = false,
            "USSD_PROCESS" => {
                self.ussd_started = Instant::now();
                let ms = Duration::from_millis;
                let answer = form.get("USSD_reply_number").map(String::as_str);
                let code = form.get("USSD_send_number").map(String::as_str);
                self.ussd = match (code, answer) {
                    (Some("*100#"), _) => {
                        vec![
                            (ms(0), 15, None),
                            (ms(700), 16, Some(utf16_reply("1. Data\n2. ሰላም", 1))),
                        ]
                    }
                    (Some("*101#"), _) => {
                        vec![
                            (ms(0), 15, None),
                            (ms(700), 16, Some(utf16_reply("Balance 5", 0))),
                        ]
                    }
                    (_, Some("1")) => {
                        vec![
                            (ms(0), 15, None),
                            (ms(500), 16, Some(utf16_reply("Done", 0))),
                        ]
                    }
                    (Some("*100*777#"), _) => {
                        vec![
                            (ms(0), 15, None),
                            (ms(500), 16, Some(utf16_reply("Long", 0))),
                        ]
                    }
                    (Some("*108#"), _) => vec![(ms(0), 15, None), (ms(12_000), 16, None)],
                    (Some(_), _) => vec![(ms(0), 15, None), (ms(600), 4, None)],
                    _ => vec![(ms(0), 13, None)],
                };
            }
            _ => {}
        }
        self.writes.push((goform, form));
        Some(json!({"result": "success"}))
    }
}

fn url_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                out.push(u8::from_str_radix(&raw[i + 1..i + 3], 16).unwrap());
                i += 2;
            }
            b'+' => out.push(b' '),
            other => out.push(other),
        }
        i += 1;
    }
    String::from_utf8(out).unwrap()
}

fn parse_form(raw: &str) -> Form {
    raw.split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(k, v)| (url_decode(k), url_decode(v)))
        .collect()
}

fn serve(mut stream: TcpStream, fake: &Mutex<Fake>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut first = String::new();
    if reader.read_line(&mut first).unwrap_or(0) == 0 {
        return;
    }
    let (mut length, mut referer) = (0, false);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        let lower = line.to_lowercase();
        if let Some(value) = lower.strip_prefix("content-length:") {
            length = value.trim().parse().unwrap();
        }
        referer |= lower.starts_with("referer:") && lower.contains("/index.html");
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();

    let mut fake = fake.lock().unwrap();
    if fake.down {
        return;
    }
    let path = first.split(' ').nth(1).unwrap();
    let answer = if !referer {
        Some(json!({"Error": "none secure connection"}).to_string())
    } else if first.starts_with("POST") {
        let form = parse_form(std::str::from_utf8(&body).unwrap());
        Some(fake.write(form).map_or(String::new(), |v| v.to_string()))
    } else {
        fake.read(&parse_form(path.split_once('?').unwrap().1))
            .map(|v| v.to_string())
    };
    let (status, text) = match answer {
        Some(text) => ("200 OK", text),
        None => ("500 Server Error", "<html>null object</html>".into()),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nSet-Cookie: JSESSIONID={SESSION};Path=/goform;HttpOnly\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    );
}

struct Rig {
    fake: Arc<Mutex<Fake>>,
    backend: Backend,
    handle: Option<JoinHandle<()>>,
}

impl Rig {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = format!("http://{}", listener.local_addr().unwrap());
        let fake = Arc::new(Mutex::new(Fake::new()));
        let shared = Arc::clone(&fake);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let fake = Arc::clone(&shared);
                thread::spawn(move || serve(stream, &fake));
            }
        });
        let (backend, handle) = super::start_with(&host, |worker| {
            worker.closing_min = Duration::from_secs(1);
            worker.hold_max = Duration::from_secs(4);
        });
        let rig = Self {
            fake,
            backend,
            handle: Some(handle),
        };
        rig.wait(|e| matches!(e, Event::NeedPassword));
        rig
    }

    fn signed_in() -> Self {
        let rig = Self::new();
        rig.sign_in(PASSWORD);
        rig.wait(|e| matches!(e, Event::SignedIn { .. }));
        rig.state(|_| true);
        rig
    }

    fn sign_in(&self, password: &str) {
        self.send(Command::SignIn {
            password: password.into(),
            remember: false,
        });
    }

    fn send(&self, command: Command) {
        self.backend.commands.send(command).unwrap();
    }

    fn fake(&self) -> MutexGuard<'_, Fake> {
        self.fake.lock().unwrap()
    }

    /// Waits for a matching event and returns it, skipping others.
    fn wait(&self, wanted: impl Fn(&Event) -> bool) -> Event {
        self.wait_for(Duration::from_secs(40), wanted)
    }

    fn wait_for(&self, limit: Duration, wanted: impl Fn(&Event) -> bool) -> Event {
        let deadline = Instant::now() + limit;
        let mut seen = Vec::new();
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            let Ok(event) = self.backend.events.recv_timeout(left) else {
                break;
            };
            if wanted(&event) {
                return event;
            }
            if !matches!(event, Event::State(_)) {
                seen.push(event);
            }
        }
        panic!("event did not arrive; saw {seen:?}");
    }

    fn state(&self, wanted: impl Fn(&RouterState) -> bool) -> RouterState {
        match self.wait(|e| matches!(e, Event::State(s) if wanted(s))) {
            Event::State(state) => *state,
            _ => unreachable!(),
        }
    }

    fn ussd(&self) -> UssdEvent {
        match self.wait(|e| matches!(e, Event::Ussd(_))) {
            Event::Ussd(event) => event,
            _ => unreachable!(),
        }
    }

    fn done(&self, action: Action) {
        match self.wait(|e| matches!(e, Event::Done(_) | Event::Failed { .. })) {
            Event::Done(done) => assert_eq!(done, action),
            other => panic!("{other:?}"),
        }
    }

    fn failed(&self) -> String {
        match self.wait(|e| matches!(e, Event::Done(_) | Event::Failed { .. })) {
            Event::Failed { why, .. } => why,
            other => panic!("{other:?}"),
        }
    }

    fn last_write(&self, goform: &str) -> Form {
        let fake = self.fake();
        let found = fake.writes.iter().rev().find(|(id, _)| id == goform);
        found
            .unwrap_or_else(|| panic!("{goform} was not sent"))
            .1
            .clone()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = self.backend.commands.send(Command::Quit);
        if let Some(handle) = self.handle.take()
            && !thread::panicking()
        {
            handle.join().unwrap();
        }
    }
}

#[test]
fn signs_in_and_reads_everything() {
    let rig = Rig::new();
    rig.sign_in(PASSWORD);
    rig.wait(|e| {
        matches!(
            e,
            Event::SignedIn {
                password_saved: false
            }
        )
    });
    let s = rig.state(|_| true);
    assert_eq!((s.network.as_str(), s.operator.as_str()), ("4G", "Example"));
    assert_eq!((s.battery, s.bars), (Some(53), 4));
    assert_eq!(s.limit_gb, None);
    assert_eq!(s.wifi_name, "Example-5G");
    assert_eq!(s.wifi_password.as_deref(), Some("old-password"));
    let names: Vec<_> = s
        .devices
        .iter()
        .map(|d| (d.name.as_str(), d.is_me, d.blocked))
        .collect();
    assert_eq!(
        names,
        [
            ("Laptop", true, false),
            ("Phone", false, false),
            ("Old phone", false, true)
        ]
    );
}

#[test]
fn wrong_passwords_are_counted_and_never_repeated() {
    let rig = Rig::new();
    rig.sign_in("nope");
    let event = rig.wait(|e| matches!(e, Event::SignInFailed(_)));
    assert_eq!(
        event,
        Event::SignInFailed(SignInError::WrongPassword { tries_left: 4 })
    );
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(rig.fake().logins, 1);

    // A locked router is not asked again, so the lock is not extended.
    rig.fake().tries_left = 0;
    rig.sign_in(PASSWORD);
    let event = rig.wait(|e| matches!(e, Event::SignInFailed(_)));
    assert_eq!(
        event,
        Event::SignInFailed(SignInError::Locked { seconds: Some(300) })
    );
    assert_eq!(rig.fake().logins, 1);
}

#[test]
fn ussd_menu_answer_and_repeat() {
    let rig = Rig::signed_in();
    rig.send(Command::UssdSend("*100#".into()));
    assert_eq!(
        rig.ussd(),
        UssdEvent::Reply {
            text: "1. Data\n2. ሰላም".into(),
            needs_answer: true
        }
    );
    assert_eq!(rig.last_write("USSD_PROCESS")["USSD_send_number"], "*100#");

    rig.send(Command::UssdAnswer("1".into()));
    assert_eq!(
        rig.ussd(),
        UssdEvent::Reply {
            text: "Done".into(),
            needs_answer: false
        }
    );
    let form = rig.last_write("USSD_PROCESS");
    assert_eq!(form["USSD_operator"], "ussd_reply");
    assert!(!form.contains_key("USSD_send_number"));
}

/// The codes and answers that reached the router, in order.
fn ussd_writes(rig: &Rig) -> Vec<String> {
    let fake = rig.fake();
    let sent = fake.writes.iter().filter(|(id, _)| id == "USSD_PROCESS");
    sent.map(|(_, form)| {
        let value = form
            .get("USSD_send_number")
            .or(form.get("USSD_reply_number"));
        value.unwrap_or(&form["USSD_operator"]).clone()
    })
    .collect()
}

fn set_network(rig: &Rig, kind: &str) {
    rig.fake().fields.insert("network_type".into(), json!(kind));
}

#[test]
fn an_answer_the_router_would_lose_goes_out_as_one_code() {
    let rig = Rig::signed_in();
    rig.send(Command::UssdSend("*100#".into()));
    rig.ussd();
    set_network(&rig, "HSPA+");
    rig.send(Command::UssdAnswer("777".into()));
    assert_eq!(rig.ussd(), UssdEvent::Held(true));
    std::thread::sleep(Duration::from_millis(2200));
    // The old session is still open, so nothing may go out yet.
    assert_eq!(ussd_writes(&rig), ["*100#", "ussd_cancel"]);
    set_network(&rig, "LTE");
    assert_eq!(rig.ussd(), UssdEvent::Held(false));
    assert_eq!(
        rig.ussd(),
        UssdEvent::Reply {
            text: "Long".into(),
            needs_answer: false
        }
    );
    assert_eq!(ussd_writes(&rig), ["*100#", "ussd_cancel", "*100*777#"]);
}

#[test]
fn nothing_is_sent_into_a_session_that_does_not_close() {
    let rig = Rig::signed_in();
    rig.send(Command::UssdSend("*100#".into()));
    rig.ussd();
    set_network(&rig, "HSPA+");
    rig.send(Command::UssdAnswer("777".into()));
    assert_eq!(rig.ussd(), UssdEvent::Held(true));
    assert!(matches!(rig.ussd(), UssdEvent::Failed { .. }));
    assert_eq!(ussd_writes(&rig), ["*100#", "ussd_cancel"]);
}

#[test]
fn a_new_code_waits_for_a_cancelled_session_and_can_be_cancelled() {
    let rig = Rig::signed_in();
    rig.send(Command::UssdSend("*100#".into()));
    rig.ussd();
    set_network(&rig, "HSPA+");
    rig.send(Command::UssdCancel);
    assert_eq!(rig.ussd(), UssdEvent::Cancelled);
    rig.send(Command::UssdSend("*101#".into()));
    assert_eq!(rig.ussd(), UssdEvent::Held(true));
    rig.send(Command::UssdCancel);
    assert_eq!(rig.ussd(), UssdEvent::Cancelled);
    set_network(&rig, "LTE");
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(ussd_writes(&rig), ["*100#", "ussd_cancel"]);
}

#[test]
fn an_answer_that_cannot_be_sent_is_not_lost_silently() {
    let rig = Rig::signed_in();
    rig.send(Command::UssdSend("*100#".into()));
    rig.ussd();
    rig.send(Command::UssdAnswer("yes".into()));
    assert!(matches!(rig.ussd(), UssdEvent::Failed { .. }));
    assert_eq!(ussd_writes(&rig), ["*100#", "ussd_cancel"]);
}

#[test]
fn ussd_rejection_and_unsafe_codes() {
    let rig = Rig::signed_in();
    rig.send(Command::UssdSend("*109#".into()));
    assert_eq!(rig.ussd(), UssdEvent::Rejected);

    let before = rig.fake().writes.len();
    rig.send(Command::UssdSend("911".into()));
    assert!(matches!(rig.ussd(), UssdEvent::Failed { .. }));
    assert_eq!(rig.fake().writes.len(), before);
}

#[test]
fn old_ussd_text_is_not_reported_as_a_reply() {
    let rig = Rig::signed_in();
    rig.fake().ussd_stored = Some(utf16_reply("Yesterday's balance", 0));
    rig.send(Command::UssdSend("*108#".into()));
    assert_eq!(rig.ussd(), UssdEvent::NoReply);
    assert_eq!(
        rig.last_write("USSD_PROCESS")["USSD_operator"],
        "ussd_cancel"
    );
}

#[test]
fn quitting_closes_an_open_menu() {
    let mut rig = Rig::signed_in();
    rig.send(Command::UssdSend("*100#".into()));
    assert!(matches!(
        rig.ussd(),
        UssdEvent::Reply {
            needs_answer: true,
            ..
        }
    ));
    rig.send(Command::Quit);
    rig.handle.take().unwrap().join().unwrap();
    assert_eq!(
        rig.last_write("USSD_PROCESS")["USSD_operator"],
        "ussd_cancel"
    );
}

#[test]
fn settings_are_confirmed_by_reading_them_back() {
    let rig = Rig::signed_in();
    rig.send(Command::SetNetworkMode(NetworkMode::LteOnly));
    rig.done(Action::NetworkMode(NetworkMode::LteOnly));
    assert_eq!(
        rig.last_write("SET_BEARER_PREFERENCE")["BearerPreference"],
        "Only_LTE"
    );

    rig.send(Command::SetBatteryProtection(true));
    rig.done(Action::BatteryProtection(true));
    rig.send(Command::SetMobileData(false));
    rig.done(Action::MobileData(false));

    rig.send(Command::SetDataWarning(70));
    assert!(rig.failed().contains("limit first"));
    rig.send(Command::SetDataLimit(Some(150)));
    rig.done(Action::DataLimit(Some(150)));
    let form = rig.last_write("DATA_LIMIT_SETTING");
    assert_eq!(form["flux_data_volume_limit_size"], "150_1024");
    // Settings we do not show are sent back as they were.
    assert_eq!(form["flux_clear_date"], "7");
    assert_eq!(form["flux_auto_clear_flow_data_switch"], "on");
    assert_eq!(form["flux_limited_disconnect"], "0");
    rig.send(Command::SetDataWarning(70));
    rig.done(Action::DataWarning(70));
    assert_eq!(
        rig.last_write("DATA_LIMIT_SETTING")["flux_data_volume_limit_size"],
        "150_1024"
    );
    rig.send(Command::SetDataLimit(None));
    rig.done(Action::DataLimit(None));
}

#[test]
fn blocking_keeps_the_other_lists_and_protects_this_computer() {
    let rig = Rig::signed_in();
    let block = |mac: &str, name: &str, blocked| Command::SetBlocked {
        mac: mac.into(),
        name: name.into(),
        blocked,
    };
    rig.send(block("AA:01", "Laptop", true));
    assert!(rig.failed().contains("lock you out"));

    rig.send(block("AA:02", "My; phone", true));
    rig.done(Action::Blocked {
        name: "My; phone".into(),
        blocked: true,
    });
    let form = rig.last_write("setDeviceAccessControlList");
    assert_eq!(form["BlackMacList"], "AA:09;AA:02;");
    assert_eq!(form["BlackNameList"], "Old phone;My  phone;");
    assert_eq!(
        (form["WhiteMacList"].as_str(), form["AclMode"].as_str()),
        ("AA:01;", "2")
    );

    rig.send(block("AA:09", "Old phone", false));
    rig.done(Action::Blocked {
        name: "Old phone".into(),
        blocked: false,
    });
    assert_eq!(
        rig.last_write("setDeviceAccessControlList")["BlackMacList"],
        "AA:02;"
    );
}

#[test]
fn an_allow_list_is_left_alone() {
    let rig = Rig::signed_in();
    rig.fake().fields.insert("AclMode".into(), json!("1"));
    rig.send(Command::SetBlocked {
        mac: "AA:02".into(),
        name: "Phone".into(),
        blocked: true,
    });
    assert!(rig.failed().contains("only lets listed devices in"));
    let sent = rig
        .fake()
        .writes
        .iter()
        .any(|(id, _)| id == "setDeviceAccessControlList");
    assert!(!sent);
}

#[test]
fn wifi_changes_send_the_whole_access_point() {
    let rig = Rig::signed_in();
    rig.send(Command::SetWifiName("New & name".into()));
    rig.done(Action::WifiName("New & name".into()));
    let form = rig.last_write("setAccessPointInfo");
    assert_eq!(
        (form["SSID"].as_str(), form["EncrypType"].as_str()),
        ("New & name", "CCMP")
    );
    assert_eq!(form["AuthMode"], "WPA2PSKWPA3PSK");
    // The password was not changed by the rename.
    assert_eq!(rig.fake().wifi_password, "old-password");

    rig.send(Command::SetWifiPassword("new pass+word&".into()));
    rig.done(Action::WifiPassword);
    assert_eq!(rig.fake().wifi_password, "new pass+word&");
    assert_eq!(rig.last_write("setAccessPointInfo")["SSID"], "New & name");
}

#[test]
fn an_ended_session_is_renewed_quietly() {
    let rig = Rig::signed_in();
    rig.fake().signed_in = false;
    rig.wait(|e| matches!(e, Event::Expired { renewing: true }));
    rig.wait(|e| matches!(e, Event::SignedIn { .. }));

    // Ending again right away means someone else took over.
    rig.fake().signed_in = false;
    rig.wait(|e| matches!(e, Event::Expired { renewing: false }));
    assert_eq!(rig.fake().logins, 2);
}

#[test]
fn restart_loses_the_router_and_finds_it_again() {
    let rig = Rig::signed_in();
    rig.send(Command::Restart);
    rig.done(Action::Restart);
    let lost = rig.wait(|e| matches!(e, Event::Lost { .. }));
    assert!(matches!(
        lost,
        Event::Lost {
            cause: Some(Action::Restart),
            ..
        }
    ));
    {
        let mut fake = rig.fake();
        fake.down = false;
        fake.signed_in = false;
        fake.cipher = None;
        fake.starting = true;
    }
    // Errors while it starts are neither "back" nor a failed sign-in.
    let event = rig.wait(|e| !matches!(e, Event::Retrying | Event::State(_)));
    assert!(
        matches!(
            event,
            Event::Lost {
                cause: Some(Action::Restart),
                ..
            }
        ),
        "{event:?}"
    );
    rig.fake().starting = false;
    rig.wait(|e| matches!(e, Event::Back));
    rig.wait(|e| matches!(e, Event::SignedIn { .. }));
    // Encrypted fields work again with the new key.
    rig.state(|s| s.wifi_password.as_deref() == Some("old-password"));
}

#[test]
fn losing_the_router_ends_a_waiting_code() {
    let rig = Rig::signed_in();
    rig.send(Command::UssdSend("*108#".into()));
    thread::sleep(Duration::from_millis(300));
    rig.fake().down = true;
    assert!(matches!(rig.ussd(), UssdEvent::Failed { .. }));
    rig.wait(|e| matches!(e, Event::Lost { cause: None, .. }));
}

#[test]
fn an_unreachable_router_can_be_retried() {
    let rig = Rig::new();
    rig.fake().down = true;
    rig.sign_in(PASSWORD);
    rig.wait(|e| matches!(e, Event::SignInFailed(SignInError::Unreachable)));
    rig.fake().down = false;
    rig.send(Command::Retry);
    rig.wait(|e| matches!(e, Event::SignedIn { .. }));
}

fn live_rig() -> Rig {
    let password = std::env::var("ZTE_PASSWORD").expect("set ZTE_PASSWORD");
    let host = std::env::var("ZTE_HOST").unwrap_or_else(|_| super::DEFAULT_HOST.into());
    let (backend, handle) = super::start(&host);
    let rig = Rig {
        fake: Arc::new(Mutex::new(Fake::new())),
        backend,
        handle: Some(handle),
    };
    rig.wait(|e| matches!(e, Event::NeedPassword | Event::SigningIn { saved: true }));
    rig.sign_in(&password);
    rig.wait(|e| matches!(e, Event::SignedIn { .. }));
    rig
}

/// Sends a code and answers from outside to a real router, to test menus without naming a service here:
/// `ZTE_PASSWORD=... ZTE_USSD="*100# 777" cargo test live_menu -- --ignored --nocapture`.
#[test]
#[ignore = "needs a real router, its password and a code with a menu"]
fn live_menu() {
    let steps = std::env::var("ZTE_USSD").expect("set ZTE_USSD");
    let rig = live_rig();
    let start = Instant::now();
    for (i, step) in steps.split_whitespace().enumerate() {
        rig.send(if i == 0 {
            Command::UssdSend(step.into())
        } else {
            Command::UssdAnswer(step.into())
        });
        loop {
            let event = rig.wait_for(Duration::from_secs(200), |e| matches!(e, Event::Ussd(_)));
            println!("{:.0?} {step}: {event:?}", start.elapsed());
            if !matches!(event, Event::Ussd(UssdEvent::Held(_))) {
                break;
            }
        }
    }
    rig.send(Command::UssdCancel);
    rig.ussd();
}

/// Talks to a real router: `ZTE_PASSWORD=... cargo test live -- --ignored --nocapture`.
/// Reads, sends one harmless code, and writes two settings back with the values they already have.
#[test]
#[ignore = "needs a real router and its password"]
fn live_router() {
    let rig = live_rig();
    let s = rig.state(|_| true);
    println!(
        "network {} ({}), {} bars, {:?} dBm, data {:?}, mode {:?}",
        s.network, s.network_detail, s.bars, s.signal_dbm, s.mobile_data, s.mode
    );
    println!(
        "battery {:?} {:?}, protection {:?}",
        s.battery, s.charge, s.battery_protection
    );
    println!(
        "down {} up {} B/s, month {} + {} B, limit {:?} warn {}",
        s.down_rate, s.up_rate, s.month_down, s.month_up, s.limit_gb, s.warn_percent
    );
    println!(
        "wifi on {}, name read {}, password decrypted {}",
        s.wifi_on,
        !s.wifi_name.is_empty(),
        s.wifi_password.is_some()
    );
    println!(
        "devices {}, this computer found {}, blocked {}, speeds {}",
        s.devices.len(),
        s.devices.iter().any(|d| d.is_me),
        s.devices.iter().filter(|d| d.blocked).count(),
        s.devices.iter().any(|d| d.down_rate.is_some())
    );

    if let Some(on) = s.battery_protection {
        rig.send(Command::SetBatteryProtection(on));
        rig.done(Action::BatteryProtection(on));
        println!("battery protection written back unchanged");
    }
    if s.limit_gb.is_none() {
        rig.send(Command::SetDataLimit(None));
        rig.done(Action::DataLimit(None));
        println!("data limit written back unchanged");
    }
    let after = rig.state(|_| true);
    assert!(
        after.month_down >= s.month_down,
        "the usage counter was reset"
    );

    rig.send(Command::UssdSend("*#43#".into()));
    println!("*#43# -> {:?}", rig.ussd());
}

#[test]
fn this_computer_is_found_when_the_router_does_not_say() {
    let rig = Rig::new();
    rig.fake().fields.insert("user_ip_addr".into(), json!(""));
    rig.fake().laptop_ip = "127.0.0.1".into();
    rig.sign_in(PASSWORD);
    let s = rig.state(|_| true);
    assert!(s.devices.iter().any(|d| d.is_me && d.name == "Laptop"));
}

#[test]
fn a_renamed_wifi_explains_the_lost_link() {
    let rig = Rig::signed_in();
    rig.send(Command::SetWifiName("New".into()));
    rig.done(Action::WifiName("New".into()));
    rig.state(|_| true);
    rig.fake().down = true;
    let event = rig.wait(|e| matches!(e, Event::Lost { .. }));
    assert!(matches!(
        event,
        Event::Lost {
            cause: Some(Action::WifiName(_)),
            ..
        }
    ));
}

#[test]
fn changing_the_warning_keeps_an_odd_limit() {
    let rig = Rig::new();
    {
        let mut fake = rig.fake();
        for (key, value) in [("switch", "1"), ("size", "2_512")] {
            let key = format!("flux_data_volume_limit_{key}");
            fake.fields.insert(key, json!(value));
        }
    }
    rig.sign_in(PASSWORD);
    assert_eq!(rig.state(|_| true).limit_gb, Some(1.0));
    rig.send(Command::SetDataWarning(60));
    rig.done(Action::DataWarning(60));
    let form = rig.last_write("DATA_LIMIT_SETTING");
    assert_eq!(form["flux_data_volume_limit_size"], "2_512");
}

#[test]
fn a_password_changed_elsewhere_costs_one_try() {
    let rig = Rig::signed_in();
    {
        let mut fake = rig.fake();
        fake.signed_in = false;
        fake.password = "changed".into();
    }
    rig.send(Command::SetBatteryProtection(true));
    rig.wait(|e| {
        matches!(
            e,
            Event::SignInFailed(_) | Event::Expired { renewing: false }
        )
    });
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(rig.fake().logins, 2);
}

#[test]
fn an_open_wifi_does_not_take_a_password() {
    let rig = Rig::new();
    rig.fake().auth = "OPEN".into();
    rig.sign_in(PASSWORD);
    rig.state(|_| true);
    rig.send(Command::SetWifiPassword("long enough".into()));
    assert!(rig.failed().contains("open"));
}
