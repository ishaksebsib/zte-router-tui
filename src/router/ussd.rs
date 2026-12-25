//! Decides what a USSD poll result means. See `docs/ussd-api.md`.
//!
//! The router keeps the previous reply after a new send, and a timer raises the "ready" flag about
//! 12 s after every send whether or not a reply arrived. So a ready flag needs checking before its
//! text can be shown as an answer.

use std::time::{Duration, Instant};

use crate::contract::{USSD_TIMEOUT_SECS, UssdEvent};

const FLAG_FAILED: i64 = 4;
const FLAG_CANCELLED: i64 = 13;
const FLAG_WAITING: i64 = 15;
const FLAG_READY: i64 = 16;

/// What fits in one USSD message.
const LONGEST_CODE: usize = 182;

const GIVE_UP: Duration = Duration::from_secs(USSD_TIMEOUT_SECS);
/// When, after a send, the router's timer may raise the ready flag. Measured at about 12 s.
const TIMER_WINDOW: std::ops::Range<Duration> = Duration::from_secs(11)..Duration::from_secs(14);

/// Whether the router passes this menu answer on. It treats answers like dialled text, by Android's
/// rule for short codes: anything longer than two characters, or two digits starting with 1, is taken
/// for a phone number and silently lost. A `#` at the end gets it through, but stays part of it.
pub fn is_delivered(answer: &str) -> bool {
    match answer.chars().count() {
        0 | 1 => true,
        2 => !answer.starts_with('1'),
        _ => answer.ends_with('#'),
    }
}

/// The code that leads straight to where `answer` leads: `*100#` and `2` become `*100*2#`.
/// `None` if the answer cannot be part of a code.
pub fn extend_code(code: &str, answer: &str) -> Option<String> {
    let digits = !answer.is_empty() && answer.bytes().all(|b| b.is_ascii_digit());
    let longer = format!("{}*{answer}#", code.strip_suffix('#')?);
    (digits && longer.len() <= LONGEST_CODE).then_some(longer)
}

/// `ussd_data_info` as the router returned it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawReply {
    pub action: i64,
    pub dcs: i64,
    pub data: String,
}

impl RawReply {
    fn text(&self) -> String {
        let decoded = (self.dcs & 0x0c == 8)
            .then(|| decode_utf16_hex(&self.data))
            .flatten();
        decoded
            .unwrap_or_else(|| self.data.clone())
            .replace("\r\n", "\n")
            .replace('\r', "\n")
    }
}

fn decode_utf16_hex(data: &str) -> Option<String> {
    let bytes = hex::decode(data).ok()?;
    if bytes.len() % 2 != 0 {
        return None;
    }
    let units: Vec<u16> = bytes
        .as_chunks()
        .0
        .iter()
        .map(|pair| u16::from_be_bytes(*pair))
        .collect();
    Some(String::from_utf16_lossy(&units))
}

/// One send or answer that is waiting for the network.
pub struct Pending {
    before: Option<RawReply>,
    sent_at: Instant,
    previous_sent_at: Option<Instant>,
    /// When the ready flag was first seen for this request.
    ready_since: Option<Instant>,
}

impl Pending {
    /// `before` is the stored reply read just before sending. `previous_sent_at` is when the last
    /// request went out, if there was one.
    pub fn new(
        before: Option<RawReply>,
        sent_at: Instant,
        previous_sent_at: Option<Instant>,
    ) -> Self {
        Self {
            before,
            sent_at,
            previous_sent_at,
            ready_since: None,
        }
    }

    /// `None` means keep waiting.
    pub fn judge(&mut self, flag: i64, data: Option<RawReply>, now: Instant) -> Option<UssdEvent> {
        let failed = |why: &str| Some(UssdEvent::Failed { why: why.into() });
        if flag == FLAG_READY {
            self.ready_since.get_or_insert(now);
        }
        match flag {
            FLAG_READY => {
                if let Some(reply) = data
                    && self.is_new(&reply)
                {
                    return Some(UssdEvent::Reply {
                        text: reply.text(),
                        needs_answer: reply.action == 1,
                    });
                }
                self.check_deadline(now)
            }
            FLAG_WAITING => self.check_deadline(now),
            FLAG_FAILED => Some(UssdEvent::Rejected),
            FLAG_CANCELLED => Some(UssdEvent::Cancelled),
            1 => failed("There is no mobile service right now."),
            2 => failed("The network ended the session."),
            3 => Some(UssdEvent::NoReply),
            10 => failed("The network is busy. Try again in a moment."),
            41 => failed("The network does not support this operation."),
            99 => failed("This SIM or network does not support USSD."),
            _ => failed("The router reported an error it did not explain."),
        }
    }

    /// Gives up once the time is over, also when polls themselves fail.
    pub fn check_deadline(&self, now: Instant) -> Option<UssdEvent> {
        (now.duration_since(self.sent_at) >= GIVE_UP).then_some(UssdEvent::NoReply)
    }

    fn is_new(&self, reply: &RawReply) -> bool {
        if self.before.as_ref() != Some(reply) {
            return true;
        }
        // Same text as before, which is normal when a balance is checked twice. Only distrust the
        // flag if it came up at the moment a timer would have raised it.
        let Some(ready) = self.ready_since else {
            return false;
        };
        let from_timer = |sent: Instant| TIMER_WINDOW.contains(&ready.duration_since(sent));
        !from_timer(self.sent_at) && !self.previous_sent_at.is_some_and(from_timer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(data: &str) -> RawReply {
        RawReply {
            action: 0,
            dcs: 72,
            data: data.into(),
        }
    }

    fn reply(text: &str) -> Option<UssdEvent> {
        Some(UssdEvent::Reply {
            text: text.into(),
            needs_answer: false,
        })
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// A request sent long after the previous one.
    fn pending(before: Option<RawReply>) -> (Pending, Instant) {
        let start = Instant::now();
        let sent = start + secs(60);
        (Pending::new(before, sent, Some(start)), sent)
    }

    #[test]
    fn answers_the_router_loses_are_known() {
        for good in ["0", "1", "00", "99", "55", "777#"] {
            assert!(is_delivered(good), "{good}");
        }
        for lost in ["10", "19", "777", "8888"] {
            assert!(!is_delivered(lost), "{lost}");
        }
    }

    #[test]
    fn answers_become_part_of_the_code() {
        assert_eq!(extend_code("*100#", "0").as_deref(), Some("*100*0#"));
        assert_eq!(
            extend_code("*100*0#", "4321").as_deref(),
            Some("*100*0*4321#")
        );
        for bad in ["", "yes", "1#", "1*2"] {
            assert_eq!(extend_code("*100#", bad), None, "{bad}");
        }
        assert_eq!(extend_code("*100#", &"1".repeat(180)), None);
    }

    #[test]
    fn decodes_the_reply_seen_live() {
        let live = "00430061006C006C002000770061006900740069006E0067000A00530065007200760069006300650020006800610073";
        assert_eq!(raw(live).text(), "Call waiting\nService has");
    }

    #[test]
    fn undecodable_data_is_shown_as_it_came() {
        assert_eq!(raw("not hex").text(), "not hex");
        let plain = RawReply {
            dcs: 15,
            ..raw("Balance 5")
        };
        assert_eq!(plain.text(), "Balance 5");
    }

    #[test]
    fn new_text_is_a_reply() {
        let (mut p, sent) = pending(Some(raw("0041")));
        assert_eq!(p.judge(16, Some(raw("0042")), sent + secs(3)), reply("B"));
    }

    #[test]
    fn menus_need_an_answer() {
        let (mut p, sent) = pending(None);
        let menu = RawReply {
            action: 1,
            ..raw("0041")
        };
        assert_eq!(
            p.judge(16, Some(menu), sent + secs(2)),
            Some(UssdEvent::Reply {
                text: "A".into(),
                needs_answer: true
            })
        );
    }

    #[test]
    fn old_text_is_never_shown_as_new() {
        let (mut p, sent) = pending(Some(raw("0041")));
        let old = || Some(raw("0041"));
        assert_eq!(p.judge(15, old(), sent + secs(1)), None);
        assert_eq!(p.judge(16, old(), sent + secs(12)), None);
        assert_eq!(p.judge(16, old(), sent + GIVE_UP), Some(UssdEvent::NoReply));
    }

    #[test]
    fn the_same_balance_twice_is_still_a_reply() {
        let same = || Some(raw("0041"));
        let (mut p, sent) = pending(same());
        assert_eq!(p.judge(16, same(), sent + secs(2)), reply("A"));

        // Asked again after 5 s: the first timer is not due yet when the reply comes.
        let start = Instant::now();
        let mut p = Pending::new(same(), start + secs(5), Some(start));
        assert_eq!(p.judge(15, same(), start + secs(6)), None);
        assert_eq!(p.judge(16, same(), start + secs(8)), reply("A"));

        let mut p = Pending::new(same(), start, None);
        assert_eq!(p.judge(16, same(), start + secs(3)), reply("A"));
    }

    #[test]
    fn an_earlier_timer_does_not_turn_old_text_into_a_reply() {
        let start = Instant::now();
        let sent = start + secs(8);
        let mut p = Pending::new(Some(raw("0041")), sent, Some(start));
        assert_eq!(p.judge(16, Some(raw("0041")), sent + secs(4)), None);
        // Still the same flag, so waiting longer does not make it trustworthy.
        assert_eq!(p.judge(16, Some(raw("0041")), sent + secs(9)), None);
        // New text always counts.
        assert_eq!(p.judge(16, Some(raw("0042")), sent + secs(10)), reply("B"));
    }

    #[test]
    fn ready_without_data_waits_and_then_gives_up() {
        let (mut p, sent) = pending(None);
        assert_eq!(p.judge(16, None, sent + secs(5)), None);
        assert_eq!(p.judge(16, None, sent + GIVE_UP), Some(UssdEvent::NoReply));
        assert_eq!(p.judge(4, None, sent + secs(1)), Some(UssdEvent::Rejected));
    }
}
