//! Tests that toggle `yansi`'s process-global enabled state live in their own
//! integration test binary so they never race with parallel unit tests in
//! `diffuse-render`'s `--lib` test harness.

use std::sync::Mutex;

use diffuse_render::{
    ansi::{Color, ColorExt, Condition, Paint, Style},
    theme::StyledColor,
};

static YANSI_STATE_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn test_yansi_conditions() {
    let _guard = YANSI_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    yansi::whenever(Condition::ALWAYS);
    assert!(yansi::is_enabled());
    yansi::whenever(Condition::NEVER);
    assert!(!yansi::is_enabled());
    yansi::whenever(Condition::DEFAULT);

    yansi::enable();
    assert!(yansi::is_enabled());
    yansi::disable();
    assert!(!yansi::is_enabled());

    let style = Style::new().fg(Color::Red).bold();
    assert_eq!(format!("{}", "hello".paint(style)), "hello");

    yansi::whenever(Condition::ALWAYS);
    assert!(yansi::is_enabled());
    assert_ne!(format!("{}", style.prefix()), "");
    assert_ne!(format!("{}", "hello".paint(style)), "hello");

    yansi::enable();
}

#[test]
fn test_color_and_styled_color_write_when_yansi_disabled() {
    let _guard = YANSI_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    // Disabled yansi must suppress ColorExt::write_fg/write_bg identically
    // to yansi, and fall back to SGR 39 for StyledColor foregrounds.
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
