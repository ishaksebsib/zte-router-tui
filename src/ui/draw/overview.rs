use super::{super::canvas::Grow, *};
use crate::contract::NetworkMode;

impl App {
    pub(super) fn draw_overview(&self, c: &mut Canvas) {
        const Y: i32 = 6;
        let w = c.column_w();
        for (i, order) in REVEAL_ORDER.iter().enumerate() {
            let x = c.stop_x(i);
            let on = i == self.stop;
            if c.is_blank(x, 5) {
                let (symbol, ink) = if on {
                    ("┃", Ink::Live)
                } else {
                    ("│", Ink::Off)
                };
                c.put(x, 5, symbol, ink);
            }
            c.hit(x, Y, w, 5, Click::Open(i));
            let ink = if on { Ink::Fg } else { Ink::Dim };
            match self.router.as_ref().filter(|_| self.reveal() >= *order) {
                Some(router) => self.draw_column(c, i, router, (x, Y, w), ink),
                None => {
                    for row in 0..3 {
                        let dots = "·".repeat(10 - 2 * row as usize);
                        c.put(x, Y + row, &dots, Ink::Off);
                    }
                }
            }
        }

        let x = c.stop_x(0);
        let w = c.w - 2 * x;
        let big = c.is_big();
        let Some(router) = self.router.as_ref().filter(|_| self.reveal() >= 5) else {
            let y = if big { 13 } else { 12 };
            c.put(x, y, "Reading usage and traffic", Ink::Dim);
            return;
        };
        let (down, up) = (rate(router.down_rate), rate(router.up_rate));
        if big {
            draw_month(c, router, x, 13, w, 12);
            const TOP: i32 = 16;
            c.big(x, TOP, &big_rate(router.down_rate), Ink::Live);
            c.put(x, TOP + 3, "▼ Mbps down", Ink::Dim);
            let h = c.bottom() - TOP + 1;
            let axis = TOP + h - 1 - below_axis(h);
            c.big(x, axis + 1, &big_rate(router.up_rate), Ink::Up);
            c.put(x, axis + 4, "▲ Mbps up", Ink::Dim);
            let left = c.stop_x(1) - 4;
            self.draw_traffic(c, left, TOP, c.w - x - left, h);
        } else {
            draw_month(c, router, x, 12, w, 12);
            let after = c.bold(x, 14, &format!("▼ {down} Mbps"), Ink::Live);
            c.bold(after + 3, 14, &format!("▲ {up} Mbps"), Ink::Up);
            c.right(x + w, 14, "Mbps, down above, up below", Ink::Dim);
            self.draw_traffic(c, x, 15, w, c.bottom() - 14);
        }
    }

    fn draw_column(
        &self,
        c: &mut Canvas,
        stop: usize,
        router: &RouterState,
        (x, y, w): (i32, i32, i32),
        ink: Ink,
    ) {
        let mut lines: Vec<String> = Vec::new();
        match stop {
            0 => {
                lines.extend(["Press * or #".into(), "to dial".into()]);
                if self.ussd.phase != Phase::Idle {
                    lines.extend([
                        String::new(),
                        format!("Last {}", self.ussd.code),
                        self.ussd.phase.label().into(),
                    ]);
                }
            }
            1 => {
                lines.push(operator(router).into());
                lines.push(match router.mobile_data {
                    _ if router.sim_problem.is_some() => {
                        router.sim_problem.unwrap_or_default().into()
                    }
                    MobileData::Off => "Data off".into(),
                    _ if !router.has_service => "No service".into(),
                    MobileData::Connecting => "Connecting".into(),
                    MobileData::On => "Connected".into(),
                });
                if router.has_service {
                    lines.push(match router.signal_dbm {
                        Some(dbm) => format!("{dbm} dBm"),
                        None => "dBm unknown".into(),
                    });
                    lines.push(format!("{} of 5 bars", router.bars));
                } else {
                    lines.extend([String::new(), String::new()]);
                }
                lines.push(
                    router
                        .mode
                        .map_or("Mode unknown", NetworkMode::label)
                        .into(),
                );
            }
            2 => {
                lines.push(
                    match router.battery_protection {
                        Some(true) => "Stops at 80%",
                        Some(false) => "Fills to 100%",
                        None => "Limit unknown",
                    }
                    .into(),
                );
                lines.push(String::new());
                match router.battery {
                    Some(level) => {
                        let mark = (router.battery_protection == Some(true)).then_some(0.8);
                        let color = if level <= 15 { Ink::Bad } else { Ink::Up };
                        c.meter(x, y + 1, w.min(13), f64::from(level) / 100.0, mark, color);
                    }
                    None => {
                        c.put(x, y + 1, "No battery data", ink);
                    }
                }
                lines.push(if router.battery_warning.is_some() {
                    "! See battery".into()
                } else {
                    String::new()
                });
                lines.push(format!("On {}", text::duration(router.session_secs)));
                if let Some(bytes) = router.session_bytes {
                    lines.push(format!("Used {:.1} GB", text::gigabytes(bytes)));
                }
            }
            3 => {
                stops::draw_switch(c, x, y, router.wifi_on);
                lines.extend([String::new(), String::new()]);
                lines.push(
                    match router.wifi_password.as_deref() {
                        Some("") => "No password",
                        Some(_) => "Password set",
                        None => "Password ?",
                    }
                    .into(),
                );
                lines.push(text::count(self.connected().len(), "device"));
            }
            _ => {
                let mut devices = self.connected();
                super::super::app::sort_by_speed(&mut devices);
                if devices.is_empty() {
                    lines.push("Nobody here".into());
                }
                let has_speeds = self.has_speeds();
                let names = if has_speeds { w - 5 } else { w };
                let shown = if devices.len() > 5 && !has_speeds {
                    4
                } else {
                    5
                };
                for (row, device) in (y..).zip(devices.iter().take(shown)) {
                    c.put(x, row, &clip(&device.name, names as usize), ink);
                    if let Some(down) = device.down_rate {
                        c.right(x + w, row, &rate(down), ink);
                    }
                }
                if shown == 4 {
                    let more = format!("and {} more", devices.len() - 4);
                    c.put(x, y + 4, &more, Ink::Dim);
                }
            }
        }
        for (row, line) in (y..).zip(&lines) {
            if !line.is_empty() {
                // One cell may run into the gap between columns.
                c.put(x, row, &clip(line, w as usize + 1), ink);
            }
        }
    }

    /// Download above the axis, upload below it, newest at the right.
    pub(super) fn draw_traffic(&self, c: &mut Canvas, x: i32, y: i32, w: i32, h: i32) {
        let below = below_axis(h);
        let above = h - 1 - below;
        let axis = y + above;
        let (left, w) = (x + 4, w - 4);
        let down = self.down.last(w as usize * 2);
        let up = self.up.last(w as usize * 2);
        let (down_max, up_max) = (scale(&down), scale(&up));
        let per_mbps = 1_000_000.0 / 8.0;
        c.area(
            (left, y, w, above),
            &down,
            down_max * per_mbps,
            Grow::Up,
            (Ink::Live, Ink::LiveDim),
        );
        c.area(
            (left, axis + 1, w, below),
            &up,
            up_max * per_mbps,
            Grow::Down,
            (Ink::Up, Ink::UpDim),
        );
        c.put(left, axis, &"─".repeat(w as usize), Ink::Off);
        c.right(x + 3, y, &down_max.to_string(), Ink::Dim);
        c.right(x + 3, axis, "0", Ink::Dim);
        c.right(x + 3, axis + below, &up_max.to_string(), Ink::Dim);
        draw_axis_ends(c, left, axis, w, w as u64 * 2);
    }
}

pub(super) fn draw_axis_ends(c: &mut Canvas, x: i32, y: i32, w: i32, seconds: u64) {
    let ago = match seconds {
        0..120 => format!(" {seconds} s ago "),
        120..7200 => format!(" {} min ago ", (seconds + 30) / 60),
        _ => format!(" {} h ago ", (seconds + 1800) / 3600),
    };
    c.put(x + 2, y, &ago, Ink::Dim);
    c.right(x + w - 2, y, " now ", Ink::Dim);
}

fn below_axis(h: i32) -> i32 {
    (((h - 1) * 33) / 100).max(1)
}

/// Large digits need more room, so they lose the decimal earlier.
fn big_rate(bytes_per_second: f64) -> String {
    let value = text::megabits(bytes_per_second);
    if value < 100.0 {
        format!("{value:.1}")
    } else {
        format!("{value:.0}")
    }
}

/// The top of a chart in Mbps: a round number that fits the highest reading.
fn scale(bytes_per_second: &[f64]) -> f64 {
    const STEPS: [f64; 16] = [
        0.5, 1.0, 2.0, 3.0, 5.0, 10.0, 15.0, 20.0, 30.0, 50.0, 100.0, 200.0, 300.0, 500.0, 1000.0,
        2000.0,
    ];
    let highest = bytes_per_second.iter().copied().fold(0.0, f64::max);
    let highest = text::megabits(highest);
    let fits = STEPS.into_iter().find(|step| highest <= *step);
    fits.unwrap_or_else(|| highest.ceil())
}

/// Usage this month. Without a limit there is nothing to compare it to, so there is no gauge.
pub(super) fn draw_month(
    c: &mut Canvas,
    router: &RouterState,
    x: i32,
    y: i32,
    w: i32,
    indent: i32,
) {
    let used = text::gigabytes(router.month_down + router.month_up);
    let Some(limit) = router.limit_gb.filter(|gb| *gb > 0.0) else {
        c.put(x, y, "This month", Ink::Fg);
        let after = c.put(x + indent, y, &format!("{used:.1} GB used"), Ink::Fg);
        c.put(after, y, ", limit off", Ink::Dim);
        return;
    };
    let share = used / limit;
    let is_over = share * 100.0 >= f64::from(router.warn_percent);
    let (ink, sign) = if is_over {
        (Ink::Warn, "! ")
    } else {
        (Ink::Fg, "")
    };
    let limit = text::limit(limit);
    let tail = format!("{sign}{used:.1} of {limit} GB, {:.0}%", share * 100.0);
    c.put(x, y, "This month", ink);
    let gauge = w - 14 - tail.len() as i32;
    let mark = f64::from(router.warn_percent) / 100.0;
    let color = if is_over { Ink::Warn } else { Ink::Live };
    c.meter(x + 12, y, gauge, share, Some(mark), color);
    c.text(x + w - tail.len() as i32, y, &tail, ink, None, is_over);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chart_scales_are_round_and_always_fit() {
        let mbps = |v: f64| v * 1_000_000.0 / 8.0;
        assert_eq!(scale(&[]), 0.5);
        assert_eq!(scale(&[f64::NAN, mbps(9.0)]), 10.0);
        assert_eq!(scale(&[mbps(2500.4)]), 2501.0);
    }
}
