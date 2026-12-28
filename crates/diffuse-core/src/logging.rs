//! Structured Tokio Tracing & Logging Infrastructure.
//!
//! Provides compact hierarchical span formatting, per-instance session log
//! files with active size-triggered rolling and background gzip compression,
//! log pruning helpers, multi-target log dispatching (file, Unix domain socket,
//! TCP stream, or stderr), and zero-overhead filtering.

use std::{
    env,
    fmt::{self, Debug},
    fs::{self, File},
    io,
    net::TcpStream,
    path::{Path, PathBuf},
    process,
    sync::Arc,
    time::SystemTime,
};

use tracing_subscriber::{
    EnvFilter,
    filter::LevelFilter,
    fmt::{FormatFields, FormattedFields, format::Writer, writer::BoxMakeWriter},
    layer::SubscriberExt,
    registry::{LookupSpan, Registry},
    util::SubscriberInitExt,
};

pub mod prune;
pub mod rotate;

pub use prune::*;
pub use rotate::*;

/// Build an [`EnvFilter`] from optional `DIFFUSE_LOG` / `RUST_LOG` values,
/// defaulting to [`LevelFilter::OFF`].
pub fn build_env_filter(diffuse_log: Option<&str>, rust_log: Option<&str>) -> EnvFilter {
    let directive = diffuse_log.or(rust_log).unwrap_or("");
    EnvFilter::builder()
        .with_default_directive(LevelFilter::OFF.into())
        .parse_lossy(directive)
}

/// Returns `true` if `filter` can emit at least one level above
/// [`LevelFilter::OFF`].
pub fn is_filter_enabled(filter: &EnvFilter) -> bool {
    filter
        .max_level_hint()
        .is_none_or(|level| level != LevelFilter::OFF)
}

/// Initialize global tracing subscriber for structured log events and spans.
///
/// When neither `DIFFUSE_LOG` nor `RUST_LOG` enables any level above `OFF`,
/// this returns immediately without creating or opening any log file.
///
/// Reads destination from `DIFFUSE_LOG_FILE` (or `RUST_LOG_FILE` fallback):
/// - `tcp:<addr>`: connects to TCP socket
/// - `unix:<path>`: connects to Unix domain socket
/// - `<path>`: appends to specified file verbatim (no rolling)
/// - unset: opens a per-instance plain `.log` file under the platform logs
///   directory (`<state_dir>/logs/diffuse-<YYYY-MM-DDTHH-MM-SS>-<pid>.log`,
///   using local wall-clock time without a timezone suffix),
///   rolling finished chunks to `.part<N>.log.gz` once they reach
///   [`MAX_LOG_FILE_BYTES`] (leaving the active file uncompressed on exit), or
///   falls back to `stderr`.
///   - Linux/Unix: `$XDG_STATE_HOME/diffuse/logs`,
///     `~/.local/state/diffuse/logs`, or `~/.share/diffuse/logs`
///   - macOS: `~/Library/Logs/diffuse/logs`
///   - Windows: `%LOCALAPPDATA%\diffuse\logs`
pub fn init_tracing_subscriber() -> io::Result<()> {
    let diffuse_log = env::var("DIFFUSE_LOG").ok();
    let rust_log = env::var("RUST_LOG").ok();
    let env_filter = build_env_filter(diffuse_log.as_deref(), rust_log.as_deref());
    if !is_filter_enabled(&env_filter) {
        return Ok(());
    }

    let log_target = env::var("DIFFUSE_LOG_FILE").or_else(|_| env::var("RUST_LOG_FILE"));

    let writer = if let Ok(log_path) = log_target {
        if let Some(tcp_addr) = log_path.strip_prefix("tcp:") {
            let stream = TcpStream::connect(tcp_addr)?;
            BoxMakeWriter::new(Arc::new(stream))
        } else if let Some(socket_path) = log_path.strip_prefix("unix:") {
            #[cfg(unix)]
            {
                use std::os::unix::net::UnixStream;
                let stream = UnixStream::connect(socket_path)?;
                BoxMakeWriter::new(Arc::new(stream))
            }
            #[cfg(not(unix))]
            {
                let _ = socket_path;
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "Unix domain sockets are not supported on this platform",
                ));
            }
        } else {
            let path = Path::new(&log_path);
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let file = File::options().create(true).append(true).open(path)?;
            BoxMakeWriter::new(Arc::new(file))
        }
    } else if let Some(log_dir) = default_log_dir() {
        let session_path = log_dir.join(session_log_filename(SystemTime::now(), process::id()));
        match RollingLogWriter::open(session_path, MAX_LOG_FILE_BYTES) {
            Ok(rolling) => BoxMakeWriter::new(rolling),
            Err(_) => BoxMakeWriter::new(Arc::new(io::stderr())),
        }
    } else {
        BoxMakeWriter::new(Arc::new(io::stderr()))
    };

    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .with_ansi(false)
        .without_time()
        .with_target(false)
        .with_span_events(
            tracing_subscriber::fmt::format::FmtSpan::ENTER
                | tracing_subscriber::fmt::format::FmtSpan::CLOSE,
        )
        .fmt_fields(LogFieldFormatter)
        .event_format(LogFormat {
            max_head_spans: 2,
            max_tail_spans: 2,
        });

    let _ = Registry::default()
        .with(env_filter)
        .with(fmt_layer)
        .try_init();

    Ok(())
}

/// Returns the platform-appropriate diffuse state directory:
/// - macOS: `~/Library/Logs/diffuse`
/// - Windows: `%LOCALAPPDATA%\diffuse`
/// - Linux/Unix: `$XDG_STATE_HOME/diffuse`, `$XDG_DATA_HOME/diffuse`,
///   `~/.local/state/diffuse`, or `~/.share/diffuse`
pub fn default_state_dir() -> Option<PathBuf> {
    default_state_dir_for(
        env::consts::OS,
        |var| env::var(var).ok(),
        |path| path.is_dir(),
    )
}

/// Pure resolution logic for the default diffuse state directory across
/// operating systems.
pub fn default_state_dir_for(
    target_os: &str,
    env_var: impl Fn(&str) -> Option<String>,
    dir_exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    match target_os {
        "macos" => {
            if let Some(home) = env_var("HOME") {
                return Some(
                    PathBuf::from(home)
                        .join("Library")
                        .join("Logs")
                        .join("diffuse"),
                );
            }
        }
        "windows" => {
            if let Some(local_app_data) = env_var("LOCALAPPDATA") {
                return Some(PathBuf::from(local_app_data).join("diffuse"));
            }
            if let Some(user_profile) = env_var("USERPROFILE") {
                return Some(
                    PathBuf::from(user_profile)
                        .join("AppData")
                        .join("Local")
                        .join("diffuse"),
                );
            }
        }
        _ => {
            // Linux & other Unix platforms (following XDG State / Data
            // specifications)
            if let Some(state_home) = env_var("XDG_STATE_HOME")
                && !state_home.is_empty()
            {
                return Some(PathBuf::from(state_home).join("diffuse"));
            }
            if let Some(data_home) = env_var("XDG_DATA_HOME")
                && !data_home.is_empty()
            {
                return Some(PathBuf::from(data_home).join("diffuse"));
            }
            if let Some(home) = env_var("HOME") {
                let home_path = PathBuf::from(home);
                let share = home_path.join(".share");
                let local_state = home_path.join(".local").join("state");

                if dir_exists(&share) && !dir_exists(&local_state) {
                    return Some(share.join("diffuse"));
                }
                return Some(local_state.join("diffuse"));
            }
        }
    }
    None
}

/// Returns the platform-appropriate directory for per-instance session log
/// files (`<state_dir>/logs`).
pub fn default_log_dir() -> Option<PathBuf> {
    default_state_dir().map(|dir| dir.join("logs"))
}

/// Pure resolution logic for the default session logs directory across
/// operating systems.
pub fn default_log_dir_for(
    target_os: &str,
    env_var: impl Fn(&str) -> Option<String>,
    dir_exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    default_state_dir_for(target_os, env_var, dir_exists).map(|dir| dir.join("logs"))
}

/// Custom log event formatter rendering compact file paths and truncated span
/// chains.
pub struct LogFormat {
    pub max_head_spans: usize,
    pub max_tail_spans: usize,
}

impl<S, N> tracing_subscriber::fmt::FormatEvent<S, N> for LogFormat
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &tracing_subscriber::fmt::FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &tracing::Event<'_>,
    ) -> fmt::Result {
        let meta = event.metadata();

        if let Some(file) = meta.file() {
            let parts: Vec<String> = Path::new(file)
                .components()
                .rev()
                .take(2)
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            let display = parts.into_iter().rev().collect::<Vec<_>>().join("/");
            write!(writer, "{}", display)?;
            if let Some(line) = meta.line() {
                write!(writer, ":{}", line)?;
            }
            write!(writer, ": ")?;
        }

        write!(writer, "{} ", meta.level())?;

        if let Some(scope) = ctx.event_scope() {
            let spans: Vec<_> = scope.from_root().collect();
            let has_spans = !spans.is_empty();

            if spans.len() <= self.max_head_spans + self.max_tail_spans {
                for span in spans {
                    write!(writer, "{}", span.name())?;
                    if let Some(fields) = span.extensions().get::<FormattedFields<N>>()
                        && !fields.is_empty()
                    {
                        write!(writer, "[{}]", fields.as_str())?;
                    }
                    write!(writer, ":")?;
                }
            } else {
                for span in &spans[0..self.max_head_spans] {
                    write!(writer, "{}", span.name())?;
                    if let Some(fields) = span.extensions().get::<FormattedFields<N>>()
                        && !fields.is_empty()
                    {
                        write!(writer, "[{}]", fields.as_str())?;
                    }
                    write!(writer, ":")?;
                }

                if self.max_head_spans > 0 || self.max_tail_spans > 0 {
                    write!(writer, "...:")?;
                }

                for span in &spans[spans.len() - self.max_tail_spans..] {
                    write!(writer, "{}", span.name())?;
                    if let Some(fields) = span.extensions().get::<FormattedFields<N>>()
                        && !fields.is_empty()
                    {
                        write!(writer, "[{}]", fields.as_str())?;
                    }
                    write!(writer, ":")?;
                }
            }
            if has_spans {
                write!(writer, " ")?;
            }
        }

        ctx.format_fields(writer.by_ref(), event)?;
        writeln!(writer)
    }
}

/// Formatter for fields within spans and events.
pub struct LogFieldFormatter;

impl<'writer> tracing_subscriber::fmt::FormatFields<'writer> for LogFieldFormatter {
    fn format_fields<R: tracing_subscriber::field::RecordFields>(
        &self,
        writer: Writer<'writer>,
        fields: R,
    ) -> fmt::Result {
        let mut visitor = LogFieldVisitor {
            writer,
            first: true,
        };
        fields.record(&mut visitor);
        Ok(())
    }
}

struct LogFieldVisitor<'writer> {
    writer: Writer<'writer>,
    first: bool,
}

impl<'writer> tracing::field::Visit for LogFieldVisitor<'writer> {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if !self.first {
            let _ = write!(self.writer, ", ");
        }
        self.first = false;

        if field.name() == "message" {
            let msg = match value {
                "enter" => "▶",
                "close" => "◀",
                other => other,
            };
            let _ = write!(self.writer, "{}", msg);
        } else if field.name() == "return" {
            let _ = write!(self.writer, "return: {}", value);
        } else {
            let _ = write!(self.writer, "{}:{}", field.name(), value);
        }
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn Debug) {
        if !self.first {
            let _ = write!(self.writer, ", ");
        }
        self.first = false;

        let value_str = format!("{:?}", value);
        if field.name() == "message" {
            let display_str = value_str
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(&value_str);
            let msg = match display_str {
                "enter" => "▶",
                "close" => "◀",
                other => other,
            };
            let _ = write!(self.writer, "{}", msg);
        } else if field.name() == "return" {
            let _ = write!(self.writer, "return: {}", value_str);
        } else {
            let _ = write!(self.writer, "{}:{}", field.name(), value_str);
        }
    }
}

#[cfg(test)]
mod tests;
