//! TOML config file: discovery, parsing, precedence merge, validation.
//!
//! Precedence: CLI flag > environment variable > config file > default.
//! (the CLI layer folds flag-vs-env into the override layer —
//! module env vars are read manually there so --no-* can rescue
//! an empty/invalid value; this module merges overrides over
//! the file over the built-in defaults.)
//!
//! No config file present means behaviour identical to the flag/env-only
//! era, including the `./poker-clock.db` default.

use crate::modules::{ModuleOverrides, Modules};
use serde::Deserialize;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // variants for other platforms than the build host
pub enum OsKind {
    Linux,
    MacOs,
    Windows,
}

pub fn current_os() -> OsKind {
    #[cfg(target_os = "macos")]
    {
        OsKind::MacOs
    }
    #[cfg(windows)]
    {
        OsKind::Windows
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        OsKind::Linux
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

/// Log line format (`[logging] format`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogFormat {
    Text,
    Json,
}

impl LogFormat {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "text" => Ok(Self::Text),
            "json" => Ok(Self::Json),
            other => Err(format!(
                "invalid logging format {other:?}: use text or json"
            )),
        }
    }
}

impl LogLevel {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "error" => Ok(Self::Error),
            "warn" => Ok(Self::Warn),
            "info" => Ok(Self::Info),
            "debug" => Ok(Self::Debug),
            "trace" => Ok(Self::Trace),
            other => Err(format!(
                "invalid logging level {other:?}: use error, warn, info, debug or trace"
            )),
        }
    }
}

/// Fully resolved settings the server runs with.
#[derive(Debug, Clone)]
pub struct Settings {
    pub bind: IpAddr,
    pub port: u16,
    pub database_path: String,
    pub admin_pin: Option<String>,
    pub tls: bool,
    pub tls_cert: Option<PathBuf>,
    pub tls_key: Option<PathBuf>,
    pub tls_dir: Option<PathBuf>,
    pub http_port: u16,
    pub http_admin: bool,
    pub mdns_enabled: bool,
    pub mdns_name: String,
    pub modules: Modules,
    pub log_level: LogLevel,
    pub log_file: Option<PathBuf>,
    pub log_format: LogFormat,
    pub log_stderr: bool,
    /// `RUST_LOG`-style filter directives; overrides `log_level`.
    pub log_filter: Option<String>,
    /// Daily GitHub Releases check for the Admin update banner.
    pub update_check: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            bind: "0.0.0.0".parse().unwrap(),
            port: 3000,
            database_path: "./poker-clock.db".into(),
            admin_pin: None,
            tls: false,
            tls_cert: None,
            tls_key: None,
            tls_dir: None,
            http_port: 3001,
            http_admin: false,
            mdns_enabled: true,
            mdns_name: crate::mdns::DEFAULT_NAME.into(),
            modules: Modules::default(),
            log_level: LogLevel::Info,
            log_file: None,
            log_format: LogFormat::Text,
            log_stderr: true,
            log_filter: None,
            update_check: true,
        }
    }
}

/// CLI/env override layer: every field optional, `None` = not given.
#[derive(Debug, Default, Clone)]
pub struct Overrides {
    pub bind: Option<IpAddr>,
    pub port: Option<u16>,
    pub database_path: Option<String>,
    pub admin_pin: Option<String>,
    pub tls: Option<bool>,
    pub tls_cert: Option<PathBuf>,
    pub tls_key: Option<PathBuf>,
    pub tls_dir: Option<PathBuf>,
    pub http_port: Option<u16>,
    pub http_admin: Option<bool>,
    pub mdns_enabled: Option<bool>,
    pub mdns_name: Option<String>,
    pub modules: ModuleOverrides,
    pub log_level: Option<LogLevel>,
    pub log_file: Option<PathBuf>,
    pub log_format: Option<LogFormat>,
    pub log_filter: Option<String>,
    pub update_check: Option<bool>,
}

// ---- TOML file shape -------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct FileConfig {
    pub server: ServerSection,
    pub tls: TlsSection,
    pub mdns: MdnsSection,
    pub modules: ModulesSection,
    pub logging: LoggingSection,
    pub updates: UpdatesSection,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ServerSection {
    pub bind: Option<String>,
    pub port: Option<i64>,
    pub database_path: Option<String>,
    pub admin_pin: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TlsSection {
    pub enabled: Option<bool>,
    pub cert: Option<PathBuf>,
    pub key: Option<PathBuf>,
    pub dir: Option<PathBuf>,
    pub http_port: Option<i64>,
    pub http_admin: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct MdnsSection {
    pub enabled: Option<bool>,
    pub name: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ModulesSection {
    pub tournaments: Option<bool>,
    pub cash: Option<bool>,
    pub credit: Option<bool>,
    pub seasons: Option<bool>,
    pub casting: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct UpdatesSection {
    pub check: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct LoggingSection {
    pub level: Option<String>,
    pub file: Option<PathBuf>,
    pub format: Option<String>,
    pub stderr: Option<bool>,
    pub filter: Option<String>,
}

impl FileConfig {
    /// Names of keys actually present, for the overridden-count banner.
    fn present_keys(&self) -> Vec<&'static str> {
        let mut keys = Vec::new();
        let mut push = |present: bool, name: &'static str| {
            if present {
                keys.push(name);
            }
        };
        push(self.server.bind.is_some(), "bind");
        push(self.server.port.is_some(), "port");
        push(self.server.database_path.is_some(), "database_path");
        push(self.server.admin_pin.is_some(), "admin_pin");
        push(self.tls.enabled.is_some(), "tls");
        push(self.tls.cert.is_some(), "tls_cert");
        push(self.tls.key.is_some(), "tls_key");
        push(self.tls.dir.is_some(), "tls_dir");
        push(self.tls.http_port.is_some(), "http_port");
        push(self.tls.http_admin.is_some(), "http_admin");
        push(self.mdns.enabled.is_some(), "mdns_enabled");
        push(self.mdns.name.is_some(), "mdns_name");
        push(self.modules.tournaments.is_some(), "tournaments");
        push(self.modules.cash.is_some(), "cash");
        push(self.modules.credit.is_some(), "credit");
        push(self.modules.seasons.is_some(), "seasons");
        push(self.modules.casting.is_some(), "casting");
        push(self.logging.level.is_some(), "log_level");
        push(self.logging.file.is_some(), "log_file");
        push(self.logging.format.is_some(), "log_format");
        push(self.logging.stderr.is_some(), "log_stderr");
        push(self.logging.filter.is_some(), "log_filter");
        push(self.updates.check.is_some(), "update_check");
        keys
    }
}

fn override_present(overrides: &Overrides, key: &str) -> bool {
    match key {
        "bind" => overrides.bind.is_some(),
        "port" => overrides.port.is_some(),
        "database_path" => overrides.database_path.is_some(),
        "admin_pin" => overrides.admin_pin.is_some(),
        "tls" => overrides.tls.is_some(),
        "tls_cert" => overrides.tls_cert.is_some(),
        "tls_key" => overrides.tls_key.is_some(),
        "tls_dir" => overrides.tls_dir.is_some(),
        "http_port" => overrides.http_port.is_some(),
        "http_admin" => overrides.http_admin.is_some(),
        "mdns_enabled" => overrides.mdns_enabled.is_some(),
        "mdns_name" => overrides.mdns_name.is_some(),
        "tournaments" => overrides.modules.tournaments.is_some(),
        "cash" => overrides.modules.cash.is_some(),
        "credit" => overrides.modules.credit.is_some(),
        "seasons" => overrides.modules.seasons.is_some(),
        "casting" => overrides.modules.casting.is_some(),
        "log_level" => overrides.log_level.is_some(),
        "log_file" => overrides.log_file.is_some(),
        "log_format" => overrides.log_format.is_some(),
        // log_stderr has no flag/env override; log_filter's is RUST_LOG.
        "log_stderr" => false,
        "log_filter" => overrides.log_filter.is_some(),
        "update_check" => overrides.update_check.is_some(),
        _ => false,
    }
}

// ---- Discovery -------------------------------------------------------------

fn env_path(env: &dyn Fn(&str) -> Option<String>, key: &str) -> Option<PathBuf> {
    env(key).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// XDG base directories must be absolute; a relative value is
/// ignored per the XDG specification.
fn env_abs_path(env: &dyn Fn(&str) -> Option<String>, key: &str) -> Option<PathBuf> {
    env_path(env, key).filter(|p| p.is_absolute())
}

/// Per-user config directory for this OS.
pub fn user_config_dir(os: OsKind, env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    match os {
        OsKind::Linux => env_abs_path(env, "XDG_CONFIG_HOME")
            .or_else(|| env_path(env, "HOME").map(|h| h.join(".config")))
            .map(|d| d.join("poker-clock")),
        OsKind::MacOs => {
            env_path(env, "HOME").map(|h| h.join("Library/Application Support/Poker Clock"))
        }
        OsKind::Windows => env_path(env, "APPDATA").map(|d| d.join("Poker Clock")),
    }
}

/// System/service config directory for this OS.
pub fn service_config_dir(os: OsKind, env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    match os {
        OsKind::Linux => Some(PathBuf::from("/etc/poker-clock")),
        OsKind::MacOs => Some(PathBuf::from("/Library/Application Support/Poker Clock")),
        OsKind::Windows => env_path(env, "ProgramData").map(|d| d.join("Poker Clock")),
    }
}

/// Per-user state directory (database home for `run` / `config init`).
pub fn user_state_dir(os: OsKind, env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    match os {
        OsKind::Linux => env_abs_path(env, "XDG_STATE_HOME")
            .or_else(|| env_path(env, "HOME").map(|h| h.join(".local/state")))
            .map(|d| d.join("poker-clock")),
        OsKind::MacOs => user_config_dir(os, env),
        OsKind::Windows => env_path(env, "LOCALAPPDATA")
            .or_else(|| env_path(env, "APPDATA"))
            .map(|d| d.join("Poker Clock")),
    }
}

/// Service state directory (database home written by `config init --service`).
pub fn service_state_dir(os: OsKind, env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    match os {
        OsKind::Linux => Some(PathBuf::from("/var/lib/poker-clock")),
        OsKind::MacOs => service_config_dir(os, env),
        OsKind::Windows => service_config_dir(os, env).map(|d| d.join("data")),
    }
}

/// Discovery candidates in search order (explicit path handled separately).
pub fn discovery_candidates(
    os: OsKind,
    env: &dyn Fn(&str) -> Option<String>,
    cwd: &Path,
) -> Vec<PathBuf> {
    let mut candidates = vec![cwd.join("poker-clock.toml")];
    if let Some(dir) = user_config_dir(os, env) {
        candidates.push(dir.join("config.toml"));
    }
    if let Some(dir) = service_config_dir(os, env) {
        let path = dir.join("config.toml");
        if !candidates.contains(&path) {
            candidates.push(path);
        }
    }
    candidates
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigSource {
    Explicit(PathBuf),
    Discovered(PathBuf),
    /// `./poker-clock.toml` found in the working directory. Tracked
    /// separately because its contents are only as trustworthy as
    /// the directory the operator happened to run from.
    DiscoveredCwd(PathBuf),
    None,
}

impl ConfigSource {
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Explicit(p) | Self::Discovered(p) | Self::DiscoveredCwd(p) => Some(p),
            Self::None => None,
        }
    }

    pub fn is_cwd_discovered(&self) -> bool {
        matches!(self, Self::DiscoveredCwd(_))
    }
}

/// Decide which config file to load. An explicit path (flag or
/// POKER_CLOCK_CONFIG) must exist; discovery picks the first existing
/// candidate; `--no-config` disables discovery entirely.
pub fn resolve_source(
    explicit: Option<PathBuf>,
    no_config: bool,
    os: OsKind,
    env: &dyn Fn(&str) -> Option<String>,
    cwd: &Path,
) -> Result<ConfigSource, String> {
    if let Some(path) = explicit.or_else(|| env_path(env, "POKER_CLOCK_CONFIG")) {
        if no_config {
            return Err("--config and --no-config cannot be used together".into());
        }
        if !path.is_file() {
            return Err(format!("config file not found: {}", path.display()));
        }
        return Ok(ConfigSource::Explicit(path));
    }
    if no_config {
        return Ok(ConfigSource::None);
    }
    for (index, candidate) in discovery_candidates(os, env, cwd).into_iter().enumerate() {
        if candidate.is_file() {
            // Candidate 0 is always ./poker-clock.toml in the cwd.
            return Ok(if index == 0 {
                ConfigSource::DiscoveredCwd(candidate)
            } else {
                ConfigSource::Discovered(candidate)
            });
        }
    }
    Ok(ConfigSource::None)
}

// ---- Load + merge ----------------------------------------------------------

pub struct Loaded {
    pub settings: Settings,
    pub source: ConfigSource,
    /// Config keys that a flag/env override replaced.
    pub overridden: usize,
    pub database_explicit: bool,
    pub port_explicit: bool,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

fn resolve_relative(base: &Path, path: PathBuf) -> PathBuf {
    if path.is_absolute() {
        path
    } else {
        base.join(path)
    }
}

fn port_from(value: i64, key: &str, source: &Path) -> Result<u16, String> {
    u16::try_from(value).map_err(|_| {
        format!(
            "{}: {key} = {value} is out of range (0-65535)",
            source.display()
        )
    })
}

/// Parse the file (if any) and merge defaults < config < overrides.
pub fn load(source: ConfigSource, overrides: &Overrides) -> Result<Loaded, String> {
    let mut settings = Settings::default();
    let mut overridden = 0;
    let mut pin_from_config = false;
    let mut database_explicit = overrides.database_path.is_some();
    // Only a flag/env port pins `run` mode; a config/default port
    // still falls back to the next free one.
    let port_explicit = overrides.port.is_some();
    let mut extra_warnings: Vec<String> = Vec::new();

    if let Some(path) = source.path() {
        // A config file is a few KiB of TOML; refuse absurd sizes
        // instead of reading them into memory whole.
        if let Ok(meta) = std::fs::metadata(path) {
            if meta.len() > 1024 * 1024 {
                return Err(format!(
                    "{}: config file is larger than 1 MiB; refusing to load it",
                    path.display()
                ));
            }
        }
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("{}: cannot read config file: {e}", path.display()))?;
        let file: FileConfig =
            toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        overridden = file
            .present_keys()
            .iter()
            .filter(|key| override_present(overrides, key))
            .count();
        let base = path.parent().unwrap_or_else(|| Path::new("."));
        let at = |key: &str| format!("{}: {key}", path.display());
        // Keys a flag/env override replaces are not parsed or
        // validated at all: a stale bad value in the file must not
        // fail startup when the operator has overridden it.
        let overridden_key = |key: &str| override_present(overrides, key);

        if source.is_cwd_discovered() {
            // ./poker-clock.toml is trusted wholesale, including
            // the admin PIN and every path. Say so loudly when it
            // actually sets security-relevant keys, so running the
            // binary inside an extracted archive or shared folder
            // is a conscious choice.
            let sensitive: Vec<&str> = file
                .present_keys()
                .into_iter()
                .filter(|key| {
                    matches!(
                        *key,
                        "admin_pin"
                            | "database_path"
                            | "bind"
                            | "tls_cert"
                            | "tls_key"
                            | "tls_dir"
                            | "log_file"
                            | "tournaments"
                            | "cash"
                            | "credit"
                            | "seasons"
                            | "casting"
                            | "http_admin"
                    ) && !overridden_key(key)
                })
                .collect();
            if !sensitive.is_empty() {
                extra_warnings.push(format!(
                    "WARNING: using {} from the current directory; it sets {} — \
                     only run poker-clock in directories you trust, or pass \
                     --config <path> / --no-config",
                    path.display(),
                    sensitive.join(", ")
                ));
            }
        }

        if let Some(bind) = &file.server.bind {
            if !overridden_key("bind") {
                settings.bind = bind.parse().map_err(|_| {
                    format!("{} = {bind:?} is not a valid IP address", at("server.bind"))
                })?;
            }
        }
        if let Some(port) = file.server.port {
            if !overridden_key("port") {
                settings.port = port_from(port, "server.port", path)?;
            }
        }
        if let Some(db) = &file.server.database_path {
            if !overridden_key("database_path") {
                if db.trim().is_empty() {
                    return Err(format!("{} must not be empty", at("server.database_path")));
                }
                database_explicit = true;
                // ":memory:" is not a relative path; keep it intact
                // so validation can reject it instead of resolving
                // it into a file literally named ":memory:".
                settings.database_path = if db == ":memory:" {
                    db.clone()
                } else {
                    resolve_relative(base, PathBuf::from(db))
                        .to_string_lossy()
                        .into_owned()
                };
            }
        }
        if let Some(pin) = &file.server.admin_pin {
            if !overridden_key("admin_pin") {
                settings.admin_pin = Some(pin.clone());
                pin_from_config = true;
            }
        }
        if let Some(v) = file.tls.enabled {
            settings.tls = v;
        }
        if let Some(p) = file.tls.cert {
            settings.tls_cert = Some(resolve_relative(base, p));
        }
        if let Some(p) = file.tls.key {
            settings.tls_key = Some(resolve_relative(base, p));
        }
        if let Some(p) = file.tls.dir {
            settings.tls_dir = Some(resolve_relative(base, p));
        }
        if let Some(port) = file.tls.http_port {
            if !overridden_key("http_port") {
                settings.http_port = port_from(port, "tls.http_port", path)?;
            }
        }
        if let Some(v) = file.tls.http_admin {
            settings.http_admin = v;
        }
        if let Some(v) = file.mdns.enabled {
            settings.mdns_enabled = v;
        }
        if let Some(name) = &file.mdns.name {
            if !overridden_key("mdns_name") {
                settings.mdns_name = crate::mdns::parse_name(name)
                    .map_err(|e| format!("{}: {e}", at("mdns.name")))?;
            }
        }
        if let Some(v) = file.modules.tournaments {
            settings.modules.tournaments = v;
        }
        if let Some(v) = file.modules.cash {
            settings.modules.cash = v;
        }
        if let Some(v) = file.modules.credit {
            settings.modules.credit = v;
        }
        if let Some(v) = file.modules.seasons {
            settings.modules.seasons = v;
        }
        if let Some(v) = file.modules.casting {
            settings.modules.casting = v;
        }
        if let Some(level) = &file.logging.level {
            if !overridden_key("log_level") {
                settings.log_level =
                    LogLevel::parse(level).map_err(|e| format!("{}: {e}", at("logging.level")))?;
            }
        }
        if let Some(p) = file.logging.file {
            settings.log_file = Some(resolve_relative(base, p));
        }
        if let Some(format) = &file.logging.format {
            if !overridden_key("log_format") {
                settings.log_format = LogFormat::parse(format)
                    .map_err(|e| format!("{}: {e}", at("logging.format")))?;
            }
        }
        if let Some(v) = file.logging.stderr {
            settings.log_stderr = v;
        }
        if let Some(v) = file.updates.check {
            settings.update_check = v;
        }
        if let Some(filter) = &file.logging.filter {
            if !overridden_key("log_filter") {
                crate::logging::parse_filter(filter)
                    .map_err(|e| format!("{}: {e}", at("logging.filter")))?;
                settings.log_filter = Some(filter.clone());
            }
        }
    }

    // Override layer (CLI flag > env, folded together by clap).
    if let Some(v) = overrides.bind {
        settings.bind = v;
    }
    if let Some(v) = overrides.port {
        settings.port = v;
    }
    if let Some(v) = &overrides.database_path {
        settings.database_path = v.clone();
    }
    if let Some(v) = &overrides.admin_pin {
        settings.admin_pin = Some(v.clone());
        pin_from_config = false;
    }
    if let Some(v) = overrides.tls {
        settings.tls = v;
    }
    if let Some(v) = &overrides.tls_cert {
        settings.tls_cert = Some(v.clone());
    }
    if let Some(v) = &overrides.tls_key {
        settings.tls_key = Some(v.clone());
    }
    if let Some(v) = &overrides.tls_dir {
        settings.tls_dir = Some(v.clone());
    }
    if let Some(v) = overrides.http_port {
        settings.http_port = v;
    }
    if let Some(v) = overrides.http_admin {
        settings.http_admin = v;
    }
    if let Some(v) = overrides.mdns_enabled {
        settings.mdns_enabled = v;
    }
    if let Some(v) = &overrides.mdns_name {
        settings.mdns_name = v.clone();
    }
    if let Some(v) = overrides.modules.tournaments {
        settings.modules.tournaments = v;
    }
    if let Some(v) = overrides.modules.cash {
        settings.modules.cash = v;
    }
    if let Some(v) = overrides.modules.credit {
        settings.modules.credit = v;
    }
    if let Some(v) = overrides.modules.seasons {
        settings.modules.seasons = v;
    }
    if let Some(v) = overrides.modules.casting {
        settings.modules.casting = v;
    }
    if let Some(v) = overrides.log_level {
        settings.log_level = v;
    }
    if let Some(v) = &overrides.log_file {
        settings.log_file = Some(v.clone());
    }
    if let Some(v) = overrides.log_format {
        settings.log_format = v;
    }
    if let Some(v) = &overrides.log_filter {
        settings.log_filter = Some(v.clone());
    }
    if let Some(v) = overrides.update_check {
        settings.update_check = v;
    }

    let (errors, mut warnings) = validate(&settings, source.path(), pin_from_config);
    extra_warnings.append(&mut warnings);
    let warnings = extra_warnings;
    Ok(Loaded {
        settings,
        source,
        overridden,
        database_explicit,
        port_explicit,
        errors,
        warnings,
    })
}

/// Semantic validation shared by `config check` and startup. Returns
/// (errors, warnings): errors fail fast, warnings are printed.
pub fn validate(
    settings: &Settings,
    source: Option<&Path>,
    pin_from_config: bool,
) -> (Vec<String>, Vec<String>) {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let where_ = source
        .map(|p| format!("{}: ", p.display()))
        .unwrap_or_default();
    // Module dependencies: seasons/casting switched on without
    // tournaments are served as off; say so at startup.
    warnings.extend(settings.modules.dependency_warnings());

    // An empty PIN from any source (config, env, flag) must never
    // silently mean "no PIN": that is exactly how a templating
    // mistake turns into a wide-open admin.
    if settings.admin_pin.as_deref() == Some("") {
        errors.push(
            "admin_pin is empty; set a PIN or remove it entirely \
             (an empty PIN does not disable the PIN check)"
                .into(),
        );
    }
    if settings.database_path.trim().is_empty() {
        errors.push("database_path must not be empty".into());
    } else if settings.database_path == ":memory:" {
        errors.push(
            "database_path = \":memory:\" would lose all data on restart; \
             use a file path, or --ephemeral for a throwaway in-memory run"
                .into(),
        );
    }
    if settings.port == 0 {
        // Legal (the OS assigns a free port, printed in the
        // listening line — test harnesses rely on it), but config
        // check must not bless it silently: nothing else can know
        // the port in advance, including healthcheck derivation.
        warnings.push(
            "port = 0: the OS will assign a free port at startup; \
             clients and `healthcheck` cannot know it in advance"
                .into(),
        );
    }
    let tls_enabled = settings.tls || settings.tls_cert.is_some();
    if tls_enabled && settings.http_port != 0 && settings.http_port == settings.port {
        errors.push(format!(
            "tls.http_port ({}) equals the HTTPS port; the plain-HTTP \
             TV listener cannot bind the same port (set http_port to a \
             different port, or 0 to disable it)",
            settings.http_port
        ));
    }
    for (label, path) in [
        ("tls.cert", &settings.tls_cert),
        ("tls.key", &settings.tls_key),
        ("tls.dir", &settings.tls_dir),
        ("logging.file", &settings.log_file),
    ] {
        if path.as_ref().is_some_and(|p| p.as_os_str().is_empty()) {
            errors.push(format!("{where_}{label} must not be empty"));
        }
    }

    match (&settings.tls_cert, &settings.tls_key) {
        (Some(_), None) => errors.push(format!(
            "{where_}tls.cert is set without tls.key; provide both or neither"
        )),
        (None, Some(_)) => errors.push(format!(
            "{where_}tls.key is set without tls.cert; provide both or neither"
        )),
        (Some(cert), Some(key)) => {
            for (label, path) in [("tls.cert", cert), ("tls.key", key)] {
                if !path.is_file() {
                    errors.push(format!(
                        "{where_}{label} file not found: {}",
                        path.display()
                    ));
                }
            }
        }
        (None, None) => {}
    }
    // Control characters in paths cannot be represented safely
    // in a systemd unit (line-based: a newline injects a
    // directive), a launchd plist, or an SCM command line.
    for (label, path) in [
        ("database_path", Some(settings.database_path.as_str())),
        (
            "logging.file",
            settings.log_file.as_deref().and_then(|p| p.to_str()),
        ),
        (
            "tls.dir",
            settings.tls_dir.as_deref().and_then(|p| p.to_str()),
        ),
        (
            "tls.cert",
            settings.tls_cert.as_deref().and_then(|p| p.to_str()),
        ),
        (
            "tls.key",
            settings.tls_key.as_deref().and_then(|p| p.to_str()),
        ),
    ] {
        if let Some(path) = path {
            if path.chars().any(|c| c.is_control()) {
                errors.push(format!(
                    "{where_}{label} contains a control character; refusing it"
                ));
            }
        }
    }
    if settings.database_path == ":memory:" {
        warnings.push("database_path is :memory: — all state is lost on restart".into());
    }
    if settings.http_admin && !settings.tls && settings.tls_cert.is_none() {
        warnings.push(
            "http_admin is set but TLS is off; it only affects the plain-HTTP \
             listener that runs alongside HTTPS, so it currently does nothing"
                .into(),
        );
    }
    // Parent directories: warn here (config check), serve fails on its
    // own with the OS error if it truly cannot create/open the file.
    let db_parent = Path::new(&settings.database_path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty());
    if let Some(parent) = db_parent {
        if !parent.is_dir() {
            warnings.push(format!(
                "database directory does not exist yet: {}",
                parent.display()
            ));
        }
    }
    if let Some(log_file) = &settings.log_file {
        if let Some(parent) = log_file.parent().filter(|p| !p.as_os_str().is_empty()) {
            if !parent.is_dir() {
                warnings.push(format!(
                    "log file directory does not exist yet: {}",
                    parent.display()
                ));
            }
        }
    }
    if !settings.log_stderr && settings.log_file.is_none() {
        warnings.push(
            "logging.stderr is false but no logging.file is set; \
             log output will be discarded"
                .into(),
        );
    }
    if pin_from_config {
        if let Some(path) = source {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(meta) = std::fs::metadata(path) {
                    if meta.permissions().mode() & 0o077 != 0 {
                        warnings.push(format!(
                            "{} contains admin_pin but is group/world-readable; \
                             chmod 600 it or move the PIN to the ADMIN_PIN env var",
                            path.display()
                        ));
                    }
                }
            }
            #[cfg(not(unix))]
            warnings.push(format!(
                "{} contains admin_pin; make sure only your account can read it, \
                 or move the PIN to the ADMIN_PIN env var",
                path.display()
            ));
        }
    }
    (errors, warnings)
}

// ---- Example config --------------------------------------------------------

fn toml_string(value: &str) -> String {
    toml::Value::String(value.to_string()).to_string()
}

/// The commented example written by `config init`, with the database
/// path filled in for this platform/context.
pub fn example_config(database_path: &Path) -> String {
    example_config_with_log(database_path, None)
}

/// Example config for a service install. On platforms whose service
/// manager gives the process no usable stderr (Windows) or only a
/// plain redirect file (launchd), `log_file` is set for real and
/// stderr logging is turned off, so the rotating file sink in
/// logging.rs is the one log. On systemd `log_file` is `None` and
/// stderr goes to the journal.
pub fn example_config_with_log(database_path: &Path, log_file: Option<&Path>) -> String {
    let (stderr_line, file_line) = match log_file {
        Some(path) => (
            "stderr = false            # service mode: the file below is the log".to_string(),
            format!(
                "file = {}  # rotating log file (10 MiB x 4; see README)",
                toml_string(&path.to_string_lossy())
            ),
        ),
        None => (
            "# stderr = true           # set false to log only to the file below".to_string(),
            "# file = \"/var/log/poker-clock.log\"  # also append logs here (--log-file / LOG_FILE);"
                .to_string(),
        ),
    };
    format!(
        r#"# poker-clock configuration — every key is optional.
# Precedence: command-line flag > environment variable > this file > default.
# Relative paths resolve relative to this file's directory.

[server]
bind = "0.0.0.0"          # --bind / BIND_ADDRESS
port = 3000               # --port / PORT
database_path = {db}  # --database-path / DATABASE_PATH
# admin_pin = "..."       # --admin-pin / ADMIN_PIN — prefer the env var.
                          # A system service config may be readable by
                          # other local users; on Linux put ADMIN_PIN in
                          # poker-clock.env next to this file instead.

[tls]
enabled = false           # --tls / TLS
# cert = "/path/cert.pem" # --tls-cert / TLS_CERT (implies enabled)
# key  = "/path/key.pem"  # --tls-key  / TLS_KEY
# dir  = "/path/tls"      # --tls-dir / TLS_DIR (default: tls/ next to the DB)
http_port = 3001          # --http-port / HTTP_PORT (0 disables the TV listener)
http_admin = false        # --http-admin / HTTP_ADMIN (cleartext admin!)

[mdns]
enabled = true            # --mdns / --no-mdns / NO_MDNS
name = "pokerclock"       # --mdns-name / MDNS_NAME (<name>.local)

[modules]
# Major features per deployment. Everything is on by default
# except the host credit ledger. A disabled module's pages and
# API routes return 404 and its data is omitted from exports;
# existing data is kept, so re-enabling restores it. Seasons and
# casting need tournaments.
tournaments = true        # --tournaments / TOURNAMENTS_ENABLED (clock, profiles)
cash = true               # --cash / CASH_ENABLED (cash-game sessions)
credit = false            # --credit / CREDIT_ENABLED (host credit ledger)
seasons = true            # --seasons / SEASONS_ENABLED (points, standings)
casting = true            # --casting / CASTING_ENABLED (cast clock to a TV)

[logging]
level = "info"            # error|warn|info|debug|trace (--log-level / LOG_LEVEL)
# filter = "poker_clock=debug"  # RUST_LOG-style directives; overrides level
# format = "text"         # text|json (--log-format / LOG_FORMAT)
{stderr_line}
{file_line}

[updates]
check = true              # daily GitHub Releases check for the Admin
                          # "update available" banner (--update-check /
                          # --no-update-check / UPDATE_CHECK). One HTTPS
                          # GET a day, nothing downloaded automatically;
                          # set false for a fully offline host.
                          # parent directories are created; the file rotates
                          # at 10 MiB keeping 3 backups. Default: stderr only.
"#,
        db = toml_string(&database_path.to_string_lossy())
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_from(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: std::collections::HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |key| map.get(key).cloned()
    }

    fn temp_config(contents: &str) -> (tempfile_dir::Dir, PathBuf) {
        let dir = tempfile_dir::Dir::new();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, contents).unwrap();
        (dir, path)
    }

    // Minimal tempdir helper (no dev-dependency needed).
    mod tempfile_dir {
        use std::path::PathBuf;
        pub struct Dir(PathBuf);
        impl Dir {
            pub fn new() -> Self {
                let path = std::env::temp_dir().join(format!(
                    "poker-clock-config-test-{}-{}",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_nanos()
                ));
                std::fs::create_dir_all(&path).unwrap();
                Self(path)
            }
            pub fn path(&self) -> &std::path::Path {
                &self.0
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    #[test]
    fn no_config_means_todays_defaults() {
        let loaded = load(ConfigSource::None, &Overrides::default()).unwrap();
        assert_eq!(loaded.settings.port, 3000);
        assert_eq!(loaded.settings.database_path, "./poker-clock.db");
        assert!(!loaded.settings.modules.credit && !loaded.settings.tls);
        assert!(loaded.settings.modules.tournaments);
        assert!(loaded.settings.modules.cash);
        assert!(loaded.settings.modules.seasons);
        assert!(loaded.settings.modules.casting);
        assert!(loaded.settings.mdns_enabled);
        assert_eq!(loaded.overridden, 0);
    }

    #[test]
    fn config_then_overrides_precedence() {
        let (_dir, path) =
            temp_config("[server]\nport = 4000\n[tls]\nenabled = true\n[modules]\ncredit = true\n");
        let overrides = Overrides {
            port: Some(5000),
            modules: ModuleOverrides {
                credit: Some(false), // --no-credit beats config true
                ..Default::default()
            },
            ..Default::default()
        };
        let loaded = load(ConfigSource::Explicit(path), &overrides).unwrap();
        assert_eq!(loaded.settings.port, 5000);
        assert!(loaded.settings.tls);
        assert!(!loaded.settings.modules.credit);
        assert_eq!(loaded.overridden, 2);
    }

    #[test]
    fn module_resolution_defaults_file_and_overrides() {
        // Defaults: everything on except credit.
        let loaded = load(ConfigSource::None, &Overrides::default()).unwrap();
        assert_eq!(loaded.settings.modules, Modules::default());
        // TOML [modules] flips individual switches.
        let (_dir, path) =
            temp_config("[modules]\ntournaments = false\ncredit = true\ncash = false\n");
        let loaded = load(ConfigSource::Explicit(path.clone()), &Overrides::default()).unwrap();
        assert!(!loaded.settings.modules.tournaments);
        assert!(loaded.settings.modules.credit);
        assert!(!loaded.settings.modules.cash);
        assert!(loaded.settings.modules.seasons);
        // Seasons/casting without tournaments warn (served as off).
        assert_eq!(loaded.warnings.len(), 2, "{:?}", loaded.warnings);
        assert!(loaded.warnings.iter().all(|w| w.contains("tournaments")));
        // Flag/env overrides beat the file, per module.
        let overrides = Overrides {
            modules: ModuleOverrides {
                tournaments: Some(true),
                credit: Some(false),
                ..Default::default()
            },
            ..Default::default()
        };
        let loaded = load(ConfigSource::Explicit(path), &overrides).unwrap();
        assert!(loaded.settings.modules.tournaments);
        assert!(!loaded.settings.modules.credit);
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
        assert_eq!(loaded.overridden, 2);
    }

    #[test]
    fn relative_paths_resolve_against_config_dir() {
        let (dir, path) = temp_config(
            "[server]\ndatabase_path = \"data/game.db\"\n[logging]\nfile = \"logs/pc.log\"\n",
        );
        let loaded = load(ConfigSource::Explicit(path), &Overrides::default()).unwrap();
        assert_eq!(
            loaded.settings.database_path,
            dir.path().join("data/game.db").to_string_lossy()
        );
        assert_eq!(
            loaded.settings.log_file.unwrap(),
            dir.path().join("logs/pc.log")
        );
    }

    #[test]
    fn unknown_keys_and_bad_values_are_clean_errors() {
        for contents in [
            "[server]\nprot = 3000\n",               // typo'd key
            "ephemeral = true\n",                    // action, not a setting
            "[server]\nport = 70000\n",              // out of range
            "[server]\nport = \"three thousand\"\n", // wrong type
            "[server]\nbind = \"not-an-ip\"\n",
            "[mdns]\nname = \"bad name!\"\n",
            "[logging]\nlevel = \"chatty\"\n",
            "[logging]\nformat = \"yaml\"\n",
            "[logging]\nfilter = \"poker_clock=banana\"\n",
            "[server]\ndatabase_path = \"\"\n",
            "this is not toml",
        ] {
            let (_dir, path) = temp_config(contents);
            let result = load(ConfigSource::Explicit(path.clone()), &Overrides::default());
            let err = result.err().expect(contents);
            assert!(
                err.contains(&path.display().to_string()),
                "{contents:?} -> {err}"
            );
        }
    }

    #[test]
    fn cert_key_pairing_validated() {
        let (_dir, path) = temp_config("[tls]\ncert = \"cert.pem\"\n");
        let loaded = load(ConfigSource::Explicit(path), &Overrides::default()).unwrap();
        let (errors, _) = validate(&loaded.settings, loaded.source.path(), false);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("tls.key"));
    }

    #[test]
    fn discovery_order_and_explicit_rules() {
        let env = env_from(&[
            ("HOME", "/home/host"),
            ("XDG_CONFIG_HOME", "/home/host/xdg"),
        ]);
        let candidates = discovery_candidates(OsKind::Linux, &env, Path::new("/work"));
        assert_eq!(
            candidates,
            vec![
                PathBuf::from("/work/poker-clock.toml"),
                PathBuf::from("/home/host/xdg/poker-clock/config.toml"),
                PathBuf::from("/etc/poker-clock/config.toml"),
            ]
        );
        let mac = discovery_candidates(OsKind::MacOs, &env, Path::new("/work"));
        assert_eq!(
            mac[1],
            PathBuf::from("/home/host/Library/Application Support/Poker Clock/config.toml")
        );
        let win_env = env_from(&[
            ("APPDATA", "C:\\Users\\host\\AppData\\Roaming"),
            ("ProgramData", "C:\\ProgramData"),
        ]);
        let win = discovery_candidates(OsKind::Windows, &win_env, Path::new("C:\\work"));
        assert_eq!(win.len(), 3);

        // Explicit missing file is an error; --no-config wins over discovery.
        assert!(resolve_source(
            Some(PathBuf::from("/nonexistent/config.toml")),
            false,
            OsKind::Linux,
            &env,
            Path::new("/work")
        )
        .is_err());
        assert_eq!(
            resolve_source(None, true, OsKind::Linux, &env, Path::new("/work")).unwrap(),
            ConfigSource::None
        );
        assert!(resolve_source(
            Some(PathBuf::from("/etc/hosts")),
            true,
            OsKind::Linux,
            &env,
            Path::new("/work")
        )
        .is_err());
    }

    #[test]
    fn empty_pin_is_an_error_from_every_source() {
        // Config file.
        let (_dir, path) = temp_config("[server]\nadmin_pin = \"\"\n");
        let loaded = load(ConfigSource::Explicit(path), &Overrides::default()).unwrap();
        assert!(
            loaded
                .errors
                .iter()
                .any(|e| e.contains("admin_pin is empty")),
            "{:?}",
            loaded.errors
        );
        // Flag/env override layer.
        let overrides = Overrides {
            admin_pin: Some(String::new()),
            ..Default::default()
        };
        let loaded = load(ConfigSource::None, &overrides).unwrap();
        assert!(loaded
            .errors
            .iter()
            .any(|e| e.contains("admin_pin is empty")));
        // A real PIN overriding an empty config value is fine.
        let (_dir, path) = temp_config("[server]\nadmin_pin = \"\"\n");
        let overrides = Overrides {
            admin_pin: Some("1234".into()),
            ..Default::default()
        };
        let loaded = load(ConfigSource::Explicit(path), &overrides).unwrap();
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        assert_eq!(loaded.settings.admin_pin.as_deref(), Some("1234"));
    }

    #[test]
    fn semantic_validation_catches_unusable_settings() {
        for (contents, needle) in [
            ("[server]\ndatabase_path = \":memory:\"\n", ":memory:"),
            // port = 0 is a warning, checked separately below.
            (
                "[server]\nport = 3000\n[tls]\nenabled = true\nhttp_port = 3000\n",
                "http_port",
            ),
        ] {
            let (_dir, path) = temp_config(contents);
            let loaded = load(ConfigSource::Explicit(path), &Overrides::default()).unwrap();
            assert!(
                loaded.errors.iter().any(|e| e.contains(needle)),
                "{contents:?} -> {:?}",
                loaded.errors
            );
        }
        // http_port = 0 (TV listener disabled) and equal ports with
        // TLS off are both fine.
        let (_dir, path) = temp_config("[tls]\nenabled = true\nhttp_port = 0\n");
        let loaded = load(ConfigSource::Explicit(path), &Overrides::default()).unwrap();
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        // Overrides are validated too (config check sees them).
        let overrides = Overrides {
            port: Some(0),
            database_path: Some(":memory:".into()),
            ..Default::default()
        };
        let loaded = load(ConfigSource::None, &overrides).unwrap();
        assert_eq!(loaded.errors.len(), 1, "{:?}", loaded.errors);
        assert!(
            loaded.warnings.iter().any(|w| w.contains("port = 0")),
            "{:?}",
            loaded.warnings
        );
    }

    #[test]
    fn overridden_bad_config_values_do_not_fail_startup() {
        let (_dir, path) = temp_config(
            "[server]\nbind = \"not-an-ip\"\nport = 70000\ndatabase_path = \"\"\n\
             [logging]\nlevel = \"chatty\"\nfilter = \"poker_clock=banana\"\n",
        );
        let overrides = Overrides {
            bind: Some("127.0.0.1".parse().unwrap()),
            port: Some(4000),
            database_path: Some("/tmp/game.db".into()),
            log_level: Some(LogLevel::Info),
            log_filter: Some("poker_clock=info".into()),
            ..Default::default()
        };
        let loaded = load(ConfigSource::Explicit(path.clone()), &overrides).unwrap();
        assert_eq!(loaded.settings.port, 4000);
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        // Without the overrides the same file still errors.
        assert!(load(ConfigSource::Explicit(path), &Overrides::default()).is_err());
    }

    #[test]
    fn cwd_config_with_sensitive_keys_warns_loudly() {
        let dir = tempfile_dir::Dir::new();
        let path = dir.path().join("poker-clock.toml");
        std::fs::write(
            &path,
            "[server]\nadmin_pin = \"9999\"\ndatabase_path = \"game.db\"\n[modules]\ncredit = true\n",
        )
        .unwrap();
        let env = env_from(&[("HOME", "/nonexistent-home")]);
        let source = resolve_source(None, false, OsKind::Linux, &env, dir.path()).unwrap();
        assert!(source.is_cwd_discovered(), "{source:?}");
        let loaded = load(source, &Overrides::default()).unwrap();
        let warning = loaded
            .warnings
            .iter()
            .find(|w| w.contains("current directory"))
            .expect("cwd trust warning");
        assert!(warning.contains("admin_pin"), "{warning}");
        assert!(warning.contains("database_path"), "{warning}");
        assert!(!warning.contains("9999"), "PIN value leaked: {warning}");
        // The same file named explicitly is a conscious choice: no
        // cwd warning.
        let loaded = load(ConfigSource::Explicit(path), &Overrides::default()).unwrap();
        assert!(
            !loaded
                .warnings
                .iter()
                .any(|w| w.contains("current directory")),
            "{:?}",
            loaded.warnings
        );
    }

    #[test]
    fn example_config_parses_and_round_trips() {
        let (_dir, path) = temp_config(&example_config(Path::new(
            "/var/lib/poker-clock/poker-clock.db",
        )));
        let loaded = load(ConfigSource::Explicit(path), &Overrides::default()).unwrap();
        assert_eq!(loaded.settings.port, 3000);
        assert_eq!(
            loaded.settings.database_path,
            "/var/lib/poker-clock/poker-clock.db"
        );
        let (errors, _) = validate(&loaded.settings, loaded.source.path(), false);
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn service_example_config_sets_rotating_log_file() {
        let text = example_config_with_log(
            Path::new("/var/lib/poker-clock/poker-clock.db"),
            Some(Path::new("/var/log/poker-clock/poker-clock.log")),
        );
        let (_dir, path) = temp_config(&text);
        let loaded = load(ConfigSource::Explicit(path), &Overrides::default()).unwrap();
        assert!(!loaded.settings.log_stderr);
        assert_eq!(
            loaded.settings.log_file.as_ref().unwrap().to_string_lossy(),
            "/var/log/poker-clock/poker-clock.log"
        );
        let (errors, warnings) = validate(&loaded.settings, loaded.source.path(), false);
        assert!(errors.is_empty(), "{errors:?}");
        // Only "directory does not exist yet" warnings for the
        // not-yet-created service dirs; no stderr-without-file one.
        assert!(
            warnings.iter().all(|w| w.contains("does not exist yet")),
            "{warnings:?}"
        );
    }
}
