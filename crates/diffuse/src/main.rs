//! `diffuse` CLI binary entry point.
//!
//! Launches the interactive terminal diff reviewer (`diffuse-tui`), renders
//! one-shot pager or Markdown output, or emits structured JSON / JSONL streams
//! conforming to the wire contract in `diffuse_core::wire`.

use std::{env, io, process};

use clap::Parser;

use diffuse::init_logging;

// System allocators (glibc ptmalloc2, musl mallocng, Windows UCRT, macOS
// libmalloc) contend on cross-thread frees between rayon workers and the main
// consumer thread; use mimalloc across all targets.
#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod cli;
mod logs_cli;
mod notes_cli;

#[path = "main_tests.rs"]
#[cfg(test)]
mod tests;

pub use cli::{
    args::{Args, LogsAction, LogsArgs, NotesAction, NotesArgs, PruneArgs, RevisionArgs},
    theme::init_color_mode,
};

#[cfg(test)]
pub use cli::{
    args::SubCommand,
    dispatch::{is_terminal_interactive, route_mode},
    theme::{ThemeTarget, resolve_theme, resolve_tui_theme},
};

fn main() -> io::Result<()> {
    cli::complete::handle_dynamic_completion();

    let _ = init_logging();
    let args = Args::parse();

    for dir in &args.directory {
        if let Err(e) = env::set_current_dir(dir) {
            eprintln!(
                "diffuse: cannot change directory to '{}': {e}",
                dir.display()
            );
            process::exit(1);
        }
    }

    cli::dispatch::dispatch(&args)
}
