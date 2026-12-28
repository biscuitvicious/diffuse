//! Log file discovery, active-lock probing, and age-based pruning.

use std::{
    fs::{self, File, TryLockError},
    io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// Default retention window in days for `diffuse logs prune`.
pub const DEFAULT_PRUNE_DAYS: u64 = 7;

/// Seconds in one calendar day used for age cutoff calculations.
const SECONDS_PER_DAY: u64 = 86_400;

/// A single inactive managed log file eligible for deletion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PruneCandidate {
    pub path: PathBuf,
    pub bytes: u64,
    pub age: Duration,
}

/// Result of scanning the state and logs directories for prunable log files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PruneScan {
    pub log_dir: PathBuf,
    pub candidates: Vec<PruneCandidate>,
    pub skipped_active: usize,
}

impl PruneScan {
    /// Total uncompressed or compressed byte count across all candidates.
    pub fn total_bytes(&self) -> u64 {
        self.candidates.iter().map(|c| c.bytes).sum()
    }
}

/// Summary of deleted log files returned by [`delete_pruned_logs`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PruneReport {
    pub deleted_files: usize,
    pub freed_bytes: u64,
}

/// Returns `true` if `path`'s file name belongs to `diffuse`'s managed log set.
///
/// Inside the `logs/` directory, files must match `diffuse-*.log` or
/// `diffuse-*.log.gz`. At the state directory root, only the legacy
/// `diffuse.log` file is managed.
pub fn is_managed_log_file(path: &Path, in_logs_dir: bool) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if in_logs_dir {
        name.starts_with("diffuse-") && (name.ends_with(".log") || name.ends_with(".log.gz"))
    } else {
        name == "diffuse.log"
    }
}

/// Scan `<state_dir>/logs` and the legacy `<state_dir>/diffuse.log` for
/// unlocked managed log files whose modification age is at least
/// `max_age_days` days relative to `now`.
///
/// Passing `max_age_days == 0` selects all unlocked managed log files
/// regardless of age. Actively locked session logs are skipped and counted in
/// [`PruneScan::skipped_active`].
pub fn scan_prunable_logs(
    state_dir: &Path,
    max_age_days: u64,
    now: SystemTime,
) -> io::Result<PruneScan> {
    let log_dir = state_dir.join("logs");
    let cutoff = Duration::from_secs(max_age_days.saturating_mul(SECONDS_PER_DAY));
    let mut candidates = Vec::new();
    let mut skipped_active = 0usize;

    let legacy_path = state_dir.join("diffuse.log");
    inspect_candidate(
        &legacy_path,
        false,
        max_age_days,
        cutoff,
        now,
        &mut candidates,
        &mut skipped_active,
    );

    if log_dir.is_dir() {
        for entry in fs::read_dir(&log_dir)? {
            let Ok(entry) = entry else {
                continue;
            };
            inspect_candidate(
                &entry.path(),
                true,
                max_age_days,
                cutoff,
                now,
                &mut candidates,
                &mut skipped_active,
            );
        }
    }

    candidates.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(PruneScan {
        log_dir,
        candidates,
        skipped_active,
    })
}

fn inspect_candidate(
    path: &Path,
    in_logs_dir: bool,
    max_age_days: u64,
    cutoff: Duration,
    now: SystemTime,
    candidates: &mut Vec<PruneCandidate>,
    skipped_active: &mut usize,
) {
    if !is_managed_log_file(path, in_logs_dir) {
        return;
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if !meta.is_file() {
        return;
    }
    let mtime = meta.modified().unwrap_or(now);
    let age = now.duration_since(mtime).unwrap_or(Duration::ZERO);
    if max_age_days > 0 && age < cutoff {
        return;
    }
    if is_file_locked(path) {
        *skipped_active += 1;
        return;
    }
    candidates.push(PruneCandidate {
        path: path.to_path_buf(),
        bytes: meta.len(),
        age,
    });
}

fn is_file_locked(path: &Path) -> bool {
    // Open with read+write access so `LockFileEx` works on Windows.
    let Ok(file) = File::options().read(true).write(true).open(path) else {
        return false;
    };
    matches!(file.try_lock(), Err(TryLockError::WouldBlock))
}

/// Delete all files listed in `candidates`, ignoring files that vanished after
/// scanning.
pub fn delete_pruned_logs(candidates: &[PruneCandidate]) -> io::Result<PruneReport> {
    let mut deleted_files = 0usize;
    let mut freed_bytes = 0u64;

    for candidate in candidates {
        match fs::remove_file(&candidate.path) {
            Ok(()) => {
                deleted_files += 1;
                freed_bytes = freed_bytes.saturating_add(candidate.bytes);
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }

    Ok(PruneReport {
        deleted_files,
        freed_bytes,
    })
}

/// Format a byte count using human-readable binary units (`B`, `KB`, `MB`, `GB`).
pub fn format_bytes(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    const GB: u64 = 1024 * MB;

    if bytes >= GB {
        format!("{:.2} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.1} KB", bytes as f64 / KB as f64)
    } else {
        format!("{bytes} B")
    }
}
