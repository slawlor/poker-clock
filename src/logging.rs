//! Minimal level-gated logging: stdout/stderr by default (journald,
//! Docker and launchd all consume it), plus an optional append-only
//! file log from `[logging] file`. No tracing stack — see the
//! deployment plan §4.4.

use crate::config::LogLevel;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;

static LEVEL: AtomicU8 = AtomicU8::new(2); // Info
static FILE: Mutex<Option<std::fs::File>> = Mutex::new(None);

fn level_value(level: LogLevel) -> u8 {
    match level {
        LogLevel::Error => 0,
        LogLevel::Warn => 1,
        LogLevel::Info => 2,
        LogLevel::Debug => 3,
    }
}

/// Apply `[logging]` settings. Call once at startup, before serving.
pub fn init(level: LogLevel, file: Option<&Path>) -> anyhow::Result<()> {
    LEVEL.store(level_value(level), Ordering::Relaxed);
    if let Some(path) = file {
        let handle = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| anyhow::anyhow!("cannot open log file {}: {e}", path.display()))?;
        *FILE.lock().unwrap() = Some(handle);
    }
    Ok(())
}

pub fn enabled(level: LogLevel) -> bool {
    level_value(level) <= LEVEL.load(Ordering::Relaxed)
}

pub fn emit(level: LogLevel, message: &str) {
    if !enabled(level) {
        return;
    }
    if level <= LogLevel::Warn {
        eprintln!("{message}");
    } else {
        println!("{message}");
    }
    if let Ok(mut guard) = FILE.lock() {
        if let Some(file) = guard.as_mut() {
            let _ = writeln!(file, "{message}");
            let _ = file.flush();
        }
    }
}

#[macro_export]
macro_rules! log_info {
    ($($arg:tt)*) => {
        $crate::logging::emit($crate::config::LogLevel::Info, &format!($($arg)*))
    };
}

#[macro_export]
macro_rules! log_warn {
    ($($arg:tt)*) => {
        $crate::logging::emit($crate::config::LogLevel::Warn, &format!($($arg)*))
    };
}

#[macro_export]
macro_rules! log_error {
    ($($arg:tt)*) => {
        $crate::logging::emit($crate::config::LogLevel::Error, &format!($($arg)*))
    };
}
