//! Per-instance log file naming, exclusive locking, and size-triggered rolling.
//!
//! Each logging-enabled `diffuse` process opens its own plain `.log` file under
//! the platform logs directory and holds an exclusive non-blocking advisory
//! lock (`File::try_lock`) for the lifetime of the session. When the active
//! file reaches [`MAX_LOG_FILE_BYTES`], it is closed, renamed to a numbered
//! `.part<N>.log` sibling, replaced immediately with a fresh active `.log`, and
//! compressed to `.part<N>.log.gz` on a background thread. On process exit, the
//! active `.log` is left uncompressed for immediate inspection.

use std::{
    fs::{self, File},
    io::{self, BufReader, BufWriter, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{SystemTime, UNIX_EPOCH},
};

use flate2::{Compression, write::GzEncoder};
use tracing_subscriber::fmt::writer::MakeWriter;

/// Maximum uncompressed size of a single active log file before rolling (50 MiB).
pub const MAX_LOG_FILE_BYTES: u64 = 50 * 1024 * 1024;

#[derive(Clone, Copy)]
struct CalendarParts {
    year: i64,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
}

fn format_calendar_parts(parts: CalendarParts) -> String {
    format!(
        "{:04}-{:02}-{:02}T{:02}-{:02}-{:02}",
        parts.year, parts.month, parts.day, parts.hour, parts.minute, parts.second
    )
}

fn utc_calendar_parts(time: SystemTime) -> CalendarParts {
    let secs = time
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let hour = (sod / 3_600) as u32;
    let minute = ((sod % 3_600) / 60) as u32;
    let second = (sod % 60) as u32;
    let (year, month, day) = civil_from_days(days);
    CalendarParts {
        year,
        month,
        day,
        hour,
        minute,
        second,
    }
}

/// Format `time` as a filename-safe UTC timestamp (`YYYY-MM-DDTHH-MM-SS`).
///
/// Timestamps before the Unix epoch clamp to `1970-01-01T00-00-00`.
pub fn format_utc_timestamp(time: SystemTime) -> String {
    format_calendar_parts(utc_calendar_parts(time))
}

/// Format `time` as a filename-safe local wall-clock timestamp
/// (`YYYY-MM-DDTHH-MM-SS`, without a timezone suffix).
///
/// Falls back to UTC if the platform timezone conversion fails.
pub fn format_local_timestamp(time: SystemTime) -> String {
    #[cfg(unix)]
    {
        let secs = time
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|d| d.as_secs().try_into().ok())
            .unwrap_or(0);
        // SAFETY: `libc::tm` is a plain C struct where zero-initialization is valid,
        // and `localtime_r` writes into our caller-owned `tm` without using static state.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let res = unsafe { libc::localtime_r(&secs, &mut tm) };
        if !res.is_null() {
            return format_calendar_parts(CalendarParts {
                year: i64::from(tm.tm_year) + 1900,
                month: (tm.tm_mon + 1) as u32,
                day: tm.tm_mday as u32,
                hour: tm.tm_hour as u32,
                minute: tm.tm_min as u32,
                second: tm.tm_sec as u32,
            });
        }
    }

    #[cfg(windows)]
    {
        use windows_sys::Win32::{
            Foundation::SYSTEMTIME, System::Time::SystemTimeToTzSpecificLocalTime,
        };
        let utc = utc_calendar_parts(time);
        let utc_st = SYSTEMTIME {
            wYear: utc.year.clamp(0, i64::from(u16::MAX)) as u16,
            wMonth: utc.month as u16,
            wDayOfWeek: 0,
            wDay: utc.day as u16,
            wHour: utc.hour as u16,
            wMinute: utc.minute as u16,
            wSecond: utc.second as u16,
            wMilliseconds: 0,
        };
        // SAFETY: `SYSTEMTIME` is a plain C struct; `null` uses the current
        // local timezone rules.
        let mut local_st: SYSTEMTIME = unsafe { std::mem::zeroed() };
        let ok =
            unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc_st, &mut local_st) };
        if ok != 0 {
            return format_calendar_parts(CalendarParts {
                year: i64::from(local_st.wYear),
                month: u32::from(local_st.wMonth),
                day: u32::from(local_st.wDay),
                hour: u32::from(local_st.wHour),
                minute: u32::from(local_st.wMinute),
                second: u32::from(local_st.wSecond),
            });
        }
    }

    format_utc_timestamp(time)
}

/// Convert days since `1970-01-01` to proleptic Gregorian `(year, month, day)`.
///
/// Uses Howard Hinnant's `civil_from_days` algorithm.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = y + i64::from(m <= 2);
    (year, m, d)
}

/// Build the per-instance log file name using local wall-clock time without a
/// timezone suffix (`diffuse-<YYYY-MM-DDTHH-MM-SS>-<pid>.log`).
pub fn session_log_filename(time: SystemTime, pid: u32) -> String {
    format!("diffuse-{}-{pid}.log", format_local_timestamp(time))
}

/// Build the rolled chunk path for `part` (1-indexed) derived from `active_path`.
///
/// Replaces a trailing `.log` suffix with `.part<part>.log`; if `active_path`
/// does not end in `.log`, appends `.part<part>.log`.
pub fn part_log_path(active_path: &Path, part: u32) -> PathBuf {
    let path_str = active_path.to_string_lossy();
    let stem = path_str.strip_suffix(".log").unwrap_or(&path_str);
    PathBuf::from(format!("{stem}.part{part}.log"))
}

/// Atomically gzip-compress `part_path` into `<part_path>.gz` and delete
/// `part_path` on success.
///
/// Streams through a sibling `.tmp` file, flushes and closes both handles
/// before renaming (required on Windows), and cleans up `.tmp` if compression
/// fails.
pub fn compress_log_file(part_path: &Path) -> io::Result<PathBuf> {
    let gz_path = PathBuf::from(format!("{}.gz", part_path.display()));
    let tmp_path = PathBuf::from(format!("{}.gz.tmp", part_path.display()));

    let result = (|| {
        let mut reader = BufReader::new(File::open(part_path)?);
        let tmp_file = File::create(&tmp_path)?;
        let mut encoder = GzEncoder::new(BufWriter::new(tmp_file), Compression::default());
        io::copy(&mut reader, &mut encoder)?;
        let mut writer = encoder.finish()?;
        writer.flush()?;
        drop(writer);
        drop(reader);
        fs::rename(&tmp_path, &gz_path)?;
        let _ = fs::remove_file(part_path);
        Ok(gz_path)
    })();

    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    result
}

/// Thread-safe log writer that holds an exclusive lock on its active plain
/// `.log` file and rolls completed chunks to background-gzipped `.part<N>.log.gz`
/// siblings once `max_bytes` is reached.
#[derive(Clone)]
pub struct RollingLogWriter {
    state: Arc<Mutex<RollingState>>,
}

struct RollingState {
    active_path: PathBuf,
    max_bytes: u64,
    bytes_written: u64,
    next_part: u32,
    file: Option<File>,
    compress_threads: Vec<JoinHandle<()>>,
}

impl RollingLogWriter {
    /// Open (or create) `active_path`, acquire a non-blocking exclusive lock,
    /// and configure active size rolling at `max_bytes` (0 disables rolling).
    pub fn open(active_path: PathBuf, max_bytes: u64) -> io::Result<Self> {
        if let Some(parent) = active_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = open_locked_log(&active_path)?;
        let bytes_written = file.metadata().map(|m| m.len()).unwrap_or(0);
        Ok(Self {
            state: Arc::new(Mutex::new(RollingState {
                active_path,
                max_bytes,
                bytes_written,
                next_part: 1,
                file: Some(file),
                compress_threads: Vec::new(),
            })),
        })
    }

    /// Return the path of the active uncompressed log file.
    pub fn path(&self) -> PathBuf {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active_path
            .clone()
    }

    /// Join and drain all background gzip compression threads spawned by rolls.
    pub fn wait_for_compression(&self) {
        let handles = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut state.compress_threads)
        };
        for handle in handles {
            let _ = handle.join();
        }
    }
}

impl RollingState {
    fn write_bytes(&mut self, buf: &[u8]) -> io::Result<usize> {
        let Some(file) = self.file.as_mut() else {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "active log file is closed",
            ));
        };
        let written = file.write(buf)?;
        self.bytes_written = self.bytes_written.saturating_add(written as u64);
        if self.max_bytes > 0 && self.bytes_written >= self.max_bytes {
            let _ = self.roll();
        }
        Ok(written)
    }

    fn flush_file(&mut self) -> io::Result<()> {
        if let Some(file) = self.file.as_mut() {
            file.flush()?;
        }
        Ok(())
    }

    fn roll(&mut self) -> io::Result<()> {
        if let Some(mut old_file) = self.file.take() {
            let _ = old_file.flush();
            // Explicitly drop before rename so Windows releases the file handle
            // and advisory lock.
            drop(old_file);
        }

        let part_path = part_log_path(&self.active_path, self.next_part);
        self.next_part = self.next_part.saturating_add(1);

        if let Err(err) = fs::rename(&self.active_path, &part_path) {
            if let Ok(reopened) = open_locked_log(&self.active_path) {
                self.file = Some(reopened);
            }
            return Err(err);
        }

        let fresh = open_locked_log(&self.active_path)?;
        self.bytes_written = 0;
        self.file = Some(fresh);

        self.compress_threads.retain(|h| !h.is_finished());
        if let Ok(handle) = thread::Builder::new()
            .name("diffuse-log-gz".to_string())
            .spawn(move || {
                let _ = compress_log_file(&part_path);
            })
        {
            self.compress_threads.push(handle);
        }
        Ok(())
    }
}

fn open_locked_log(path: &Path) -> io::Result<File> {
    let file = File::options()
        .create(true)
        .append(true)
        .read(true)
        .open(path)?;
    // Best-effort advisory lock: another process will probe via `try_lock()`
    // during pruning and skip this file while held.
    let _ = file.try_lock();
    Ok(file)
}

impl Write for RollingLogWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .write_bytes(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .flush_file()
    }
}

/// Per-event writer handle yielded by [`RollingLogWriter`]'s [`MakeWriter`].
pub struct RollingLogHandle(Arc<Mutex<RollingState>>);

impl Write for RollingLogHandle {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .write_bytes(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .flush_file()
    }
}

impl<'a> MakeWriter<'a> for RollingLogWriter {
    type Writer = RollingLogHandle;

    fn make_writer(&'a self) -> Self::Writer {
        RollingLogHandle(Arc::clone(&self.state))
    }
}
