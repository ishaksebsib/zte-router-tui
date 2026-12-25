//! Questions and notices. They sit under the line, so the line itself can show what is about to
//! break.

use super::{
    super::app::Restart,
    login::{FORM_ROWS, seconds_until},
    *,
};
use crate::contract::NetworkMode;

enum Row {
    Blank,
    Text(String, Ink),
    Buttons { yes: &'static str, accept: bool },
    Word(&'static str),
    Mode(usize, NetworkMode),
    Log(String, bool),
    LogPlace(String),
    Form(i32),
    NextTry,
    RestartPhase(usize),
    RestartTime,
}

impl App {
    /// How many lines of the log sheet fit.
    pub fn log_height(&self) -> usize {
        (self.size.1 - 15).max(1) as usize
    }

    fn sheet_rows(&self, sheet: &Sheet, w: i32) -> Vec<Row> {
        let mut rows = Vec::new();
        let mut text = |text: &str, ink: Ink| {
            let lines = text::wrap(text, w as usize);
            rows.extend(lines.into_iter().map(|line| Row::Text(line, ink)));
        };
        match sheet {
            Sheet::Confirm {
                lines, yes, accept, ..
            } => {
                lines.iter().for_each(|line| text(line, Ink::Fg));
                rows.push(Row::Blank);
                rows.push(Row::Buttons {
                    yes,
                    accept: *accept,
                });
            }
            Sheet::Word { lines, word, .. } => {
                lines.iter().for_each(|line| text(line, Ink::Fg));
                rows.push(Row::Blank);
                rows.push(Row::Word(word));
            }
            Sheet::Mode { .. } => {
                let modes = NetworkMode::ALL.into_iter().enumerate();
                rows.extend(modes.map(|(i, mode)| Row::Mode(i, mode)));
            }
            Sheet::Log { top } => {
                let lines = self.log_lines();
                let (count, height) = (lines.len(), self.log_height());
                let top = (*top).min(count.saturating_sub(height));
                let shown = lines.into_iter().skip(top).take(height);
                rows.extend(shown.map(|(line, is_heading)| Row::Log(line, is_heading)));
                if count > height {
                    let place = format!("{} of {count} lines", top + height);
                    rows.push(Row::LogPlace(place));
                }
            }
            Sheet::SignIn => {
                text(
                    "The router signs you out after a while. Sign in to carry on where you were.",
                    Ink::Fg,
                );
                rows.push(Row::Blank);
                rows.extend((0..FORM_ROWS).map(Row::Form));
            }
            Sheet::Lost { why } => {
                text(why, Ink::Fg);
                text(
                    "The values behind this are the last ones it sent.",
                    Ink::Dim,
                );
                rows.extend([Row::Blank, Row::NextTry]);
            }
            Sheet::Restart => {
                rows.extend((0..Restart::PHASES.len()).map(Row::RestartPhase));
                rows.extend([Row::Blank, Row::RestartTime]);
            }
        }
        rows
    }

    pub(super) fn draw_sheet(&self, c: &mut Canvas, sheet: &Sheet) {
        c.hits.clear();
        c.dim_rows(6, c.bottom());
        let left = c.stop_x(0);
        let x = left + 3;
        let w = match sheet {
            _ if !c.is_wide() => c.w - 2 * left,
            Sheet::Log { .. } => 78,
            _ => 72,
        };
        let top = if self.screen == Screen::Overview {
            6
        } else {
            7
        };
        let title = match sheet {
            Sheet::Confirm { title, .. } | Sheet::Word { title, .. } => title,
            Sheet::Mode { .. } => "Network mode",
            Sheet::Log { .. } => "Earlier replies, newest first",
            Sheet::SignIn => "Your session ended",
            Sheet::Lost { .. } => "Lost the router",
            Sheet::Restart => "Restarting the router",
        };
        let edge = if matches!(sheet, Sheet::Word { .. } | Sheet::Lost { .. }) {
            Ink::Bad
        } else {
            Ink::Live
        };
        let rows = self.sheet_rows(sheet, w - 6);
        let h = rows.len() as i32 + 4;
        c.fill(left, top, w, h, Ink::Raise);
        for y in top..top + h {
            c.put(left, y, "▌", edge);
        }
        c.bold(x, top + 1, &clip(title, w as usize - 6), edge);
        for (y, row) in (top + 3..).zip(&rows) {
            self.draw_sheet_row(c, sheet, row, (left, x, w), y);
        }
        if c.theme.is_flat() {
            c.put(left, top + h, &"▀".repeat(w as usize), Ink::Off);
        }
    }

    fn draw_sheet_row(
        &self,
        c: &mut Canvas,
        sheet: &Sheet,
        row: &Row,
        (left, x, w): (i32, i32, i32),
        y: i32,
    ) {
        match row {
            Row::Blank => {}
            Row::Text(text, ink) => {
                c.put(x, y, text, *ink);
            }
            Row::Buttons { yes, accept } => {
                let buttons = [
                    ("Cancel", 'n', !accept, Click::Cancel),
                    (yes, 'y', *accept, Click::Accept),
                ];
                let mut at = x;
                for (label, key, on, click) in buttons {
                    let text = format!("{}{label}  {key} ", if on { "▸ " } else { "  " });
                    let (ink, bg) = if on {
                        (Ink::OnLive, Ink::Live)
                    } else {
                        (Ink::Fg, Ink::Sel)
                    };
                    let end = c.text(at, y, &text, ink, Some(bg), true);
                    c.hit(at, y, end - at, 1, click);
                    at = end + 2;
                }
            }
            Row::Word(word) => {
                let after = c.put(x, y, "Type ", Ink::Fg);
                let after = c.bold(after, y, word, Ink::Bad);
                let after = c.put(after, y, " to go ahead", Ink::Fg);
                if let Some(field) = &self.field {
                    c.field(after + 2, y, 14, field, true, Ink::Bg);
                }
            }
            Row::Mode(index, mode) => {
                let on = matches!(sheet, Sheet::Mode { selected } if selected == index);
                if on {
                    c.fill(left + 1, y, w - 1, 1, Ink::Sel);
                }
                if self.router.as_ref().and_then(|r| r.mode) == Some(*mode) {
                    c.put(x, y, "●", Ink::Up);
                } else {
                    c.put(x, y, "○", Ink::Dim);
                }
                c.text(x + 2, y, mode.label(), Ink::Fg, None, on);
                c.put(x + 18, y, stops::mode_help(*mode), Ink::Dim);
                c.hit(left, y, w, 1, Click::Mode(*index));
            }
            Row::Log(text, is_heading) => {
                let ink = if *is_heading { Ink::Live } else { Ink::Fg };
                c.text(x, y, text, ink, None, *is_heading);
            }
            Row::LogPlace(text) => c.right(left + w - 2, y, text, Ink::Dim),
            Row::Form(row) => self.draw_form_row(c, *row, x, y, Ink::Bg),
            Row::NextTry => match self.link {
                Link::Lost { trying: true, .. } => {
                    c.spin(self, x, y);
                    c.put(x + 2, y, "Trying now", Ink::Fg);
                }
                Link::Lost { retry_at, .. } => {
                    let seconds = seconds_until(retry_at, self.now);
                    let text = format!("Trying again in {seconds} s. r tries now");
                    c.put(x, y, &text, Ink::Fg);
                }
                _ => {}
            },
            Row::RestartPhase(index) => {
                let Link::Restarting(restart) = &self.link else {
                    return;
                };
                let now = restart.phase();
                match index.cmp(&now) {
                    std::cmp::Ordering::Less => {
                        c.put(x, y, "✓", Ink::Up);
                    }
                    std::cmp::Ordering::Equal => c.spin(self, x, y),
                    std::cmp::Ordering::Greater => {
                        c.put(x, y, "·", Ink::Dim);
                    }
                }
                let ink = if *index <= now { Ink::Fg } else { Ink::Dim };
                c.text(x + 2, y, Restart::PHASES[*index], ink, None, *index == now);
            }
            Row::RestartTime => {
                if let Link::Restarting(restart) = &self.link {
                    let seconds = self.now.duration_since(restart.since).as_secs();
                    let text = format!("{seconds} s so far. No need to do anything.");
                    c.put(x, y, &text, Ink::Dim);
                }
            }
        }
    }
}
