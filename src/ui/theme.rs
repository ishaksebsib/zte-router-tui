use ratatui::style::{Color, Modifier, Style};

/// What a colour means. Screens only ever name these, never a real colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    Bg,
    Raise,
    Sel,
    Fg,
    Dim,
    Off,
    Wire,
    Live,
    Hot,
    LiveDim,
    Up,
    UpDim,
    Warn,
    Bad,
    /// Text on top of `Live`.
    OnLive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Dark,
    Light,
    Sixteen,
    /// No colours at all, for `NO_COLOR`. Selection is shown in reverse.
    Mono,
}

const fn rgb(hex: u32) -> Color {
    Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

impl Theme {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            "16" => Some(Self::Sixteen),
            _ => None,
        }
    }

    /// Without background shades, text boxes and sheets need drawn edges.
    pub fn is_flat(self) -> bool {
        matches!(self, Self::Sixteen | Self::Mono)
    }

    fn color(self, ink: Ink) -> Color {
        match self {
            Self::Dark => rgb(match ink {
                Ink::Bg | Ink::OnLive => 0x13201e,
                Ink::Raise => 0x1f312d,
                Ink::Sel => 0x2c443e,
                Ink::Fg => 0xe6ebde,
                Ink::Dim => 0x9bb0a7,
                Ink::Off => 0x637a72,
                Ink::Wire => 0xa56c4b,
                Ink::Live => 0xf29c60,
                Ink::Hot => 0xffe3c9,
                Ink::LiveDim => 0xa9623a,
                Ink::Up => 0x72d6bd,
                Ink::UpDim => 0x3f9382,
                Ink::Warn => 0xf0c95e,
                Ink::Bad => 0xff8b7b,
            }),
            Self::Light => rgb(match ink {
                Ink::Bg | Ink::OnLive => 0xf1f2e8,
                Ink::Raise => 0xe2e6d7,
                Ink::Sel => 0xd0d9c6,
                Ink::Fg => 0x1b2926,
                Ink::Dim => 0x4a5e57,
                Ink::Off => 0x7a8c84,
                Ink::Wire => 0xad6b42,
                Ink::Live => 0x983f0d,
                Ink::Hot => 0x541f02,
                Ink::LiveDim => 0xcb8558,
                Ink::Up => 0x0b6152,
                Ink::UpDim => 0x4c9a8a,
                Ink::Warn => 0x724c00,
                Ink::Bad => 0xa52015,
            }),
            Self::Sixteen => match ink {
                Ink::Bg | Ink::Raise | Ink::OnLive => Color::Black,
                Ink::Sel => Color::Blue,
                Ink::Fg | Ink::Hot => Color::White,
                Ink::Dim => Color::Gray,
                Ink::Off => Color::DarkGray,
                Ink::Wire | Ink::LiveDim => Color::Yellow,
                Ink::Live | Ink::Warn => Color::LightYellow,
                Ink::Up => Color::LightCyan,
                Ink::UpDim => Color::Cyan,
                Ink::Bad => Color::LightRed,
            },
            Self::Mono => Color::Reset,
        }
    }

    pub fn style(self, fg: Ink, bg: Ink, bold: bool) -> Style {
        // Red on the 16-colour blue selection is hard to read.
        let fg = if self == Self::Sixteen && bg == Ink::Sel && fg == Ink::Bad {
            Ink::Fg
        } else {
            fg
        };
        let mut style = Style::reset().fg(self.color(fg)).bg(self.color(bg));
        if bold {
            style = style.add_modifier(Modifier::BOLD);
        }
        if self == Self::Mono && !matches!(bg, Ink::Bg | Ink::Raise) {
            style = style.add_modifier(Modifier::REVERSED);
        }
        style
    }
}
