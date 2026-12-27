//! ANSI 256-color and TrueColor models with formatting and extensions.

use std::fmt::{self, Write};

use yansi::{Color, Style};

use super::sgr::{BG_RESET, FG_RESET};

/// An ANSI color specification supporting 256-color palette and 24-bit
/// TrueColor RGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AnsiColor {
    Reset,
    Index(u8),
    Rgb(u8, u8, u8),
}

impl From<AnsiColor> for yansi::Color {
    fn from(color: AnsiColor) -> Self {
        match color {
            AnsiColor::Reset => yansi::Color::Primary,
            AnsiColor::Index(idx) => yansi::Color::Fixed(idx),
            AnsiColor::Rgb(r, g, b) => yansi::Color::Rgb(r, g, b),
        }
    }
}

impl From<yansi::Color> for AnsiColor {
    fn from(color: yansi::Color) -> Self {
        match color {
            yansi::Color::Primary => AnsiColor::Reset,
            yansi::Color::Fixed(idx) => AnsiColor::Index(idx),
            yansi::Color::Rgb(r, g, b) => AnsiColor::Rgb(r, g, b),
            yansi::Color::Black => AnsiColor::Index(0),
            yansi::Color::Red => AnsiColor::Index(1),
            yansi::Color::Green => AnsiColor::Index(2),
            yansi::Color::Yellow => AnsiColor::Index(3),
            yansi::Color::Blue => AnsiColor::Index(4),
            yansi::Color::Magenta => AnsiColor::Index(5),
            yansi::Color::Cyan => AnsiColor::Index(6),
            yansi::Color::White => AnsiColor::Index(7),
            yansi::Color::BrightBlack => AnsiColor::Index(8),
            yansi::Color::BrightRed => AnsiColor::Index(9),
            yansi::Color::BrightGreen => AnsiColor::Index(10),
            yansi::Color::BrightYellow => AnsiColor::Index(11),
            yansi::Color::BrightBlue => AnsiColor::Index(12),
            yansi::Color::BrightMagenta => AnsiColor::Index(13),
            yansi::Color::BrightCyan => AnsiColor::Index(14),
            yansi::Color::BrightWhite => AnsiColor::Index(15),
        }
    }
}

impl AnsiColor {
    /// Format the ANSI foreground escape sequence for this color.
    #[must_use]
    pub fn fg_code(&self) -> String {
        match self {
            Self::Reset => FG_RESET.to_string(),
            Self::Index(idx) => format!("\x1b[38;5;{idx}m"),
            Self::Rgb(r, g, b) => format!("\x1b[38;2;{r};{g};{b}m"),
        }
    }

    /// Format the ANSI italic foreground escape sequence for this color (fused
    /// SGR).
    #[must_use]
    pub fn italic_fg_code(&self) -> String {
        match self {
            Self::Reset => "\x1b[3;39m".to_string(),
            Self::Index(idx) => format!("\x1b[3;38;5;{idx}m"),
            Self::Rgb(r, g, b) => format!("\x1b[3;38;2;{r};{g};{b}m"),
        }
    }

    /// Format the ANSI background escape sequence for this color.
    #[must_use]
    pub fn bg_code(&self) -> String {
        match self {
            Self::Reset => BG_RESET.to_string(),
            Self::Index(idx) => format!("\x1b[48;5;{idx}m"),
            Self::Rgb(r, g, b) => format!("\x1b[48;2;{r};{g};{b}m"),
        }
    }

    /// Write foreground escape code directly into a string buffer without
    /// intermediate allocations.
    pub fn write_fg<W: Write>(&self, out: &mut W) -> fmt::Result {
        match self {
            Self::Reset => write!(out, "{FG_RESET}"),
            Self::Index(idx) => write!(out, "\x1b[38;5;{idx}m"),
            Self::Rgb(r, g, b) => write!(out, "\x1b[38;2;{r};{g};{b}m"),
        }
    }

    /// Write background escape code directly into a string buffer without
    /// intermediate allocations.
    pub fn write_bg<W: Write>(&self, out: &mut W) -> fmt::Result {
        match self {
            Self::Reset => write!(out, "{BG_RESET}"),
            Self::Index(idx) => write!(out, "\x1b[48;5;{idx}m"),
            Self::Rgb(r, g, b) => write!(out, "\x1b[48;2;{r};{g};{b}m"),
        }
    }
}

/// Extension trait providing styling code generation and helpers on
/// [`yansi::Color`].
pub trait ColorExt {
    /// Format the ANSI foreground escape sequence for this color.
    fn fg_code(&self) -> String;

    /// Format the ANSI italic foreground escape sequence for this color (fused
    /// SGR).
    fn italic_fg_code(&self) -> String;

    /// Format the ANSI background escape sequence for this color.
    fn bg_code(&self) -> String;

    /// Build a [`yansi::Style`] setting this color as the foreground.
    fn fg_style(&self) -> Style;

    /// Build a [`yansi::Style`] setting this color as the background.
    fn bg_style(&self) -> Style;

    /// Write foreground escape code directly into a string buffer without
    /// intermediate allocations.
    fn write_fg<W: Write>(&self, out: &mut W) -> fmt::Result;

    /// Write background escape code directly into a string buffer without
    /// intermediate allocations.
    fn write_bg<W: Write>(&self, out: &mut W) -> fmt::Result;
}

/// Precomputed ASCII decimal strings for `0..=255`, avoiding both `std::fmt`
/// integer formatting and runtime UTF-8 validation when writing SGR color
/// codes.
const U8_STR: [&str; 256] = [
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16",
    "17", "18", "19", "20", "21", "22", "23", "24", "25", "26", "27", "28", "29", "30", "31", "32",
    "33", "34", "35", "36", "37", "38", "39", "40", "41", "42", "43", "44", "45", "46", "47", "48",
    "49", "50", "51", "52", "53", "54", "55", "56", "57", "58", "59", "60", "61", "62", "63", "64",
    "65", "66", "67", "68", "69", "70", "71", "72", "73", "74", "75", "76", "77", "78", "79", "80",
    "81", "82", "83", "84", "85", "86", "87", "88", "89", "90", "91", "92", "93", "94", "95", "96",
    "97", "98", "99", "100", "101", "102", "103", "104", "105", "106", "107", "108", "109", "110",
    "111", "112", "113", "114", "115", "116", "117", "118", "119", "120", "121", "122", "123",
    "124", "125", "126", "127", "128", "129", "130", "131", "132", "133", "134", "135", "136",
    "137", "138", "139", "140", "141", "142", "143", "144", "145", "146", "147", "148", "149",
    "150", "151", "152", "153", "154", "155", "156", "157", "158", "159", "160", "161", "162",
    "163", "164", "165", "166", "167", "168", "169", "170", "171", "172", "173", "174", "175",
    "176", "177", "178", "179", "180", "181", "182", "183", "184", "185", "186", "187", "188",
    "189", "190", "191", "192", "193", "194", "195", "196", "197", "198", "199", "200", "201",
    "202", "203", "204", "205", "206", "207", "208", "209", "210", "211", "212", "213", "214",
    "215", "216", "217", "218", "219", "220", "221", "222", "223", "224", "225", "226", "227",
    "228", "229", "230", "231", "232", "233", "234", "235", "236", "237", "238", "239", "240",
    "241", "242", "243", "244", "245", "246", "247", "248", "249", "250", "251", "252", "253",
    "254", "255",
];

/// Write the bare SGR foreground parameter group (without leading `\x1b[` or
/// trailing `m`) for `color`, falling back to `"39"` when `yansi` is disabled.
#[inline]
pub(crate) fn write_sgr_fg_params<W: Write>(out: &mut W, color: Color) -> fmt::Result {
    if !yansi::is_enabled() {
        return out.write_str("39");
    }
    match color {
        Color::Primary => out.write_str("39"),
        Color::Fixed(idx) => {
            out.write_str("38;5;")?;
            out.write_str(U8_STR[idx as usize])
        }
        Color::Rgb(r, g, b) => {
            out.write_str("38;2;")?;
            out.write_str(U8_STR[r as usize])?;
            out.write_str(";")?;
            out.write_str(U8_STR[g as usize])?;
            out.write_str(";")?;
            out.write_str(U8_STR[b as usize])
        }
        Color::Black => out.write_str("30"),
        Color::Red => out.write_str("31"),
        Color::Green => out.write_str("32"),
        Color::Yellow => out.write_str("33"),
        Color::Blue => out.write_str("34"),
        Color::Magenta => out.write_str("35"),
        Color::Cyan => out.write_str("36"),
        Color::White => out.write_str("37"),
        Color::BrightBlack => out.write_str("90"),
        Color::BrightRed => out.write_str("91"),
        Color::BrightGreen => out.write_str("92"),
        Color::BrightYellow => out.write_str("93"),
        Color::BrightBlue => out.write_str("94"),
        Color::BrightMagenta => out.write_str("95"),
        Color::BrightCyan => out.write_str("96"),
        Color::BrightWhite => out.write_str("97"),
    }
}

#[inline]
fn write_sgr_color<W: Write>(out: &mut W, color: Color, is_bg: bool) -> fmt::Result {
    if !yansi::is_enabled() {
        return Ok(());
    }
    match color {
        Color::Fixed(idx) => {
            out.write_str(if is_bg { "\x1b[48;5;" } else { "\x1b[38;5;" })?;
            out.write_str(U8_STR[idx as usize])?;
            out.write_str("m")
        }
        Color::Rgb(r, g, b) => {
            out.write_str(if is_bg { "\x1b[48;2;" } else { "\x1b[38;2;" })?;
            out.write_str(U8_STR[r as usize])?;
            out.write_str(";")?;
            out.write_str(U8_STR[g as usize])?;
            out.write_str(";")?;
            out.write_str(U8_STR[b as usize])?;
            out.write_str("m")
        }
        Color::Primary => out.write_str(if is_bg { BG_RESET } else { FG_RESET }),
        other => {
            let style = if is_bg {
                Style::new().bg(other)
            } else {
                Style::new().fg(other)
            };
            write!(out, "{}", style.prefix())
        }
    }
}

impl ColorExt for Color {
    #[inline]
    fn fg_code(&self) -> String {
        let mut s = String::with_capacity(20);
        let _ = self.write_fg(&mut s);
        s
    }

    #[inline]
    fn italic_fg_code(&self) -> String {
        format!("{}", Style::new().italic().fg(*self).prefix())
    }

    #[inline]
    fn bg_code(&self) -> String {
        let mut s = String::with_capacity(20);
        let _ = self.write_bg(&mut s);
        s
    }

    #[inline]
    fn fg_style(&self) -> Style {
        Style::new().fg(*self)
    }

    #[inline]
    fn bg_style(&self) -> Style {
        Style::new().bg(*self)
    }

    #[inline]
    fn write_fg<W: Write>(&self, out: &mut W) -> fmt::Result {
        write_sgr_color(out, *self, false)
    }

    #[inline]
    fn write_bg<W: Write>(&self, out: &mut W) -> fmt::Result {
        write_sgr_color(out, *self, true)
    }
}

#[cfg(test)]
mod tests {
    use yansi::Condition;

    use super::*;
    use crate::theme::StyledColor;

    #[test]
    fn test_ansi_color_formatting() {
        assert_eq!(AnsiColor::Reset.fg_code(), "\x1b[39m");
        assert_eq!(AnsiColor::Reset.bg_code(), "\x1b[49m");

        assert_eq!(AnsiColor::Index(120).fg_code(), "\x1b[38;5;120m");
        assert_eq!(AnsiColor::Index(28).bg_code(), "\x1b[48;5;28m");

        assert_eq!(
            AnsiColor::Rgb(255, 128, 64).fg_code(),
            "\x1b[38;2;255;128;64m"
        );
        assert_eq!(AnsiColor::Rgb(10, 20, 30).bg_code(), "\x1b[48;2;10;20;30m");
    }

    #[test]
    fn test_yansi_color_roundtrip() {
        assert_eq!(yansi::Color::from(AnsiColor::Reset), yansi::Color::Primary);
        assert_eq!(AnsiColor::from(yansi::Color::Primary), AnsiColor::Reset);

        assert_eq!(
            yansi::Color::from(AnsiColor::Index(120)),
            yansi::Color::Fixed(120)
        );
        assert_eq!(
            AnsiColor::from(yansi::Color::Fixed(120)),
            AnsiColor::Index(120)
        );

        assert_eq!(
            yansi::Color::from(AnsiColor::Rgb(10, 20, 30)),
            yansi::Color::Rgb(10, 20, 30)
        );
        assert_eq!(
            AnsiColor::from(yansi::Color::Rgb(10, 20, 30)),
            AnsiColor::Rgb(10, 20, 30)
        );
    }

    #[test]
    fn test_color_and_styled_color_write_parity_with_yansi() {
        yansi::whenever(Condition::ALWAYS);
        let colors = [
            Color::Primary,
            Color::Fixed(0),
            Color::Fixed(9),
            Color::Fixed(10),
            Color::Fixed(99),
            Color::Fixed(100),
            Color::Fixed(255),
            Color::Rgb(0, 12, 255),
            Color::Rgb(100, 5, 42),
            Color::Black,
            Color::Red,
            Color::Green,
            Color::Yellow,
            Color::Blue,
            Color::Magenta,
            Color::Cyan,
            Color::White,
            Color::BrightBlack,
            Color::BrightRed,
            Color::BrightGreen,
            Color::BrightYellow,
            Color::BrightBlue,
            Color::BrightMagenta,
            Color::BrightCyan,
            Color::BrightWhite,
        ];
        for c in colors {
            let mut fg = String::new();
            c.write_fg(&mut fg).unwrap();
            assert_eq!(fg, format!("{}", Style::new().fg(c).prefix()), "fg {c:?}");

            let mut bg = String::new();
            c.write_bg(&mut bg).unwrap();
            assert_eq!(bg, format!("{}", Style::new().bg(c).prefix()), "bg {c:?}");

            for &(bold, italic, dim, underline) in &[
                (false, false, false, false),
                (true, false, false, false),
                (false, true, false, false),
                (true, true, true, true),
            ] {
                let sc = StyledColor {
                    color: c,
                    bold,
                    italic,
                    dim,
                    underline,
                };
                let mut out = String::new();
                sc.write_fg(&mut out).unwrap();
                assert_eq!(out, sc.fg_code(), "StyledColor::write_fg {sc:?}");
            }
        }

        // Disabled yansi must suppress ColorExt::write_fg/write_bg identically
        // to yansi.
        yansi::whenever(Condition::NEVER);
        let mut fg_off = String::new();
        let mut bg_off = String::new();
        Color::Rgb(1, 2, 3).write_fg(&mut fg_off).unwrap();
        Color::Fixed(120).write_bg(&mut bg_off).unwrap();
        assert!(fg_off.is_empty());
        assert!(bg_off.is_empty());
        let sc_off = StyledColor::new(Color::Fixed(120)).with_bold(true);
        let mut sc_buf = String::new();
        sc_off.write_fg(&mut sc_buf).unwrap();
        assert_eq!(sc_buf, "\x1b[1;39m");
        yansi::enable();
    }
}
