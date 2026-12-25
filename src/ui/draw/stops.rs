//! The Carrier, Router and Wi-Fi stops, and the path that leads to the selected row.

use super::{
    super::{
        app::{BATTERY_KEEP, BATTERY_STEP, sort_by_speed},
        canvas::Grow,
        field::Field,
    },
    overview::{draw_axis_ends, draw_month},
    *,
};
use crate::contract::{Command, NetworkMode};

/// Column of a row's value, counted from its label.
const VALUE: i32 = 20;

pub(super) fn draw_switch(c: &mut Canvas, x: i32, y: i32, on: bool) {
    let (switch, ink) = if on {
        ("●━━●", Ink::Up)
    } else {
        ("●╱ ●", Ink::Dim)
    };
    c.bold(x, y, switch, ink);
    let (word, ink) = if on {
        ("on", Ink::Fg)
    } else {
        ("off", Ink::Dim)
    };
    c.bold(x + 5, y, word, ink);
}

fn mode_note(mode: Option<NetworkMode>) -> &'static str {
    match mode {
        Some(mode) => mode_help(mode),
        None => "The router is in a mode that Longwire does not offer",
    }
}

pub(super) fn mode_help(mode: NetworkMode) -> &'static str {
    match mode {
        NetworkMode::Auto => "Uses the best signal it can find",
        NetworkMode::Nsa5g => "5G that leans on a 4G anchor",
        NetworkMode::Sa5g => "5G on its own. No 5G here means no internet",
        NetworkMode::Lte3g => "Skips 5G, which can save battery",
        NetworkMode::LteOnly => "No fallback to 3G",
    }
}

impl App {
    pub(super) fn draw_stop(&self, c: &mut Canvas) {
        let router = self.router.as_ref().filter(|_| self.reveal() >= 5);
        let Some(router) = router else {
            c.put(c.stop_x(0) + 3, 8, "Reading from the router", Ink::Dim);
            return;
        };
        match self.stop {
            0 => self.draw_codes(c),
            1 => self.draw_carrier(c, router),
            2 => self.draw_router(c, router),
            3 => self.draw_wifi(c, router),
            _ => self.draw_devices(c, router),
        }
    }

    fn content_w(&self, c: &Canvas) -> i32 {
        if c.is_wide() {
            62
        } else {
            c.w - 2 * c.stop_x(0) - 2
        }
    }

    /// The rows that can be changed, the path to the selected one, and what it means.
    fn draw_items(&self, c: &mut Canvas, router: &RouterState, rows: &[i32]) {
        let left = c.stop_x(0);
        let (x, w) = (left + 3, self.content_w(c));
        for (i, (item, &y)) in items(self.stop).iter().zip(rows).enumerate() {
            let on = i == self.row();
            if on {
                c.fill(left + 2, y, w, 1, Ink::Sel);
            }
            c.text(x, y, item_label(*item), Ink::Fg, None, on);
            self.draw_value(c, router, *item, x + VALUE, y);
            c.hit(left, y, w + 2, 1, Click::Row(i));
        }
        if let Some(item) = items(self.stop).get(self.row()) {
            self.draw_note(c, item_label(*item), &self.note(router, *item));
        }
        self.draw_path(c, rows, Some(self.row()));
    }

    /// Beside the rows when there is room, otherwise at the bottom.
    fn draw_note(&self, c: &mut Canvas, title: &str, note: &str) {
        if c.is_wide() {
            let x = c.stop_x(3);
            c.bold(x, 9, title, Ink::Fg);
            c.paragraph(x, 11, c.w - x - 4, 8, note, Ink::Dim);
        } else {
            let x = c.stop_x(0) + 3;
            let w = c.w - 2 * x + 3;
            c.paragraph(x, c.bottom() - 3, w, 4, note, Ink::Dim);
        }
    }

    fn field_for(&self, id: FieldId) -> Option<&Field> {
        self.field.as_ref().filter(|f| f.id == id)
    }

    /// What is happening to a setting that the router has not confirmed yet.
    fn progress(&self, item: Item) -> Option<&'static str> {
        let command = self.pending(|c| {
            matches!(
                (item, c),
                (Item::Data, Command::SetMobileData(_))
                    | (Item::Mode, Command::SetNetworkMode(_))
                    | (Item::Limit, Command::SetDataLimit(_))
                    | (Item::Warn, Command::SetDataWarning(_))
                    | (Item::Protect, Command::SetBatteryProtection(_))
                    | (Item::SavePassword, Command::SavePassword(_))
                    | (Item::Wifi, Command::SetWifi(_))
                    | (Item::WifiName, Command::SetWifiName(_))
                    | (Item::WifiPassword, Command::SetWifiPassword(_))
            )
        })?;
        Some(match command {
            Command::SetMobileData(true) => "connecting",
            Command::SetNetworkMode(_) => "switching",
            Command::SetBatteryProtection(true) | Command::SetWifi(true) => "turning on",
            Command::SetMobileData(false)
            | Command::SetBatteryProtection(false)
            | Command::SetWifi(false) => "turning off",
            Command::SavePassword(false) => "removing",
            Command::SetWifiName(_) => "renaming",
            Command::SetWifiPassword(_) => "changing",
            _ => "saving",
        })
    }

    fn draw_value(&self, c: &mut Canvas, router: &RouterState, item: Item, x: i32, y: i32) {
        let progress = self.progress(item);
        let room = (c.stop_x(0) + self.content_w(c) - x) as usize;
        let switch = |c: &mut Canvas, on: bool, note: &str| {
            draw_switch(c, x, y, on);
            match progress {
                Some(what) => c.busy(self, x + 10, y, what),
                None => {
                    c.put(x + 10, y, note, Ink::Dim);
                }
            }
        };
        let field = |id| self.field_for(id);
        let after = match item {
            Item::Data => return switch(c, router.mobile_data != MobileData::Off, ""),
            Item::Wifi => return switch(c, router.wifi_on, ""),
            Item::SavePassword => {
                let note = if self.password_saved {
                    "in the system keychain"
                } else {
                    "asks each time"
                };
                return switch(c, self.password_saved, note);
            }
            Item::Protect => match router.battery_protection {
                Some(true) => return switch(c, true, "stops charging at about 80%"),
                Some(false) => return switch(c, false, "charges to 100%"),
                None => c.put(x, y, "unknown", Ink::Dim),
            },
            Item::Restart => c.put(x, y, "takes a minute or two", Ink::Dim),
            Item::SignOut => c.put(x, y, "back to the password screen", Ink::Dim),
            Item::Mode => match router.mode {
                Some(mode) => c.put(x, y, mode.label(), Ink::Fg),
                None => c.put(x, y, "unknown", Ink::Dim),
            },
            Item::Limit => {
                if let Some(field) = field(FieldId::Limit) {
                    c.field(x - 1, y, 10, field, true, Ink::Bg);
                    c.put(x + 10, y, "GB, 0 for no limit", Ink::Dim);
                    return;
                }
                match router.limit_gb {
                    Some(gb) => c.put(x, y, &format!("{} GB", text::limit(gb)), Ink::Fg),
                    None => c.put(x, y, "off", Ink::Dim),
                }
            }
            Item::Warn => {
                if let Some(field) = field(FieldId::Warn) {
                    return c.field(x - 1, y, 8, field, true, Ink::Bg);
                }
                let percent = router.warn_percent;
                match router.limit_gb {
                    Some(gb) => {
                        let at = gb * f64::from(percent) / 100.0;
                        let text = format!("{percent}%, which is {at:.0} GB");
                        c.put(x, y, &text, Ink::Fg)
                    }
                    None => c.put(x, y, "needs a monthly limit", Ink::Dim),
                }
            }
            Item::WifiName => {
                if let Some(field) = field(FieldId::WifiName) {
                    return c.field(x - 1, y, 36, field, true, Ink::Bg);
                }
                c.put(x, y, &clip(wifi_name(router), room.min(34)), Ink::Fg)
            }
            Item::WifiPassword => {
                if let Some(field) = field(FieldId::WifiPassword) {
                    return c.field(x - 1, y, 36, field, true, Ink::Bg);
                }
                match router.wifi_password.as_deref() {
                    None => c.put(x, y, "unknown", Ink::Dim),
                    Some("") => c.put(x, y, "none, anyone can join", Ink::Warn),
                    Some(password) => {
                        let (shown, hint) = if self.show_wifi_password {
                            (clip(password, 28), "v hides")
                        } else {
                            ("•".repeat(12), "v shows")
                        };
                        let after = c.put(x, y, &shown, Ink::Fg);
                        if progress.is_none() {
                            c.put(after + 2, y, hint, Ink::Dim);
                        }
                        after
                    }
                }
            }
        };
        if let Some(what) = progress {
            c.busy(self, after + 2, y, what);
        }
    }

    fn note(&self, router: &RouterState, item: Item) -> String {
        match item {
            Item::Data if router.mobile_data == MobileData::Off => {
                "It is off, so no device has internet. Turning it on takes a few seconds.".into()
            }
            Item::Data => "Turning it off cuts the internet for every device. Wi-Fi stays up, so \
                 you can turn it back on from here."
                .into(),
            Item::Mode => format!(
                "{}. Changing it drops the internet for up to half a minute.",
                mode_note(router.mode)
            ),
            Item::Limit => format!(
                "Downloads and uploads both count. So far {:.1} GB down and {:.1} GB up. 0 turns \
                 the limit off.",
                text::gigabytes(router.month_down),
                text::gigabytes(router.month_up)
            ),
            Item::Warn if router.limit_gb.is_none() => {
                "The warning is a share of the monthly limit, so it works once a limit is set."
                    .into()
            }
            Item::Warn => "The usage line turns to a warning at this point. The mark on the line \
                 shows where it is."
                .into(),
            Item::Protect => "Holding at about 80% wears the battery less. Useful when the router \
                 stays plugged in."
                .into(),
            Item::Restart => "Everything goes offline for a minute or two. Longwire waits and \
                 reconnects."
                .into(),
            Item::SavePassword => "Keeps the router password in your system keychain, so Longwire \
                 can sign you back in by itself."
                .into(),
            Item::SignOut => "Ends the session. The router keeps running.".into(),
            Item::Wifi if router.wifi_on => "Turning it off disconnects this computer too, and \
                 you could not turn it back on from here."
                .into(),
            Item::Wifi => "Turn it on and known devices rejoin by themselves.".into(),
            Item::WifiName => "What people see when they pick a network. Changing it disconnects \
                 every device until it joins the new name."
                .into(),
            Item::WifiPassword => "At least 8 characters. Changing it disconnects every device \
                 until it has the new one."
                .into(),
        }
    }

    fn draw_carrier(&self, c: &mut Canvas, router: &RouterState) {
        let left = c.stop_x(0);
        let (x, big) = (left + 3, c.is_big());
        c.bold(x, 7, &clip(operator(router), VALUE as usize - 2), Ink::Fg);
        let (status, ink) = match router.mobile_data {
            _ if router.sim_problem.is_some() => {
                (router.sim_problem.unwrap_or_default().to_owned(), Ink::Bad)
            }
            _ if !router.has_service => ("no service".into(), Ink::Bad),
            MobileData::Off => ("data off".into(), Ink::Fg),
            MobileData::Connecting => ("connecting".into(), Ink::Fg),
            MobileData::On => {
                let mut text = "connected".to_owned();
                if !router.network.is_empty() {
                    text = format!("connected on {}", router.network);
                }
                let detail = &router.network_detail;
                if !detail.is_empty() && *detail != router.network {
                    text = format!("{text} ({detail})");
                }
                (text, Ink::Fg)
            }
        };
        c.put(x + VALUE, 7, &clip(&status, 27), ink);
        if router.has_service {
            let signal = match router.signal_dbm {
                Some(dbm) => format!("{dbm} dBm, {} of 5", router.bars),
                None => format!("{} of 5 bars", router.bars),
            };
            c.put(x + 48, 7, &signal, Ink::Dim);
        }
        let month_y = if big { 13 } else { 12 };
        draw_month(c, router, x, month_y, self.content_w(c) - 2, VALUE);
        let rows = if big {
            [9, 11, 15, 17]
        } else {
            [9, 10, 13, 14]
        };
        self.draw_items(c, router, &rows);
        if big {
            c.bold(x, 20, "Traffic", Ink::Fg);
            self.draw_traffic(c, x, 21, c.w - 2 * left - 3, c.bottom() - 20);
        }
    }

    fn draw_router(&self, c: &mut Canvas, router: &RouterState) {
        let x = c.stop_x(0) + 3;
        let big = c.is_big();
        let model = match router.model.as_str() {
            "" => "Router",
            model => model,
        };
        c.bold(x, 7, &clip(model, VALUE as usize - 2), Ink::Fg);
        let mut session = format!("online for {}", text::duration(router.session_secs));
        if let Some(bytes) = router.session_bytes {
            let used = text::gigabytes(bytes);
            session.push_str(&format!(", {used:.1} GB used this session"));
        }
        c.put(x + VALUE, 7, &session, Ink::Fg);

        let right = x + self.content_w(c) - 2;
        let (ink, sign) = if is_low(router) {
            (Ink::Bad, "! ")
        } else {
            (Ink::Fg, "")
        };
        c.put(x, 9, "Battery", ink);
        if let Some(level) = router.battery {
            let state = match router.charge {
                Charge::Unknown => "",
                Charge::OnBattery => " on battery",
                Charge::Charging if is_holding(router) => " holding at 80%",
                Charge::Charging => " charging",
                Charge::Full => " full",
            };
            let text = format!("{sign}{level}%{state}");
            let w = self.content_w(c) - 16 - text.len() as i32;
            let mark = (router.battery_protection == Some(true)).then_some(0.8);
            let color = if is_low(router) { Ink::Bad } else { Ink::Up };
            c.meter(x + 12, 9, w, f64::from(level) / 100.0, mark, color);
            c.right_bold(right, 9, &text, ink);
        } else {
            c.put(x + VALUE, 9, "unknown", Ink::Dim);
        }
        if let Some(warning) = router.battery_warning {
            c.put(x + 12, 10, &format!("! {}", clip(warning, 48)), Ink::Bad);
        }
        let rows = if big {
            [11, 13, 15, 17]
        } else {
            [11, 12, 13, 14]
        };
        self.draw_items(c, router, &rows);
        if big && router.battery.is_some() {
            self.draw_battery_history(c, x);
        }
    }

    /// The router keeps no battery history, so this grows for as long as Longwire is open.
    fn draw_battery_history(&self, c: &mut Canvas, x: i32) {
        const SHORTEST: usize = 600 / BATTERY_STEP as usize;
        let known = self.battery.len();
        let full = known >= BATTERY_KEEP;
        let title = if full {
            "Charge over the last 3 hours"
        } else {
            "Charge since Longwire opened"
        };
        c.bold(x, 20, title, Ink::Fg);
        if known * (BATTERY_STEP as usize) < 60 {
            let text = "Fills in while Longwire stays open.";
            c.put(x + 32, 20, text, Ink::Dim);
        }
        let span = known.clamp(SHORTEST, BATTERY_KEEP);
        let w = c.w - 2 * c.stop_x(0) - 7;
        let h = c.bottom() - 22;
        let samples = self.battery.resampled(span, w as usize * 2);
        let area = (x + 4, 21, w, h);
        c.area(area, &samples, 100.0, Grow::Up, (Ink::Up, Ink::UpDim));
        c.put(x + 4, 21 + h, &"─".repeat(w as usize), Ink::Off);
        c.right(x + 3, 21, "100", Ink::Dim);
        c.right(x + 3, 21 + h, "0", Ink::Dim);
        draw_axis_ends(c, x + 4, 21 + h, w, span as u64 * BATTERY_STEP);
    }

    fn draw_wifi(&self, c: &mut Canvas, router: &RouterState) {
        let x = c.stop_x(0) + 3;
        let mut devices = self.connected();
        if router.wifi_on {
            c.bold(x, 7, "Broadcasting", Ink::Fg);
            let text = format!("{} connected", text::count(devices.len(), "device"));
            c.put(x + VALUE, 7, &text, Ink::Fg);
        } else {
            c.bold(x, 7, "Not broadcasting", Ink::Bad);
            let text = "nothing can connect over Wi-Fi";
            c.put(x + VALUE, 7, text, Ink::Fg);
        }
        self.draw_items(c, router, &[9, 11, 13]);
        if !c.is_big() {
            return;
        }
        let has_speeds = self.has_speeds();
        let title = if has_speeds {
            "Who is using it now"
        } else {
            "Who is connected now"
        };
        c.bold(x, 17, title, Ink::Fg);
        if devices.is_empty() {
            let text = if router.wifi_on {
                "Nobody yet."
            } else {
                "Nobody. Wi-Fi is off."
            };
            c.put(x, 19, text, Ink::Dim);
            return;
        }
        sort_by_speed(&mut devices);
        let end = c.w - c.stop_x(0);
        let rate_of = |d: &crate::contract::Device| d.down_rate.unwrap_or(0.0);
        let fastest = devices.iter().map(|d| rate_of(d)).fold(12_500.0, f64::max);
        for (y, device) in (19..=c.bottom()).step_by(2).zip(&devices) {
            let you = if device.is_me { " (you)" } else { "" };
            let name = clip(&device.name, 21 - you.len());
            let after = c.put(x, y, &name, Ink::Fg);
            c.put(after, y, you, Ink::Fg);
            if has_speeds {
                let full = f64::from(end - x - 39);
                let w = (full * rate_of(device) / fastest).round() as usize;
                let bar = if w == 0 {
                    "╺".to_owned()
                } else {
                    "━".repeat(w)
                };
                c.put(x + 23, y, &bar, Ink::Live);
                c.right(end, y, &format!("{} Mbps", rate(rate_of(device))), Ink::Dim);
            } else {
                c.put(x + 23, y, &device.ip, Ink::Dim);
                c.put(x + 42, y, &device.mac, Ink::Dim);
            }
        }
    }

    /// The live path: from the stop down to the list and into the selected row.
    pub(super) fn draw_path(&self, c: &mut Canvas, rows: &[i32], selected: Option<usize>) {
        let (stop, spine) = (c.stop_x(self.stop), c.stop_x(0));
        let Some(&last) = rows.last() else {
            return;
        };
        for y in 7..=last {
            let is_row = rows.contains(&y);
            let symbol = match (is_row, y == last) {
                (false, _) => "│",
                (true, true) => "└",
                (true, false) => "├",
            };
            c.put(spine, y, symbol, Ink::Off);
            if is_row {
                c.put(spine + 1, y, "─", Ink::Off);
            }
        }
        let Some(&target) = selected.and_then(|i| rows.get(i)) else {
            return;
        };

        let mut cells = vec![(stop, 5, "┃")];
        if stop == spine {
            cells.push((stop, 6, "┃"));
        } else {
            cells.push((stop, 6, "┛"));
            cells.extend((spine + 1..stop).rev().map(|x| (x, 6, "━")));
            cells.push((spine, 6, "┏"));
        }
        cells.extend((7..target).map(|y| {
            let symbol = if rows.contains(&y) { "┠" } else { "┃" };
            (spine, y, symbol)
        }));
        cells.push((spine, target, if target == last { "┗" } else { "┡" }));
        cells.push((spine + 1, target, "━"));

        // While a pulse runs, cells beyond its head are still dark.
        let head = self.pulse.filter(|_| self.options.motion).map(|pulse| {
            let from = pulse
                .rows
                .and_then(|(old, new)| rows.get(old.min(new)))
                .and_then(|y| {
                    cells
                        .iter()
                        .position(|cell| (cell.0, cell.1) == (spine, *y))
                })
                .unwrap_or(0);
            let speed = (cells.len() - from).div_ceil(7).max(1);
            let age = self.frame.saturating_sub(pulse.start) as usize;
            from + (age + 1) * speed
        });
        for (i, (x, y, symbol)) in cells.into_iter().enumerate() {
            let ink = match head {
                Some(head) if i > head => continue,
                Some(head) if head - i < 8 => Ink::Hot,
                _ => Ink::Live,
            };
            // The label of a cut can sit right under the stop.
            if y != 5 || c.is_blank(x, y) {
                c.put(x, y, symbol, ink);
            }
        }
    }
}

fn item_label(item: Item) -> &'static str {
    match item {
        Item::Data => "Mobile data",
        Item::Mode => "Network mode",
        Item::Limit => "Monthly limit",
        Item::Warn => "Warn me at",
        Item::Protect => "Battery protection",
        Item::Restart => "Restart router",
        Item::SavePassword => "Saved password",
        Item::SignOut => "Sign out",
        Item::Wifi => "Wi-Fi",
        Item::WifiName => "Name",
        Item::WifiPassword => "Password",
    }
}
