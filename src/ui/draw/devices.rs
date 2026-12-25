use super::{super::canvas::Grow, *};
use crate::contract::{Command, Device};

/// Where each column starts, or ends for the two speeds, counted from the name.
struct Columns {
    ip: i32,
    mac: i32,
    /// Ends of the download and upload columns.
    speeds: Option<(i32, i32)>,
    history: Option<i32>,
    status: i32,
}

impl Columns {
    fn new(is_wide: bool, has_speeds: bool) -> Self {
        let (ip, mac, speeds, history, status) = match (is_wide, has_speeds) {
            (true, true) => (26, 43, Some((70, 79)), Some(83), 98),
            (false, true) => (16, 31, Some((55, 62)), None, 64),
            (true, false) => (36, 57, None, None, 82),
            (false, false) => (24, 41, None, None, 61),
        };
        Self {
            ip,
            mac,
            speeds,
            history,
            status,
        }
    }
}

impl App {
    pub(super) fn draw_devices(&self, c: &mut Canvas, router: &RouterState) {
        let left = c.stop_x(0);
        let x = left + 3;
        let list = self.devices();
        let has_speeds = self.has_speeds();
        // The widest table needs a little more than the other wide layouts.
        let is_wide = c.w >= 120 || c.is_wide() && !has_speeds;
        let columns = Columns::new(is_wide, has_speeds);
        self.draw_devices_header(c, router, x, list.len());

        c.put(x, 9, "NAME", Ink::Dim);
        c.put(x + columns.ip, 9, "ADDRESS", Ink::Dim);
        c.put(x + columns.mac, 9, "MAC", Ink::Dim);
        if let Some((down, up)) = columns.speeds {
            c.right(x + down, 9, "▼ Mbps", Ink::Dim);
            c.right(x + up, 9, "▲", Ink::Dim);
        }
        if let Some(history) = columns.history {
            c.put(x + history, 9, "LAST 24 S", Ink::Dim);
        }
        if is_wide || !has_speeds {
            c.put(x + columns.status, 9, "STATUS", Ink::Dim);
        }

        if list.is_empty() {
            let (title, help) = if !self.filter.is_empty() {
                (
                    format!("No device matches “{}”.", self.filter),
                    "Esc clears the filter.".to_owned(),
                )
            } else if !router.wifi_on {
                (
                    "Wi-Fi is off, so nothing can connect.".into(),
                    "Press 4 to go to Wi-Fi and turn it on.".into(),
                )
            } else {
                (
                    "Nothing is connected.".into(),
                    format!(
                        "Join “{}” on a phone or laptop and it shows up here.",
                        wifi_name(router)
                    ),
                )
            };
            let w = c.w - left - x;
            c.bold(x, 11, &clip(&title, w as usize), Ink::Fg);
            c.paragraph(x, 12, w, 3, &help, Ink::Dim);
            self.draw_path(c, &[11], Some(0));
            return;
        }

        const TOP: i32 = 10;
        let count = list.len() as i32;
        let step = if c.is_big() && count * 2 + 15 <= c.bottom() {
            2
        } else {
            1
        };
        let gap = if c.is_big() { 3 } else { 2 };
        // The selected device is described in three rows below the table.
        let room = ((c.bottom() - TOP - gap - 2) / step + 1).max(1);
        let selected = self.row();
        let first = (selected as i32 + 1 - room).max(0) as usize;
        let shown = &list[first..list.len().min(first + room as usize)];
        if shown.len() < list.len() {
            let text = format!("{} to {} of {count}", first + 1, first + shown.len());
            c.right(c.w - left, 7, &text, Ink::Dim);
        }
        let rows: Vec<i32> = (0..shown.len() as i32).map(|i| TOP + i * step).collect();
        for (i, (device, &y)) in shown.iter().zip(&rows).enumerate() {
            let on = first + i == selected;
            if on {
                c.fill(left + 2, y, c.w - 2 * left - 2, 1, Ink::Sel);
            }
            self.draw_device(c, device, &columns, x, y, on, is_wide);
            let click = Click::Device(device.mac.clone());
            c.hit(left, y, c.w - 2 * left, 1, click);
        }
        if let (Some(device), Some(last)) = (list.get(selected), rows.last()) {
            self.draw_device_detail(c, router, device, x, last + gap);
        }
        self.draw_path(c, &rows, Some(selected - first));
    }

    fn draw_devices_header(&self, c: &mut Canvas, router: &RouterState, x: i32, shown: usize) {
        let field = self.field.as_ref().filter(|f| f.id == FieldId::Filter);
        if field.is_none() && self.filter.is_empty() {
            let after = c.bold(
                x,
                7,
                &format!("{} connected", self.connected().len()),
                Ink::Fg,
            );
            let blocked = router.devices.iter().filter(|d| d.blocked).count();
            if blocked > 0 {
                c.put(after + 3, 7, &format!("{blocked} blocked"), Ink::Bad);
            }
            return;
        }
        c.put(x, 7, "Filter", Ink::Dim);
        match field {
            Some(field) => c.field(x + 7, 7, 28, field, true, Ink::Raise),
            None => {
                c.bold(x + 8, 7, &clip(&self.filter, 27), Ink::Live);
            }
        }
        let text = format!("{shown} of {} shown", router.devices.len());
        c.put(x + 37, 7, &text, Ink::Dim);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_device(
        &self,
        c: &mut Canvas,
        device: &Device,
        columns: &Columns,
        x: i32,
        y: i32,
        on: bool,
        is_wide: bool,
    ) {
        let ink = if device.blocked { Ink::Dim } else { Ink::Fg };
        let name = clip(&device.name, columns.ip as usize - 2);
        c.text(x, y, &name, ink, None, on);
        let room = (columns.mac - columns.ip - 1) as usize;
        c.put(x + columns.ip, y, &clip(&device.ip, room), Ink::Dim);
        c.put(x + columns.mac, y, &clip(&device.mac, 17), Ink::Dim);
        if let Some((down, up)) = columns.speeds {
            for (end, speed) in [(down, device.down_rate), (up, device.up_rate)] {
                match speed.filter(|_| !device.blocked) {
                    Some(speed) => c.right(x + end, y, &rate(speed), ink),
                    None => c.right(x + end, y, "-", Ink::Dim),
                }
            }
        }
        if let Some(history) = columns.history
            && let Some(speeds) = self.speeds.get(&device.mac).filter(|_| !device.blocked)
        {
            let samples = speeds.last(24);
            let highest = samples.iter().copied().fold(25_000.0, f64::max);
            let area = (x + history, y, 12, 1);
            c.area(area, &samples, highest, Grow::Up, (Ink::Live, Ink::Live));
        }

        let status = x + columns.status;
        let is_changing =
            |c: &Command| matches!(c, Command::SetBlocked { mac, .. } if *mac == device.mac);
        if let Some(change) = self.pending(is_changing) {
            let what = match change {
                _ if !is_wide => "saving",
                Command::SetBlocked { blocked: true, .. } => "blocking",
                _ => "unblocking",
            };
            c.busy(self, status, y, what);
        } else if device.blocked {
            let text = if is_wide { "× blocked" } else { "blocked" };
            c.bold(status, y, text, Ink::Bad);
        } else if device.is_me {
            let text = if is_wide { "this device" } else { "you" };
            c.bold(status, y, text, Ink::Up);
        }
    }

    fn draw_device_detail(
        &self,
        c: &mut Canvas,
        router: &RouterState,
        device: &Device,
        x: i32,
        y: i32,
    ) {
        let w = c.w - x - c.stop_x(0);
        c.bold(x, y, &clip(&device.name, w as usize), Ink::Fg);
        let mut text = String::new();
        if device.blocked {
            text.push_str("Blocked. It cannot join this Wi-Fi until you unblock it.");
        } else if device.is_me {
            text.push_str("This is the computer you are using. Blocking it would lock you out. ");
        }
        let mut row = y + 1;
        match device.down_rate.filter(|_| !device.blocked) {
            Some(down) => {
                let share = if router.down_rate > 0.0 {
                    (down / router.down_rate).min(1.0)
                } else {
                    0.0
                };
                c.meter(x, row, 40, share, None, Ink::Live);
                row += 1;
                let percent = (share * 100.0).round();
                text.push_str(&format!("Taking {percent}% of the download right now."));
            }
            None if text.is_empty() => {
                text.push_str(
                    "Connected. b blocks it. This router does not report speed per device.",
                );
            }
            None => {}
        }
        c.paragraph(x, row, w, c.bottom() + 1 - row, text.trim_end(), Ink::Dim);
    }
}
