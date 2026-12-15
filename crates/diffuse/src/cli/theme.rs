//! Terminal theme resolution and color mode initialization.

use std::{env, ffi::OsStr};

use diffuse::{
    TuiTheme,
    prelude::DiffuseTheme,
    theme::{TerminalMode, detect_terminal_mode, load_theme},
};

/// Resolve the theme for an interactive TUI session without toggling raw mode
/// before [`diffuse::tui::TerminalGuard::enter_with_osc11_probe`].
///
/// Explicit CLI overrides, `DIFFUSE_THEME`, `TERM_BACKGROUND`, `COLORFGBG`,
/// and `TERM=dumb` resolve immediately to [`TuiTheme::Resolved`]. Only when
/// all non-interactive tiers are silent does this return
/// [`TuiTheme::AutoDetect`], instructing the TUI to send OSC 11 inside its own
/// uninterrupted raw-mode session.
#[must_use]
pub fn resolve_tui_theme(cli_theme: Option<&OsStr>) -> TuiTheme {
    if let Some(spec) = cli_theme
        && !spec
            .to_str()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("auto"))
    {
        match load_theme(spec) {
            Ok(theme) => return TuiTheme::Resolved(theme),
            Err(err) => eprintln!("diffuse: {err}; falling back to default theme"),
        }
    }
    if let Ok(val) = env::var("DIFFUSE_THEME")
        && !val.trim().eq_ignore_ascii_case("auto")
        && let Some(theme) = DiffuseTheme::from_name(&val)
    {
        return TuiTheme::Resolved(theme);
    }
    if env::var("TERM").as_deref() == Ok("dumb") {
        return TuiTheme::Resolved(DiffuseTheme::dark());
    }
    match detect_terminal_mode() {
        Some(TerminalMode::Light) => TuiTheme::Resolved(DiffuseTheme::light()),
        Some(TerminalMode::Dark) => TuiTheme::Resolved(DiffuseTheme::dark()),
        None => TuiTheme::AutoDetect(DiffuseTheme::dark()),
    }
}

/// Where the resolved non-TUI theme will be rendered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeTarget {
    /// One-shot pager output printed to the terminal the user is reading.
    Pager,
    /// Pipes, redirects, and machine-readable output.
    Batch,
}

/// Resolves the diffuse color theme based on CLI override, environment, and
/// terminal capability.
///
/// A CLI value resolves through the 3-tier loader: an existing file path
/// loads directly, builtin names (`dark`, `default`, `black`, `light`,
/// `white`) map to the bundled assets, and any other value searches the
/// XDG config directories (`$XDG_CONFIG_HOME/diffuse/themes/`,
/// `~/.config/diffuse/themes/<name>.toml`). Unresolvable or malformed
/// themes degrade gracefully to the default with an informative error.
///
/// `auto` consults the environment in every target; [`ThemeTarget::Pager`]
/// may additionally ask the terminal for its background while its output is
/// attached to the terminal. Interactive TUI sessions use
/// [`resolve_tui_theme`] so OSC 11 runs inside their own raw-mode lifecycle.
pub fn resolve_theme(cli_theme: Option<&OsStr>, target: ThemeTarget) -> DiffuseTheme {
    if let Some(spec) = cli_theme {
        if spec
            .to_str()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("auto"))
        {
            return match target {
                ThemeTarget::Pager => DiffuseTheme::auto_detect_pager(),
                ThemeTarget::Batch => DiffuseTheme::auto_detect(),
            };
        }
        match load_theme(spec) {
            Ok(theme) => return theme,
            Err(err) => eprintln!("diffuse: {err}; falling back to default theme"),
        }
    }
    match target {
        ThemeTarget::Pager => DiffuseTheme::from_env_pager(),
        ThemeTarget::Batch => DiffuseTheme::from_env(),
    }
}

/// Configure global ANSI styling condition via `yansi` from CLI flags and
/// environment.
pub fn init_color_mode(color: &str, no_color: bool) -> bool {
    let no_color_env = env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
    if no_color || color == "never" || (color == "auto" && no_color_env) {
        yansi::disable();
        false
    } else {
        yansi::enable();
        true
    }
}
