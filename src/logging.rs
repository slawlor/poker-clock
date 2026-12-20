//! `tracing`-based logging: stderr by default (journald, Docker and
//! launchd all consume it), plus an optional append-only file sink
//! from `[logging] file`. User-facing CLI output (the listening
//! line, QR code, `config path`, …) is plain stdout and never goes
//! through here — see the call sites in main.rs/ops.rs.
//!
//! Filtering: `[logging] level` (or `--log-level`/`LOG_LEVEL`) sets
//! the default level; a `RUST_LOG`-style filter (`[logging] filter`,
//! `--log-filter`, or the `RUST_LOG` env var — flag/env beats
//! config) overrides it with per-target directives, e.g.
//! `poker_clock=debug,mdns_sd=warn`.
//!
//! Rotation is deliberately not built in: the file sink appends
//! forever, so point it at a path your OS log rotator manages
//! (logrotate/newsyslog) or a service manager's journal. Size-based
//! rotation arrives with the service-integration phase if needed;
//! `tracing-appender` was weighed and skipped for now to keep the
//! dependency tree small.

use crate::config::{LogFormat, LogLevel, Settings};
use std::io::IsTerminal;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

/// Parse `RUST_LOG`-style filter directives, with a clean error.
pub fn parse_filter(directives: &str) -> Result<EnvFilter, String> {
    EnvFilter::try_new(directives).map_err(|e| format!("invalid log filter {directives:?}: {e}"))
}

fn level_filter(level: LogLevel) -> EnvFilter {
    let name = match level {
        LogLevel::Error => "error",
        LogLevel::Warn => "warn",
        LogLevel::Info => "info",
        LogLevel::Debug => "debug",
        LogLevel::Trace => "trace",
    };
    // Scoped to this crate so dependency chatter stays out unless a
    // filter explicitly asks for it; warn+ from dependencies still
    // surfaces (a broken mDNS/TLS stack should not fail silently).
    EnvFilter::new(format!("warn,poker_clock={name}"))
}

/// The effective filter: explicit directives win over the level.
fn resolve_filter(settings: &Settings) -> Result<EnvFilter, String> {
    match &settings.log_filter {
        Some(directives) => parse_filter(directives),
        None => Ok(level_filter(settings.log_level)),
    }
}

/// Append-only file writer shared by every log event.
#[derive(Clone)]
struct FileWriter(Arc<Mutex<std::fs::File>>);

impl std::io::Write for FileWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.lock().unwrap().flush()
    }
}

impl<'a> MakeWriter<'a> for FileWriter {
    type Writer = Self;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

/// Open (creating parent directories) the log file for appending.
/// A path that cannot be opened is a startup error naming the path:
/// silently dropping the file sink a service config asked for would
/// hide exactly the logs someone went looking for.
fn open_log_file(path: &Path) -> anyhow::Result<std::fs::File> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| {
            anyhow::anyhow!("cannot create log file directory {}: {e}", parent.display())
        })?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| anyhow::anyhow!("cannot open log file {}: {e}", path.display()))
}

type BoxedLayer = Box<dyn Layer<tracing_subscriber::Registry> + Send + Sync>;

fn stderr_layer(format: LogFormat) -> BoxedLayer {
    // Colours only on a real terminal: piped/journald/Docker output
    // stays plain.
    let ansi = std::io::stderr().is_terminal();
    match format {
        LogFormat::Text => tracing_subscriber::fmt::layer()
            .with_writer(std::io::stderr)
            .with_ansi(ansi)
            .boxed(),
        LogFormat::Json => tracing_subscriber::fmt::layer()
            .json()
            .with_writer(std::io::stderr)
            .with_ansi(false)
            .boxed(),
    }
}

fn file_layer(format: LogFormat, file: std::fs::File) -> BoxedLayer {
    let writer = FileWriter(Arc::new(Mutex::new(file)));
    match format {
        LogFormat::Text => tracing_subscriber::fmt::layer()
            .with_writer(writer)
            .with_ansi(false)
            .boxed(),
        LogFormat::Json => tracing_subscriber::fmt::layer()
            .json()
            .with_writer(writer)
            .with_ansi(false)
            .boxed(),
    }
}

/// Install the global subscriber from resolved settings. Call once
/// at startup, before serving.
pub fn init(settings: &Settings) -> anyhow::Result<()> {
    let filter = resolve_filter(settings).map_err(anyhow::Error::msg)?;
    let mut layers: Vec<BoxedLayer> = Vec::new();
    if settings.log_stderr {
        layers.push(stderr_layer(settings.log_format));
    }
    if let Some(path) = &settings.log_file {
        layers.push(file_layer(settings.log_format, open_log_file(path)?));
    }
    // Boxed layers are `Layer<Registry>`, so they go on first and
    // the filter wraps the whole stack.
    let _ = tracing_subscriber::registry()
        .with(layers)
        .with(filter)
        .try_init();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::sync::Mutex as StdMutex;

    #[derive(Clone, Default)]
    struct Buffer(Arc<StdMutex<Vec<u8>>>);

    impl Buffer {
        fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
        }
    }

    impl std::io::Write for Buffer {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(buf)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for Buffer {
        type Writer = Self;
        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    fn capture(settings: &Settings, emit: impl FnOnce()) -> String {
        let buffer = Buffer::default();
        let layer = match settings.log_format {
            LogFormat::Text => tracing_subscriber::fmt::layer()
                .with_writer(buffer.clone())
                .with_ansi(false)
                .boxed(),
            LogFormat::Json => tracing_subscriber::fmt::layer()
                .json()
                .with_writer(buffer.clone())
                .with_ansi(false)
                .boxed(),
        };
        let subscriber = tracing_subscriber::registry()
            .with(layer)
            .with(resolve_filter(settings).unwrap());
        tracing::subscriber::with_default(subscriber, emit);
        buffer.text()
    }

    fn settings(level: LogLevel) -> Settings {
        Settings {
            log_level: level,
            ..Settings::default()
        }
    }

    #[test]
    fn level_filtering_gates_events() {
        let out = capture(&settings(LogLevel::Warn), || {
            tracing::info!("quiet info");
            tracing::warn!("loud warn");
            tracing::error!("loud error");
        });
        assert!(!out.contains("quiet info"), "{out}");
        assert!(
            out.contains("loud warn") && out.contains("loud error"),
            "{out}"
        );
        // Timestamps and levels are on the line.
        assert!(out.contains("WARN") && out.contains("ERROR"), "{out}");
    }

    #[test]
    fn filter_directives_override_level() {
        // Config/env filter wins over the configured level…
        let mut s = settings(LogLevel::Error);
        s.log_filter = Some("poker_clock=info".into());
        let out = capture(&s, || tracing::info!("filter lets info through"));
        assert!(out.contains("filter lets info through"), "{out}");
        // …and can silence below the level too.
        let mut s = settings(LogLevel::Debug);
        s.log_filter = Some("error".into());
        let out = capture(&s, || {
            tracing::info!("silenced info");
            tracing::error!("still error");
        });
        assert!(!out.contains("silenced info"), "{out}");
        assert!(out.contains("still error"), "{out}");
        // Garbage directives are a clean error, not a panic.
        assert!(parse_filter("poker_clock=banana").is_err());
        assert!(parse_filter("=debug").is_err());
    }

    #[test]
    fn json_format_emits_json_lines() {
        let mut s = settings(LogLevel::Info);
        s.log_format = LogFormat::Json;
        let out = capture(&s, || tracing::info!(port = 3000, "listening"));
        let line = out.lines().next().expect(&out);
        let value: serde_json::Value = serde_json::from_str(line).unwrap();
        assert_eq!(value["level"], "INFO");
        assert_eq!(value["fields"]["message"], "listening");
        assert_eq!(value["fields"]["port"], 3000);
    }

    #[test]
    fn file_sink_appends_and_creates_parents() {
        let dir = std::env::temp_dir().join(format!(
            "poker-clock-log-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = dir.join("nested/pc.log");
        {
            let mut w = FileWriter(Arc::new(Mutex::new(open_log_file(&path).unwrap())));
            writeln!(w, "first").unwrap();
        }
        {
            // Reopening appends; it does not truncate.
            let mut w = FileWriter(Arc::new(Mutex::new(open_log_file(&path).unwrap())));
            writeln!(w, "second").unwrap();
        }
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text, "first\nsecond\n");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn bad_log_path_is_a_named_startup_error() {
        // A directory where the file should be cannot be opened.
        let err = open_log_file(&std::env::temp_dir()).unwrap_err();
        assert!(err.to_string().contains("cannot open log file"), "{err}");
    }
}
