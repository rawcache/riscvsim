//! The colors of the full-screen simulator, for dark and light terminals.
//!
//! The terminal keeps its own background. Every color a frame uses comes
//! from the table below, so there is one place to look and to change.

use crate::term::Depth;
use ratatui::style::{Color, Modifier, Style};

/// What `/theme` was set to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Theme {
    Auto,
    Dark,
    Light,
}

impl Theme {
    pub fn parse(word: &str) -> Option<Self> {
        [Theme::Auto, Theme::Dark, Theme::Light].into_iter().find(|t| t.label() == word)
    }

    pub fn label(self) -> &'static str {
        match self {
            Theme::Auto => "auto",
            Theme::Dark => "dark",
            Theme::Light => "light",
        }
    }
}

/// One named color.
#[derive(Clone, Copy, Debug)]
pub struct Tone {
    dark: u32,
    /// The 256-color number of `dark`.
    indexed: u8,
    light: u32,
    /// The stand-ins (dark, light) among the 16 basic colors.
    basic: (Color, Color),
}

const fn tone(dark: u32, indexed: u8, light: u32, basic: (Color, Color)) -> Tone {
    Tone { dark, indexed, light, basic }
}

/// What is happening now, and nothing else.
pub const GREEN: Tone = tone(0x57d37a, 78, 0x157a3a, (Color::Green, Color::Green));
/// Text on a filled label.
pub const ON_GREEN: Tone = tone(0x07210f, 16, 0xffffff, (Color::Black, Color::White));
/// Plain text on a filled row. `/theme light` can be used in a dark window,
/// where the terminal's own text would be white on white.
pub const ON_ROW: Tone = tone(0xe6e8eb, 255, 0x14181d, (Color::White, Color::Black));
/// The filled current row, and the selected choice.
pub const ROW: Tone = tone(0x2a2f38, 236, 0xe9edf3, (Color::Black, Color::White));
/// Behind open tabs and popup titles.
pub const LABEL: Tone = tone(0x3b424e, 238, 0xdde3eb, (Color::DarkGray, Color::Gray));
/// Panel borders.
pub const LINE: Tone = tone(0x454c59, 239, 0xc3cad4, (Color::DarkGray, Color::Gray));
/// Hints, tabs that are not open, and descriptions.
pub const SOFT: Tone = tone(0xa9b1bd, 248, 0x55606e, (Color::Gray, Color::DarkGray));
pub const YELLOW: Tone = tone(0xf2c94c, 221, 0x8a5a00, (Color::Yellow, Color::Yellow));
pub const YELLOW_ROW: Tone = tone(0x3a3114, 58, 0xfbeec9, (Color::Black, Color::White));
pub const RED: Tone = tone(0xff8d7e, 210, 0xb3261e, (Color::LightRed, Color::Red));
pub const RED_ROW: Tone = tone(0x3d1f1b, 52, 0xfbe3e0, (Color::Black, Color::White));
/// Register and variable names, in code and in the list.
pub const REGISTERS: Tone = tone(0xb9b3f2, 147, 0x5a4fb0, (Color::LightMagenta, Color::Magenta));
pub const NUMBERS: Tone = tone(0xf3c58f, 222, 0x8f4a00, (Color::LightYellow, Color::Yellow));
/// Comments, and stages that are empty.
pub const COMMENTS: Tone = tone(0x858e9b, 245, 0x6b7583, (Color::Gray, Color::DarkGray));
/// The logo at rest, from its top bar to the green one.
pub const LOGO: [Tone; 4] = [
    tone(0xffffff, 231, 0x14181d, (Color::White, Color::Black)),
    tone(0xd9dee6, 254, 0x46505d, (Color::Gray, Color::DarkGray)),
    tone(0xaab3c0, 249, 0x8b95a3, (Color::DarkGray, Color::Gray)),
    GREEN,
];

/// How to draw: the terminal's abilities and the chosen side of the table.
#[derive(Clone, Copy)]
pub struct Th {
    pub color: bool,
    pub unicode: bool,
    pub depth: Depth,
    pub light: bool,
}

impl Th {
    pub fn color(&self, tone: Tone) -> Color {
        let rgb = if self.light { tone.light } else { tone.dark };
        match self.depth {
            Depth::Full => Color::from_u32(rgb),
            Depth::Indexed if self.light => Color::Indexed(nearest(rgb)),
            Depth::Indexed => Color::Indexed(tone.indexed),
            Depth::Basic if self.light => tone.basic.1,
            Depth::Basic => tone.basic.0,
        }
    }

    pub fn fg(&self, tone: Tone) -> Style {
        if self.color { Style::new().fg(self.color(tone)) } else { Style::new() }
    }

    pub fn bg(&self, tone: Tone) -> Style {
        if self.color { Style::new().bg(self.color(tone)) } else { Style::new() }
    }

    /// Bold, in the terminal's own text color. The color is set, so that a
    /// title does not take the one of the border under it.
    pub fn strong(&self) -> Style {
        Style::new().fg(Color::Reset).add_modifier(Modifier::BOLD)
    }

    /// The terminal's own text color, set for the same reason as in `strong`.
    pub fn plain(&self) -> Style {
        Style::new().fg(Color::Reset)
    }

    /// An open tab or a popup's title. Without color it is shown in reverse.
    pub fn tab(&self) -> Style {
        if self.color { self.strong().patch(self.bg(LABEL)) } else { self.label(LABEL) }
    }

    /// Dark text on a filled label. Without color it is shown in reverse.
    pub fn label(&self, tone: Tone) -> Style {
        if self.color {
            self.bg(tone).fg(self.color(ON_GREEN)).add_modifier(Modifier::BOLD)
        } else {
            Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD)
        }
    }

    pub fn sym(&self, uni: &'static str, ascii: &'static str) -> &'static str {
        if self.unicode { uni } else { ascii }
    }
}

/// The red, green and blue of a 256-color number from 16 up: 216 colors,
/// then 24 grays.
fn indexed(index: u8) -> [i32; 3] {
    let n = i32::from(index) - 16;
    if n >= 216 {
        return [8 + 10 * (n - 216); 3];
    }
    [n / 36, n / 6 % 6, n % 6].map(|step| if step == 0 { 0 } else { 55 + 40 * step })
}

/// The closest 256-color number. The first 16 are left out, because every
/// terminal has its own idea of them.
fn nearest(rgb: u32) -> u8 {
    let want = [16, 8, 0].map(|shift| (rgb >> shift & 0xff) as i32);
    (16..=255u8)
        .min_by_key(|index| indexed(*index).iter().zip(want).map(|(a, b)| (a - b).pow(2)).sum::<i32>())
        .unwrap_or(16)
}

/// `COLORFGBG` is "text;background": is the background a light one?
pub fn light_in(colorfgbg: &str) -> Option<bool> {
    let background: u8 = colorfgbg.rsplit(';').next()?.trim().parse().ok()?;
    (background < 16).then_some(background == 7 || background > 8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colorfgbg_names_the_background_last() {
        assert_eq!(light_in("15;0"), Some(false));
        assert_eq!(light_in("0;15"), Some(true));
        assert_eq!(light_in("0;default;7"), Some(true));
        assert_eq!(light_in("12;8"), Some(false));
        for unknown in ["", "15;default", "nonsense"] {
            assert_eq!(light_in(unknown), None, "{unknown}");
        }
    }

    #[test]
    fn the_nearest_of_256_colors_can_be_a_gray() {
        assert_eq!([0xe9edf3, 0x6b7583, 0x14181d].map(nearest), [255, 243, 234]);
        assert_eq!([0xffffff, 0x000000, 0x5fd787].map(nearest), [231, 16, 78]);
    }

    #[test]
    fn every_depth_has_its_own_form_of_a_color() {
        let th = |depth, light| Th { color: true, unicode: true, depth, light };
        assert_eq!(th(Depth::Full, false).color(GREEN), Color::Rgb(0x57, 0xd3, 0x7a));
        assert_eq!(th(Depth::Full, true).color(GREEN), Color::Rgb(0x15, 0x7a, 0x3a));
        assert_eq!(th(Depth::Indexed, false).color(GREEN), Color::Indexed(78));
        assert_eq!(th(Depth::Indexed, true).color(ON_GREEN), Color::Indexed(231));
        assert_eq!(th(Depth::Basic, false).color(GREEN), Color::Green);
        let none = Th { color: false, ..th(Depth::Full, false) };
        assert!(none.fg(GREEN).fg.is_none() && none.label(GREEN).bg.is_none());
    }
}
