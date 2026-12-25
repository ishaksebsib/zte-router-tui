//! A character grid with the drawing tools the screens share. Text outside the grid is dropped,
//! so no screen can panic or spill over an edge.

use ratatui::{buffer::Buffer, crossterm::event::KeyEvent, layout::Rect};

use super::{
    field::Field,
    text,
    theme::{Ink, Theme},
};

/// What a mouse click on a part of the screen does.
#[derive(Clone, Debug, PartialEq)]
pub enum Click {
    /// Select a stop on the overview, or open it when it is already selected.
    Stop(usize),
    Open(usize),
    Row(usize),
    /// A device, by MAC address.
    Device(String),
    CodeField,
    MenuOption(String),
    PasswordField,
    Remember,
    Cancel,
    Accept,
    Mode(usize),
    Command(usize),
    Key(KeyEvent),
}

pub struct Hit {
    /// Column, row, width, height.
    pub area: (i32, i32, i32, i32),
    pub click: Click,
}

#[derive(Clone, Copy)]
struct Look {
    fg: Ink,
    bg: Ink,
    bold: bool,
}

/// Which way a chart grows from its axis.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Grow {
    Up,
    Down,
}

pub struct Canvas<'a> {
    buffer: &'a mut Buffer,
    looks: Vec<Look>,
    pub theme: Theme,
    pub w: i32,
    pub h: i32,
    pub hits: Vec<Hit>,
}

impl<'a> Canvas<'a> {
    pub fn new(buffer: &'a mut Buffer, theme: Theme) -> Self {
        let Rect { width, height, .. } = buffer.area;
        buffer.reset();
        let blank = Look {
            fg: Ink::Fg,
            bg: Ink::Bg,
            bold: false,
        };
        Self {
            looks: vec![blank; usize::from(width) * usize::from(height)],
            buffer,
            theme,
            w: i32::from(width),
            h: i32::from(height),
            hits: Vec::new(),
        }
    }

    /// Turns the named inks into real colours and hands back the clickable areas.
    pub fn finish(self) -> Vec<Hit> {
        for (cell, look) in self.buffer.content.iter_mut().zip(&self.looks) {
            cell.set_style(self.theme.style(look.fg, look.bg, look.bold));
        }
        self.hits
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        ((0..self.w).contains(&x) && (0..self.h).contains(&y)).then(|| (y * self.w + x) as usize)
    }

    fn set(&mut self, x: i32, y: i32, symbol: &str, fg: Ink, bg: Option<Ink>, bold: bool) {
        if let Some(i) = self.index(x, y) {
            self.buffer.content[i].set_symbol(symbol);
            let look = &mut self.looks[i];
            look.fg = fg;
            look.bg = bg.unwrap_or(look.bg);
            look.bold = bold;
        }
    }

    /// Writes text and returns the column after it. `bg: None` keeps the background.
    pub fn text(
        &mut self,
        mut x: i32,
        y: i32,
        text: &str,
        fg: Ink,
        bg: Option<Ink>,
        bold: bool,
    ) -> i32 {
        // Writing over the second half of a wide character would leave the first half behind.
        if let Some(i) = self.index(x - 1, y)
            && text::grapheme_width(self.buffer.content[i].symbol()) > 1
        {
            self.buffer.content[i].set_symbol(" ");
        }
        for grapheme in text::graphemes(text) {
            let cells = text::grapheme_width(grapheme) as i32;
            if cells == 0 {
                continue;
            }
            let fits = x >= 0 && x + cells <= self.w;
            self.set(x, y, if fits { grapheme } else { " " }, fg, bg, bold);
            for extra in 1..cells {
                self.set(x + extra, y, " ", fg, bg, bold);
            }
            x += cells;
        }
        x
    }

    pub fn put(&mut self, x: i32, y: i32, text: &str, fg: Ink) -> i32 {
        self.text(x, y, text, fg, None, false)
    }

    pub fn bold(&mut self, x: i32, y: i32, text: &str, fg: Ink) -> i32 {
        self.text(x, y, text, fg, None, true)
    }

    /// Writes text that ends just before column `right`.
    pub fn right(&mut self, right: i32, y: i32, text: &str, fg: Ink) {
        self.put(right - text::width(text) as i32, y, text, fg);
    }

    pub fn right_bold(&mut self, right: i32, y: i32, text: &str, fg: Ink) {
        self.bold(right - text::width(text) as i32, y, text, fg);
    }

    pub fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, bg: Ink) {
        for row in y..y + h {
            for column in x..x + w {
                self.set(column, row, " ", Ink::Fg, Some(bg), false);
            }
        }
    }

    pub fn is_blank(&self, x: i32, y: i32) -> bool {
        self.index(x, y)
            .is_none_or(|i| self.buffer.content[i].symbol() == " ")
    }

    pub fn recolor(&mut self, x: i32, y: i32, w: i32, fg: Ink) {
        for column in x..x + w {
            if let Some(i) = self.index(column, y) {
                self.looks[i].fg = fg;
            }
        }
    }

    /// Greys out rows `first` to `last`, so a sheet stands out.
    pub fn dim_rows(&mut self, first: i32, last: i32) {
        for row in first..=last {
            for column in 0..self.w {
                if let Some(i) = self.index(column, row) {
                    self.looks[i] = Look {
                        fg: Ink::Off,
                        bg: Ink::Bg,
                        bold: false,
                    };
                }
            }
        }
    }

    pub fn hit(&mut self, x: i32, y: i32, w: i32, h: i32, click: Click) {
        self.hits.push(Hit {
            area: (x, y, w, h),
            click,
        });
    }

    pub fn field(&mut self, x: i32, y: i32, w: i32, field: &Field, active: bool, bg: Ink) {
        let (mut x, mut w, mut bg) = (x, w, bg);
        if self.theme.is_flat() {
            bg = Ink::Bg;
            self.fill(x, y, w, 1, bg);
            self.put(x, y, "[", Ink::Dim);
            self.put(x + w - 1, y, "]", Ink::Dim);
            x += 1;
            w -= 2;
        }
        self.fill(x, y, w, 1, bg);
        let view = field.view(w - 2);
        self.text(x + 1, y, &view.text, Ink::Fg, Some(bg), active);
        if active {
            self.text(
                x + 1 + view.cursor,
                y,
                &view.under_cursor,
                Ink::OnLive,
                Some(Ink::Live),
                true,
            );
        }
    }

    /// Large digits and letters, two pixels per cell.
    pub fn big(&mut self, mut x: i32, y: i32, text: &str, fg: Ink) {
        for c in text.chars() {
            let pattern = big_glyph(c).as_bytes();
            let w = pattern.len() / 5;
            for row in 0..3 {
                for column in 0..w {
                    let dot = |line: usize| pattern.get(line * w + column) == Some(&b'1');
                    let symbol = match (dot(row * 2), dot(row * 2 + 1)) {
                        (true, true) => "█",
                        (true, false) => "▀",
                        (false, true) => "▄",
                        (false, false) => continue,
                    };
                    self.put(x + column as i32, y + row as i32, symbol, fg);
                }
            }
            x += w as i32 + 1;
        }
    }

    /// A horizontal gauge from 0 to 1, with an optional mark on it.
    pub fn meter(&mut self, x: i32, y: i32, w: i32, value: f64, mark: Option<f64>, fg: Ink) {
        let filled = (f64::from(w) * value.clamp(0.0, 1.0)).round() as i32;
        let mark = mark.map(|m| ((f64::from(w) * m).round() as i32).min(w - 1));
        for i in 0..w {
            let on = i < filled;
            let (symbol, ink) = match (Some(i) == mark, on) {
                (true, true) => ("╂", Ink::Warn),
                (true, false) => ("┼", Ink::Warn),
                (false, true) => ("━", fg),
                (false, false) => ("─", Ink::Off),
            };
            self.put(x + i, y, symbol, ink);
        }
    }

    /// A braille area chart, two samples per cell, newest at the right. `NaN` means no reading and
    /// stays empty. `inks` colours the edge and the body.
    pub fn area(
        &mut self,
        (x, y, w, h): (i32, i32, i32, i32),
        data: &[f64],
        max: f64,
        grow: Grow,
        inks: (Ink, Ink),
    ) {
        const DOTS: [[u32; 2]; 4] = [[1, 8], [2, 16], [4, 32], [64, 128]];
        let wanted = (w.max(0) * 2) as usize;
        let data = &data[data.len().saturating_sub(wanted)..];
        let missing = wanted - data.len();
        let level = |i: i32| {
            let value = (i as usize)
                .checked_sub(missing)
                .and_then(|i| data.get(i))
                .copied()
                .unwrap_or(0.0);
            // A NaN becomes 0 in this cast.
            (value / max * f64::from(h * 4)).round() as i32
        };
        for column in 0..w {
            let levels = [level(column * 2), level(column * 2 + 1)];
            for row in 0..h {
                let base = match grow {
                    Grow::Up => (h - 1 - row) * 4,
                    Grow::Down => row * 4,
                };
                let mut mask = 0;
                for (side, level) in levels.into_iter().enumerate() {
                    for dot in (0..4).filter(|dot| base + (*dot as i32) < level) {
                        mask |= DOTS[if grow == Grow::Up { 3 - dot } else { dot }][side];
                    }
                }
                if mask == 0 {
                    continue;
                }
                let top = levels.iter().any(|v| (base + 1..=base + 4).contains(v));
                if let Some(symbol) = char::from_u32(0x2800 + mask) {
                    let ink = if top { inks.0 } else { inks.1 };
                    self.put(x + column, y + row, symbol.encode_utf8(&mut [0; 4]), ink);
                }
            }
        }
    }
}

/// Five rows of dots, top to bottom.
fn big_glyph(c: char) -> &'static str {
    match c {
        '0' | 'O' => "111101101101111",
        '1' => "110010010010111",
        '2' => "111001111100111",
        '3' => "111001111001111",
        '4' => "101101111001001",
        '5' => "111100111001111",
        '6' => "111100111101111",
        '7' => "111001001001001",
        '8' => "111101111101111",
        '9' => "111101111001111",
        '.' => "00001",
        'L' => "100100100100111",
        'N' => "10011101101110011001",
        'G' => "111100101101111",
        'W' => "1000110001101011101110001",
        'I' => "11111",
        'R' => "110101110101101",
        'E' => "111100110100111",
        _ => "",
    }
}
