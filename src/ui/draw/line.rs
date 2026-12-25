//! The line from the carrier to the devices, with traffic running along it.

use super::super::{
    app::{App, Link, Sheet},
    canvas::Canvas,
    text::megabits,
    theme::Ink,
    ussd::Phase,
};
use crate::contract::{Command, MobileData};

/// A stretch of the line between two stops.
#[derive(Clone, Copy, PartialEq)]
enum Stretch {
    /// Codes travel here, not data.
    Code,
    Dark,
    Idle,
    Live,
    Cut(&'static str),
}

impl App {
    fn stretch(&self, i: usize) -> Stretch {
        if i == 0 {
            return Stretch::Code;
        }
        match self.link {
            Link::Up => {}
            Link::Lost { .. } if i == 3 => return Stretch::Cut("no contact"),
            _ => return Stretch::Dark,
        }
        let Some(router) = &self.router else {
            return Stretch::Dark;
        };
        if self.reveal() < [0, 3, 1, 2][i] {
            return Stretch::Dark;
        }
        let is_pending = |is_it: fn(&Command) -> bool| self.pending(is_it).is_some();
        match i {
            1 if is_pending(|c| matches!(c, Command::SetNetworkMode(_))) => {
                Stretch::Cut("switching")
            }
            1 if router.mobile_data == MobileData::Connecting
                || is_pending(|c| *c == Command::SetMobileData(true)) =>
            {
                Stretch::Cut("connecting")
            }
            1 if router.mobile_data == MobileData::Off => Stretch::Cut("data off"),
            1 if !router.has_service => Stretch::Cut("no service"),
            2 if !router.wifi_on => Stretch::Cut("Wi-Fi off"),
            3 if !router.wifi_on => Stretch::Dark,
            3 if self.connected().is_empty() => Stretch::Idle,
            _ => Stretch::Live,
        }
    }

    pub(super) fn draw_line(&self, c: &mut Canvas, y: i32) {
        let stops: [i32; 5] = std::array::from_fn(|i| c.stop_x(i));
        let stretches: [Stretch; 4] = std::array::from_fn(|i| self.stretch(i));
        for (i, stretch) in stretches.iter().enumerate() {
            let (symbol, ink) = match stretch {
                Stretch::Code => ("╌", Ink::Off),
                Stretch::Dark => ("─", Ink::Off),
                _ => ("━", Ink::Wire),
            };
            for x in stops[i] + 1..stops[i + 1] {
                c.put(x, y, symbol, ink);
            }
        }

        if self.options.motion {
            if let Some(router) = self.router.as_ref().filter(|_| self.link == Link::Up) {
                let is_live = |x: i32| {
                    (1..4)
                        .any(|i| stretches[i] == Stretch::Live && stops[i] < x && x < stops[i + 1])
                };
                let up = Beam {
                    rate: router.up_rate,
                    to_right: false,
                    speed: 1,
                    inks: &[Ink::Up, Ink::Up, Ink::Up, Ink::Up, Ink::UpDim, Ink::UpDim],
                };
                let down = Beam {
                    rate: router.down_rate,
                    to_right: true,
                    speed: 2,
                    inks: &[
                        Ink::Hot,
                        Ink::Hot,
                        Ink::Hot,
                        Ink::Live,
                        Ink::Live,
                        Ink::Live,
                        Ink::Live,
                        Ink::Live,
                        Ink::LiveDim,
                        Ink::LiveDim,
                    ],
                };
                up.draw(c, self.frame, (stops[1], stops[4]), y, is_live);
                down.draw(c, self.frame, (stops[1], stops[4]), y, is_live);
            }
        } else {
            for i in (1..4).filter(|i| stretches[*i] == Stretch::Live) {
                let middle = (stops[i] + stops[i + 1]) / 2;
                c.bold(middle - 1, y, "▸", Ink::Live);
                c.bold(middle + 2, y, "◂", Ink::Up);
            }
        }

        if self.ussd.phase == Phase::Waiting {
            let start = stops[0] + 1;
            let length = stops[1] - start;
            for pulse in 0..2 {
                let head = if self.options.motion {
                    (self.frame % 1_000_000) as i32 + pulse * ((length + 1) / 2)
                } else {
                    pulse * 8 + 4
                } % (length + 4);
                for tail in 0..4 {
                    let x = start + head - tail;
                    if (start..stops[1]).contains(&x) {
                        let (symbol, ink) = if tail == 0 {
                            ("▸", Ink::Hot)
                        } else {
                            ("╌", Ink::Live)
                        };
                        c.bold(x, y, symbol, ink);
                    }
                }
            }
        }

        for (i, stretch) in stretches.iter().enumerate() {
            if let Stretch::Cut(label) = stretch {
                draw_cut(c, (stops[i], stops[i + 1]), y, Ink::Bad, label, true);
            }
        }
        // An open question shows on the line what it is about to break.
        if let Some(Sheet::Confirm { cuts, .. } | Sheet::Word { cuts, .. }) = &self.sheet {
            let is_shown = !self.options.motion || !(self.frame / 4).is_multiple_of(4);
            for &i in cuts.iter() {
                if !matches!(stretches[i], Stretch::Cut(_)) {
                    let ends = (stops[i], stops[i + 1]);
                    draw_cut(c, ends, y, Ink::Warn, "cuts here", is_shown);
                }
            }
        }

        for (i, x) in stops.into_iter().enumerate() {
            let is_known =
                i == 0 || self.link == Link::Up || matches!(self.link, Link::Lost { .. }) && i == 4;
            let ink = match (i == self.stop, is_known) {
                (true, _) => Ink::Live,
                (_, true) => Ink::Wire,
                _ => Ink::Off,
            };
            c.bold(x, y, if is_known { "◆" } else { "◇" }, ink);
        }
    }
}

/// Traffic in one direction. More traffic sends beams closer together.
struct Beam {
    /// Bytes per second.
    rate: f64,
    to_right: bool,
    speed: u64,
    /// From the head to the end of the tail.
    inks: &'static [Ink],
}

impl Beam {
    fn draw(
        &self,
        c: &mut Canvas,
        frame: u64,
        (start, end): (i32, i32),
        y: i32,
        is_live: impl Fn(i32) -> bool,
    ) {
        let rate = megabits(self.rate);
        if rate < 0.02 {
            return;
        }
        let span = end - start;
        let length = self.inks.len() as i32;
        let gap = ((64.0 - 12.0 * (1.0 + rate * 2.0).log2()).round() as i32).max(16);
        let mut head = (frame * self.speed % gap as u64) as i32;
        while head < span + length {
            for (tail, ink) in (0..length).zip(self.inks).rev() {
                let at = head - tail;
                let x = if self.to_right { start + at } else { end - at };
                if !(0..span).contains(&at) || !is_live(x) {
                    continue;
                }
                let symbol = match (tail, self.to_right) {
                    (0, true) => "▸",
                    (0, false) => "◂",
                    _ => "━",
                };
                c.text(x, y, symbol, *ink, None, tail == 0);
            }
            head += gap;
        }
    }
}

pub(super) fn draw_cut(
    c: &mut Canvas,
    (start, end): (i32, i32),
    y: i32,
    ink: Ink,
    label: &str,
    is_shown: bool,
) {
    let middle = (start + end) / 2;
    c.put(middle - 2, y, "╸   ╺", Ink::Wire);
    if is_shown {
        c.bold(middle, y, "×", ink);
    } else {
        c.put(middle, y, "━", Ink::Wire);
    }
    c.put(middle - label.len() as i32 / 2, y + 1, label, ink);
}
