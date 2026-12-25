use super::{super::field::Field, *};

/// Rows of the sign-in form, shared by the first screen and the "session ended" sheet.
pub(super) const FORM_ROWS: i32 = 6;

impl App {
    pub(super) fn draw_login(&self, c: &mut Canvas) {
        const W: i32 = 66;
        let x = (c.w - W) / 2;
        let top = ((c.h - 20) / 2).max(1);
        c.big(x, top, "LONGWIRE", Ink::Live);
        c.put(x + 34, top + 2, "for the U30 Pro", Ink::Dim);

        let y = top + 6;
        let end = x + W - 8;
        let phase = &self.login.phase;
        let seeking = matches!(phase, LoginPhase::Unreachable | LoginPhase::Seeking);
        let locked = matches!(phase, LoginPhase::Locked { .. });
        c.put(x, y - 1, "This computer", Ink::Dim);
        c.right(end + 1, y - 1, "Your router", Ink::Dim);
        let wire = if seeking { "─" } else { "━" };
        for column in x + 1..end {
            let ink = if seeking || locked {
                Ink::Off
            } else {
                Ink::Wire
            };
            c.put(column, y, wire, ink);
        }
        if matches!(phase, LoginPhase::Busy | LoginPhase::Seeking) {
            self.draw_knock(c, x, end, y, wire);
        }
        if phase == &LoginPhase::Unreachable {
            line::draw_cut(c, (x, end), y, Ink::Bad, "", true);
        } else if locked || matches!(phase, LoginPhase::Wrong | LoginPhase::Failed(_)) {
            line::draw_cut(c, (x, 2 * end - x - 12), y, Ink::Bad, "", true);
        }
        c.bold(x, y, "◆", Ink::Live);
        let router = if *phase == LoginPhase::Busy {
            "◈"
        } else {
            "◇"
        };
        c.bold(end, y, router, Ink::Wire);
        for row in 0..FORM_ROWS {
            self.draw_form_row(c, row, x, y + 3 + row, Ink::Raise);
        }
    }

    /// A beam that runs to the router and back while we wait for it.
    fn draw_knock(&self, c: &mut Canvas, x: i32, end: i32, y: i32, wire: &str) {
        let length = end - x - 1;
        let at = if self.options.motion {
            (self.frame * 3 % (length as u64 * 2)) as i32
        } else {
            30
        };
        let going = at < length;
        let head = if going {
            x + 1 + at
        } else {
            end - 1 - (at - length)
        };
        for tail in 0..9 {
            let column = if going { head - tail } else { head + tail };
            if column <= x || column >= end {
                continue;
            }
            let symbol = match (tail, going) {
                (0, true) => "▸",
                (0, false) => "◂",
                _ => wire,
            };
            let ink = match tail {
                0..2 => Ink::Hot,
                2..6 => Ink::Live,
                _ => Ink::LiveDim,
            };
            c.put(column, y, symbol, ink);
        }
    }

    pub(super) fn draw_form_row(&self, c: &mut Canvas, row: i32, x: i32, y: i32, bg: Ink) {
        let login = &self.login;
        let value = x + 10;
        let accepts = !matches!(
            login.phase,
            LoginPhase::Busy | LoginPhase::Seeking | LoginPhase::Locked { until: Some(_) }
        );
        match row {
            0 => {
                let ink = if login.on_remember { Ink::Dim } else { Ink::Fg };
                c.bold(x, y, "Password", ink);
                match self.field.as_ref().filter(|f| f.id == FieldId::Password) {
                    Some(field) => c.field(value, y, 32, field, true, bg),
                    None => {
                        let idle = Field::new(FieldId::Password, &login.password, 64).secret(true);
                        c.field(value, y, 32, &idle, false, bg);
                    }
                }
                c.hit(x, y, 42, 1, Click::PasswordField);
            }
            2 => {
                let on = login.on_remember && accepts;
                let tick = if login.remember { "[x]" } else { "[ ]" };
                let label = format!("{tick} Remember in the system keychain");
                let w = label.len() as i32 + 2;
                if on {
                    c.fill(value - 1, y, w, 1, Ink::Sel);
                }
                let ink = if on { Ink::Fg } else { Ink::Dim };
                c.text(value, y, &label, ink, None, on);
                c.hit(value - 1, y, w, 1, Click::Remember);
            }
            4 => self.draw_login_status(c, value, y),
            5 => match (&login.phase, login.tries_left) {
                (LoginPhase::Unreachable, _) => {
                    let text = "Is this computer on the router’s Wi-Fi? r tries again";
                    c.put(value, y, text, Ink::Dim);
                }
                (LoginPhase::Locked { until: None }, _) => {
                    let text = "The router does not say for how long. i tries again";
                    c.put(value, y, text, Ink::Dim);
                }
                (LoginPhase::Failed(why), _) => {
                    let rest = text::wrap(why, 54).into_iter().skip(1).collect::<Vec<_>>();
                    c.put(value + 2, y, &clip(&rest.join(" "), 54), Ink::Bad);
                }
                (LoginPhase::Busy, _) => {}
                (_, Some(left)) if left < 5 => {
                    let left = left as usize;
                    let dots = "●".repeat(left) + &"○".repeat(5 - left);
                    c.put(value, y, &dots, Ink::Warn);
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn draw_login_status(&self, c: &mut Canvas, x: i32, y: i32) {
        match &self.login.phase {
            LoginPhase::Idle => {}
            LoginPhase::Busy => {
                c.spin(self, x, y);
                c.put(x + 2, y, "Signing in", Ink::Fg);
            }
            LoginPhase::Seeking => {
                c.spin(self, x, y);
                c.put(x + 2, y, "Looking for the router", Ink::Fg);
            }
            LoginPhase::Wrong => {
                let after = c.bold(x, y, "× Wrong password. ", Ink::Bad);
                let left = match self.login.tries_left {
                    Some(1) => "Last try before it locks".to_owned(),
                    Some(n) => format!("{n} tries left"),
                    None => String::new(),
                };
                c.put(after, y, &left, Ink::Fg);
            }
            LoginPhase::Locked { until } => {
                let text = match until {
                    Some(until) => format!(
                        "× Locked after too many wrong tries. Try again in {} s",
                        seconds_until(*until, self.now)
                    ),
                    None => "× Locked after too many wrong tries".to_owned(),
                };
                c.bold(x, y, &text, Ink::Bad);
            }
            LoginPhase::Unreachable => {
                let host = self.options.host.trim_start_matches("http://");
                let text = format!("× No answer from {}", clip(host, 36));
                c.bold(x, y, &text, Ink::Bad);
            }
            LoginPhase::Failed(why) => {
                let first = text::wrap(why, 54).into_iter().next().unwrap_or_default();
                c.bold(x, y, &format!("× {first}"), Ink::Bad);
            }
        }
    }
}

/// Whole seconds left, rounded up.
pub(super) fn seconds_until(at: std::time::Instant, now: std::time::Instant) -> u64 {
    at.saturating_duration_since(now).as_millis().div_ceil(1000) as u64
}
