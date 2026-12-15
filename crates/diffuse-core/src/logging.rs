//! Structured Tokio Tracing & Logging Infrastructure.
//!
//! Provides compact hierarchical span formatting, multi-target log dispatching
//! (file, Unix domain socket, TCP stream, or stderr), and zero-overhead
//! filtering.

use std::{
    env,
    fmt::{self, Debug},
    fs::{self, File},
    io,
    net::TcpStream,
    path::{Path, PathBuf},
    sync::Arc,
};

use tracing_subscriber::{
    EnvFilter,
    filter::LevelFilter,
    fmt::{FormatFields, FormattedFields, format::Writer, writer::BoxMakeWriter},
    layer::SubscriberExt,
    registry::{LookupSpan, Registry},
    util::SubscriberInitExt,
};

/// Initialize global tracing subscriber for structured log events and spans.
///
/// Reads destination from `DIFFUSE_LOG_FILE` (or `RUST_LOG_FILE` fallback):
/// - `tcp:<addr>`: connects to TCP socket
/// - `unix:<path>`: connects to Unix domain socket
/// - `<path>`: appends to specified file
/// - unset: appends to the platform-appropriate default log path (or falls back
///   to `stderr`):
///   - Linux/Unix: `$XDG_STATE_HOME/diffuse/diffuse.log`,
///     `~/.local/state/diffuse/diffuse.log`, or `~/.share/diffuse/diffuse.log`
///   - macOS: `~/Library/Logs/diffuse/diffuse.log`
///   - Windows: `%LOCALAPPDATA%\diffuse\diffuse.log`
///
/// Default log filter is `LevelFilter::OFF` unless overridden by `DIFFUSE_LOG`
/// or `RUST_LOG`.
pub fn init_tracing_subscriber() -> io::Result<()> {
    let env_filter = if let Ok(val) = env::var("DIFFUSE_LOG") {
        EnvFilter::builder()
            .with_default_directive(LevelFilter::OFF.into())
            .parse_lossy(val)
    } else if let Ok(val) = env::var("RUST_LOG") {
        EnvFilter::builder()
            .with_default_directive(LevelFilter::OFF.into())
            .parse_lossy(val)
    } else {
        EnvFilter::builder()
            .with_default_directive(LevelFilter::OFF.into())
            .from_env_lossy()
    };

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
    } else if let Some(default_path) = default_log_path() {
        if let Some(parent) = default_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        match File::options()
            .create(true)
            .append(true)
            .open(&default_path)
        {
            Ok(file) => BoxMakeWriter::new(Arc::new(file)),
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

/// Returns the platform-appropriate default log file path:
/// - macOS: `~/Library/Logs/diffuse/diffuse.log`
/// - Windows: `%LOCALAPPDATA%\diffuse\diffuse.log`
/// - Linux/Unix: `$XDG_STATE_HOME/diffuse/diffuse.log`, or
///   `~/.local/state/diffuse/diffuse.log`, or `~/.share/diffuse/diffuse.log`
pub fn default_log_path() -> Option<PathBuf> {
    default_log_path_for(
        env::consts::OS,
        |var| env::var(var).ok(),
        |path| path.is_dir(),
    )
}

/// Pure resolution logic for the default log file path across operating
/// systems.
pub fn default_log_path_for(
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
                        .join("diffuse")
                        .join("diffuse.log"),
                );
            }
        }
        "windows" => {
            if let Some(local_app_data) = env_var("LOCALAPPDATA") {
                return Some(
                    PathBuf::from(local_app_data)
                        .join("diffuse")
                        .join("diffuse.log"),
                );
            }
            if let Some(user_profile) = env_var("USERPROFILE") {
                return Some(
                    PathBuf::from(user_profile)
                        .join("AppData")
                        .join("Local")
                        .join("diffuse")
                        .join("diffuse.log"),
                );
            }
        }
        _ => {
            // Linux & other Unix platforms (following XDG State / Data
            // specifications)
            if let Some(state_home) = env_var("XDG_STATE_HOME")
                && !state_home.is_empty()
            {
                return Some(
                    PathBuf::from(state_home)
                        .join("diffuse")
                        .join("diffuse.log"),
                );
            }
            if let Some(data_home) = env_var("XDG_DATA_HOME")
                && !data_home.is_empty()
            {
                return Some(PathBuf::from(data_home).join("diffuse").join("diffuse.log"));
            }
            if let Some(home) = env_var("HOME") {
                let home_path = PathBuf::from(home);
                let share = home_path.join(".share");
                let local_state = home_path.join(".local").join("state");

                if dir_exists(&share) && !dir_exists(&local_state) {
                    return Some(share.join("diffuse").join("diffuse.log"));
                }
                return Some(local_state.join("diffuse").join("diffuse.log"));
            }
        }
    }
    None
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
