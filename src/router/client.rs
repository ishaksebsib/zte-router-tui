//! HTTP access to the router: session, signing, and the commands this app uses.
//! See `docs/router-api.md` and `docs/api-catalogue.md`.

use std::collections::HashSet;
use std::fmt;
use std::net::UdpSocket;
use std::time::Duration;

use serde_json::{Map, Value};
use ureq::Agent;

use super::crypto::{FieldCipher, login_hash, write_token};
use super::parse::{Fields, number, text};
use super::ussd::RawReply;

const READ_PATH: &str = "/goform/goform_get_cmd_process";
const WRITE_PATH: &str = "/goform/goform_set_cmd_process";
const TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Debug)]
pub enum Error {
    /// No answer at all.
    Unreachable,
    /// The session ended, so a write was ignored.
    SessionEnded,
    /// The router has no value for this (it answers HTTP 500).
    NoData,
    /// The router understood and said no, or answered something unexpected.
    Refused(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreachable => write!(f, "The router did not answer."),
            Self::SessionEnded => write!(f, "The router ended the session."),
            Self::NoData => write!(f, "The router had no data for this."),
            Self::Refused(why) => write!(f, "{why}"),
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub enum Login {
    Ok,
    WrongPassword { tries_left: u32 },
    Locked { seconds: Option<u64> },
    Other(String),
}

pub struct Client {
    agent: Agent,
    base: String,
    cookie: Option<String>,
    cipher: Option<FieldCipher>,
    /// Fields this firmware answers with HTTP 500. One of them would fail a whole batch.
    broken_fields: HashSet<String>,
}

impl Client {
    pub fn new(base: &str) -> Self {
        let agent = Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(TIMEOUT))
            .build()
            .into();
        Self {
            agent,
            base: base.trim_end_matches('/').to_owned(),
            cookie: None,
            cipher: None,
            broken_fields: HashSet::new(),
        }
    }

    /// The address this computer uses to reach the router. Connecting a UDP socket sends nothing.
    pub fn local_ip(&self) -> Option<String> {
        let address = self.base.split("//").last()?.split('/').next()?;
        let target = if address.contains(':') {
            address.to_owned()
        } else {
            format!("{address}:80")
        };
        let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
        socket.connect(target).ok()?;
        Some(socket.local_addr().ok()?.ip().to_string())
    }

    pub fn cipher(&self) -> Option<&FieldCipher> {
        self.cipher.as_ref()
    }

    /// Reads one command.
    pub fn read(&mut self, cmd: &str) -> Result<Fields> {
        self.get(&[("isTest", "false"), ("cmd", cmd)])
    }

    /// Reads many plain fields at once.
    pub fn read_many(&mut self, names: &[&str]) -> Result<Fields> {
        let wanted: Vec<&str> = names
            .iter()
            .copied()
            .filter(|n| !self.broken_fields.contains(*n))
            .collect();
        match self.read_batch(&wanted) {
            Err(Error::NoData) => {}
            other => return other,
        }
        // One field broke the batch. Find it and leave it out from now on.
        let mut all = Map::new();
        let mut broken = Vec::new();
        for name in wanted {
            match self.read_batch(&[name]) {
                Ok(fields) => all.extend(fields),
                Err(Error::NoData) => {
                    broken.push(name.to_owned());
                }
                Err(e) => return Err(e),
            }
        }
        if all.is_empty() {
            // The router itself is not ready, so no field is to blame.
            return Err(Error::NoData);
        }
        self.broken_fields.extend(broken);
        Ok(all)
    }

    fn read_batch(&mut self, names: &[&str]) -> Result<Fields> {
        let cmd = names.join(",");
        self.get(&[("isTest", "false"), ("multi_data", "1"), ("cmd", &cmd)])
    }

    /// Sends a change. The router only says that it accepted it, not that it is finished.
    pub fn write(&mut self, goform: &str, params: &[(&str, &str)]) -> Result<()> {
        let versions = self.read_many(&["wa_inner_version", "cr_version"])?;
        let rd = text(&self.read("RD")?, "RD");
        let token = write_token(
            &text(&versions, "wa_inner_version"),
            &text(&versions, "cr_version"),
            &rd,
        );
        let mut form = vec![("isTest", "false"), ("goformId", goform)];
        form.extend_from_slice(params);
        form.push(("AD", &token));

        let answer = self.post(&form)?;
        match text(&answer, "result").as_str() {
            "success" | "0" => Ok(()),
            other => Err(Error::Refused(format!(
                "The router refused the change ({}).",
                if other.is_empty() { "no reason" } else { other }
            ))),
        }
    }

    pub fn login(&mut self, password: &str) -> Result<Login> {
        // Asking first means a locked router never costs another try.
        let limits = self.login_limits()?;
        if limits.0 == Some(0) {
            return Ok(Login::Locked { seconds: limits.1 });
        }
        let ld = text(&self.read("LD")?, "LD");
        if ld.is_empty() {
            return Err(Error::Refused(
                "This does not look like a supported ZTE router.".into(),
            ));
        }
        let hash = login_hash(password, &ld);
        let answer = self.post(&[
            ("isTest", "false"),
            ("goformId", "LOGIN"),
            ("password", &hash),
        ])?;
        match text(&answer, "result").as_str() {
            "0" | "4" => {
                self.broken_fields.clear();
                match self.exchange_key() {
                    // Without a key only the Wi-Fi password is out of reach.
                    Ok(()) | Err(Error::NoData | Error::Refused(_)) => {}
                    Err(e) => return Err(e),
                }
                Ok(Login::Ok)
            }
            "1" | "3" => {
                let (left, seconds) = self.login_limits()?;
                Ok(match left {
                    Some(0) => Login::Locked { seconds },
                    left => Login::WrongPassword {
                        tries_left: left.unwrap_or(1),
                    },
                })
            }
            "2" => Ok(Login::Other(
                "Someone else is signed in to the router. Sign out there and try again.".into(),
            )),
            code => Ok(Login::Other(format!(
                "The router refused the sign-in (code {code})."
            ))),
        }
    }

    fn login_limits(&mut self) -> Result<(Option<u32>, Option<u64>)> {
        let f = self.read_many(&["psw_fail_num_str", "login_lock_time"])?;
        let left = number(&f, "psw_fail_num_str").map(|n| n.max(0) as u32);
        let seconds = number(&f, "login_lock_time")
            .filter(|n| *n > 0)
            .map(|n| n as u64);
        Ok((left, seconds))
    }

    /// Agrees on the key for encrypted fields. Needed after every login.
    fn exchange_key(&mut self) -> Result<()> {
        self.cipher = None;
        let certificate = text(&self.read("web_crt_get")?, "result");
        let cipher = FieldCipher::generate();
        let wrapped = cipher
            .wrap_for(&certificate)
            .map_err(|e| Error::Refused(format!("Could not set up encryption: {e}.")))?;
        self.write("web_http_enstr_set", &[("web_enstr", &wrapped)])?;
        self.cipher = Some(cipher);
        Ok(())
    }

    pub fn logout(&mut self) -> Result<()> {
        let result = self.write("LOGOUT", &[]);
        self.cookie = None;
        self.cipher = None;
        result
    }

    /// Whether we are signed in, or `None` while the router cannot sign anyone in yet.
    pub fn is_ready(&mut self) -> Result<Option<bool>> {
        if text(&self.read("loginfo")?, "loginfo") == "ok" {
            return Ok(Some(true));
        }
        let can_sign_in = !text(&self.read("LD")?, "LD").is_empty();
        Ok(can_sign_in.then_some(false))
    }

    /// The reply the router holds right now, which may belong to an earlier request.
    pub fn stored_ussd_reply(&mut self) -> Result<Option<RawReply>> {
        match self.read("ussd_data_info") {
            Ok(f) => {
                let data = text(&f, "ussd_data");
                Ok((!data.is_empty()).then(|| RawReply {
                    action: number(&f, "ussd_action").unwrap_or(0),
                    dcs: number(&f, "ussd_dcs").unwrap_or(0),
                    data,
                }))
            }
            Err(Error::NoData) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn ussd_flag(&mut self) -> Result<i64> {
        Ok(number(&self.read("ussd_write_flag")?, "ussd_write_flag").unwrap_or(-1))
    }

    fn get(&mut self, query: &[(&str, &str)]) -> Result<Fields> {
        let mut request = self
            .agent
            .get(format!("{}{READ_PATH}", self.base))
            .header("Referer", format!("{}/index.html", self.base));
        if let Some(cookie) = &self.cookie {
            request = request.header("Cookie", cookie);
        }
        for (key, value) in query {
            request = request.query(key, value);
        }
        let response = request.call().map_err(|_| Error::Unreachable)?;
        self.finish(response)
    }

    fn post(&mut self, form: &[(&str, &str)]) -> Result<Fields> {
        let mut request = self
            .agent
            .post(format!("{}{WRITE_PATH}", self.base))
            .header("Referer", format!("{}/index.html", self.base));
        if let Some(cookie) = &self.cookie {
            request = request.header("Cookie", cookie);
        }
        let response = request
            .send_form(form.iter().copied())
            .map_err(|_| Error::Unreachable)?;
        self.finish(response)
    }

    fn finish(&mut self, mut response: ureq::http::Response<ureq::Body>) -> Result<Fields> {
        for value in response.headers().get_all("set-cookie") {
            if let Ok(value) = value.to_str()
                && let Some(pair) = value.split(';').next()
                && pair.starts_with("JSESSIONID=")
            {
                self.cookie = Some(pair.to_owned());
            }
        }
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .read_to_string()
            .map_err(|_| Error::Unreachable)?;
        if status == 500 {
            return Err(Error::NoData);
        }
        if status != 200 {
            return Err(Error::Refused(format!(
                "The router answered with HTTP {status}."
            )));
        }
        if body.trim().is_empty() {
            return Err(Error::SessionEnded);
        }
        match serde_json::from_str(&body) {
            Ok(Value::Object(fields)) => Ok(fields),
            _ => Err(Error::Refused(
                "The router sent an answer this app does not understand.".into(),
            )),
        }
    }
}
