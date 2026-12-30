//! Centralized ANSI escape sequences, color models, and terminal styling
//! primitives.
//!
//! Enforces that no raw `\x1b[...]` strings are hardcoded across modules.

pub mod color;
pub mod optimize;
pub mod sgr;
pub mod style;

pub use yansi::{Color, Condition, Paint, Style};

pub use color::{AnsiColor, ColorExt};
pub use optimize::{optimize_ansi, optimize_ansi_line, write_optimized_ansi_line};
pub use sgr::{
    BG_RESET, FG_RESET, SGR_RESET, STRIKE_OFF, STRIKE_ON, decode_sgr, encode_sgr,
    raw_matches_encoded_sgr, sgr_off, sgr_off_code, sgr_on, sgr_on_str, strip_ansi,
};
pub use style::AnsiStyle;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_yansi_conditions() {
        yansi::whenever(Condition::ALWAYS);
        assert!(yansi::is_enabled());
        yansi::whenever(Condition::NEVER);
        assert!(!yansi::is_enabled());
        yansi::whenever(Condition::DEFAULT);

        yansi::enable();
        assert!(yansi::is_enabled());
        yansi::disable();
        assert!(!yansi::is_enabled());

        let style = yansi::Style::new().fg(yansi::Color::Red).bold();
        assert_eq!(format!("{}", "hello".paint(style)), "hello");

        yansi::whenever(Condition::ALWAYS);
        assert!(yansi::is_enabled());
        assert_ne!(format!("{}", style.prefix()), "");
        assert_ne!(format!("{}", "hello".paint(style)), "hello");

        yansi::enable();
    }
}
