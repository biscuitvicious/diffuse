//! CLI handler for `diffuse logs`.

use std::{
    io::{self, BufRead, IsTerminal, Write},
    path::Path,
    process,
    time::SystemTime,
};

use diffuse::logging::{default_state_dir, delete_pruned_logs, format_bytes, scan_prunable_logs};

use crate::{LogsAction, LogsArgs, PruneArgs};

/// Execute a `diffuse logs` subcommand.
pub fn run_logs_command(args: &LogsArgs) -> io::Result<()> {
    match &args.action {
        LogsAction::Prune(prune_args) => run_prune_command(prune_args),
    }
}

fn run_prune_command(args: &PruneArgs) -> io::Result<()> {
    let Some(state_dir) = default_state_dir() else {
        eprintln!("diffuse: could not determine default state directory");
        process::exit(2);
    };

    let stdin = io::stdin();
    let stdin_is_tty = stdin.is_terminal();
    let mut input = stdin.lock();
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();

    let code = run_prune_in_dir(
        &state_dir,
        args,
        SystemTime::now(),
        stdin_is_tty,
        &mut input,
        &mut stdout,
        &mut stderr,
    )?;
    if code != 0 {
        process::exit(code);
    }
    Ok(())
}

fn run_prune_in_dir(
    state_dir: &Path,
    args: &PruneArgs,
    now: SystemTime,
    stdin_is_tty: bool,
    input: &mut dyn BufRead,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> io::Result<i32> {
    let scan = scan_prunable_logs(state_dir, args.days, now)?;

    if scan.candidates.is_empty() {
        writeln!(
            stdout,
            "No log files older than {} day(s) found in {}.",
            args.days,
            scan.log_dir.display()
        )?;
        if scan.skipped_active > 0 {
            writeln!(
                stdout,
                "Skipped {} active log file(s).",
                scan.skipped_active
            )?;
        }
        return Ok(0);
    }

    let total_bytes = scan.total_bytes();
    for candidate in &scan.candidates {
        writeln!(
            stdout,
            "  {} ({})",
            candidate.path.display(),
            format_bytes(candidate.bytes)
        )?;
    }
    writeln!(
        stdout,
        "Found {} log file(s) ({}) older than {} day(s) in {}.",
        scan.candidates.len(),
        format_bytes(total_bytes),
        args.days,
        scan.log_dir.display()
    )?;
    if scan.skipped_active > 0 {
        writeln!(
            stdout,
            "Skipped {} active log file(s).",
            scan.skipped_active
        )?;
    }

    if args.dry_run {
        writeln!(stdout, "Dry run: no files deleted.")?;
        return Ok(0);
    }

    if !args.yes {
        if !stdin_is_tty {
            writeln!(
                stderr,
                "diffuse: refusing to delete log files without confirmation on non-interactive stdin (pass --yes to confirm)"
            )?;
            return Ok(2);
        }
        write!(
            stdout,
            "Delete {} log file(s) ({})? [y/N] ",
            scan.candidates.len(),
            format_bytes(total_bytes)
        )?;
        stdout.flush()?;
        let mut line = String::new();
        let _ = input.read_line(&mut line)?;
        let answer = line.trim().to_ascii_lowercase();
        if answer != "y" && answer != "yes" {
            writeln!(stdout, "Aborted.")?;
            return Ok(0);
        }
    }

    let report = delete_pruned_logs(&scan.candidates)?;
    writeln!(
        stdout,
        "Deleted {} log file(s) ({} freed).",
        report.deleted_files,
        format_bytes(report.freed_bytes)
    )?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::io::Cursor;

    use super::*;

    fn make_prune_args(days: u64, dry_run: bool, yes: bool) -> PruneArgs {
        PruneArgs { days, dry_run, yes }
    }

    #[test]
    fn empty_scan_reports_nothing_and_skipped_active_count() {
        let tmp = tempfile::tempdir().unwrap();
        let logs_dir = tmp.path().join("logs");
        fs::create_dir_all(&logs_dir).unwrap();

        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let code = run_prune_in_dir(
            tmp.path(),
            &make_prune_args(7, false, false),
            SystemTime::now(),
            false,
            &mut Cursor::new(b""),
            &mut stdout,
            &mut stderr,
        )
        .unwrap();
        assert_eq!(code, 0);
        assert!(
            String::from_utf8(stdout)
                .unwrap()
                .contains("No log files older than 7 day(s)")
        );
        assert!(stderr.is_empty());

        let active = logs_dir.join("diffuse-2026-12-28T00-00-00-1.log");
        fs::write(&active, "live").unwrap();
        let lock = File::options()
            .read(true)
            .write(true)
            .open(&active)
            .unwrap();
        lock.try_lock().unwrap();

        let mut stdout2 = Vec::new();
        let mut stderr2 = Vec::new();
        let code2 = run_prune_in_dir(
            tmp.path(),
            &make_prune_args(0, false, false),
            SystemTime::now(),
            false,
            &mut Cursor::new(b""),
            &mut stdout2,
            &mut stderr2,
        )
        .unwrap();
        assert_eq!(code2, 0);
        let out2 = String::from_utf8(stdout2).unwrap();
        assert!(out2.contains("No log files older than 0 day(s)"));
        assert!(out2.contains("Skipped 1 active log file(s)."));
    }

    #[test]
    fn interactive_prompt_handles_abort_and_confirm() {
        let tmp = tempfile::tempdir().unwrap();
        let logs_dir = tmp.path().join("logs");
        fs::create_dir_all(&logs_dir).unwrap();
        let log1 = logs_dir.join("diffuse-2026-01-01T00-00-00-1.log");
        let active = logs_dir.join("diffuse-2026-12-28T00-00-00-2.log");
        fs::write(&log1, "hello").unwrap();
        fs::write(&active, "live").unwrap();
        let lock = File::options()
            .read(true)
            .write(true)
            .open(&active)
            .unwrap();
        lock.try_lock().unwrap();

        for reply in [b"".as_slice(), b"\n", b"n\n", b"no\n"] {
            let mut stdout = Vec::new();
            let mut stderr = Vec::new();
            let code = run_prune_in_dir(
                tmp.path(),
                &make_prune_args(0, false, false),
                SystemTime::now(),
                true,
                &mut Cursor::new(reply),
                &mut stdout,
                &mut stderr,
            )
            .unwrap();
            assert_eq!(code, 0);
            let out = String::from_utf8(stdout).unwrap();
            assert!(out.contains("Skipped 1 active log file(s)."));
            assert!(out.contains("[y/N]"));
            assert!(out.contains("Aborted."));
            assert!(log1.exists());
        }

        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let code = run_prune_in_dir(
            tmp.path(),
            &make_prune_args(0, false, false),
            SystemTime::now(),
            true,
            &mut Cursor::new(b"YES\n"),
            &mut stdout,
            &mut stderr,
        )
        .unwrap();
        assert_eq!(code, 0);
        let out = String::from_utf8(stdout).unwrap();
        assert!(out.contains("Deleted 1 log file(s) (5 B freed)."));
        assert!(!log1.exists());
        assert!(active.exists());
    }
}
