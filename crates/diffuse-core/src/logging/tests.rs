use std::{
    fs,
    io::{self, Write},
    sync::{Arc, Mutex, MutexGuard},
};

use tracing::{info, info_span};
use tracing_subscriber::fmt::MakeWriter;

use super::*;

#[derive(Clone)]
struct SharedWriter(Arc<Mutex<Vec<u8>>>);

struct SharedWriterGuard<'a>(MutexGuard<'a, Vec<u8>>);

impl<'a> Write for SharedWriterGuard<'a> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl<'a> MakeWriter<'a> for SharedWriter {
    type Writer = SharedWriterGuard<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        SharedWriterGuard(self.0.lock().unwrap())
    }
}

#[derive(Debug)]
#[allow(dead_code)]
struct DummyMetrics {
    stat: String,
    mmap: String,
}

#[test]
fn test_log_format_no_spaces_in_structs() {
    let buf = Arc::new(Mutex::new(Vec::new()));
    let writer = SharedWriter(buf.clone());

    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .with_ansi(false)
        .without_time()
        .with_target(false)
        .fmt_fields(LogFieldFormatter)
        .event_format(LogFormat {
            max_head_spans: 2,
            max_tail_spans: 2,
        });

    let subscriber = Registry::default().with(fmt_layer);

    tracing::subscriber::with_default(subscriber, || {
        let metrics = DummyMetrics {
            stat: "1.2ms".to_string(),
            mmap: "40us".to_string(),
        };

        let span = info_span!("test_span", metrics = ?metrics, id = 42);
        let _guard = span.enter();

        info!(test_val = 123, "this is a test");
    });

    let output_bytes = buf.lock().unwrap().clone();
    let output = String::from_utf8_lossy(&output_bytes);

    assert!(
        output.contains(
            "test_span[metrics:DummyMetrics { stat: \"1.2ms\", mmap: \"40us\" }, id:42]: "
        ),
        "Span formatting is incorrect. Output was: {}",
        output
    );

    assert!(
        output.contains("test_val:123"),
        "Event formatting is incorrect. Output was: {}",
        output
    );

    assert!(
        output.contains("this is a test"),
        "Message is missing. Output was: {}",
        output
    );

    assert!(
        !output.contains("message:"),
        "Output still contains 'message:' prefix: {}",
        output
    );
}

#[test]
fn test_log_format_nested_spans() {
    let buf = Arc::new(Mutex::new(Vec::new()));
    let writer = SharedWriter(buf.clone());

    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .with_ansi(false)
        .without_time()
        .with_target(false)
        .fmt_fields(LogFieldFormatter)
        .event_format(LogFormat {
            max_head_spans: 2,
            max_tail_spans: 2,
        });

    let subscriber = Registry::default().with(fmt_layer);

    tracing::subscriber::with_default(subscriber, || {
        let outer_span = info_span!("outer_span", outer_id = 1);
        let _outer_guard = outer_span.enter();

        let inner_span = info_span!("inner_span", inner_id = 2);
        let _inner_guard = inner_span.enter();

        info!(test_val = 456, "nested message");
    });

    let output_bytes = buf.lock().unwrap().clone();
    let output = String::from_utf8_lossy(&output_bytes);

    assert!(
        output.contains(
            "outer_span[outer_id:1]:inner_span[inner_id:2]: nested message, test_val:456"
        ),
        "Nested span formatting is incorrect. Output was: {}",
        output
    );
}

#[test]
fn test_log_format_empty_span_fields() {
    let buf = Arc::new(Mutex::new(Vec::new()));
    let writer = SharedWriter(buf.clone());

    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .with_ansi(false)
        .without_time()
        .with_target(false)
        .fmt_fields(LogFieldFormatter)
        .event_format(LogFormat {
            max_head_spans: 2,
            max_tail_spans: 2,
        });

    let subscriber = Registry::default().with(fmt_layer);

    tracing::subscriber::with_default(subscriber, || {
        let span = info_span!("empty_span");
        let _guard = span.enter();

        info!("message with empty span");
    });

    let output_bytes = buf.lock().unwrap().clone();
    let output = String::from_utf8_lossy(&output_bytes);

    assert!(
        output.contains("empty_span: message with empty span"),
        "Empty span formatting is incorrect (should not contain []). Output was: {}",
        output
    );
}

#[test]
fn test_log_format_file_line_level() {
    let buf = Arc::new(Mutex::new(Vec::new()));
    let writer = SharedWriter(buf.clone());

    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .with_ansi(false)
        .without_time()
        .with_target(false)
        .fmt_fields(LogFieldFormatter)
        .event_format(LogFormat {
            max_head_spans: 2,
            max_tail_spans: 2,
        });

    let subscriber = Registry::default().with(fmt_layer);

    tracing::subscriber::with_default(subscriber, || {
        info!("just checking file and line");
    });

    let output_bytes = buf.lock().unwrap().clone();
    let output = String::from_utf8_lossy(&output_bytes);

    assert!(
        output.contains("logging/tests.rs:"),
        "Missing file name formatting. Output was: {}",
        output
    );
    assert!(
        output.contains(": INFO just checking file and line"),
        "Missing log level or message formatting. Output was: {}",
        output
    );
}

#[test]
fn test_log_format_truncated_spans() {
    let buf = Arc::new(Mutex::new(Vec::new()));
    let writer = SharedWriter(buf.clone());

    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .with_ansi(false)
        .without_time()
        .with_target(false)
        .fmt_fields(LogFieldFormatter)
        .event_format(LogFormat {
            max_head_spans: 2,
            max_tail_spans: 2,
        });

    let subscriber = Registry::default().with(fmt_layer);

    tracing::subscriber::with_default(subscriber, || {
        let span1 = info_span!("span1");
        let _g1 = span1.enter();
        let span2 = info_span!("span2");
        let _g2 = span2.enter();
        let span3 = info_span!("span3");
        let _g3 = span3.enter();
        let span4 = info_span!("span4");
        let _g4 = span4.enter();
        let span5 = info_span!("span5");
        let _g5 = span5.enter();

        info!("deeply nested message");
    });

    let output_bytes = buf.lock().unwrap().clone();
    let output = String::from_utf8_lossy(&output_bytes);

    assert!(
        output.contains("span1:span2:...:span4:span5: deeply nested message"),
        "Truncated span formatting is incorrect. Output was: {}",
        output
    );
}

#[test]
fn test_log_format_truncated_spans_zero_head() {
    let buf = Arc::new(Mutex::new(Vec::new()));
    let writer = SharedWriter(buf.clone());

    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .with_ansi(false)
        .without_time()
        .with_target(false)
        .fmt_fields(LogFieldFormatter)
        .event_format(LogFormat {
            max_head_spans: 0,
            max_tail_spans: 2,
        });

    let subscriber = Registry::default().with(fmt_layer);

    tracing::subscriber::with_default(subscriber, || {
        let span1 = info_span!("span1");
        let _g1 = span1.enter();
        let span2 = info_span!("span2");
        let _g2 = span2.enter();
        let span3 = info_span!("span3");
        let _g3 = span3.enter();

        info!("message");
    });

    let output_bytes = buf.lock().unwrap().clone();
    let output = String::from_utf8_lossy(&output_bytes);

    assert!(
        output.contains("...:span2:span3: message"),
        "Zero head span formatting is incorrect. Output was: {}",
        output
    );
}

#[test]
fn test_log_format_truncated_spans_zero_tail() {
    let buf = Arc::new(Mutex::new(Vec::new()));
    let writer = SharedWriter(buf.clone());

    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .with_ansi(false)
        .without_time()
        .with_target(false)
        .fmt_fields(LogFieldFormatter)
        .event_format(LogFormat {
            max_head_spans: 2,
            max_tail_spans: 0,
        });

    let subscriber = Registry::default().with(fmt_layer);

    tracing::subscriber::with_default(subscriber, || {
        let span1 = info_span!("span1");
        let _g1 = span1.enter();
        let span2 = info_span!("span2");
        let _g2 = span2.enter();
        let span3 = info_span!("span3");
        let _g3 = span3.enter();

        info!("message");
    });

    let output_bytes = buf.lock().unwrap().clone();
    let output = String::from_utf8_lossy(&output_bytes);

    assert!(
        output.contains("span1:span2:...: message"),
        "Zero tail span formatting is incorrect. Output was: {}",
        output
    );
}

#[test]
fn test_init_tracing_subscriber_file_output() {
    let temp_file = tempfile::NamedTempFile::new().unwrap();
    let path = temp_file.path().to_str().unwrap().to_string();

    let file = File::options()
        .create(true)
        .append(true)
        .open(&path)
        .unwrap();
    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_writer(Arc::new(file))
        .with_ansi(false)
        .without_time()
        .with_target(false)
        .fmt_fields(LogFieldFormatter)
        .event_format(LogFormat {
            max_head_spans: 2,
            max_tail_spans: 2,
        });

    let subscriber = Registry::default().with(fmt_layer);
    tracing::subscriber::with_default(subscriber, || {
        info!("test event to file");
    });

    let content = fs::read_to_string(&path).unwrap();
    assert!(
        content.contains("test event to file"),
        "Got content: '{content}'"
    );
}

#[test]
fn test_log_format_unquoted_messages_and_return_spacing() {
    let buf = Arc::new(Mutex::new(Vec::new()));
    let writer = SharedWriter(buf.clone());

    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .with_ansi(false)
        .without_time()
        .with_target(false)
        .fmt_fields(LogFieldFormatter)
        .event_format(LogFormat {
            max_head_spans: 2,
            max_tail_spans: 2,
        });

    let subscriber = Registry::default().with(fmt_layer);

    tracing::subscriber::with_default(subscriber, || {
        info!("enter");
        info!("close");
        info!(r#return = "ok", "completed");
    });

    let output_bytes = buf.lock().unwrap().clone();
    let output = String::from_utf8_lossy(&output_bytes);

    // enter and close mapped to unicode symbols without quotes
    assert!(output.contains(": INFO ▶\n"), "Output was: {output}");
    assert!(output.contains(": INFO ◀\n"), "Output was: {output}");
    assert!(
        output.contains("completed, return: ok"),
        "Output was: {output}"
    );
}

#[test]
fn test_default_log_dir_macos() {
    let dir = default_log_dir_for(
        "macos",
        |var| {
            if var == "HOME" {
                Some("/Users/testuser".into())
            } else {
                None
            }
        },
        |_| false,
    )
    .unwrap();
    assert_eq!(
        dir,
        PathBuf::from("/Users/testuser/Library/Logs/diffuse/logs")
    );
}

#[test]
fn test_default_log_dir_windows_localappdata() {
    let dir = default_log_dir_for(
        "windows",
        |var| {
            if var == "LOCALAPPDATA" {
                Some("C:/Users/testuser/AppData/Local".into())
            } else {
                None
            }
        },
        |_| false,
    )
    .unwrap();
    assert_eq!(
        dir,
        PathBuf::from("C:/Users/testuser/AppData/Local")
            .join("diffuse")
            .join("logs")
    );
}

#[test]
fn test_default_log_dir_windows_userprofile_fallback() {
    let dir = default_log_dir_for(
        "windows",
        |var| {
            if var == "USERPROFILE" {
                Some("C:/Users/testuser".into())
            } else {
                None
            }
        },
        |_| false,
    )
    .unwrap();
    assert_eq!(
        dir,
        PathBuf::from("C:/Users/testuser")
            .join("AppData")
            .join("Local")
            .join("diffuse")
            .join("logs")
    );
}

#[test]
fn test_default_log_dir_linux_xdg_state_home() {
    let dir = default_log_dir_for(
        "linux",
        |var| {
            if var == "XDG_STATE_HOME" {
                Some("/custom/state".into())
            } else {
                None
            }
        },
        |_| false,
    )
    .unwrap();
    assert_eq!(dir, PathBuf::from("/custom/state/diffuse/logs"));
}

#[test]
fn test_default_log_dir_linux_xdg_data_home() {
    let dir = default_log_dir_for(
        "linux",
        |var| {
            if var == "XDG_DATA_HOME" {
                Some("/custom/share".into())
            } else {
                None
            }
        },
        |_| false,
    )
    .unwrap();
    assert_eq!(dir, PathBuf::from("/custom/share/diffuse/logs"));
}

#[test]
fn test_default_log_dir_linux_share_exists() {
    let dir = default_log_dir_for(
        "linux",
        |var| {
            if var == "HOME" {
                Some("/home/testuser".into())
            } else {
                None
            }
        },
        |p| p == Path::new("/home/testuser/.share"),
    )
    .unwrap();
    assert_eq!(dir, PathBuf::from("/home/testuser/.share/diffuse/logs"));
}

#[test]
fn test_default_log_dir_linux_local_state_default() {
    let dir = default_log_dir_for(
        "linux",
        |var| {
            if var == "HOME" {
                Some("/home/testuser".into())
            } else {
                None
            }
        },
        |p| p == Path::new("/home/testuser/.local/state"),
    )
    .unwrap();
    assert_eq!(
        dir,
        PathBuf::from("/home/testuser/.local/state/diffuse/logs")
    );
}

#[test]
fn test_default_state_and_log_dir_none_when_no_env() {
    assert!(default_state_dir_for("linux", |_| None, |_| false).is_none());
    assert!(default_state_dir_for("macos", |_| None, |_| false).is_none());
    assert!(default_state_dir_for("windows", |_| None, |_| false).is_none());
    assert!(default_log_dir_for("linux", |_| None, |_| false).is_none());
}

#[test]
fn test_logging_constants_and_filter_enabled() {
    assert_eq!(MAX_LOG_FILE_BYTES, 50 * 1024 * 1024);
    assert_eq!(DEFAULT_PRUNE_DAYS, 7);

    assert!(!is_filter_enabled(&build_env_filter(None, None)));
    assert!(!is_filter_enabled(&build_env_filter(Some("off"), None)));
    assert!(!is_filter_enabled(&build_env_filter(Some(""), None)));
    assert!(!is_filter_enabled(&build_env_filter(
        Some("off"),
        Some("debug")
    )));
    assert!(is_filter_enabled(&build_env_filter(None, Some("info"))));
    assert!(is_filter_enabled(&build_env_filter(
        Some("diffuse_core=trace"),
        None
    )));
}

#[test]
fn test_utc_timestamp_and_session_filename() {
    use std::time::{Duration, UNIX_EPOCH};

    assert_eq!(format_utc_timestamp(UNIX_EPOCH), "1970-01-01T00-00-00");
    // 2024-02-29T23:59:59Z
    let leap = UNIX_EPOCH + Duration::from_secs(1_709_251_199);
    assert_eq!(format_utc_timestamp(leap), "2024-02-29T23-59-59");
    // 2026-12-28T15:55:22Z
    let dec2026 = UNIX_EPOCH + Duration::from_secs(1_798_473_322);
    assert_eq!(format_utc_timestamp(dec2026), "2026-12-28T15-55-22");

    let local = format_local_timestamp(dec2026);
    let local_next = format_local_timestamp(dec2026 + Duration::from_secs(1));
    assert_eq!(local.len(), 19, "expected YYYY-MM-DDTHH-MM-SS: {local}");
    let bytes = local.as_bytes();
    assert_eq!(bytes[4], b'-');
    assert_eq!(bytes[7], b'-');
    assert_eq!(bytes[10], b'T');
    assert_eq!(bytes[13], b'-');
    assert_eq!(bytes[16], b'-');
    assert_ne!(local, local_next);

    #[cfg(unix)]
    {
        let secs = 1_798_473_322u64.try_into().unwrap();
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let res = unsafe { libc::localtime_r(&secs, &mut tm) };
        assert!(!res.is_null());
        let expected_local = format!(
            "{:04}-{:02}-{:02}T{:02}-{:02}-{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        );
        assert_eq!(local, expected_local);
        if tm.tm_gmtoff != 0 {
            assert_ne!(local, format_utc_timestamp(dec2026));
        }
    }

    assert_eq!(
        session_log_filename(dec2026, 4242),
        format!("diffuse-{local}-4242.log")
    );
}

#[test]
fn test_rolling_log_writer_locks_rolls_gzips_and_leaves_active_plain() {
    use std::fs::TryLockError;
    use std::io::{Read, Write};

    let tmp = tempfile::tempdir().unwrap();
    let active_path = tmp.path().join("diffuse-2026-12-28T00-00-00-7.log");
    let mut writer = RollingLogWriter::open(active_path.clone(), 128).unwrap();
    assert_eq!(writer.path(), active_path);

    let probe = File::options()
        .read(true)
        .write(true)
        .open(&active_path)
        .unwrap();
    assert!(matches!(probe.try_lock(), Err(TryLockError::WouldBlock)));
    drop(probe);

    let chunk1 = "a".repeat(130);
    let chunk2 = "b".repeat(140);
    let tail = "final-active-tail\n";

    writer.write_all(chunk1.as_bytes()).unwrap();
    writer.write_all(chunk2.as_bytes()).unwrap();
    writer.write_all(tail.as_bytes()).unwrap();
    writer.wait_for_compression();
    drop(writer);

    let part1_raw = part_log_path(&active_path, 1);
    let part2_raw = part_log_path(&active_path, 2);
    let part1_gz = PathBuf::from(format!("{}.gz", part1_raw.display()));
    let part2_gz = PathBuf::from(format!("{}.gz", part2_raw.display()));

    assert!(!part1_raw.exists(), "rolled part 1 raw log must be removed");
    assert!(!part2_raw.exists(), "rolled part 2 raw log must be removed");
    assert!(part1_gz.exists(), "rolled part 1 must be gzipped");
    assert!(part2_gz.exists(), "rolled part 2 must be gzipped");

    for (gz_path, expected) in [(&part1_gz, chunk1), (&part2_gz, chunk2)] {
        let mut decoder = flate2::read::GzDecoder::new(File::open(gz_path).unwrap());
        let mut decoded = String::new();
        decoder.read_to_string(&mut decoded).unwrap();
        assert_eq!(decoded, expected);
    }

    assert_eq!(fs::read_to_string(&active_path).unwrap(), tail);
}

#[test]
fn test_prune_scan_lock_skip_delete_and_format_bytes() {
    use std::time::{Duration, SystemTime};

    assert!(is_managed_log_file(
        Path::new("diffuse-2026-01-01.log"),
        true
    ));
    assert!(is_managed_log_file(
        Path::new("diffuse-2026-01-01.part1.log.gz"),
        true
    ));
    assert!(!is_managed_log_file(Path::new("notes.json"), true));
    assert!(!is_managed_log_file(Path::new("other.log"), true));
    assert!(!is_managed_log_file(
        Path::new("diffuse-2026-01-01.log.gz.tmp"),
        true
    ));
    assert!(is_managed_log_file(Path::new("diffuse.log"), false));
    assert!(!is_managed_log_file(Path::new("notes.json"), false));

    let tmp = tempfile::tempdir().unwrap();
    let state_dir = tmp.path();
    let logs_dir = state_dir.join("logs");
    fs::create_dir_all(&logs_dir).unwrap();

    let old_log = logs_dir.join("diffuse-2026-01-01T00-00-00-1.log");
    let old_gz = logs_dir.join("diffuse-2026-01-01T00-00-00-1.part1.log.gz");
    let locked_log = logs_dir.join("diffuse-2026-01-01T00-00-00-2.log");
    let other_log = logs_dir.join("unrelated.log");
    let legacy_log = state_dir.join("diffuse.log");
    let notes = state_dir.join("notes.json");

    fs::write(&old_log, "12345").unwrap();
    fs::write(&old_gz, "6789").unwrap();
    fs::write(&locked_log, "active").unwrap();
    fs::write(&other_log, "ignore").unwrap();
    fs::write(&legacy_log, "old-legacy").unwrap();
    fs::write(&notes, "{}").unwrap();

    let lock_handle = File::options()
        .read(true)
        .write(true)
        .open(&locked_log)
        .unwrap();
    lock_handle.try_lock().unwrap();

    let now = SystemTime::now();
    let fresh_scan = scan_prunable_logs(state_dir, 7, now).unwrap();
    assert!(fresh_scan.candidates.is_empty());
    assert_eq!(fresh_scan.skipped_active, 0);

    let future = now + Duration::from_secs(10 * 86_400);
    let old_scan = scan_prunable_logs(state_dir, 7, future).unwrap();
    let old_paths: Vec<PathBuf> = old_scan.candidates.iter().map(|c| c.path.clone()).collect();
    assert_eq!(
        old_paths,
        vec![legacy_log.clone(), old_log.clone(), old_gz.clone()]
    );
    assert_eq!(old_scan.skipped_active, 1);

    let zero_days_scan = scan_prunable_logs(state_dir, 0, now).unwrap();
    assert_eq!(zero_days_scan.candidates.len(), 3);
    assert_eq!(zero_days_scan.skipped_active, 1);

    let report = delete_pruned_logs(&old_scan.candidates).unwrap();
    assert_eq!(report.deleted_files, 3);
    assert_eq!(report.freed_bytes, 5 + 4 + 10);
    assert!(!old_log.exists());
    assert!(!old_gz.exists());
    assert!(!legacy_log.exists());
    assert!(locked_log.exists());
    assert!(other_log.exists());
    assert!(notes.exists());
    drop(lock_handle);

    assert_eq!(format_bytes(0), "0 B");
    assert_eq!(format_bytes(512), "512 B");
    assert_eq!(format_bytes(1024), "1.0 KB");
    assert_eq!(format_bytes(50 * 1024 * 1024), "50.0 MB");
    assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.00 GB");
}
