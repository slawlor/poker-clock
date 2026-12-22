//! `service install|uninstall|start|stop|status`: register this
//! binary with the OS service manager so it runs `serve` at boot
//! (or login), restarts on failure, and stops gracefully.
//!
//! One UX on every OS; the backend differs:
//! - Linux: systemd unit. Per-user by default
//!   (`~/.config/systemd/user/poker-clock.service`, journald logs);
//!   `--system` installs a hardened system unit
//!   (`/etc/systemd/system/poker-clock.service`, `DynamicUser`,
//!   `StateDirectory=/var/lib/poker-clock`).
//! - macOS: launchd LaunchAgent by default
//!   (`~/Library/LaunchAgents/com.pokerclock.server.plist`, starts
//!   at login); `--system` installs a LaunchDaemon
//!   (`/Library/LaunchDaemons/…`, starts at boot, needs sudo).
//! - Windows: a real Windows Service (`PokerClock`) speaking the
//!   Service Control Manager protocol via the `windows-service`
//!   crate, delayed auto-start, restart-on-failure recovery, a
//!   virtual service account (`NT SERVICE\PokerClock`), named
//!   firewall rules for the configured ports, and a rotating log
//!   file (services have no console/journal).
//!
//! Install never overwrites an existing config file: it creates
//! the platform config (with an absolute database path in the
//! platform data directory) only if none exists, and points the
//! registration at `serve --config <abs path>`. Uninstall stops
//! and deregisters but preserves config/data/logs unless
//! `--purge` is given.
//!
//! `status` exit codes (scriptable): 0 = installed and running,
//! 3 = installed but not running, 4 = not installed (or the
//! service manager could not be queried).

use crate::config::{self, OsKind, Settings};
use std::path::{Component, Path, PathBuf};

pub const SYSTEMD_UNIT: &str = "poker-clock.service";
pub const LAUNCHD_LABEL: &str = "com.pokerclock.server";
#[cfg_attr(not(windows), allow(dead_code))] // Windows backend only
pub const WINDOWS_SERVICE_NAME: &str = "PokerClock";
pub const WINDOWS_DISPLAY_NAME: &str = "Poker Clock";
#[cfg_attr(not(windows), allow(dead_code))] // Windows backend only
pub const FIREWALL_RULE: &str = "Poker Clock";
#[cfg_attr(not(windows), allow(dead_code))] // Windows backend only
pub const FIREWALL_RULE_MDNS: &str = "Poker Clock (mDNS)";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Per-user registration (systemd user unit / LaunchAgent).
    User,
    /// System-wide registration (systemd system unit /
    /// LaunchDaemon / Windows Service).
    System,
}

impl Scope {
    fn other(self) -> Scope {
        match self {
            Scope::User => Scope::System,
            Scope::System => Scope::User,
        }
    }
    fn flag(self) -> &'static str {
        match self {
            Scope::User => "--user",
            Scope::System => "--system",
        }
    }
}

/// Resolve `--system`/`--user` flags to a scope for this OS.
/// Defaults: per-user on Linux/macOS (no admin rights needed,
/// starts at login), system on Windows (the only kind there is).
pub fn resolve_scope(os: OsKind, system: bool, user: bool) -> Result<Scope, String> {
    match (os, system, user) {
        (OsKind::Windows, _, true) => Err(
            "Windows services are system-wide; there is no per-user variant \
             (drop --user and run from an elevated terminal)"
                .into(),
        ),
        (OsKind::Windows, _, false) => Ok(Scope::System),
        (_, true, false) => Ok(Scope::System),
        (_, false, _) => Ok(Scope::User),
        (_, true, true) => Err("--system and --user cannot be used together".into()),
    }
}

/// Where everything lives for one OS/scope combination.
#[derive(Debug, Clone)]
pub struct Layout {
    pub os: OsKind,
    pub scope: Scope,
    pub config_dir: PathBuf,
    pub config_path: PathBuf,
    pub data_dir: PathBuf,
    pub log_dir: Option<PathBuf>,
    /// Rotating log file the generated config points at, on
    /// platforms without a journal (macOS/Windows). `None` on
    /// Linux: stderr goes to journald.
    pub log_file: Option<PathBuf>,
    /// Unit/plist path (Linux/macOS); Windows registers with the
    /// SCM instead of a file.
    pub registration_path: Option<PathBuf>,
    pub manager: &'static str,
}

pub fn layout_for(
    os: OsKind,
    scope: Scope,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<Layout, String> {
    let missing = |what: &str| format!("cannot determine the {what} directory on this OS");
    match (os, scope) {
        (OsKind::Linux, Scope::User) => {
            let config_dir = config::user_config_dir(os, env).ok_or_else(|| missing("config"))?;
            let data_dir = config::user_state_dir(os, env).ok_or_else(|| missing("state"))?;
            // ~/.config/poker-clock -> ~/.config/systemd/user/…
            let unit_dir = config_dir
                .parent()
                .map(|p| p.join("systemd").join("user"))
                .ok_or_else(|| missing("systemd user unit"))?;
            Ok(Layout {
                os,
                scope,
                config_path: config_dir.join("config.toml"),
                config_dir,
                data_dir,
                log_dir: None,
                log_file: None,
                registration_path: Some(unit_dir.join(SYSTEMD_UNIT)),
                manager: "systemd user unit",
            })
        }
        (OsKind::Linux, Scope::System) => Ok(Layout {
            os,
            scope,
            config_dir: PathBuf::from("/etc/poker-clock"),
            config_path: PathBuf::from("/etc/poker-clock/config.toml"),
            data_dir: PathBuf::from("/var/lib/poker-clock"),
            log_dir: None,
            log_file: None,
            registration_path: Some(PathBuf::from("/etc/systemd/system").join(SYSTEMD_UNIT)),
            manager: "systemd system unit",
        }),
        (OsKind::MacOs, Scope::User) => {
            let home = env("HOME")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .ok_or_else(|| missing("home"))?;
            let config_dir = config::user_config_dir(os, env).ok_or_else(|| missing("config"))?;
            let log_dir = home.join("Library/Logs/Poker Clock");
            Ok(Layout {
                os,
                scope,
                config_path: config_dir.join("config.toml"),
                data_dir: config_dir.clone(),
                config_dir,
                log_file: Some(log_dir.join("poker-clock.log")),
                log_dir: Some(log_dir),
                registration_path: Some(
                    home.join("Library/LaunchAgents")
                        .join(format!("{LAUNCHD_LABEL}.plist")),
                ),
                manager: "launchd LaunchAgent",
            })
        }
        (OsKind::MacOs, Scope::System) => {
            let config_dir =
                config::service_config_dir(os, env).ok_or_else(|| missing("config"))?;
            let log_dir = PathBuf::from("/Library/Logs/Poker Clock");
            Ok(Layout {
                os,
                scope,
                config_path: config_dir.join("config.toml"),
                data_dir: config_dir.clone(),
                config_dir,
                log_file: Some(log_dir.join("poker-clock.log")),
                log_dir: Some(log_dir),
                registration_path: Some(
                    PathBuf::from("/Library/LaunchDaemons").join(format!("{LAUNCHD_LABEL}.plist")),
                ),
                manager: "launchd LaunchDaemon",
            })
        }
        (OsKind::Windows, _) => {
            let config_dir =
                config::service_config_dir(os, env).ok_or_else(|| missing("ProgramData"))?;
            let data_dir = config_dir.join("data");
            let log_dir = config_dir.join("logs");
            Ok(Layout {
                os,
                scope: Scope::System,
                config_path: config_dir.join("config.toml"),
                config_dir,
                data_dir,
                log_file: Some(log_dir.join("poker-clock.log")),
                log_dir: Some(log_dir),
                registration_path: None,
                manager: "Windows Service",
            })
        }
    }
}

fn env_lookup(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

fn current_layout(scope: Scope) -> anyhow::Result<Layout> {
    let layout =
        layout_for(config::current_os(), scope, &env_lookup).map_err(anyhow::Error::msg)?;
    // Env-derived layout dirs (HOME, XDG_*, ProgramData) must be
    // absolute and control-character-free: a relative
    // WorkingDirectory is rejected by systemd, and a newline in
    // HOME would inject into the unit (audit H1/M12).
    for (what, dir) in [
        ("config directory", &layout.config_dir),
        ("data directory", &layout.data_dir),
    ] {
        if !dir.is_absolute() {
            anyhow::bail!(
                "{what} is not absolute ({}); check HOME/XDG environment variables",
                dir.display()
            );
        }
        validate_registration_path(what, dir)?;
    }
    if let Some(log_dir) = &layout.log_dir {
        if !log_dir.is_absolute() {
            anyhow::bail!("log directory is not absolute ({})", log_dir.display());
        }
        validate_registration_path("log directory", log_dir)?;
    }
    Ok(layout)
}

fn privilege_hint(os: OsKind, scope: Scope) -> &'static str {
    match (os, scope) {
        (OsKind::Windows, _) => {
            "run this from an elevated terminal (PowerShell: Run as Administrator)"
        }
        (_, Scope::System) => "re-run with sudo",
        _ => "check the directory permissions",
    }
}

/// Absolute form of a possibly-relative path (no symlink
/// resolution: the file may not exist yet).
fn absolutize(path: &Path) -> PathBuf {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut out = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Strip the `\\?\` verbatim prefix `canonicalize` adds on
/// Windows; the SCM and firewall tools handle plain paths better.
fn strip_verbatim_prefix(path: &str) -> &str {
    path.strip_prefix(r"\\?\").unwrap_or(path)
}

/// Reject paths that cannot safely appear in a service
/// registration. systemd units are line-based (a newline in a
/// path injects a new directive, potentially `ExecStartPre=+…`
/// running as root), plist XML 1.0 forbids most control
/// characters, and the SCM command line has no safe encoding for
/// them either. Quoting does not contain a line break, so
/// rejection is the honest option (audit H1).
pub fn validate_registration_path(what: &str, path: &Path) -> anyhow::Result<()> {
    let text = path.to_string_lossy();
    if let Some(ch) = text.chars().find(|c| c.is_control()) {
        anyhow::bail!(
            "{what} path contains a control character (U+{:04X}): {text:?}; \
             refusing to register a service with it",
            ch as u32
        );
    }
    Ok(())
}

fn validate_settings_paths(settings: &Settings) -> anyhow::Result<()> {
    validate_registration_path("database", Path::new(&settings.database_path))?;
    if let Some(log) = &settings.log_file {
        validate_registration_path("log file", log)?;
    }
    if let Some(dir) = &settings.tls_dir {
        validate_registration_path("tls dir", dir)?;
    }
    if let Some(cert) = &settings.tls_cert {
        validate_registration_path("tls cert", cert)?;
    }
    if let Some(key) = &settings.tls_key {
        validate_registration_path("tls key", key)?;
    }
    Ok(())
}

/// A versioned package-manager path that the next upgrade will
/// delete out from under a registered service (audit M7):
/// Homebrew Cellar, Scoop's per-version app dir, similar
/// `…/versions/<x>/…` layouts.
pub fn versioned_package_path(path: &Path) -> bool {
    let text = path.to_string_lossy().replace('\\', "/");
    let lower = text.to_lowercase();
    lower.contains("/cellar/") || lower.contains("/scoop/apps/") || lower.contains("/versions/")
}

/// Which exe path to register: prefer the path the user actually
/// invoked when it is a stable symlink/shim location (Homebrew's
/// `bin/` link survives upgrades; the Cellar target does not).
/// On Windows the Scoop shim is a forwarder that cannot speak
/// the SCM protocol, so there the resolved binary is registered
/// and the versioned path is warned about instead.
fn current_exe() -> anyhow::Result<PathBuf> {
    let raw = std::env::current_exe()?;
    let resolved = std::fs::canonicalize(&raw).unwrap_or_else(|_| raw.clone());
    let chosen = choose_exe_path(&raw, &resolved, cfg!(windows));
    if versioned_package_path(&chosen) {
        println!(
            "warning: the binary lives in a versioned package directory ({}); \
             a package upgrade may delete this path and break the service. \
             Re-run `service install` after upgrading, or copy the binary to \
             a stable location first",
            chosen.display()
        );
    }
    Ok(PathBuf::from(strip_verbatim_prefix(
        &chosen.to_string_lossy(),
    )))
}

pub fn choose_exe_path(raw: &Path, resolved: &Path, windows: bool) -> PathBuf {
    if !windows
        && raw != resolved
        && std::fs::symlink_metadata(raw)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        && !versioned_package_path(raw)
    {
        raw.to_path_buf()
    } else {
        resolved.to_path_buf()
    }
}

// ---- config preparation ----------------------------------------------------

pub struct Prepared {
    pub config_path: PathBuf,
    pub settings: Settings,
    /// The config file already existed (kept byte-for-byte)
    /// rather than being generated by this install. Read by the
    /// Windows pre-plant check.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub config_existed: bool,
}

/// Create data/log/config directories and the config file (only
/// if absent — an existing config is kept byte-for-byte and
/// validated). The generated config pins an absolute database
/// path in the platform data directory, plus the rotating log
/// file on macOS/Windows.
fn prepare(layout: &Layout, explicit_config: Option<PathBuf>) -> anyhow::Result<Prepared> {
    let config_path = absolutize(&explicit_config.unwrap_or_else(|| layout.config_path.clone()));
    validate_registration_path("config", &config_path)?;
    let hint = privilege_hint(layout.os, layout.scope);
    let mkdir = |dir: &Path| -> anyhow::Result<()> {
        std::fs::create_dir_all(dir)
            .map_err(|e| anyhow::anyhow!("cannot create {}: {e} ({hint})", dir.display()))
    };
    // A symlinked config in system scope would let whoever
    // planted the link choose what a root/elevated install reads
    // (and, for a dangling link, where it writes). Per-user scope
    // keeps working with dotfiles-style symlinks.
    if layout.scope == Scope::System
        && std::fs::symlink_metadata(&config_path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
    {
        anyhow::bail!(
            "config {} is a symlink; refusing to register a system service \
             through it (replace it with a regular file owned by an administrator)",
            config_path.display()
        );
    }
    let config_existed = config_path.is_file();
    mkdir(&layout.data_dir)?;
    if let Some(log_dir) = &layout.log_dir {
        mkdir(log_dir)?;
    }
    if let Some(parent) = config_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        mkdir(parent)?;
    }
    tighten_layout_dirs(layout);

    if config_existed {
        println!("keeping existing config {}", config_path.display());
    } else {
        let database_path = layout.data_dir.join("poker-clock.db");
        let text = config::example_config_with_log(&database_path, layout.log_file.as_deref());
        // create_new, not check-then-write: a file or dangling
        // symlink appearing at the config path must not be
        // truncated or followed by a privileged install (M1).
        use std::io::Write as _;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&config_path)
            .map_err(|e| {
                anyhow::anyhow!(
                    "cannot create {}: {e} ({hint}); if a file or symlink \
                     appeared there, inspect it and re-run",
                    config_path.display()
                )
            })?;
        file.write_all(text.as_bytes())
            .map_err(|e| anyhow::anyhow!("cannot write {}: {e} ({hint})", config_path.display()))?;
        println!("wrote config {}", config_path.display());
        // The service account must be able to read the config we
        // just created regardless of the installer's umask: a
        // system service runs as a different (dynamic/dedicated)
        // user, a per-user service as the same user. An existing
        // config's permissions are never touched.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let (file_mode, dir_mode) = match (layout.os, layout.scope) {
                // macOS daemon owns its config dir (0750) and the
                // config is tightened to 0600 after chown.
                (OsKind::MacOs, Scope::System) => (0o644, 0o750),
                (_, Scope::System) => (0o644, 0o755),
                (_, Scope::User) => (0o600, 0o700),
            };
            let _ =
                std::fs::set_permissions(&config_path, std::fs::Permissions::from_mode(file_mode));
            if config_path.parent() == Some(layout.config_dir.as_path()) {
                let _ = std::fs::set_permissions(
                    &layout.config_dir,
                    std::fs::Permissions::from_mode(dir_mode),
                );
            }
        }
    }

    let loaded = config::load(
        config::ConfigSource::Explicit(config_path.clone()),
        &config::Overrides::default(),
    )
    .map_err(anyhow::Error::msg)?;
    for warning in &loaded.warnings {
        println!("warning: {warning}");
    }
    if !loaded.errors.is_empty() {
        for error in &loaded.errors {
            eprintln!("error: {error}");
        }
        anyhow::bail!(
            "{} has {} config error(s); fix it (see `poker-clock config check --config {}`) \
             and re-run service install",
            config_path.display(),
            loaded.errors.len(),
            config_path.display()
        );
    }
    let settings = loaded.settings;
    validate_settings_paths(&settings)?;
    // The config controls which directories the privileged
    // installer creates and later grants to the service account
    // (chown/ACL/ReadWritePaths). A system install must never do
    // that to a filesystem/home/system root, however the config
    // got there (audit H3).
    if layout.scope == Scope::System {
        for dir in writable_dirs(layout, &settings) {
            if dangerous_writable_dir(layout, &dir) {
                anyhow::bail!(
                    "config points a writable directory at {} — a system/home \
                     root the installer will not create, chown, or grant to \
                     the service account. Point database_path/[logging] \
                     file/[tls] dir at a dedicated directory (e.g. under {}) \
                     and re-run",
                    dir.display(),
                    layout.data_dir.display()
                );
            }
        }
    }
    // The database and log parents may be custom paths from an
    // existing config; make sure they exist so first start works.
    if settings.database_path != ":memory:" {
        if let Some(parent) = Path::new(&settings.database_path)
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
        {
            mkdir(parent)?;
        }
    }
    if let Some(log_file) = &settings.log_file {
        if let Some(parent) = log_file.parent().filter(|p| !p.as_os_str().is_empty()) {
            mkdir(parent)?;
        }
    }
    if let Some(tls_dir) = &settings.tls_dir {
        mkdir(tls_dir)?;
    }
    #[cfg(unix)]
    if layout.scope == Scope::System {
        // The service runs as a different user (dynamic/dedicated/
        // root); a config only root can read will fail at start.
        // Warn rather than chmod: the file may contain an admin PIN.
        use std::os::unix::fs::PermissionsExt;
        let file_mode = std::fs::metadata(&config_path)
            .map(|m| m.permissions().mode())
            .unwrap_or(0o644);
        let dir_mode = config_path
            .parent()
            .and_then(|parent| std::fs::metadata(parent).ok())
            .map(|m| m.permissions().mode())
            .unwrap_or(0o755);
        // macOS daemon config gets chowned to _pokerclock and
        // tightened to 0600 in install_launchd, so neither
        // warning applies there.
        if layout.os != OsKind::MacOs && (file_mode & 0o004 == 0 || dir_mode & 0o001 == 0) {
            println!(
                "warning: {} (mode {:o}) or its directory (mode {:o}) is not \
                 readable by other users; the service account may not be able \
                 to read the config. If it contains no secrets, chmod 644 the \
                 file and 755 the directory",
                config_path.display(),
                file_mode & 0o777,
                dir_mode & 0o777
            );
        }
        // The PIN-in-a-world-readable-config contradiction
        // (audit M9): a system config the dynamic service user
        // can read is readable by every local user on Linux.
        // Say so specifically, with the supported alternative.
        let config_text = std::fs::read_to_string(&config_path).unwrap_or_default();
        let pin_in_file = config_text
            .lines()
            .any(|l| l.trim_start().starts_with("admin_pin"));
        if pin_in_file && file_mode & 0o004 != 0 && layout.os == OsKind::Linux {
            println!(
                "warning: {} contains admin_pin and is world-readable (mode \
                 {:o}) — every local user can read the PIN. Move it to \
                 ADMIN_PIN in {} (mode 0600, read by systemd via \
                 EnvironmentFile) and remove it from the config",
                config_path.display(),
                file_mode & 0o777,
                layout.config_dir.join("poker-clock.env").display()
            );
        }
    }
    // Per-user install: an existing config with a PIN that other
    // local users can read gets tightened (same owner, no
    // service-account readership to preserve).
    #[cfg(unix)]
    if layout.scope == Scope::User {
        use std::os::unix::fs::PermissionsExt;
        let config_text = std::fs::read_to_string(&config_path).unwrap_or_default();
        let pin_in_file = config_text
            .lines()
            .any(|l| l.trim_start().starts_with("admin_pin"));
        if pin_in_file {
            if let Ok(meta) = std::fs::metadata(&config_path) {
                if meta.permissions().mode() & 0o077 != 0
                    && std::fs::set_permissions(
                        &config_path,
                        std::fs::Permissions::from_mode(0o600),
                    )
                    .is_ok()
                {
                    println!(
                        "tightened {} to mode 0600 (it contains admin_pin)",
                        config_path.display()
                    );
                }
            }
        }
    }
    warn_about_settings(layout, &settings);
    Ok(Prepared {
        config_path,
        settings,
        config_existed,
    })
}

/// Tighten the layout's own data/log/config directories (never
/// config-controlled custom dirs): per-user 0700; system 0750
/// where the service account owns or will own them (macOS), and
/// left to systemd/ACL hardening on Linux/Windows. Only modes
/// are narrowed, and only on directories inside the layout.
fn tighten_layout_dirs(layout: &Layout) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = match (layout.os, layout.scope) {
            (_, Scope::User) => Some(0o700),
            (OsKind::MacOs, Scope::System) => Some(0o750),
            // Linux system: StateDirectory/ConfigurationDirectory
            // ownership is systemd's; Windows uses ACLs.
            _ => None,
        };
        if let Some(mode) = mode {
            let mut dirs = vec![layout.data_dir.clone(), layout.config_dir.clone()];
            if let Some(log_dir) = &layout.log_dir {
                dirs.push(log_dir.clone());
            }
            dirs.sort();
            dirs.dedup();
            for dir in dirs {
                // Never chmod through a symlink.
                if std::fs::symlink_metadata(&dir)
                    .map(|m| !m.file_type().is_symlink())
                    .unwrap_or(false)
                {
                    let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode));
                }
            }
        }
    }
    #[cfg(not(unix))]
    let _ = layout;
}

/// Directories a privileged install must never create/chown/
/// grant wholesale: filesystem roots, system roots, home roots
/// and the installing user's home itself (audit H3).
pub fn dangerous_writable_dir(layout: &Layout, dir: &Path) -> bool {
    let text = dir.to_string_lossy().replace('\\', "/");
    let trimmed = text.trim_end_matches('/');
    if trimmed.is_empty() || trimmed == "." {
        return true;
    }
    // "/" or "C:" / "C:/"
    let components: Vec<&str> = trimmed.split('/').filter(|c| !c.is_empty()).collect();
    if components.len() <= 1 {
        return true;
    }
    let lower = trimmed.to_lowercase();
    const ROOTS: &[&str] = &[
        "/etc",
        "/usr",
        "/var",
        "/home",
        "/users",
        "/library",
        "/system",
        "/bin",
        "/sbin",
        "/opt",
        "/root",
        "/private",
        "/programdata",
    ];
    if ROOTS.contains(&lower.as_str()) {
        return true;
    }
    // A home directory itself: /home/<user>, /Users/<user>,
    // C:/Users/<user> — granting/chowning the whole home tree.
    if components.len() == 2
        && (components[0].eq_ignore_ascii_case("home")
            || components[0].eq_ignore_ascii_case("users"))
    {
        return true;
    }
    if components.len() == 3
        && components[1].eq_ignore_ascii_case("users")
        && components[0].ends_with(':')
    {
        return true;
    }
    // Windows system roots.
    if components.len() == 2
        && components[0].ends_with(':')
        && (components[1].eq_ignore_ascii_case("windows")
            || components[1].eq_ignore_ascii_case("program files")
            || components[1].eq_ignore_ascii_case("program files (x86)")
            || components[1].eq_ignore_ascii_case("programdata"))
    {
        return true;
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() && Path::new(&home) == dir {
            return true;
        }
    }
    let _ = layout;
    false
}

/// Is `dir` one of (or inside) the layout's own directories?
/// Only those get recursive ownership/ACL treatment; custom
/// config dirs get non-recursive grants (audit H3).
pub fn inside_layout(layout: &Layout, dir: &Path) -> bool {
    let mut roots = vec![layout.config_dir.clone(), layout.data_dir.clone()];
    if let Some(log_dir) = &layout.log_dir {
        roots.push(log_dir.clone());
    }
    roots
        .iter()
        .any(|root| dir == root || dir.starts_with(root))
}

fn warn_about_settings(layout: &Layout, settings: &Settings) {
    let db_parent = Path::new(&settings.database_path)
        .parent()
        .map(|p| p.to_path_buf());
    match layout.os {
        OsKind::Linux if layout.scope == Scope::System => {
            if db_parent.as_deref() != Some(layout.data_dir.as_path()) {
                println!(
                    "warning: database is outside {}; the hardened unit runs as a \
                     dynamic user and may not be able to write there. Keeping the \
                     database in {} is recommended",
                    layout.data_dir.display(),
                    layout.data_dir.display()
                );
            }
        }
        OsKind::Windows if settings.log_file.is_none() => {
            if let Some(log_file) = &layout.log_file {
                println!(
                    "warning: the config sets no [logging] file; a Windows service \
                     has no console, so logs will be discarded. Add:\n  \
                     [logging]\n  stderr = false\n  file = \"{}\"",
                    log_file.display()
                );
            }
        }
        OsKind::MacOs if settings.log_file.is_none() => {
            println!(
                "warning: the config sets no [logging] file; launchd will redirect \
                 stderr to a plain file with no rotation"
            );
        }
        _ => {}
    }
    if settings.database_path == ":memory:" {
        println!(
            "warning: database_path is :memory: — the service will lose all \
             state on every restart"
        );
    }
    if layout.scope == Scope::System {
        for dir in writable_dirs(layout, settings) {
            if !inside_layout(layout, &dir) {
                println!(
                    "warning: {} is outside the service directories; the \
                     installer grants the service account access to that \
                     directory only (no recursive ownership/ACL changes)",
                    dir.display()
                );
            }
        }
    }
    if layout.scope == Scope::User && settings.port < 1024 {
        println!(
            "warning: port {} is privileged; a per-user service may not be able \
             to bind it (use a port >= 1024, or install with --system)",
            settings.port
        );
    }
}

/// Directories the service process must be able to write: the
/// data dir, the database's parent (TLS dir and `.secret` live
/// next to the DB) and the log file's parent.
fn writable_dirs(layout: &Layout, settings: &Settings) -> Vec<PathBuf> {
    let mut dirs = vec![layout.data_dir.clone()];
    if let Some(parent) = Path::new(&settings.database_path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
    {
        dirs.push(parent.to_path_buf());
    }
    if let Some(log_file) = &settings.log_file {
        if let Some(parent) = log_file.parent().filter(|p| !p.as_os_str().is_empty()) {
            dirs.push(parent.to_path_buf());
        }
    }
    if let Some(log_dir) = &layout.log_dir {
        dirs.push(log_dir.clone());
    }
    // A custom TLS directory must be writable too, or cert
    // generation fails under ProtectSystem=strict / the daemon
    // account (audit M12). The default tls/ next to the DB is
    // already covered by the database parent.
    if let Some(tls_dir) = &settings.tls_dir {
        dirs.push(tls_dir.clone());
    }
    dirs.sort();
    dirs.dedup();
    dirs
}

fn logs_description(layout: &Layout, settings: Option<&Settings>) -> String {
    match layout.os {
        OsKind::Linux => {
            let user = if layout.scope == Scope::User {
                " --user"
            } else {
                ""
            };
            match settings.and_then(|s| s.log_file.as_ref()) {
                Some(file) => format!(
                    "journalctl{user} -u {SYSTEMD_UNIT} -f (plus log file {})",
                    file.display()
                ),
                None => format!("journalctl{user} -u {SYSTEMD_UNIT} -f"),
            }
        }
        _ => {
            let file = settings
                .and_then(|s| s.log_file.clone())
                .or_else(|| layout.log_file.clone());
            match file {
                Some(file) => format!("{} (rotates at 10 MiB, 3 backups)", file.display()),
                None => "stderr (no log file configured)".into(),
            }
        }
    }
}

fn print_summary(layout: &Layout, prepared: &Prepared, verb: &str) {
    println!("{verb} {} ({})", WINDOWS_DISPLAY_NAME, layout.manager);
    println!("  config:   {}", prepared.config_path.display());
    println!("  database: {}", prepared.settings.database_path);
    println!(
        "  logs:     {}",
        logs_description(layout, Some(&prepared.settings))
    );
    println!(
        "  manage:   poker-clock service status|start|stop|uninstall{}",
        if layout.scope == Scope::System && layout.os != OsKind::Windows {
            " --system"
        } else {
            ""
        }
    );
}

// ---- registration file generation (pure, unit-tested) ----------------------

/// Quote one argument for a systemd `ExecStart=` line: double
/// quotes, with `\`, `"`, `%` (specifier) and `$` (variable)
/// escaped.
fn systemd_quote(arg: &str) -> String {
    let mut out = String::from("\"");
    for ch in arg.chars() {
        match ch {
            '\\' | '"' => {
                out.push('\\');
                out.push(ch);
            }
            '%' => out.push_str("%%"),
            '$' => out.push_str("$$"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// Escape a bare (unquoted) systemd path value such as
/// `WorkingDirectory=`: quoting is not accepted there, so spaces
/// and backslashes use systemd's C-style `\xNN` escapes and `%`
/// is doubled. Control characters never reach here —
/// `validate_registration_path` rejects them at install time.
fn systemd_escape_path(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        match ch {
            '%' => out.push_str("%%"),
            ' ' => out.push_str("\\x20"),
            '\\' => out.push_str("\\x5c"),
            '"' => out.push_str("\\x22"),
            _ => out.push(ch),
        }
    }
    out
}

pub const GENERATED_MARKER: &str = "Generated by `poker-clock service install`";

pub struct UnitSpec<'a> {
    pub exe: &'a Path,
    pub config_path: &'a Path,
    pub scope: Scope,
    pub data_dir: &'a Path,
    pub writable_dirs: &'a [PathBuf],
    pub port: u16,
    pub http_port: u16,
    pub tls: bool,
    /// Optional `EnvironmentFile=` for secrets (ADMIN_PIN) that
    /// must not live in the world-readable system config.
    pub env_file: Option<&'a Path>,
}

/// The systemd unit. Hardened: dynamic/dedicated user, strict
/// filesystem protection with only the data dirs writable,
/// private /tmp, no new privileges, empty capability set (unless
/// a privileged port is configured on the system unit), restart
/// on failure, journald via stderr.
pub fn systemd_unit(spec: &UnitSpec) -> String {
    let system = spec.scope == Scope::System;
    let privileged_port = spec.port < 1024 || (spec.tls && (1..1024).contains(&spec.http_port));
    let mut unit = String::new();
    unit.push_str(&format!(
        "# {GENERATED_MARKER}; re-running install overwrites this file \
         (a differing previous version is kept as .bak).\n"
    ));
    unit.push_str("[Unit]\nDescription=Poker Clock tournament server\n");
    if system {
        unit.push_str("After=network-online.target\nWants=network-online.target\n");
    }
    unit.push_str("StartLimitIntervalSec=300\nStartLimitBurst=10\n\n[Service]\nType=simple\n");
    unit.push_str(&format!(
        "ExecStart={} serve --config {}\n",
        systemd_quote(&spec.exe.to_string_lossy()),
        systemd_quote(&spec.config_path.to_string_lossy())
    ));
    unit.push_str(&format!(
        "WorkingDirectory={}\n",
        systemd_escape_path(&spec.data_dir.to_string_lossy())
    ));
    if let Some(env_file) = spec.env_file {
        // `-` prefix: absence is fine. systemd reads this as
        // root before dropping to the dynamic user, so it can
        // stay mode 0600 while holding ADMIN_PIN.
        unit.push_str(&format!(
            "EnvironmentFile=-{}\n",
            systemd_escape_path(&env_file.to_string_lossy())
        ));
    }
    unit.push_str("Restart=on-failure\nRestartSec=5\nTimeoutStopSec=15\nKillSignal=SIGTERM\n");
    unit.push_str("StandardOutput=journal\nStandardError=journal\nSyslogIdentifier=poker-clock\n");
    unit.push_str("UMask=0077\n");
    if system {
        unit.push_str(
            "DynamicUser=yes\nStateDirectory=poker-clock\nConfigurationDirectory=poker-clock\n",
        );
    }
    // The full hardening set is system-only. Several directives
    // (PrivateDevices, ProtectKernel*, ProtectClock/Hostname,
    // RestrictRealtime/SUIDSGID, CapabilityBoundingSet) make
    // systemd drop capabilities from the bounding set, which a
    // user manager cannot do without CAP_SETPCAP — the unit then
    // fails with status=218/CAPABILITIES in restricted
    // environments (observed on GitHub-hosted runners). The user
    // unit keeps the namespace/seccomp directives that need no
    // capability changes; an unprivileged user process holds no
    // capabilities anyway.
    unit.push_str(
        "NoNewPrivileges=yes\nPrivateTmp=yes\n\
         ProtectSystem=strict\nProtectHome=read-only\n\
         LockPersonality=yes\nMemoryDenyWriteExecute=yes\n\
         SystemCallArchitectures=native\n\
         RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK\n",
    );
    if system {
        unit.push_str(
            "PrivateDevices=yes\n\
             ProtectKernelTunables=yes\nProtectKernelModules=yes\n\
             ProtectKernelLogs=yes\nProtectControlGroups=yes\n\
             ProtectClock=yes\nProtectHostname=yes\n\
             RestrictRealtime=yes\nRestrictSUIDSGID=yes\nRemoveIPC=yes\n",
        );
    }
    if system {
        // CapabilityBoundingSet is system-only: a user manager
        // cannot drop the bounding set (no CAP_SETPCAP), and the
        // unit fails with status=218/CAPABILITIES. An unprivileged
        // user process holds no capabilities anyway.
        if privileged_port {
            unit.push_str(
                "AmbientCapabilities=CAP_NET_BIND_SERVICE\n\
                 CapabilityBoundingSet=CAP_NET_BIND_SERVICE\n",
            );
        } else {
            unit.push_str("CapabilityBoundingSet=\n");
        }
    }
    for dir in spec.writable_dirs {
        // `-` prefix: a writable dir deleted after install must
        // not fail the unit with 226/NAMESPACE (audit M12). The
        // `-` goes inside the quotes for systemd's parser.
        let quoted = systemd_quote(&dir.to_string_lossy());
        unit.push_str(&format!("ReadWritePaths=\"-{}\n", &quoted[1..]));
    }
    unit.push_str("\n[Install]\n");
    unit.push_str(if system {
        "WantedBy=multi-user.target\n"
    } else {
        "WantedBy=default.target\n"
    });
    unit
}

fn xml_escape(value: &str) -> String {
    // Strip characters XML 1.0 forbids outright (most control
    // characters): install rejects them in paths up front, this
    // is the belt-and-braces so a plist is never unloadable.
    let cleaned: String = value
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r'))
        .collect();
    cleaned
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn xml_unescape(value: &str) -> String {
    value
        .replace("&quot;", "\"")
        .replace("&gt;", ">")
        .replace("&lt;", "<")
        .replace("&amp;", "&")
}

pub struct PlistSpec<'a> {
    pub exe: &'a Path,
    pub config_path: &'a Path,
    pub scope: Scope,
    pub data_dir: &'a Path,
    pub log_dir: &'a Path,
    /// Dedicated daemon account, when it exists (`_pokerclock`).
    pub user_name: Option<&'a str>,
}

/// The launchd plist: RunAtLoad, KeepAlive on crash only
/// (`SuccessfulExit=false`, so a clean stop stays stopped until
/// the next login/boot or explicit start), stdout/stderr to log
/// files (the rotating `[logging] file` carries the real logs).
pub fn launchd_plist(spec: &PlistSpec) -> String {
    let mut plist = String::new();
    plist.push_str(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n",
    );
    plist.push_str(&format!(
        "<!-- {GENERATED_MARKER}; re-running install overwrites this file \
         (a differing previous version is kept as .bak). -->\n<dict>\n"
    ));
    plist.push_str(&format!(
        "  <key>Label</key>\n  <string>{LAUNCHD_LABEL}</string>\n"
    ));
    plist.push_str("  <key>ProgramArguments</key>\n  <array>\n");
    for arg in [
        spec.exe.to_string_lossy().into_owned(),
        "serve".into(),
        "--config".into(),
        spec.config_path.to_string_lossy().into_owned(),
    ] {
        plist.push_str(&format!("    <string>{}</string>\n", xml_escape(&arg)));
    }
    plist.push_str("  </array>\n");
    plist.push_str(&format!(
        "  <key>WorkingDirectory</key>\n  <string>{}</string>\n",
        xml_escape(&spec.data_dir.to_string_lossy())
    ));
    plist.push_str("  <key>RunAtLoad</key>\n  <true/>\n");
    plist.push_str(
        "  <key>KeepAlive</key>\n  <dict>\n    <key>SuccessfulExit</key>\n    \
         <false/>\n  </dict>\n",
    );
    plist.push_str("  <key>ThrottleInterval</key>\n  <integer>5</integer>\n");
    plist.push_str(&format!(
        "  <key>ProcessType</key>\n  <string>{}</string>\n",
        if spec.scope == Scope::System {
            "Background"
        } else {
            "Interactive"
        }
    ));
    if let Some(user) = spec.user_name {
        plist.push_str(&format!(
            "  <key>UserName</key>\n  <string>{}</string>\n",
            xml_escape(user)
        ));
    }
    // stdout goes to /dev/null: launchd redirect files never
    // rotate, and the rotating [logging] file is the real log.
    // stderr keeps a file so panics/startup failures are not
    // lost; install/start truncate it if it grows past the
    // rotating log's cap (audit M8).
    plist.push_str("  <key>StandardOutPath</key>\n  <string>/dev/null</string>\n");
    plist.push_str(&format!(
        "  <key>StandardErrorPath</key>\n  <string>{}</string>\n",
        xml_escape(
            &spec
                .log_dir
                .join("poker-clock.stderr.log")
                .to_string_lossy()
        )
    ));
    plist.push_str("</dict>\n</plist>\n");
    plist
}

/// TCP ports the Windows firewall rule must open: the main port,
/// plus the plain-HTTP TV port when TLS dual-publish is on.
#[cfg_attr(not(windows), allow(dead_code))] // Windows backend only; unit-tested everywhere
pub fn firewall_ports(port: u16, http_port: u16, tls: bool) -> Vec<u16> {
    let mut ports = vec![port];
    if tls && http_port != 0 && http_port != port {
        ports.push(http_port);
    }
    ports
}

pub const FIREWALL_DESCRIPTION: &str = "Poker Clock tournament server (LAN)";
pub const FIREWALL_DESCRIPTION_MDNS: &str = "Poker Clock mDNS/Bonjour name (pokerclock.local)";

/// `netsh advfirewall` argument vectors (without the `netsh`
/// program name) to add the named inbound rules. Private/domain
/// profiles only: this is a LAN tool, and the public profile is
/// for untrusted networks. Rules are program-scoped so another
/// local process squatting the port does not inherit the LAN
/// opening (audit M4).
#[cfg_attr(not(windows), allow(dead_code))] // Windows backend only; unit-tested everywhere
pub fn firewall_add_args(ports: &[u16], exe: &Path) -> Vec<Vec<String>> {
    let localport = ports
        .iter()
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let program = format!("program={}", exe.to_string_lossy());
    vec![
        vec![
            "advfirewall".into(),
            "firewall".into(),
            "add".into(),
            "rule".into(),
            format!("name={FIREWALL_RULE}"),
            "dir=in".into(),
            "action=allow".into(),
            "protocol=TCP".into(),
            format!("localport={localport}"),
            program.clone(),
            "profile=private,domain".into(),
            format!("description={FIREWALL_DESCRIPTION}"),
        ],
        vec![
            "advfirewall".into(),
            "firewall".into(),
            "add".into(),
            "rule".into(),
            format!("name={FIREWALL_RULE_MDNS}"),
            "dir=in".into(),
            "action=allow".into(),
            "protocol=UDP".into(),
            "localport=5353".into(),
            program,
            "profile=private,domain".into(),
            format!("description={FIREWALL_DESCRIPTION_MDNS}"),
        ],
    ]
}

/// Does `netsh advfirewall firewall show rule name=… verbose`
/// output describe a rule we created? Delete-by-name removes
/// *every* rule with that name, including an admin's hand-made
/// one, so uninstall/install only delete when the existing rule
/// carries our description or points at our binary (audit M4).
/// Older installs created rules with our description but no
/// program scope; those still match.
#[cfg_attr(not(windows), allow(dead_code))] // Windows backend only; unit-tested everywhere
pub fn firewall_rule_is_ours(show_output: &str, exe: Option<&Path>) -> bool {
    if show_output.contains(FIREWALL_DESCRIPTION) || show_output.contains(FIREWALL_DESCRIPTION_MDNS)
    {
        return true;
    }
    if let Some(exe) = exe {
        let exe_text = exe.to_string_lossy().to_lowercase();
        for line in show_output.lines() {
            let line = line.trim();
            if let Some(program) = line.strip_prefix("Program:") {
                if program.trim().to_lowercase() == exe_text {
                    return true;
                }
            }
        }
    }
    false
}

/// Parse `icacls <path>` output into (principal, rights)
/// pairs. Principals may contain spaces (`NT AUTHORITY\SYSTEM`),
/// and the first line prefixes the queried path, so the caller
/// passes that path to strip it.
#[cfg_attr(not(windows), allow(dead_code))] // Windows backend only; unit-tested everywhere
pub fn icacls_aces(output: &str, path: &str) -> Vec<(String, String)> {
    let mut aces = Vec::new();
    for line in output.lines() {
        let Some(colon) = line.rfind(":(") else {
            continue;
        };
        let rights = line[colon + 1..].trim().to_string();
        let mut before = line[..colon].trim();
        if let Some(rest) = before.strip_prefix(path) {
            before = rest.trim();
        }
        let principal = before.to_string();
        if principal.contains('\\') || principal == "Everyone" || principal == "CREATOR OWNER" {
            aces.push((principal, rights));
        }
    }
    aces
}

/// A principal outside the trusted set (SYSTEM, Administrators,
/// the virtual service account, CREATOR OWNER) holding
/// write-ish rights (W/M/F) in `icacls <path>` output. Used to
/// detect a pre-planted ProgramData config (audit H4) and a
/// user-writable service binary (audit H5/M13). Heuristic over
/// icacls' text format, not a full ACL read: inherit-only ACEs
/// `(IO)` are ignored, and the installing admin's own explicit
/// ACE will also match — callers decide whether that is a
/// refusal (pre-existing config) or a warning (binary path).
#[cfg_attr(not(windows), allow(dead_code))] // Windows backend only; unit-tested everywhere
pub fn icacls_untrusted_writer(output: &str, path: &str) -> Option<String> {
    const TRUSTED: &[&str] = &[
        "nt authority\\system",
        "builtin\\administrators",
        "nt service\\pokerclock",
        "creator owner",
        "nt authority\\local service",
        "nt authority\\network service",
    ];
    for (principal, rights) in icacls_aces(output, path) {
        if rights.contains("(IO)") || rights.contains("(DENY)") {
            continue;
        }
        let write = rights.contains("(F)")
            || rights.contains("(M)")
            || rights.contains("(W)")
            || rights.contains("WD")
            || rights.contains("AD");
        if write && !TRUSTED.contains(&principal.to_lowercase().as_str()) {
            return Some(principal);
        }
    }
    None
}

/// All principals holding an ACE in `icacls <path>` output.
#[cfg_attr(not(windows), allow(dead_code))] // Windows backend only; unit-tested everywhere
pub fn icacls_principals(output: &str, path: &str) -> Vec<String> {
    let mut principals = Vec::new();
    for (principal, _) in icacls_aces(output, path) {
        if !principals.contains(&principal) {
            principals.push(principal);
        }
    }
    principals
}

#[cfg_attr(not(windows), allow(dead_code))] // Windows backend only; unit-tested everywhere
pub fn firewall_delete_args() -> Vec<Vec<String>> {
    [FIREWALL_RULE, FIREWALL_RULE_MDNS]
        .iter()
        .map(|name| {
            vec![
                "advfirewall".into(),
                "firewall".into(),
                "delete".into(),
                "rule".into(),
                format!("name={name}"),
            ]
        })
        .collect()
}

// ---- registration parsing (status/uninstall after --config) ----------------

fn config_from_args(args: &[String]) -> Option<PathBuf> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--config" {
            return iter.next().map(PathBuf::from);
        }
        if let Some(value) = arg.strip_prefix("--config=") {
            return Some(PathBuf::from(value));
        }
    }
    None
}

/// Tokenize a systemd ExecStart value (double-quoted arguments,
/// backslash escapes, `%%`/`$$` unescaping).
fn systemd_tokenize(value: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut chars = value.chars().peekable();
    let mut in_quotes = false;
    let mut has_token = false;
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                has_token = true;
            }
            '\\' if in_quotes => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            '%' if chars.peek() == Some(&'%') => {
                chars.next();
                current.push('%');
            }
            '$' if chars.peek() == Some(&'$') => {
                chars.next();
                current.push('$');
            }
            c if c.is_whitespace() && !in_quotes => {
                if has_token || !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            c => {
                current.push(c);
                has_token = true;
            }
        }
    }
    if has_token || !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn systemd_exec_args(unit_text: &str) -> Option<Vec<String>> {
    // Last non-empty ExecStart wins (an empty `ExecStart=`
    // resets the list in systemd; hand-edited units may carry
    // several lines).
    unit_text
        .lines()
        .filter_map(|line| line.strip_prefix("ExecStart="))
        .rfind(|value| !value.trim().is_empty())
        .map(systemd_tokenize)
}

fn plist_strings(plist_text: &str) -> Vec<String> {
    let mut strings = Vec::new();
    let mut rest = plist_text;
    while let Some(start) = rest.find("<string>") {
        rest = &rest[start + "<string>".len()..];
        let Some(end) = rest.find("</string>") else {
            break;
        };
        strings.push(xml_unescape(&rest[..end]));
        rest = &rest[end + "</string>".len()..];
    }
    strings
}

/// The `ProgramArguments` array only, so a `--config` string
/// elsewhere in a hand-edited plist cannot be mistaken for the
/// registered config.
fn plist_program_args(plist_text: &str) -> Vec<String> {
    let Some(start) = plist_text.find("<key>ProgramArguments</key>") else {
        return Vec::new();
    };
    let rest = &plist_text[start..];
    let Some(array_start) = rest.find("<array>") else {
        return Vec::new();
    };
    let rest = &rest[array_start..];
    let end = rest.find("</array>").unwrap_or(rest.len());
    plist_strings(&rest[..end])
}

/// Tokenize a Windows command line (the SCM `BinaryPathName`)
/// following the usual quoting/backslash rules.
#[cfg_attr(not(windows), allow(dead_code))] // Windows backend only; unit-tested everywhere
pub fn windows_tokenize(command_line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut chars = command_line.chars().peekable();
    let mut in_quotes = false;
    let mut has_token = false;
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                // Count the backslash run; it only escapes a
                // following quote (halving itself).
                let mut count = 1;
                while chars.peek() == Some(&'\\') {
                    chars.next();
                    count += 1;
                }
                if chars.peek() == Some(&'"') {
                    for _ in 0..count / 2 {
                        current.push('\\');
                    }
                    if count % 2 == 1 {
                        chars.next();
                        current.push('"');
                    }
                    // Even count: the quote is a delimiter, left
                    // for the next iteration.
                } else {
                    for _ in 0..count {
                        current.push('\\');
                    }
                }
                has_token = true;
            }
            '"' => {
                in_quotes = !in_quotes;
                has_token = true;
            }
            c if c.is_whitespace() && !in_quotes => {
                if has_token || !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            c => {
                current.push(c);
                has_token = true;
            }
        }
    }
    if has_token || !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// (binary, config) recorded in an existing registration, so
/// status/uninstall report the real paths even after an install
/// with a custom `--config`.
fn registration_paths(layout: &Layout) -> (Option<PathBuf>, Option<PathBuf>) {
    let Some(path) = &layout.registration_path else {
        return (None, None);
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return (None, None);
    };
    match layout.os {
        OsKind::Linux => match systemd_exec_args(&text) {
            Some(args) => (args.first().map(PathBuf::from), config_from_args(&args)),
            None => (None, None),
        },
        OsKind::MacOs => {
            let args = plist_program_args(&text);
            // ProgramArguments: exe, serve, --config, path.
            (args.first().map(PathBuf::from), config_from_args(&args))
        }
        OsKind::Windows => (None, None),
    }
}

// ---- running OS commands ----------------------------------------------------

struct CmdOutput {
    success: bool,
    stdout: String,
    stderr: String,
}

/// Absolute locations for elevated helper commands. Resolving
/// `systemctl`/`chown` through a user-influenced PATH, or
/// `netsh.exe` through the application directory (Windows
/// searches it before System32), would let a planted binary run
/// with the installer's privileges (audit M2).
pub fn helper_candidates(os: OsKind, name: &str) -> Vec<PathBuf> {
    match os {
        OsKind::Windows => {
            let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
            vec![PathBuf::from(root)
                .join("System32")
                .join(format!("{name}.exe"))]
        }
        OsKind::MacOs => match name {
            "launchctl" => vec![PathBuf::from("/bin/launchctl")],
            "chown" => vec![PathBuf::from("/usr/sbin/chown")],
            "id" => vec![PathBuf::from("/usr/bin/id")],
            _ => vec![PathBuf::from(format!("/usr/bin/{name}"))],
        },
        OsKind::Linux => ["/usr/bin", "/bin", "/usr/sbin", "/sbin"]
            .iter()
            .map(|dir| PathBuf::from(dir).join(name))
            .collect(),
    }
}

fn helper_path(name: &str) -> PathBuf {
    let candidates = helper_candidates(config::current_os(), name);
    for candidate in &candidates {
        if candidate.is_file() {
            return candidate.clone();
        }
    }
    // Fall back to the first absolute candidate so the error
    // names a real path instead of silently using PATH.
    candidates
        .into_iter()
        .next()
        .unwrap_or_else(|| PathBuf::from(name))
}

fn run_command(program: &str, args: &[String]) -> Result<CmdOutput, String> {
    let resolved = helper_path(program);
    match std::process::Command::new(&resolved).args(args).output() {
        Ok(output) => Ok(CmdOutput {
            success: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).trim().to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        }),
        Err(e) => Err(format!("cannot run {program}: {e}")),
    }
}

fn display_command(program: &str, args: &[String]) -> String {
    let mut parts = vec![program.to_string()];
    for arg in args {
        if arg.contains(char::is_whitespace) || arg.contains('"') {
            // Escape embedded quotes/backslashes so the printed
            // manual fallback is pasteable as shown.
            let escaped = arg.replace('"', "\\\"");
            parts.push(format!("\"{escaped}\""));
        } else {
            parts.push(arg.clone());
        }
    }
    parts.join(" ")
}

fn run_ok(program: &str, args: &[String], hint: &str) -> anyhow::Result<String> {
    let output = run_command(program, args).map_err(anyhow::Error::msg)?;
    if output.success {
        Ok(output.stdout)
    } else {
        let detail = if output.stderr.is_empty() {
            output.stdout
        } else {
            output.stderr
        };
        anyhow::bail!(
            "`{}` failed: {detail}\n{hint}",
            display_command(program, args)
        )
    }
}

fn systemctl_args(scope: Scope, args: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    if scope == Scope::User {
        out.push("--user".to_string());
    }
    out.extend(args.iter().map(|a| a.to_string()));
    out
}

fn systemctl_hint(scope: Scope) -> &'static str {
    match scope {
        Scope::System => {
            "systemd system services need root: re-run with sudo. If this machine \
             does not run systemd, run `poker-clock serve --config <path>` under \
             your init system instead"
        }
        Scope::User => {
            "a systemd user session is required. On a headless box, log in once \
             and run `loginctl enable-linger $USER`, then retry. If this machine \
             does not run systemd, run `poker-clock serve --config <path>` under \
             your init system instead"
        }
    }
}

fn launchctl_domain(scope: Scope, uid: u32) -> String {
    match scope {
        Scope::User => format!("gui/{uid}"),
        Scope::System => "system".to_string(),
    }
}

fn current_uid() -> anyhow::Result<u32> {
    let out = run_ok("id", &["-u".to_string()], "cannot determine the user id")?;
    out.parse()
        .map_err(|_| anyhow::anyhow!("cannot parse uid from `id -u`: {out}"))
}

fn user_exists(name: &str) -> bool {
    run_command("id", &["-u".to_string(), name.to_string()])
        .map(|out| out.success)
        .unwrap_or(false)
}

// ---- install ----------------------------------------------------------------

pub fn install(
    system: bool,
    user: bool,
    config: Option<PathBuf>,
    no_start: bool,
) -> anyhow::Result<()> {
    let os = config::current_os();
    let scope = resolve_scope(os, system, user).map_err(anyhow::Error::msg)?;
    let layout = current_layout(scope)?;
    let exe = current_exe()?;
    validate_registration_path("binary", &exe)?;
    // Windows: prove SCM elevation (and learn any existing
    // registration's config, to preserve it) BEFORE prepare()
    // creates directories/config — an unelevated run must not
    // leave attacker-owned state for a later elevated install
    // to adopt (audit H4/M3).
    let mut config = config;
    if os == OsKind::Windows {
        let existing = windows::preflight()?;
        if config.is_none() {
            if let Some(existing_config) = existing {
                if existing_config != layout.config_path {
                    println!(
                        "keeping the existing service's config {}",
                        existing_config.display()
                    );
                    config = Some(existing_config);
                }
            }
        }
    }
    let prepared = prepare(&layout, config)?;
    if scope == Scope::System {
        check_system_registration_paths(&layout, &exe, &prepared)?;
    }
    match os {
        OsKind::Linux => install_systemd(&layout, &exe, &prepared, no_start),
        OsKind::MacOs => install_launchd(&layout, &exe, &prepared, no_start),
        OsKind::Windows => windows::install(&layout, &exe, &prepared, no_start),
    }
}

/// A system registration must not execute (or read config from)
/// files unprivileged users can replace: that is a
/// privilege-escalation persistence primitive (audit H5).
/// Unix: refuse when the exe/config is group/world-writable or
/// owned by neither root nor the daemon account; warn loudly
/// when a parent directory is non-root-owned (Homebrew's
/// user-owned /usr/local/bin on Intel Macs). Windows: warn
/// loudly via the icacls heuristic (the installing admin's own
/// ACE cannot be distinguished from another user's).
fn check_system_registration_paths(
    layout: &Layout,
    exe: &Path,
    prepared: &Prepared,
) -> anyhow::Result<()> {
    let _ = layout; // used by the Unix branch below
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let daemon_uid = if layout.os == OsKind::MacOs {
            uid_of("_pokerclock")
        } else {
            None
        };
        for (what, path) in [("binary", exe), ("config", prepared.config_path.as_path())] {
            // Follow symlinks for the target's owner/mode (a
            // Homebrew bin/ link points into the Cellar).
            if let Ok(meta) = std::fs::metadata(path) {
                let mode = meta.permissions().mode();
                if mode & 0o022 != 0 {
                    anyhow::bail!(
                        "{what} {} is group/world-writable (mode {:o}); \
                         refusing to register a system service on it. \
                         chmod go-w it (or install it root-owned) and re-run",
                        path.display(),
                        mode & 0o777
                    );
                }
                let owner_ok = meta.uid() == 0 || Some(meta.uid()) == daemon_uid;
                if !owner_ok {
                    anyhow::bail!(
                        "{what} {} is owned by uid {}, not root; a system \
                         service executing/reading a user-owned {what} is a \
                         privilege-escalation path. Install it root-owned \
                         (e.g. /usr/local/bin) and re-run `service install \
                         --system` from there",
                        path.display(),
                        meta.uid()
                    );
                }
            }
            if let Some(parent) = path.parent() {
                if let Ok(meta) = std::fs::metadata(parent) {
                    if meta.uid() != 0 || meta.permissions().mode() & 0o022 != 0 {
                        println!(
                            "warning: {} is in {}, which is not root-owned \
                             and/or is group/world-writable (owner uid {}, \
                             mode {:o}); whoever can write that directory \
                             can replace the {what} the system service uses",
                            path.display(),
                            parent.display(),
                            meta.uid(),
                            meta.permissions().mode() & 0o777
                        );
                    }
                }
            }
        }
    }
    #[cfg(windows)]
    {
        for (what, path) in [("binary", exe), ("config", prepared.config_path.as_path())] {
            if let Some(principal) = windows::untrusted_writer(path) {
                println!(
                    "warning: {what} {} is writable by {principal}; whoever \
                     can replace it controls the service account. Installing \
                     under Program Files (the MSI default) avoids this",
                    path.display()
                );
            }
        }
    }
    #[cfg(not(any(unix, windows)))]
    let _ = (layout, exe, prepared);
    Ok(())
}

#[cfg(unix)]
fn uid_of(name: &str) -> Option<u32> {
    let out = run_command("id", &["-u".to_string(), name.to_string()]).ok()?;
    if out.success {
        out.stdout.parse().ok()
    } else {
        None
    }
}

fn write_registration(layout: &Layout, contents: &str) -> anyhow::Result<PathBuf> {
    let path = layout
        .registration_path
        .clone()
        .expect("unix layouts have a registration path");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            anyhow::anyhow!(
                "cannot create {}: {e} ({})",
                parent.display(),
                privilege_hint(layout.os, layout.scope)
            )
        })?;
    }
    // Never write through a symlink: a planted link at the unit/
    // plist path would redirect a privileged write (audit M1).
    if std::fs::symlink_metadata(&path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        anyhow::bail!(
            "registration {} is a symlink; refusing to write through it \
             (remove the link and re-run)",
            path.display()
        );
    }
    // A differing existing registration (hand-edited, or from an
    // older version) is kept as .bak instead of silently lost.
    if let Ok(existing) = std::fs::read_to_string(&path) {
        if existing != contents {
            let backup = PathBuf::from(format!("{}.bak", path.display()));
            if std::fs::write(&backup, &existing).is_ok() {
                println!(
                    "previous registration differed; kept a copy at {}",
                    backup.display()
                );
            }
        }
    }
    // Write to a temp file in the same directory with an
    // explicit mode, then rename over: no inherited mode/owner
    // surprises, no half-written unit if interrupted.
    use std::io::Write as _;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let temp = parent.join(format!(
        ".poker-clock-registration-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let write_temp = |temp: &Path| -> anyhow::Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o644);
        }
        let mut file = options.open(temp).map_err(|e| {
            anyhow::anyhow!(
                "cannot write {}: {e} ({})",
                path.display(),
                privilege_hint(layout.os, layout.scope)
            )
        })?;
        file.write_all(contents.as_bytes())
            .map_err(|e| anyhow::anyhow!("cannot write {}: {e}", path.display()))?;
        // Explicit mode regardless of umask (the open mode is
        // masked by it).
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = file.set_permissions(std::fs::Permissions::from_mode(0o644));
        }
        file.sync_all().ok();
        Ok(())
    };
    if let Err(e) = write_temp(&temp) {
        let _ = std::fs::remove_file(&temp);
        return Err(e);
    }
    std::fs::rename(&temp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        anyhow::anyhow!(
            "cannot write {}: {e} ({})",
            path.display(),
            privilege_hint(layout.os, layout.scope)
        )
    })?;
    Ok(path)
}

fn install_systemd(
    layout: &Layout,
    exe: &Path,
    prepared: &Prepared,
    no_start: bool,
) -> anyhow::Result<()> {
    // Secrets file for ADMIN_PIN: systemd reads it as root
    // (system) / the user (user unit) via EnvironmentFile, so
    // the PIN never has to live in the world-readable system
    // config (audit M9). Created as a commented stub, mode
    // 0600, never overwritten.
    let env_file = layout.config_dir.join("poker-clock.env");
    if !env_file.exists() {
        use std::io::Write as _;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        if let Ok(mut file) = options.open(&env_file) {
            let _ = file.write_all(
                b"# Secrets for the poker-clock service (read by systemd\n\
                  # via EnvironmentFile; keep mode 0600).\n\
                  # ADMIN_PIN=<your-pin>\n",
            );
            println!("wrote secrets file stub {}", env_file.display());
        }
    }
    let unit = systemd_unit(&UnitSpec {
        exe,
        config_path: &prepared.config_path,
        scope: layout.scope,
        data_dir: &layout.data_dir,
        writable_dirs: &writable_dirs(layout, &prepared.settings),
        port: prepared.settings.port,
        http_port: prepared.settings.http_port,
        tls: prepared.settings.tls || prepared.settings.tls_cert.is_some(),
        env_file: Some(&env_file),
    });
    let unit_path = write_registration(layout, &unit)?;
    println!("wrote unit {}", unit_path.display());
    let hint = systemctl_hint(layout.scope);
    // From here the files are in place; if systemctl cannot talk
    // to systemd, say so plainly and leave a retryable state.
    run_ok(
        "systemctl",
        &systemctl_args(layout.scope, &["daemon-reload"]),
        hint,
    )
    .map_err(|e| {
        anyhow::anyhow!(
            "{e}\nThe unit and config were written; once systemd is available, \
             finish with: systemctl{} enable --now {SYSTEMD_UNIT}",
            if layout.scope == Scope::User {
                " --user"
            } else {
                ""
            }
        )
    })?;
    run_ok(
        "systemctl",
        &systemctl_args(layout.scope, &["enable", SYSTEMD_UNIT]),
        hint,
    )?;
    if no_start {
        print_summary(layout, prepared, "installed (not started)");
        // A reinstall over a running service leaves the old
        // process serving the old binary/config; say so instead
        // of implying the new registration is live (audit M6).
        if let Ok(out) = run_command(
            "systemctl",
            &systemctl_args(layout.scope, &["is-active", SYSTEMD_UNIT]),
        ) {
            if out.stdout.trim() == "active" {
                println!(
                    "  warning: the previous instance is still running and \
                     serving the old binary/config; restart it to pick up \
                     this install"
                );
            }
        }
        println!(
            "  start it: poker-clock service start{}",
            if layout.scope == Scope::System {
                " --system"
            } else {
                ""
            }
        );
    } else {
        // restart (not start) so a reinstall picks up the new
        // unit/binary even if the service was already running.
        // Clear any start-limit failure from a previous crash
        // loop first, or systemd refuses the job.
        let _ = run_command(
            "systemctl",
            &systemctl_args(layout.scope, &["reset-failed", SYSTEMD_UNIT]),
        );
        run_ok(
            "systemctl",
            &systemctl_args(layout.scope, &["restart", SYSTEMD_UNIT]),
            &format!(
                "the service failed to start; see `journalctl{} -u {SYSTEMD_UNIT} -n 50`. {hint}",
                if layout.scope == Scope::User {
                    " --user"
                } else {
                    ""
                }
            ),
        )?;
        // `restart` succeeding only means systemd accepted the
        // job; a crash-looping service (bad config, unwritable
        // data dir, unexecutable binary) must not be reported
        // as "started".
        // Type=simple reports "active" the instant the process
        // is forked, even if exec then fails, so require the
        // state to still be active on a second check.
        // Require ~2s of continuous active, and watch NRestarts:
        // a process crash-looping on a slower fuse increments it
        // even while is-active flickers through "active".
        let restarts = |layout: &Layout| -> Option<u64> {
            run_command(
                "systemctl",
                &systemctl_args(
                    layout.scope,
                    &["show", SYSTEMD_UNIT, "-p", "NRestarts", "--value"],
                ),
            )
            .ok()
            .and_then(|out| out.stdout.trim().parse().ok())
        };
        let initial_restarts = restarts(layout);
        let mut state = String::new();
        let mut active_checks = 0;
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            if let (Some(initial), Some(now)) = (initial_restarts, restarts(layout)) {
                if now > initial {
                    state = "restarting (crash loop)".to_string();
                    break;
                }
            }
            if let Ok(out) = run_command(
                "systemctl",
                &systemctl_args(layout.scope, &["is-active", SYSTEMD_UNIT]),
            ) {
                state = out.stdout.trim().to_string();
                if state == "active" {
                    active_checks += 1;
                    if active_checks >= 8 {
                        break;
                    }
                } else {
                    active_checks = 0;
                    if state == "failed" {
                        break;
                    }
                }
            }
        }
        if state != "active" {
            anyhow::bail!(
                "the service was registered but is not running (state: {}); see `journalctl{} -u {SYSTEMD_UNIT} -n 50` for the cause",
                if state.is_empty() { "unknown" } else { &state },
                if layout.scope == Scope::User {
                    " --user"
                } else {
                    ""
                }
            );
        }
        print_summary(layout, prepared, "installed and started");
    }
    if layout.scope == Scope::User {
        println!(
            "  note: a user service starts at login; for a headless box run \
             `loginctl enable-linger $USER` so it also runs without a login session"
        );
    }
    Ok(())
}

fn install_launchd(
    layout: &Layout,
    exe: &Path,
    prepared: &Prepared,
    no_start: bool,
) -> anyhow::Result<()> {
    // A LaunchDaemon must not run as root: serving LAN HTTP as
    // root because an account was never created is exactly the
    // documented-path failure in audit H5. Refuse --system
    // without `_pokerclock`, with the creation commands, rather
    // than creating users behind the admin's back.
    let daemon_user = if layout.scope == Scope::System {
        if user_exists("_pokerclock") {
            Some("_pokerclock")
        } else {
            anyhow::bail!(
                "no `_pokerclock` account exists, so the LaunchDaemon would \
                 run as root; refusing. Create the hidden service account \
                 first (pick a free UID below 500):\n  \
                 sudo dscl . -create /Users/_pokerclock\n  \
                 sudo dscl . -create /Users/_pokerclock RealName \"Poker Clock\"\n  \
                 sudo dscl . -create /Users/_pokerclock UniqueID 499\n  \
                 sudo dscl . -create /Users/_pokerclock PrimaryGroupID 20\n  \
                 sudo dscl . -create /Users/_pokerclock UserShell /usr/bin/false\n  \
                 sudo dscl . -create /Users/_pokerclock NFSHomeDirectory /var/empty\n  \
                 sudo dscl . -create /Users/_pokerclock IsHidden 1\n\
                 then re-run `sudo poker-clock service install --system`. \
                 For a per-user service instead: `poker-clock service install`"
            );
        }
    } else {
        None
    };
    // Capture the previous plist before overwriting, so a
    // bootstrap failure can tell "already loaded with the same
    // plist" from "new plist is broken" (audit M6).
    let previous_plist = layout
        .registration_path
        .as_ref()
        .and_then(|p| std::fs::read_to_string(p).ok());
    let plist = launchd_plist(&PlistSpec {
        exe,
        config_path: &prepared.config_path,
        scope: layout.scope,
        data_dir: &layout.data_dir,
        log_dir: layout.log_dir.as_deref().expect("mac layout has log dir"),
        user_name: daemon_user,
    });
    let plist_path = write_registration(layout, &plist)?;
    println!("wrote plist {}", plist_path.display());
    if let Some(user) = daemon_user {
        // Recursive chown only inside the layout's own dirs;
        // custom config dirs get a non-recursive chown of the
        // directory itself, never their whole tree (audit H3).
        for dir in writable_dirs(layout, &prepared.settings) {
            let mut args = Vec::new();
            if inside_layout(layout, &dir) {
                args.push("-R".to_string());
            }
            args.push(user.to_string());
            args.push(dir.to_string_lossy().into_owned());
            if let Err(e) = run_ok("chown", &args, "re-run with sudo") {
                println!("warning: could not chown {} to {user}: {e}", dir.display());
            }
        }
        // The daemon owns its config: tighten to 0600 so an
        // admin_pin in it is not world-readable (audit M9).
        let _ = run_ok(
            "chown",
            &[
                user.to_string(),
                prepared.config_path.to_string_lossy().into_owned(),
            ],
            "re-run with sudo",
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(
                &prepared.config_path,
                std::fs::Permissions::from_mode(0o600),
            );
        }
    }
    truncate_oversized_redirect(layout);
    let uid = current_uid()?;
    let domain = launchctl_domain(layout.scope, uid);
    let target = format!("{domain}/{LAUNCHD_LABEL}");
    if no_start {
        print_summary(layout, prepared, "installed (not started)");
        if launchd_loaded(&target) {
            println!(
                "  warning: the previous instance is still loaded and \
                 serving the old binary/config; restart it to pick up \
                 this install"
            );
        }
        println!(
            "  it will start at {} (RunAtLoad); start now with: \
             poker-clock service start{}",
            if layout.scope == Scope::System {
                "boot"
            } else {
                "login"
            },
            if layout.scope == Scope::System {
                " --system"
            } else {
                ""
            }
        );
        return Ok(());
    }
    // Reinstall = unload the old registration, load the new one.
    launchd_bootout(&target)?;
    let bootstrap = run_command(
        "launchctl",
        &[
            "bootstrap".into(),
            domain.clone(),
            plist_path.to_string_lossy().into_owned(),
        ],
    )
    .map_err(anyhow::Error::msg)?;
    if !bootstrap.success {
        // Only fall back to kickstarting the loaded job when it
        // is loaded with the *same* plist we just wrote (race
        // with RunAtLoad). Otherwise the new plist failed to
        // load and claiming "installed and started" would leave
        // the old job serving silently (audit M6).
        let same_plist = previous_plist.as_deref() == Some(plist.as_str());
        if same_plist && launchd_loaded(&target) {
            run_ok(
                "launchctl",
                &["kickstart".into(), "-k".into(), target.clone()],
                "launchctl kickstart failed",
            )?;
        } else {
            anyhow::bail!(
                "launchctl bootstrap failed: {}\n{}",
                bootstrap.stderr,
                if layout.scope == Scope::System {
                    "LaunchDaemons need root: re-run with sudo"
                } else {
                    "a logged-in GUI session is required for a LaunchAgent"
                }
            );
        }
    }
    print_summary(layout, prepared, "installed and started");
    println!(
        "  note: macOS may ask for Local Network permission for this binary \
         on first start (System Settings > Privacy & Security > Local \
         Network); mDNS/Bonjour and LAN access need it granted"
    );
    Ok(())
}

/// A successful bootout can return while the job is still SIGTERMed.
/// Wait for launchd to release the label before bootstrap, status or purge.
fn launchd_bootout(target: &str) -> anyhow::Result<bool> {
    use std::time::{Duration, Instant};
    let out =
        run_command("launchctl", &["bootout".into(), target.into()]).map_err(anyhow::Error::msg)?;
    if !out.success {
        if launchd_loaded(target) {
            anyhow::bail!("launchctl bootout {target} failed: {}", out.stderr);
        }
        return Ok(false);
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    while launchd_loaded(target) {
        if Instant::now() >= deadline {
            anyhow::bail!("timed out waiting for launchd to unload {target}");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(true)
}

fn launchd_loaded(target: &str) -> bool {
    run_command("launchctl", &["print".into(), target.to_string()])
        .map(|out| out.success)
        .unwrap_or(false)
}

/// launchd's stderr redirect file never rotates. The rotating
/// [logging] file is the real log; this file only catches
/// panics/startup failures. Cap it at install/start time by
/// rotating an oversized file to `.1` (audit M8).
fn truncate_oversized_redirect(layout: &Layout) {
    let Some(log_dir) = &layout.log_dir else {
        return;
    };
    for name in ["poker-clock.stderr.log", "poker-clock.stdout.log"] {
        let path = log_dir.join(name);
        let oversized = std::fs::metadata(&path)
            .map(|m| m.len() > 10 * 1024 * 1024)
            .unwrap_or(false);
        if oversized
            && !std::fs::symlink_metadata(&path)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false)
        {
            let backup = PathBuf::from(format!("{}.1", path.display()));
            let _ = std::fs::rename(&path, &backup);
            println!(
                "rotated oversized {} to {}",
                path.display(),
                backup.display()
            );
        }
    }
}

// ---- start / stop -------------------------------------------------------------

fn other_scope_hint(layout: &Layout) -> Option<String> {
    if layout.os == OsKind::Windows {
        return None;
    }
    let other = layout_for(layout.os, layout.scope.other(), &env_lookup).ok()?;
    let path = other.registration_path?;
    if path.is_file() {
        Some(format!(
            "note: a {} registration exists at {}; did you mean `poker-clock \
             service … {}`?",
            other.manager,
            path.display(),
            layout.scope.other().flag()
        ))
    } else {
        None
    }
}

fn not_installed_error(layout: &Layout, verb: &str) -> anyhow::Error {
    let mut message = format!(
        "poker-clock is not installed as a {} (no registration{}); \
         run `poker-clock service install{}` first",
        layout.manager,
        layout
            .registration_path
            .as_ref()
            .map(|p| format!(" at {}", p.display()))
            .unwrap_or_default(),
        if layout.scope == Scope::System && layout.os != OsKind::Windows {
            " --system"
        } else {
            ""
        }
    );
    let _ = verb;
    if let Some(hint) = other_scope_hint(layout) {
        message.push('\n');
        message.push_str(&hint);
    }
    anyhow::anyhow!(message)
}

pub fn start(system: bool, user: bool) -> anyhow::Result<()> {
    let (layout, _) = resolve_layout(system, user)?;
    match layout.os {
        OsKind::Linux => {
            require_registration(&layout, "start")?;
            let _ = run_command(
                "systemctl",
                &systemctl_args(layout.scope, &["reset-failed", SYSTEMD_UNIT]),
            );
            run_ok(
                "systemctl",
                &systemctl_args(layout.scope, &["start", SYSTEMD_UNIT]),
                systemctl_hint(layout.scope),
            )?;
            println!("started {SYSTEMD_UNIT} ({})", layout.manager);
            Ok(())
        }
        OsKind::MacOs => {
            let plist_path = require_registration(&layout, "start")?;
            truncate_oversized_redirect(&layout);
            let domain = launchctl_domain(layout.scope, current_uid()?);
            let target = format!("{domain}/{LAUNCHD_LABEL}");
            let kick = run_command("launchctl", &["kickstart".into(), target.clone()])
                .map_err(anyhow::Error::msg)?;
            if !kick.success {
                // Not loaded (stopped via bootout, or first start
                // after `install --no-start`): load it.
                run_ok(
                    "launchctl",
                    &[
                        "bootstrap".into(),
                        domain,
                        plist_path.to_string_lossy().into_owned(),
                    ],
                    if layout.scope == Scope::System {
                        "LaunchDaemons need root: re-run with sudo"
                    } else {
                        "a logged-in GUI session is required for a LaunchAgent"
                    },
                )?;
            }
            println!("started {LAUNCHD_LABEL} ({})", layout.manager);
            Ok(())
        }
        OsKind::Windows => windows::start(&layout),
    }
}

pub fn stop(system: bool, user: bool) -> anyhow::Result<()> {
    let (layout, _) = resolve_layout(system, user)?;
    match layout.os {
        OsKind::Linux => {
            require_registration(&layout, "stop")?;
            run_ok(
                "systemctl",
                &systemctl_args(layout.scope, &["stop", SYSTEMD_UNIT]),
                systemctl_hint(layout.scope),
            )?;
            println!("stopped {SYSTEMD_UNIT} ({})", layout.manager);
            Ok(())
        }
        OsKind::MacOs => {
            require_registration(&layout, "stop")?;
            let domain = launchctl_domain(layout.scope, current_uid()?);
            let target = format!("{domain}/{LAUNCHD_LABEL}");
            if launchd_bootout(&target)? {
                println!(
                    "stopped {LAUNCHD_LABEL} ({}); it will load again at {} \
                     while the plist is installed",
                    layout.manager,
                    if layout.scope == Scope::System {
                        "boot"
                    } else {
                        "login"
                    }
                );
            } else {
                println!("{LAUNCHD_LABEL} was not loaded; nothing to stop");
            }
            Ok(())
        }
        OsKind::Windows => windows::stop(&layout),
    }
}

fn resolve_layout(system: bool, user: bool) -> anyhow::Result<(Layout, Scope)> {
    let os = config::current_os();
    let scope = resolve_scope(os, system, user).map_err(anyhow::Error::msg)?;
    Ok((current_layout(scope)?, scope))
}

fn require_registration(layout: &Layout, verb: &str) -> anyhow::Result<PathBuf> {
    let path = layout
        .registration_path
        .clone()
        .expect("unix layouts have a registration path");
    if path.is_file() {
        Ok(path)
    } else {
        Err(not_installed_error(layout, verb))
    }
}

// ---- status -------------------------------------------------------------------

/// Scriptable status exit codes: 0 running, 3 installed but not
/// running, 4 not installed / manager unreachable.
pub fn status_exit_code(installed: bool, running: bool, known: bool) -> u8 {
    if running {
        0
    } else if installed && known {
        3
    } else {
        4
    }
}

pub struct StatusReport {
    pub installed: bool,
    pub running: bool,
    /// False when the manager could not be queried at all.
    pub known: bool,
    pub state: String,
    pub binary: Option<PathBuf>,
    pub config_path: PathBuf,
    pub extra: Vec<(String, String)>,
}

fn print_status(layout: &Layout, report: &StatusReport) -> u8 {
    println!("service:   {} ({})", WINDOWS_DISPLAY_NAME, layout.manager);
    println!(
        "installed: {}",
        if report.installed {
            match &layout.registration_path {
                Some(path) => format!("yes ({})", path.display()),
                None => "yes".to_string(),
            }
        } else {
            "no".to_string()
        }
    );
    println!("state:     {}", report.state);
    println!("running:   {}", if report.running { "yes" } else { "no" });
    if let Some(binary) = &report.binary {
        println!("binary:    {}", binary.display());
    }
    // Settings from the registered config, when readable, give
    // the real database/log locations.
    let settings = if report.config_path.is_file() {
        config::load(
            config::ConfigSource::Explicit(report.config_path.clone()),
            &config::Overrides::default(),
        )
        .ok()
        .map(|loaded| loaded.settings)
    } else {
        None
    };
    println!(
        "config:    {}{}",
        report.config_path.display(),
        if report.config_path.is_file() {
            ""
        } else {
            " (missing)"
        }
    );
    match &settings {
        Some(settings) => {
            println!("database:  {}", settings.database_path);
            println!("port:      {}", settings.port);
        }
        None => println!("data:      {}", layout.data_dir.display()),
    }
    println!("logs:      {}", logs_description(layout, settings.as_ref()));
    for (key, value) in &report.extra {
        println!("{key:<10} {value}");
    }
    if !report.installed {
        if let Some(hint) = other_scope_hint(layout) {
            println!("{hint}");
        }
    }
    status_exit_code(report.installed, report.running, report.known)
}

pub fn status(system: bool, user: bool) -> anyhow::Result<u8> {
    let (layout, _) = resolve_layout(system, user)?;
    let report = match layout.os {
        OsKind::Linux => status_systemd(&layout),
        OsKind::MacOs => status_launchd(&layout)?,
        OsKind::Windows => windows::status(&layout)?,
    };
    Ok(print_status(&layout, &report))
}

fn status_systemd(layout: &Layout) -> StatusReport {
    let (binary, registered_config) = registration_paths(layout);
    let installed = layout
        .registration_path
        .as_ref()
        .map(|p| p.is_file())
        .unwrap_or(false);
    let (running, known, state) = if !installed {
        (false, true, "not installed".to_string())
    } else {
        match run_command(
            "systemctl",
            &systemctl_args(layout.scope, &["is-active", SYSTEMD_UNIT]),
        ) {
            Ok(out) => {
                let state = out.stdout.trim().to_string();
                if state.is_empty() {
                    (false, false, format!("unknown (systemctl: {})", out.stderr))
                } else {
                    (state == "active", true, state)
                }
            }
            Err(e) => (false, false, format!("unknown ({e})")),
        }
    };
    let mut extra = Vec::new();
    if installed {
        if let Ok(out) = run_command(
            "systemctl",
            &systemctl_args(layout.scope, &["is-enabled", SYSTEMD_UNIT]),
        ) {
            if !out.stdout.is_empty() {
                extra.push(("enabled:".to_string(), out.stdout));
            }
        }
    }
    StatusReport {
        installed,
        running,
        known,
        state,
        binary,
        config_path: registered_config.unwrap_or_else(|| layout.config_path.clone()),
        extra,
    }
}

fn status_launchd(layout: &Layout) -> anyhow::Result<StatusReport> {
    let (binary, registered_config) = registration_paths(layout);
    let installed = layout
        .registration_path
        .as_ref()
        .map(|p| p.is_file())
        .unwrap_or(false);
    let (running, known, state, mut extra) = if !installed {
        (false, true, "not installed".to_string(), Vec::new())
    } else {
        let domain = launchctl_domain(layout.scope, current_uid()?);
        let target = format!("{domain}/{LAUNCHD_LABEL}");
        match run_command("launchctl", &["print".into(), target]) {
            Ok(out) if out.success => {
                let mut state = "loaded".to_string();
                let mut extra = Vec::new();
                for line in out.stdout.lines() {
                    let line = line.trim();
                    if let Some(value) = line.strip_prefix("state = ") {
                        state = value.trim().to_string();
                    }
                    if let Some(value) = line.strip_prefix("pid = ") {
                        extra.push(("pid:".to_string(), value.trim().to_string()));
                    }
                }
                (state == "running", true, state, extra)
            }
            Ok(_) => (false, true, "not loaded".to_string(), Vec::new()),
            Err(e) => (false, false, format!("unknown ({e})"), Vec::new()),
        }
    };
    let _ = &mut extra;
    Ok(StatusReport {
        installed,
        running,
        known,
        state,
        binary,
        config_path: registered_config.unwrap_or_else(|| layout.config_path.clone()),
        extra,
    })
}

// ---- uninstall / purge ----------------------------------------------------------

pub fn uninstall(system: bool, user: bool, purge: bool) -> anyhow::Result<()> {
    let (layout, _) = resolve_layout(system, user)?;
    match layout.os {
        OsKind::Linux | OsKind::MacOs => uninstall_unix(&layout, purge),
        OsKind::Windows => windows::uninstall(&layout, purge),
    }
}

fn uninstall_unix(layout: &Layout, purge: bool) -> anyhow::Result<()> {
    // Capture the registered config before removing anything, so
    // purge/preserve reporting names the real paths.
    let (_, registered_config) = registration_paths(layout);
    let config_path = registered_config.unwrap_or_else(|| layout.config_path.clone());
    let settings = load_settings_if_present(&config_path);
    let registration = layout.registration_path.clone().expect("unix layout");
    let masked = std::fs::read_link(&registration)
        .map(|target| target == Path::new("/dev/null"))
        .unwrap_or(false);
    if registration.is_file() || masked {
        // Stop first and verify: purging under a still-running
        // process deletes its lock/DB out from under it and lets
        // a second instance start on a recreated database
        // (audit M5). A failed stop aborts a purge; without
        // --purge it is a loud warning.
        let still_running = match layout.os {
            OsKind::Linux => {
                let _ = run_command(
                    "systemctl",
                    &systemctl_args(layout.scope, &["stop", SYSTEMD_UNIT]),
                );
                let _ = run_command(
                    "systemctl",
                    &systemctl_args(layout.scope, &["disable", SYSTEMD_UNIT]),
                );
                run_command(
                    "systemctl",
                    &systemctl_args(layout.scope, &["is-active", SYSTEMD_UNIT]),
                )
                .map(|out| out.stdout.trim() == "active")
                .unwrap_or(false)
            }
            _ => {
                let domain = launchctl_domain(layout.scope, current_uid()?);
                let target = format!("{domain}/{LAUNCHD_LABEL}");
                launchd_bootout(&target)?;
                launchd_loaded(&target)
            }
        };
        if still_running {
            if purge {
                anyhow::bail!(
                    "the service is still running after a stop attempt; \
                     refusing to purge under a live process. Stop it \
                     manually and re-run `service uninstall --purge`"
                );
            }
            println!(
                "warning: the service still appears to be running after a \
                 stop attempt; deregistering anyway, but the process may \
                 keep serving until it exits"
            );
        }
        std::fs::remove_file(&registration).map_err(|e| {
            anyhow::anyhow!(
                "cannot remove {}: {e} ({})",
                registration.display(),
                privilege_hint(layout.os, layout.scope)
            )
        })?;
        if masked {
            println!("note: the unit was masked (symlink to /dev/null); removed the mask");
        }
        if layout.os == OsKind::Linux {
            let _ = run_command(
                "systemctl",
                &systemctl_args(layout.scope, &["daemon-reload"]),
            );
            let _ = run_command(
                "systemctl",
                &systemctl_args(layout.scope, &["reset-failed", SYSTEMD_UNIT]),
            );
            // Drop-ins can override ExecStart and would silently
            // apply to the next install; report, don't delete
            // (they are the admin's files).
            if let Some(parent) = registration.parent() {
                let drop_ins = parent.join(format!("{SYSTEMD_UNIT}.d"));
                if drop_ins.is_dir() {
                    println!(
                        "warning: systemd drop-in directory {} remains and \
                         will apply to any future install; remove it manually \
                         if it is no longer wanted",
                        drop_ins.display()
                    );
                }
            }
        }
        println!("uninstalled {} ({})", WINDOWS_DISPLAY_NAME, layout.manager);
    } else {
        println!(
            "{} is not installed as a {}; nothing to deregister",
            WINDOWS_DISPLAY_NAME, layout.manager
        );
        if let Some(hint) = other_scope_hint(layout) {
            println!("{hint}");
        }
    }
    purge_or_preserve(layout, &config_path, settings.as_ref(), purge)
}

fn load_settings_if_present(config_path: &Path) -> Option<Settings> {
    if !config_path.is_file() {
        return None;
    }
    config::load(
        config::ConfigSource::Explicit(config_path.to_path_buf()),
        &config::Overrides::default(),
    )
    .ok()
    .map(|loaded| loaded.settings)
}

/// A directory is only ever removed by `--purge` when it is one
/// of the layout's own directories (all of which carry a
/// poker-clock/Poker Clock path component) — never a parent like
/// a home directory that a custom config happened to point into.
fn safe_purge_dir(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    path.components().count() >= 2 && (name.contains("poker-clock") || name.contains("poker clock"))
}

/// Does this directory look like our generated TLS material
/// directory (only cert.pem/key.pem, at least one present)?
/// Anything else is somebody else's `tls/` and purge must not
/// recursively delete it (audit H2).
pub fn tls_dir_is_ours(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    let mut saw_ours = false;
    for entry in entries.flatten() {
        match entry.file_name().to_string_lossy().as_ref() {
            "cert.pem" | "key.pem" => saw_ours = true,
            _ => return false,
        }
    }
    saw_ours
}

fn purge_or_preserve(
    layout: &Layout,
    config_path: &Path,
    settings: Option<&Settings>,
    purge: bool,
) -> anyhow::Result<()> {
    let database = settings.map(|s| s.database_path.clone());
    if !purge {
        println!("kept config:   {}", config_path.display());
        match &database {
            Some(db) => println!("kept database: {db}"),
            None => println!("kept data:     {}", layout.data_dir.display()),
        }
        println!("kept logs:     {}", logs_description(layout, settings));
        println!("(re-run with --purge to delete config, data and logs)");
        return Ok(());
    }
    let mut removed: Vec<PathBuf> = Vec::new();
    let mut kept: Vec<PathBuf> = Vec::new();
    // Config-controlled paths are only deleted when they live
    // inside the layout's own directories. A database/log/TLS
    // path outside them is reported and kept: purge must not
    // become arbitrary file/directory deletion driven by a
    // copied or planted config (audit H2). The one exception is
    // the exact log file the config names (plus its rotations):
    // that file is the service's log by definition.
    if let Some(settings) = settings {
        let db = &settings.database_path;
        if db != ":memory:" {
            if inside_layout(layout, Path::new(db)) {
                for suffix in ["", "-wal", "-shm", "-journal", ".lock", ".secret"] {
                    let file = PathBuf::from(format!("{db}{suffix}"));
                    if file.is_file() && std::fs::remove_file(&file).is_ok() {
                        removed.push(file);
                    }
                }
            } else if Path::new(db).is_file() {
                kept.push(PathBuf::from(db));
            }
        }
        // TLS material: the configured [tls] dir, else tls/
        // next to the database. Recursive removal only inside
        // the layout, or when the directory contains nothing
        // but our cert/key files.
        let tls_dir = settings.tls_dir.clone().or_else(|| {
            Path::new(db)
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(|parent| parent.join("tls"))
        });
        if let Some(tls_dir) = tls_dir {
            let is_symlink = std::fs::symlink_metadata(&tls_dir)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false);
            if tls_dir.is_dir() && !is_symlink {
                if inside_layout(layout, &tls_dir) || tls_dir_is_ours(&tls_dir) {
                    if std::fs::remove_dir_all(&tls_dir).is_ok() {
                        removed.push(tls_dir);
                    }
                } else {
                    kept.push(tls_dir);
                }
            }
        }
        if let Some(log_file) = &settings.log_file {
            for suffix in ["", ".1", ".2", ".3"] {
                let file = PathBuf::from(format!("{}{suffix}", log_file.display()));
                if file.is_file() && std::fs::remove_file(&file).is_ok() {
                    removed.push(file);
                }
            }
        }
    }
    if config_path.is_file() && std::fs::remove_file(config_path).is_ok() {
        removed.push(config_path.to_path_buf());
    }
    let mut dirs = vec![layout.data_dir.clone(), layout.config_dir.clone()];
    if let Some(log_dir) = &layout.log_dir {
        dirs.push(log_dir.clone());
    }
    dirs.sort();
    dirs.dedup();
    for dir in dirs {
        if !safe_purge_dir(&dir) {
            continue;
        }
        // systemd DynamicUser makes the state dir a symlink into
        // /var/lib/private/…; remove that target as well as the
        // link. Any other symlink target is not ours to delete:
        // remove the link only and report the target as kept.
        let symlink_target = std::fs::symlink_metadata(&dir)
            .ok()
            .filter(|m| m.file_type().is_symlink())
            .and_then(|_| std::fs::canonicalize(&dir).ok());
        match symlink_target {
            Some(target) => {
                let private_target =
                    target.starts_with("/var/lib/private") && safe_purge_dir(&target);
                let mut ok = true;
                if private_target {
                    if let Err(e) = std::fs::remove_dir_all(&target) {
                        println!("warning: could not remove {}: {e}", target.display());
                        ok = false;
                    }
                } else {
                    kept.push(target);
                }
                match std::fs::remove_file(&dir) {
                    Ok(()) if ok => removed.push(dir),
                    Ok(()) => {}
                    Err(e) => println!("warning: could not remove {}: {e}", dir.display()),
                }
            }
            None => {
                if !dir.is_dir() {
                    continue;
                }
                match std::fs::remove_dir_all(&dir) {
                    Ok(()) => removed.push(dir),
                    Err(e) => println!("warning: could not remove {}: {e}", dir.display()),
                }
            }
        }
    }
    if removed.is_empty() && kept.is_empty() {
        println!("nothing to purge (no config, data or logs found)");
    } else {
        for path in &removed {
            println!("removed {}", path.display());
        }
        for path in &kept {
            println!(
                "kept {} (outside the service directories; delete it manually \
                 if it is really poker-clock data)",
                path.display()
            );
        }
    }
    Ok(())
}

// ---- graceful shutdown requested by the service manager -----------------------

static SHUTDOWN_TX: std::sync::OnceLock<tokio::sync::watch::Sender<bool>> =
    std::sync::OnceLock::new();

fn shutdown_sender() -> &'static tokio::sync::watch::Sender<bool> {
    SHUTDOWN_TX.get_or_init(|| tokio::sync::watch::channel(false).0)
}

/// Ask the running server to shut down gracefully. Called by the
/// Windows SCM control handler; Unix service managers send
/// SIGTERM instead, which `shutdown_signal` in main.rs handles.
#[cfg_attr(not(windows), allow(dead_code))] // Windows backend only; unit-tested everywhere
pub fn request_shutdown() {
    let _ = shutdown_sender().send(true);
}

/// Resolves once `request_shutdown` has been called.
pub async fn wait_shutdown() {
    let mut rx = shutdown_sender().subscribe();
    let _ = rx.wait_for(|stop| *stop).await;
}

// ---- Windows Service backend ----------------------------------------------------

#[cfg(windows)]
mod windows {
    use super::*;
    use std::ffi::OsString;
    use std::time::{Duration, Instant};
    use windows_service::service::{
        Service, ServiceAccess, ServiceAction, ServiceActionType, ServiceControl,
        ServiceControlAccept, ServiceErrorControl, ServiceExitCode, ServiceFailureActions,
        ServiceFailureResetPeriod, ServiceInfo, ServiceStartType, ServiceState, ServiceStatus,
        ServiceType,
    };
    use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
    use windows_service::service_dispatcher;
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

    const ACCESS: ServiceAccess = ServiceAccess::QUERY_STATUS
        .union(ServiceAccess::QUERY_CONFIG)
        .union(ServiceAccess::CHANGE_CONFIG)
        .union(ServiceAccess::START)
        .union(ServiceAccess::STOP)
        .union(ServiceAccess::DELETE);

    fn win_error(context: &str, err: windows_service::Error) -> anyhow::Error {
        match err {
            windows_service::Error::Winapi(io) => match io.raw_os_error() {
                Some(5) => anyhow::anyhow!(
                    "{context}: access denied; run this from an elevated \
                     terminal (PowerShell: Run as Administrator)"
                ),
                Some(1060) => anyhow::anyhow!("{context}: the service does not exist"),
                Some(1056) => anyhow::anyhow!("{context}: the service is already running"),
                Some(1062) => anyhow::anyhow!("{context}: the service is not started"),
                _ => anyhow::anyhow!("{context}: {io}"),
            },
            other => anyhow::anyhow!("{context}: {other}"),
        }
    }

    fn is_not_exist(err: &windows_service::Error) -> bool {
        matches!(
            err,
            windows_service::Error::Winapi(io) if io.raw_os_error() == Some(1060)
        )
    }

    fn manager(create: bool) -> anyhow::Result<ServiceManager> {
        let mut access = ServiceManagerAccess::CONNECT;
        if create {
            access |= ServiceManagerAccess::CREATE_SERVICE;
        }
        ServiceManager::local_computer(None::<&str>, access)
            .map_err(|e| win_error("cannot open the Service Control Manager", e))
    }

    fn open_existing(manager: &ServiceManager) -> anyhow::Result<Option<Service>> {
        open_existing_with(manager, ACCESS)
    }

    /// Open with only the rights the operation needs, so
    /// `status` (and usually start/stop) work unelevated.
    fn open_existing_with(
        manager: &ServiceManager,
        access: ServiceAccess,
    ) -> anyhow::Result<Option<Service>> {
        match manager.open_service(WINDOWS_SERVICE_NAME, access) {
            Ok(service) => Ok(Some(service)),
            Err(e) if is_not_exist(&e) => Ok(None),
            Err(e) => Err(win_error("cannot open the PokerClock service", e)),
        }
    }

    fn service_info(exe: &Path, config_path: &Path, account: Option<OsString>) -> ServiceInfo {
        ServiceInfo {
            name: OsString::from(WINDOWS_SERVICE_NAME),
            display_name: OsString::from(WINDOWS_DISPLAY_NAME),
            service_type: ServiceType::OWN_PROCESS,
            start_type: ServiceStartType::AutoStart,
            error_control: ServiceErrorControl::Normal,
            executable_path: exe.to_path_buf(),
            // `--windows-service` switches the binary into SCM
            // mode; without it, `serve` is the console server.
            launch_arguments: vec![
                OsString::from("serve"),
                OsString::from("--config"),
                config_path.as_os_str().to_owned(),
                OsString::from("--windows-service"),
            ],
            dependencies: vec![],
            account_name: account,
            account_password: None,
        }
    }

    fn wait_for_state(
        service: &Service,
        wanted: &[ServiceState],
        timeout: Duration,
    ) -> anyhow::Result<ServiceStatus> {
        let deadline = Instant::now() + timeout;
        loop {
            let status = service
                .query_status()
                .map_err(|e| win_error("cannot query service status", e))?;
            if wanted.contains(&status.current_state) {
                return Ok(status);
            }
            if Instant::now() >= deadline {
                anyhow::bail!(
                    "service did not reach {wanted:?} within {}s (still {:?}); \
                     check the log file",
                    timeout.as_secs(),
                    status.current_state
                );
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    fn start_service(service: &Service) -> anyhow::Result<()> {
        let status = service
            .query_status()
            .map_err(|e| win_error("cannot query service status", e))?;
        if status.current_state == ServiceState::Running {
            return Ok(());
        }
        service
            .start::<&str>(&[])
            .map_err(|e| win_error("cannot start the service", e))?;
        wait_for_state(service, &[ServiceState::Running], Duration::from_secs(30))?;
        Ok(())
    }

    fn stop_service(service: &Service) -> anyhow::Result<()> {
        let status = service
            .query_status()
            .map_err(|e| win_error("cannot query service status", e))?;
        if status.current_state == ServiceState::Stopped {
            return Ok(());
        }
        service
            .stop()
            .map_err(|e| win_error("cannot stop the service", e))?;
        wait_for_state(service, &[ServiceState::Stopped], Duration::from_secs(30))?;
        Ok(())
    }

    /// Delete our firewall rules — but only rules that are
    /// actually ours. `netsh delete rule name=` removes every
    /// rule with that name, including an admin's hand-made one
    /// (audit M4), so check the existing rule first.
    fn firewall_delete(exe: Option<&Path>) -> bool {
        let mut deleted_any = false;
        for args in firewall_delete_args() {
            let name = args
                .iter()
                .find_map(|a| a.strip_prefix("name="))
                .unwrap_or("")
                .to_string();
            let show = run_command(
                "netsh",
                &[
                    "advfirewall".into(),
                    "firewall".into(),
                    "show".into(),
                    "rule".into(),
                    format!("name={name}"),
                    "verbose".into(),
                ],
            );
            let ours = match &show {
                Ok(out) if out.success => firewall_rule_is_ours(&out.stdout, exe),
                _ => false,
            };
            if !ours {
                // Absent, or somebody else's rule with our name:
                // leave it alone.
                continue;
            }
            match run_command("netsh", &args) {
                Ok(out) if out.success => deleted_any = true,
                Ok(out) => println!(
                    "warning: could not delete firewall rule \"{name}\": {}",
                    out.stderr
                ),
                Err(e) => println!("warning: {e}"),
            }
        }
        deleted_any
    }

    fn firewall_add(ports: &[u16], exe: &Path) {
        // Best effort with a printed manual fallback: a disabled
        // firewall service should not fail the whole install, but
        // the user must know the LAN ports may be blocked.
        for args in firewall_add_args(ports, exe) {
            match run_command("netsh", &args) {
                Ok(out) if out.success => {}
                Ok(out) => println!(
                    "warning: firewall rule failed ({}): {}\n  add it manually: {}",
                    display_command("netsh", &args),
                    out.stderr,
                    display_command("netsh", &args)
                ),
                Err(e) => println!(
                    "warning: {e}\n  add the firewall rule manually: {}",
                    display_command("netsh", &args)
                ),
            }
        }
    }

    fn icacls(args: &[String], what: &str) {
        match run_command("icacls", args) {
            Ok(out) if out.success => {}
            Ok(out) => println!("warning: {what}: {}", out.stderr),
            Err(e) => println!("warning: {e}"),
        }
    }

    /// Principal outside the trusted set that can write `path`,
    /// per icacls (see `icacls_untrusted_writer`).
    pub fn untrusted_writer(path: &Path) -> Option<String> {
        let out = run_command("icacls", &[path.to_string_lossy().into_owned()]).ok()?;
        if out.success {
            icacls_untrusted_writer(&out.stdout, &path.to_string_lossy())
        } else {
            None
        }
    }

    /// Prove SCM elevation and learn an existing registration's
    /// config path, before prepare() mutates anything (H4/M3).
    pub fn preflight() -> anyhow::Result<Option<PathBuf>> {
        let manager = manager(true)?;
        match open_existing_with(
            &manager,
            ServiceAccess::QUERY_STATUS | ServiceAccess::QUERY_CONFIG,
        )? {
            Some(service) => {
                let config = service
                    .query_config()
                    .map_err(|e| win_error("cannot query the existing service", e))?;
                let tokens = windows_tokenize(&config.executable_path.to_string_lossy());
                Ok(config_from_args(&tokens))
            }
            None => Ok(None),
        }
    }

    /// Restrict a layout directory's DACL to SYSTEM,
    /// Administrators and the service account, removing
    /// inherited ProgramData ACEs that let other local users
    /// read the database/secret/TLS key (audit H4). Custom
    /// config directories outside the layout are never
    /// re-ACL'd wholesale; they only get the account grant.
    fn harden_layout_acl(layout: &Layout, account: &str) {
        let mut dirs = vec![
            (layout.config_dir.clone(), "(OI)(CI)RX"),
            (layout.data_dir.clone(), "(OI)(CI)M"),
        ];
        if let Some(log_dir) = &layout.log_dir {
            dirs.push((log_dir.clone(), "(OI)(CI)M"));
        }
        for (dir, rights) in dirs {
            restrict_acl(&dir, rights, account);
        }
    }

    /// Protected DACL on one layout path: drop inheritance,
    /// grant only SYSTEM/Administrators/account, and remove any
    /// explicit grant to another principal (e.g. whoever
    /// pre-created the ProgramData directory).
    fn restrict_acl(path: &Path, account_rights: &str, account: &str) {
        let trusted = [
            "nt authority\\system",
            "builtin\\administrators",
            "creator owner",
        ];
        if let Ok(out) = run_command("icacls", &[path.to_string_lossy().into_owned()]) {
            if out.success {
                for principal in icacls_principals(&out.stdout, &path.to_string_lossy()) {
                    let lower = principal.to_lowercase();
                    if !trusted.contains(&lower.as_str()) && lower != account.to_lowercase() {
                        icacls(
                            &[
                                path.to_string_lossy().into_owned(),
                                "/remove:g".into(),
                                principal.clone(),
                                "/Q".into(),
                            ],
                            &format!(
                                "could not remove {principal} from ACL of {}",
                                path.display()
                            ),
                        );
                    }
                }
            }
        }
        let inherit = if account_rights.contains("(OI)") {
            "(OI)(CI)"
        } else {
            ""
        };
        icacls(
            &[
                path.to_string_lossy().into_owned(),
                "/inheritance:r".into(),
                "/grant:r".into(),
                format!("NT AUTHORITY\\SYSTEM:{inherit}F"),
                format!("BUILTIN\\Administrators:{inherit}F"),
                format!("{account}:{account_rights}"),
                "/Q".into(),
            ],
            &format!("could not restrict ACLs on {}", path.display()),
        );
    }

    pub fn install(
        layout: &Layout,
        exe: &Path,
        prepared: &Prepared,
        no_start: bool,
    ) -> anyhow::Result<()> {
        // A pre-existing config that an unprivileged principal
        // can write may have been pre-planted under ProgramData
        // (standard users can create folders there) with a PIN
        // the planter chose (audit H4). Refuse to adopt it;
        // deleting it (or fixing its ACL) is a one-step remedy.
        // Configs our own previous installs hardened, and
        // admin-created configs with only inherited ACEs, pass.
        if prepared.config_existed && inside_layout(layout, &prepared.config_path) {
            if let Some(principal) = untrusted_writer(&prepared.config_path) {
                anyhow::bail!(
                    "existing config {} is writable by {principal}, who is \
                     not an administrator or the service account; it may \
                     have been pre-planted. Inspect it, and either delete \
                     it (a fresh config will be generated) or restrict its \
                     ACL to Administrators/SYSTEM, then re-run",
                    prepared.config_path.display()
                );
            }
        }
        let manager = manager(true)?;
        let virtual_account = format!("NT SERVICE\\{WINDOWS_SERVICE_NAME}");
        let was_running;
        let (service, account) = match open_existing(&manager)? {
            Some(service) => {
                was_running = service
                    .query_status()
                    .map(|s| s.current_state == ServiceState::Running)
                    .unwrap_or(false);
                // Preserve a deliberately configured account
                // (domain/gMSA) instead of silently re-accounting
                // on reinstall/MSI upgrade (audit M3). The old
                // LocalSystem fallback is migrated to the virtual
                // account, loudly.
                let existing_account = service
                    .query_config()
                    .ok()
                    .and_then(|c| c.account_name)
                    .map(|a| a.to_string_lossy().into_owned());
                let account = match existing_account.as_deref() {
                    Some(existing)
                        if !existing.eq_ignore_ascii_case(&virtual_account)
                            && !existing.eq_ignore_ascii_case("LocalSystem")
                            && !existing.eq_ignore_ascii_case("NT AUTHORITY\\SYSTEM") =>
                    {
                        println!("keeping the existing service account {existing}");
                        existing.to_string()
                    }
                    Some(existing)
                        if existing.eq_ignore_ascii_case("LocalSystem")
                            || existing.eq_ignore_ascii_case("NT AUTHORITY\\SYSTEM") =>
                    {
                        println!(
                            "warning: the existing service runs as {existing}; \
                             switching it to the virtual account {virtual_account}"
                        );
                        virtual_account.clone()
                    }
                    _ => virtual_account.clone(),
                };
                service
                    .change_config(&service_info(
                        exe,
                        &prepared.config_path,
                        Some(OsString::from(&account)),
                    ))
                    .map_err(|e| win_error("cannot update the existing service", e))?;
                (service, account)
            }
            None => {
                was_running = false;
                // No silent LocalSystem fallback: virtual service
                // accounts exist on every supported Windows, and
                // ending up as SYSTEM invisibly (MSI/silent
                // installs show no stdout) is worse than failing
                // the install (audit M3).
                let service = manager
                    .create_service(
                        &service_info(
                            exe,
                            &prepared.config_path,
                            Some(OsString::from(&virtual_account)),
                        ),
                        ACCESS,
                    )
                    .map_err(|e| {
                        win_error(
                            "cannot create the service as the virtual account \
                             NT SERVICE\\PokerClock (refusing to fall back to \
                             LocalSystem)",
                            e,
                        )
                    })?;
                (service, virtual_account.clone())
            }
        };
        if let Err(e) = service.set_description(
            "Poker tournament clock server (LAN web UI). \
             Manage with `poker-clock service status|start|stop|uninstall`.",
        ) {
            println!("warning: could not set the service description: {e}");
        }
        if let Err(e) = service.set_delayed_auto_start(true) {
            println!("warning: could not set delayed auto-start: {e}");
        }
        service
            .update_failure_actions(ServiceFailureActions {
                reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(86400)),
                reboot_msg: None,
                command: None,
                actions: Some(vec![
                    ServiceAction {
                        action_type: ServiceActionType::Restart,
                        delay: Duration::from_secs(5),
                    },
                    ServiceAction {
                        action_type: ServiceActionType::Restart,
                        delay: Duration::from_secs(15),
                    },
                    ServiceAction {
                        action_type: ServiceActionType::Restart,
                        delay: Duration::from_secs(60),
                    },
                ]),
            })
            .map_err(|e| win_error("cannot set failure recovery actions", e))?;
        // Restart also when the process exits non-zero without
        // crashing (e.g. the database lock is held at boot).
        let _ = service.set_failure_actions_on_non_crash_failures(true);

        // The virtual account only resolves once the service
        // exists, so ACLs are set after creation. Layout dirs
        // get a protected DACL; custom config dirs get a
        // non-recursive grant only — never a recursive Modify
        // over a config-controlled tree (audit H3/H4).
        harden_layout_acl(layout, &account);
        for dir in writable_dirs(layout, &prepared.settings) {
            if !inside_layout(layout, &dir) {
                icacls(
                    &[
                        dir.to_string_lossy().into_owned(),
                        "/grant".into(),
                        format!("{account}:(OI)(CI)M"),
                        "/Q".into(),
                    ],
                    &format!("could not grant {account} access to {}", dir.display()),
                );
            }
        }
        if inside_layout(layout, &prepared.config_path) {
            restrict_acl(&prepared.config_path, "R", &account);
        } else {
            icacls(
                &[
                    prepared.config_path.to_string_lossy().into_owned(),
                    "/grant".into(),
                    format!("{account}:R"),
                    "/Q".into(),
                ],
                "could not grant the service account read access to the config",
            );
        }

        let tls = prepared.settings.tls || prepared.settings.tls_cert.is_some();
        let ports = firewall_ports(prepared.settings.port, prepared.settings.http_port, tls);
        firewall_delete(Some(exe)); // clear our stale rules first
        firewall_add(&ports, exe);

        if no_start {
            print_summary(layout, prepared, "installed (not started)");
            if was_running {
                println!(
                    "  warning: the previous instance is still running and \
                     serving the old binary/config; restart it to pick up \
                     this install"
                );
            }
        } else {
            // Restart so a reinstall runs the new binary/config.
            stop_service(&service)?;
            start_service(&service).map_err(|e| {
                anyhow::anyhow!(
                    "{e}\nlogs: {}",
                    logs_description(layout, Some(&prepared.settings))
                )
            })?;
            print_summary(layout, prepared, "installed and started");
        }
        println!("  account:  {account}");
        println!(
            "  firewall: inbound TCP {} + UDP 5353 (mDNS), private/domain \
             profiles, program-scoped rules \"{FIREWALL_RULE}\" / \
             \"{FIREWALL_RULE_MDNS}\"",
            ports
                .iter()
                .map(|p| p.to_string())
                .collect::<Vec<_>>()
                .join(",")
        );
        println!("  start type: automatic (delayed); recovery: restart on failure");
        Ok(())
    }

    pub fn start(layout: &Layout) -> anyhow::Result<()> {
        let manager = manager(false)?;
        // Only the rights the operation needs, so start/stop can
        // work unelevated where the service DACL allows it.
        let service =
            open_existing_with(&manager, ServiceAccess::QUERY_STATUS | ServiceAccess::START)?
                .ok_or_else(|| not_installed_error(layout, "start"))?;
        start_service(&service)?;
        println!("started {WINDOWS_SERVICE_NAME} ({})", layout.manager);
        Ok(())
    }

    pub fn stop(layout: &Layout) -> anyhow::Result<()> {
        let manager = manager(false)?;
        let service =
            open_existing_with(&manager, ServiceAccess::QUERY_STATUS | ServiceAccess::STOP)?
                .ok_or_else(|| not_installed_error(layout, "stop"))?;
        stop_service(&service)?;
        println!("stopped {WINDOWS_SERVICE_NAME} ({})", layout.manager);
        Ok(())
    }

    pub fn status(layout: &Layout) -> anyhow::Result<StatusReport> {
        let manager = manager(false)?;
        let Some(service) = open_existing_with(
            &manager,
            ServiceAccess::QUERY_STATUS | ServiceAccess::QUERY_CONFIG,
        )?
        else {
            return Ok(StatusReport {
                installed: false,
                running: false,
                known: true,
                state: "not installed".into(),
                binary: None,
                config_path: layout.config_path.clone(),
                extra: Vec::new(),
            });
        };
        let status = service
            .query_status()
            .map_err(|e| win_error("cannot query service status", e))?;
        let (binary, config_path, mut extra) = match service.query_config() {
            Ok(config) => {
                // executable_path is the whole BinaryPathName,
                // arguments included.
                let tokens = windows_tokenize(&config.executable_path.to_string_lossy());
                let mut extra = Vec::new();
                if let Some(account) = &config.account_name {
                    extra.push((
                        "account:".to_string(),
                        account.to_string_lossy().into_owned(),
                    ));
                }
                extra.push((
                    "start:".to_string(),
                    format!("{:?}", config.start_type).to_lowercase(),
                ));
                (
                    tokens.first().map(PathBuf::from),
                    config_from_args(&tokens).unwrap_or_else(|| layout.config_path.clone()),
                    extra,
                )
            }
            Err(_) => (None, layout.config_path.clone(), Vec::new()),
        };
        if let Some(pid) = status.process_id {
            extra.push(("pid:".to_string(), pid.to_string()));
        }
        let state = match status.current_state {
            ServiceState::Stopped => "stopped",
            ServiceState::StartPending => "start pending",
            ServiceState::StopPending => "stop pending",
            ServiceState::Running => "running",
            ServiceState::ContinuePending => "continue pending",
            ServiceState::PausePending => "pause pending",
            ServiceState::Paused => "paused",
        }
        .to_string();
        Ok(StatusReport {
            installed: true,
            running: status.current_state == ServiceState::Running,
            known: true,
            state,
            binary,
            config_path,
            extra,
        })
    }

    pub fn uninstall(layout: &Layout, purge: bool) -> anyhow::Result<()> {
        let manager = manager(false)?;
        // Capture the registered config/binary before deleting
        // anything (the binary scopes firewall-rule deletion).
        let report = status(layout)?;
        let config_path = report.config_path.clone();
        let settings = load_settings_if_present(&config_path);
        match open_existing(&manager)? {
            Some(service) => {
                // stop_service waits for Stopped, so purge never
                // runs under a live process.
                stop_service(&service)?;
                service
                    .delete()
                    .map_err(|e| win_error("cannot delete the service", e))?;
                println!("uninstalled {} ({})", WINDOWS_DISPLAY_NAME, layout.manager);
            }
            None => {
                println!(
                    "{} is not installed as a {}; nothing to deregister",
                    WINDOWS_DISPLAY_NAME, layout.manager
                );
            }
        }
        if firewall_delete(report.binary.as_deref()) {
            println!("removed firewall rules \"{FIREWALL_RULE}\" / \"{FIREWALL_RULE_MDNS}\"");
        }
        purge_or_preserve(layout, &config_path, settings.as_ref(), purge)
    }

    // -- SCM entry point ---------------------------------------------------

    type ServiceBody = Box<dyn FnOnce() -> anyhow::Result<()> + Send>;
    static SERVICE_BODY: std::sync::OnceLock<std::sync::Mutex<Option<ServiceBody>>> =
        std::sync::OnceLock::new();

    /// Run `body` (the server) under the Service Control
    /// Manager. Blocks until the service stops. Only succeeds
    /// when the process was actually launched by the SCM (the
    /// registration passes `--windows-service`); from a console
    /// it fails with a clear message instead of serving.
    pub fn run_as_service(body: ServiceBody) -> anyhow::Result<()> {
        let slot = SERVICE_BODY.get_or_init(|| std::sync::Mutex::new(None));
        *slot.lock().unwrap() = Some(body);
        service_dispatcher::start(WINDOWS_SERVICE_NAME, ffi_service_main).map_err(|e| {
            anyhow::anyhow!(
                "--windows-service is only for launches by the Service Control \
                 Manager ({}); to run in a console use `poker-clock serve`, \
                 to manage the service use `poker-clock service start|stop|status`",
                win_error("service dispatcher", e)
            )
        })
    }

    windows_service::define_windows_service!(ffi_service_main, service_main);

    fn service_main(_arguments: Vec<OsString>) {
        let _ = run_service();
    }

    fn run_service() -> anyhow::Result<()> {
        let event_handler = |control| -> ServiceControlHandlerResult {
            match control {
                ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
                // Route SCM stop/shutdown into the same graceful
                // shutdown path as Ctrl-C/SIGTERM.
                ServiceControl::Stop | ServiceControl::Shutdown | ServiceControl::Preshutdown => {
                    request_shutdown();
                    ServiceControlHandlerResult::NoError
                }
                _ => ServiceControlHandlerResult::NotImplemented,
            }
        };
        let status_handle = service_control_handler::register(WINDOWS_SERVICE_NAME, event_handler)
            .map_err(|e| win_error("cannot register the service control handler", e))?;
        let report = |state: ServiceState, exit_code: ServiceExitCode| {
            let _ = status_handle.set_service_status(ServiceStatus {
                service_type: ServiceType::OWN_PROCESS,
                current_state: state,
                controls_accepted: if state == ServiceState::Running {
                    ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
                } else {
                    ServiceControlAccept::empty()
                },
                exit_code,
                checkpoint: 0,
                wait_hint: Duration::default(),
                process_id: None,
            });
        };
        report(ServiceState::Running, ServiceExitCode::NO_ERROR);
        let body = SERVICE_BODY
            .get()
            .and_then(|slot| slot.lock().unwrap().take());
        let result = match body {
            Some(body) => std::panic::catch_unwind(std::panic::AssertUnwindSafe(body))
                .unwrap_or_else(|_| Err(anyhow::anyhow!("server panicked"))),
            None => Err(anyhow::anyhow!("no service body registered")),
        };
        match result {
            Ok(()) => {
                report(ServiceState::Stopped, ServiceExitCode::NO_ERROR);
                Ok(())
            }
            Err(err) => {
                // Non-zero service-specific exit: with failure
                // actions on non-crash failures, the SCM restarts
                // the service per the recovery policy. The error
                // itself is in the log file (the server logs
                // startup failures before returning them when it
                // can; a config error may only be here).
                eprintln!("poker-clock service failed: {err:#}");
                if let Ok(layout) = layout_for(OsKind::Windows, Scope::System, &env_lookup) {
                    if let Some(log_file) = &layout.log_file {
                        use std::io::Write as _;
                        if let Some(parent) = log_file.parent() {
                            let _ = std::fs::create_dir_all(parent);
                        }
                        // Respect the rotating sink's cap: a
                        // crash-looping service must not grow the
                        // log without bound via this path (M8).
                        if std::fs::metadata(log_file)
                            .map(|m| m.len() > 10 * 1024 * 1024)
                            .unwrap_or(false)
                        {
                            let backup = PathBuf::from(format!("{}.1", log_file.display()));
                            let _ = std::fs::rename(log_file, backup);
                        }
                        if let Ok(mut file) = std::fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(log_file)
                        {
                            let _ = writeln!(file, "poker-clock service failed: {err:#}");
                        }
                    }
                }
                report(ServiceState::Stopped, ServiceExitCode::ServiceSpecific(1));
                Err(err)
            }
        }
    }
}

#[cfg(not(windows))]
mod windows {
    use super::*;

    fn unreachable() -> anyhow::Error {
        anyhow::anyhow!("Windows Service management is only available on Windows")
    }

    pub fn install(
        _layout: &Layout,
        _exe: &Path,
        _prepared: &Prepared,
        _no_start: bool,
    ) -> anyhow::Result<()> {
        Err(unreachable())
    }
    pub fn start(_layout: &Layout) -> anyhow::Result<()> {
        Err(unreachable())
    }
    pub fn stop(_layout: &Layout) -> anyhow::Result<()> {
        Err(unreachable())
    }
    pub fn status(_layout: &Layout) -> anyhow::Result<StatusReport> {
        Err(unreachable())
    }
    pub fn uninstall(_layout: &Layout, _purge: bool) -> anyhow::Result<()> {
        Err(unreachable())
    }
    pub fn preflight() -> anyhow::Result<Option<PathBuf>> {
        Err(unreachable())
    }
}

/// Entry point for `serve --windows-service` (see main.rs).
#[cfg(windows)]
pub fn run_as_windows_service(
    body: Box<dyn FnOnce() -> anyhow::Result<()> + Send>,
) -> anyhow::Result<()> {
    windows::run_as_service(body)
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

    #[test]
    fn scope_defaults_per_os() {
        assert_eq!(resolve_scope(OsKind::Linux, false, false), Ok(Scope::User));
        assert_eq!(resolve_scope(OsKind::Linux, true, false), Ok(Scope::System));
        assert_eq!(resolve_scope(OsKind::MacOs, false, false), Ok(Scope::User));
        assert_eq!(resolve_scope(OsKind::MacOs, true, false), Ok(Scope::System));
        assert_eq!(
            resolve_scope(OsKind::Windows, false, false),
            Ok(Scope::System)
        );
        assert_eq!(
            resolve_scope(OsKind::Windows, true, false),
            Ok(Scope::System)
        );
        assert!(resolve_scope(OsKind::Windows, false, true).is_err());
    }

    #[test]
    fn layouts_match_platform_conventions() {
        let env = env_from(&[("HOME", "/home/host")]);
        let user = layout_for(OsKind::Linux, Scope::User, &env).unwrap();
        assert_eq!(
            user.config_path,
            PathBuf::from("/home/host/.config/poker-clock/config.toml")
        );
        assert_eq!(
            user.data_dir,
            PathBuf::from("/home/host/.local/state/poker-clock")
        );
        assert_eq!(
            user.registration_path.unwrap(),
            PathBuf::from("/home/host/.config/systemd/user/poker-clock.service")
        );
        assert!(user.log_file.is_none(), "systemd logs to the journal");

        let system = layout_for(OsKind::Linux, Scope::System, &env).unwrap();
        assert_eq!(
            system.config_path,
            PathBuf::from("/etc/poker-clock/config.toml")
        );
        assert_eq!(system.data_dir, PathBuf::from("/var/lib/poker-clock"));
        assert_eq!(
            system.registration_path.unwrap(),
            PathBuf::from("/etc/systemd/system/poker-clock.service")
        );

        let agent = layout_for(OsKind::MacOs, Scope::User, &env).unwrap();
        assert_eq!(
            agent.config_path,
            PathBuf::from("/home/host/Library/Application Support/Poker Clock/config.toml")
        );
        assert_eq!(
            agent.registration_path.unwrap(),
            PathBuf::from("/home/host/Library/LaunchAgents/com.pokerclock.server.plist")
        );
        assert_eq!(
            agent.log_file.unwrap(),
            PathBuf::from("/home/host/Library/Logs/Poker Clock/poker-clock.log")
        );

        let daemon = layout_for(OsKind::MacOs, Scope::System, &env).unwrap();
        assert_eq!(
            daemon.registration_path.unwrap(),
            PathBuf::from("/Library/LaunchDaemons/com.pokerclock.server.plist")
        );
        assert_eq!(
            daemon.log_file.unwrap(),
            PathBuf::from("/Library/Logs/Poker Clock/poker-clock.log")
        );

        let win_env = env_from(&[("ProgramData", "C:\\ProgramData")]);
        let win = layout_for(OsKind::Windows, Scope::System, &win_env).unwrap();
        assert!(win.registration_path.is_none());
        assert!(win.config_path.to_string_lossy().contains("Poker Clock"));
        assert!(win.data_dir.ends_with("data"));
        assert!(win.log_file.unwrap().ends_with("poker-clock.log"));
    }

    fn make_unit(scope: Scope, port: u16) -> String {
        systemd_unit(&UnitSpec {
            exe: Path::new("/opt/poker clock/poker-clock"),
            config_path: Path::new("/etc/poker-clock/config.toml"),
            scope,
            data_dir: Path::new("/var/lib/poker-clock"),
            writable_dirs: &[PathBuf::from("/var/lib/poker-clock")],
            port,
            http_port: 3001,
            tls: false,
            env_file: None,
        })
    }

    #[test]
    fn systemd_system_unit_is_hardened() {
        let unit = make_unit(Scope::System, 3000);
        for expected in [
            "ExecStart=\"/opt/poker clock/poker-clock\" serve --config \"/etc/poker-clock/config.toml\"",
            "DynamicUser=yes",
            "StateDirectory=poker-clock",
            "ConfigurationDirectory=poker-clock",
            "ProtectSystem=strict",
            "PrivateTmp=yes",
            "NoNewPrivileges=yes",
            "Restart=on-failure",
            "After=network-online.target",
            "StandardError=journal",
            "CapabilityBoundingSet=\n",
            "ReadWritePaths=\"-/var/lib/poker-clock\"",
            "WantedBy=multi-user.target",
        ] {
            assert!(unit.contains(expected), "missing {expected:?} in:\n{unit}");
        }
        // Privileged port on the system unit gets exactly one cap.
        let unit = make_unit(Scope::System, 443);
        assert!(
            unit.contains("AmbientCapabilities=CAP_NET_BIND_SERVICE"),
            "{unit}"
        );
        assert!(
            unit.contains("CapabilityBoundingSet=CAP_NET_BIND_SERVICE"),
            "{unit}"
        );
    }

    #[test]
    fn systemd_user_unit_has_no_system_only_directives() {
        let unit = make_unit(Scope::User, 443);
        assert!(!unit.contains("DynamicUser"), "{unit}");
        assert!(!unit.contains("StateDirectory"), "{unit}");
        assert!(!unit.contains("AmbientCapabilities"), "{unit}");
        assert!(!unit.contains("CapabilityBoundingSet"), "{unit}");
        assert!(unit.contains("WantedBy=default.target"), "{unit}");
        assert!(unit.contains("ProtectSystem=strict"), "{unit}");
        assert!(unit.contains("Restart=on-failure"), "{unit}");
    }

    #[test]
    fn systemd_unit_round_trips_through_the_parser() {
        let text = make_unit(Scope::System, 3000);
        let args = systemd_exec_args(&text).unwrap();
        assert_eq!(args[0], "/opt/poker clock/poker-clock");
        assert_eq!(
            config_from_args(&args).unwrap(),
            PathBuf::from("/etc/poker-clock/config.toml")
        );
        // Specifiers/variables in paths are escaped, then parsed back.
        let quoted = systemd_quote("/tmp/100%/$HOME/\"x\"");
        assert_eq!(quoted, "\"/tmp/100%%/$$HOME/\\\"x\\\"\"");
        assert_eq!(systemd_tokenize(&quoted), vec!["/tmp/100%/$HOME/\"x\""]);
    }

    #[test]
    fn launchd_plist_agent_and_daemon() {
        let agent = launchd_plist(&PlistSpec {
            exe: Path::new("/Users/host/bin/poker-clock"),
            config_path: Path::new(
                "/Users/host/Library/Application Support/Poker Clock/config.toml",
            ),
            scope: Scope::User,
            data_dir: Path::new("/Users/host/Library/Application Support/Poker Clock"),
            log_dir: Path::new("/Users/host/Library/Logs/Poker Clock"),
            user_name: None,
        });
        for expected in [
            "<string>com.pokerclock.server</string>",
            "<key>RunAtLoad</key>\n  <true/>",
            "<key>SuccessfulExit</key>",
            "<key>StandardOutPath</key>\n  <string>/dev/null</string>",
            "<string>/Users/host/Library/Logs/Poker Clock/poker-clock.stderr.log</string>",
            "<string>Interactive</string>",
        ] {
            assert!(
                agent.contains(expected),
                "missing {expected:?} in:\n{agent}"
            );
        }
        assert!(!agent.contains("UserName"), "{agent}");
        // The plist parser recovers binary + config for status.
        let strings = plist_strings(&agent);
        assert_eq!(
            config_from_args(&strings).unwrap(),
            PathBuf::from("/Users/host/Library/Application Support/Poker Clock/config.toml")
        );

        let daemon = launchd_plist(&PlistSpec {
            exe: Path::new("/usr/local/bin/poker-clock"),
            config_path: Path::new("/Library/Application Support/Poker Clock/config.toml"),
            scope: Scope::System,
            data_dir: Path::new("/Library/Application Support/Poker Clock"),
            log_dir: Path::new("/Library/Logs/Poker Clock"),
            user_name: Some("_pokerclock"),
        });
        assert!(daemon.contains("<key>UserName</key>\n  <string>_pokerclock</string>"));
        assert!(daemon.contains("<string>Background</string>"));
        // XML escaping round-trips.
        assert_eq!(xml_unescape(&xml_escape("a<&>\"b")), "a<&>\"b");
    }

    #[test]
    fn firewall_rules_cover_configured_ports() {
        assert_eq!(firewall_ports(3000, 3001, false), vec![3000]);
        assert_eq!(firewall_ports(3000, 3001, true), vec![3000, 3001]);
        assert_eq!(firewall_ports(8443, 0, true), vec![8443]);
        assert_eq!(firewall_ports(3000, 3000, true), vec![3000]);

        let add = firewall_add_args(
            &[3000, 3001],
            Path::new(r"C:\Program Files\Poker Clock\poker-clock.exe"),
        );
        assert_eq!(add.len(), 2);
        let tcp = add[0].join(" ");
        assert!(tcp.contains("name=Poker Clock"), "{tcp}");
        assert!(tcp.contains("protocol=TCP"), "{tcp}");
        assert!(tcp.contains("localport=3000,3001"), "{tcp}");
        assert!(tcp.contains("profile=private,domain"), "{tcp}");
        assert!(
            tcp.contains(r"program=C:\Program Files\Poker Clock\poker-clock.exe"),
            "{tcp}"
        );
        let udp = add[1].join(" ");
        assert!(
            udp.contains("protocol=UDP") && udp.contains("localport=5353"),
            "{udp}"
        );

        let delete = firewall_delete_args();
        assert_eq!(delete.len(), 2);
        assert!(delete[0].join(" ").contains("name=Poker Clock"));
        assert!(delete[1].join(" ").contains("name=Poker Clock (mDNS)"));
    }

    #[test]
    fn windows_command_line_parsing() {
        let tokens = windows_tokenize(
            "\"C:\\Program Files\\Poker Clock\\poker-clock.exe\" serve \
             --config \"C:\\ProgramData\\Poker Clock\\config.toml\" --windows-service",
        );
        assert_eq!(
            tokens,
            vec![
                "C:\\Program Files\\Poker Clock\\poker-clock.exe",
                "serve",
                "--config",
                "C:\\ProgramData\\Poker Clock\\config.toml",
                "--windows-service",
            ]
        );
        assert_eq!(
            config_from_args(&tokens).unwrap(),
            PathBuf::from("C:\\ProgramData\\Poker Clock\\config.toml")
        );
        assert_eq!(
            strip_verbatim_prefix(r"\\?\C:\x\poker-clock.exe"),
            r"C:\x\poker-clock.exe"
        );
        assert_eq!(
            strip_verbatim_prefix("/usr/bin/poker-clock"),
            "/usr/bin/poker-clock"
        );
    }

    #[test]
    fn status_exit_codes_are_scriptable() {
        assert_eq!(status_exit_code(true, true, true), 0);
        assert_eq!(status_exit_code(true, false, true), 3);
        assert_eq!(status_exit_code(false, false, true), 4);
        assert_eq!(status_exit_code(true, false, false), 4);
    }

    #[test]
    fn purge_only_removes_our_own_directories() {
        assert!(safe_purge_dir(Path::new("/var/lib/poker-clock")));
        assert!(safe_purge_dir(Path::new(
            "/Users/host/Library/Application Support/Poker Clock"
        )));
        assert!(!safe_purge_dir(Path::new("/home/host")));
        assert!(!safe_purge_dir(Path::new("/")));
        assert!(!safe_purge_dir(Path::new("/var/lib")));
    }

    #[test]
    fn manager_command_arguments() {
        assert_eq!(
            systemctl_args(Scope::User, &["start", SYSTEMD_UNIT]),
            vec!["--user", "start", "poker-clock.service"]
        );
        assert_eq!(
            systemctl_args(Scope::System, &["daemon-reload"]),
            vec!["daemon-reload"]
        );
        assert_eq!(launchctl_domain(Scope::User, 501), "gui/501");
        assert_eq!(launchctl_domain(Scope::System, 0), "system");
    }

    #[test]
    fn hostile_paths_are_rejected_before_registration() {
        // Newline injection into a systemd unit / plist / SCM
        // command line (audit H1), plus other control chars.
        for hostile in [
            "/var/lib/poker-clock/db\nExecStartPre=+/bin/sh -c id",
            "/etc/poker-clock/config.toml\r\n[Service]",
            "/tmp/a\u{0}b",
            "/tmp/a\u{1b}[31mb",
            "C:\\ProgramData\\Poker Clock\\config.toml\n",
        ] {
            assert!(
                validate_registration_path("database", Path::new(hostile)).is_err(),
                "{hostile:?} must be rejected"
            );
        }
        // Spaces, quotes, %, $ remain legal and round-trip.
        for ok in [
            "/opt/poker clock/poker-clock",
            "/tmp/100%/$HOME/\"x\"",
            "C:\\Program Files\\Poker Clock\\poker-clock.exe",
        ] {
            assert!(validate_registration_path("binary", Path::new(ok)).is_ok());
        }
        // Settings-level validation covers db/log/tls paths.
        let mut settings = Settings {
            database_path: "/data/db\nExecStartPre=+/bin/sh".into(),
            ..Settings::default()
        };
        assert!(validate_settings_paths(&settings).is_err());
        settings.database_path = "/data/poker-clock.db".into();
        settings.log_file = Some(PathBuf::from("/logs/a\rb.log"));
        assert!(validate_settings_paths(&settings).is_err());
        settings.log_file = None;
        settings.tls_dir = Some(PathBuf::from("/tls\n"));
        assert!(validate_settings_paths(&settings).is_err());
    }

    #[test]
    fn systemd_bare_path_escaping() {
        assert_eq!(
            systemd_escape_path("/var/lib/poker clock"),
            "/var/lib/poker\\x20clock"
        );
        assert_eq!(systemd_escape_path("/tmp/100%"), "/tmp/100%%");
        assert_eq!(systemd_escape_path("/tmp/a\\b"), "/tmp/a\\x5cb");
        // EnvironmentFile line is emitted when configured.
        let unit = systemd_unit(&UnitSpec {
            exe: Path::new("/usr/local/bin/poker-clock"),
            config_path: Path::new("/etc/poker-clock/config.toml"),
            scope: Scope::System,
            data_dir: Path::new("/var/lib/poker-clock"),
            writable_dirs: &[PathBuf::from("/var/lib/poker-clock")],
            port: 3000,
            http_port: 3001,
            tls: false,
            env_file: Some(Path::new("/etc/poker-clock/poker-clock.env")),
        });
        assert!(
            unit.contains("EnvironmentFile=-/etc/poker-clock/poker-clock.env"),
            "{unit}"
        );
        assert!(unit.contains(GENERATED_MARKER), "{unit}");
    }

    #[test]
    fn dangerous_writable_dirs_are_refused() {
        let env = env_from(&[("HOME", "/home/host")]);
        let layout = layout_for(OsKind::Linux, Scope::System, &env).unwrap();
        for dangerous in [
            "/",
            "/etc",
            "/usr",
            "/var",
            "/home",
            "/home/host",
            "/Users/host",
            "/Library",
            "/root",
        ] {
            assert!(
                dangerous_writable_dir(&layout, Path::new(dangerous)),
                "{dangerous} must be dangerous"
            );
        }
        for ok in [
            "/var/lib/poker-clock",
            "/srv/poker-clock/data",
            "/home/host/poker-clock-data",
            "/opt/poker-clock",
        ] {
            assert!(
                !dangerous_writable_dir(&layout, Path::new(ok)),
                "{ok} must be allowed"
            );
        }
        // Windows spellings.
        for dangerous in [
            "C:\\",
            "C:\\Users\\host",
            "C:\\Windows",
            "C:\\Program Files",
            "C:\\ProgramData",
        ] {
            assert!(
                dangerous_writable_dir(&layout, Path::new(dangerous)),
                "{dangerous} must be dangerous"
            );
        }
        assert!(!dangerous_writable_dir(
            &layout,
            Path::new("C:\\ProgramData\\Poker Clock\\data")
        ));
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "poker-clock-service-test-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn test_layout(base: &Path) -> Layout {
        Layout {
            os: OsKind::Linux,
            scope: Scope::User,
            config_dir: base.join("poker-clock-config"),
            config_path: base.join("poker-clock-config/config.toml"),
            data_dir: base.join("poker-clock-data"),
            log_dir: Some(base.join("poker-clock-logs")),
            log_file: Some(base.join("poker-clock-logs/poker-clock.log")),
            registration_path: Some(base.join("poker-clock.service")),
            manager: "test",
        }
    }

    #[test]
    fn purge_keeps_config_controlled_paths_outside_layout() {
        let base = temp_dir("purge");
        let layout = test_layout(&base);
        for dir in [&layout.config_dir, &layout.data_dir] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(&layout.config_path, "[server]\n").unwrap();
        // Database outside the layout, with a sibling tls/ that
        // is NOT ours (audit H2 scenario).
        let outside = base.join("host-home");
        std::fs::create_dir_all(outside.join("tls")).unwrap();
        std::fs::write(outside.join("poker-clock.db"), "db").unwrap();
        std::fs::write(outside.join("tls/important.txt"), "keep").unwrap();
        let settings = Settings {
            database_path: outside
                .join("poker-clock.db")
                .to_string_lossy()
                .into_owned(),
            ..Settings::default()
        };
        purge_or_preserve(&layout, &layout.config_path, Some(&settings), true).unwrap();
        assert!(
            outside.join("poker-clock.db").is_file(),
            "outside database must be kept"
        );
        assert!(
            outside.join("tls/important.txt").is_file(),
            "unrelated sibling tls/ must be kept"
        );
        assert!(!layout.config_dir.exists(), "layout config dir purged");
        assert!(!layout.data_dir.exists(), "layout data dir purged");
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn purge_removes_our_tls_and_custom_log() {
        let base = temp_dir("purge-tls");
        let layout = test_layout(&base);
        std::fs::create_dir_all(&layout.config_dir).unwrap();
        std::fs::create_dir_all(&layout.data_dir).unwrap();
        std::fs::write(&layout.config_path, "[server]\n").unwrap();
        // Custom TLS dir outside the layout containing only our
        // cert/key: removed. Custom log file + rotation: removed.
        let tls = base.join("custom-tls");
        std::fs::create_dir_all(&tls).unwrap();
        std::fs::write(tls.join("cert.pem"), "c").unwrap();
        std::fs::write(tls.join("key.pem"), "k").unwrap();
        assert!(tls_dir_is_ours(&tls));
        std::fs::write(tls.join("other.txt"), "x").unwrap();
        assert!(!tls_dir_is_ours(&tls));
        std::fs::remove_file(tls.join("other.txt")).unwrap();
        let log = base.join("custom.log");
        std::fs::write(&log, "l").unwrap();
        std::fs::write(base.join("custom.log.1"), "l").unwrap();
        let settings = Settings {
            database_path: layout
                .data_dir
                .join("poker-clock.db")
                .to_string_lossy()
                .into_owned(),
            tls_dir: Some(tls.clone()),
            log_file: Some(log.clone()),
            ..Settings::default()
        };
        std::fs::write(layout.data_dir.join("poker-clock.db"), "db").unwrap();
        purge_or_preserve(&layout, &layout.config_path, Some(&settings), true).unwrap();
        assert!(!tls.exists(), "our tls dir purged");
        assert!(!log.exists(), "custom log purged");
        assert!(!base.join("custom.log.1").exists(), "log rotation purged");
        std::fs::remove_dir_all(&base).ok();
    }

    #[cfg(unix)]
    #[test]
    fn purge_does_not_follow_layout_symlink() {
        let base = temp_dir("purge-link");
        let layout = test_layout(&base);
        std::fs::create_dir_all(&layout.config_dir).unwrap();
        // data_dir is a symlink to a directory elsewhere with
        // contents purge must not delete.
        let elsewhere = base.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("keep.txt"), "keep").unwrap();
        std::os::unix::fs::symlink(&elsewhere, &layout.data_dir).unwrap();
        purge_or_preserve(&layout, &layout.config_path, None, true).unwrap();
        assert!(
            elsewhere.join("keep.txt").is_file(),
            "symlink target contents must survive purge"
        );
        assert!(
            std::fs::symlink_metadata(&layout.data_dir).is_err(),
            "the link itself is removed"
        );
        std::fs::remove_dir_all(&base).ok();
    }

    #[cfg(unix)]
    #[test]
    fn write_registration_refuses_symlink_and_backs_up_edits() {
        let base = temp_dir("registration");
        let layout = test_layout(&base);
        let registration = layout.registration_path.clone().unwrap();
        // Symlink at the registration path: refuse.
        let target = base.join("target.service");
        std::fs::write(&target, "original").unwrap();
        std::os::unix::fs::symlink(&target, &registration).unwrap();
        assert!(write_registration(&layout, "new unit").is_err());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "original");
        std::fs::remove_file(&registration).unwrap();
        // Hand-edited registration: backed up to .bak, mode 0644.
        std::fs::write(&registration, "hand edited").unwrap();
        write_registration(&layout, "generated").unwrap();
        assert_eq!(std::fs::read_to_string(&registration).unwrap(), "generated");
        let backup = PathBuf::from(format!("{}.bak", registration.display()));
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "hand edited");
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&registration)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o644, "mode {mode:o}");
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn firewall_delete_only_matches_our_rules() {
        let ours = "Rule Name: Poker Clock\nDescription: Poker Clock tournament \
                    server (LAN)\nProgram: C:\\Program Files\\Poker Clock\\poker-clock.exe\n";
        assert!(firewall_rule_is_ours(ours, None));
        // Older rule: our description, no program scope.
        let old = "Rule Name: Poker Clock\nDescription: Poker Clock tournament server (LAN)\n";
        assert!(firewall_rule_is_ours(old, None));
        // Admin's hand-made rule with our name: not ours.
        let theirs = "Rule Name: Poker Clock\nDescription: my own rule\n\
                      Program: C:\\other\\thing.exe\n";
        assert!(!firewall_rule_is_ours(
            theirs,
            Some(Path::new(r"C:\Program Files\Poker Clock\poker-clock.exe"))
        ));
        // Program match alone (description edited) still ours.
        let renamed = "Program: c:\\program files\\poker clock\\poker-clock.exe\n";
        assert!(firewall_rule_is_ours(
            renamed,
            Some(Path::new(r"C:\Program Files\Poker Clock\poker-clock.exe"))
        ));
    }

    #[test]
    fn icacls_untrusted_writer_detection() {
        // Hardened by us: only trusted principals write.
        let hardened = "C:\\ProgramData\\Poker Clock\\config.toml \
                        NT AUTHORITY\\SYSTEM:(F)\n\
                        BUILTIN\\Administrators:(F)\n\
                        NT SERVICE\\PokerClock:(R)\n";
        assert_eq!(
            icacls_untrusted_writer(hardened, r"C:\ProgramData\Poker Clock\config.toml"),
            None
        );
        // Pre-planted by a standard user.
        let planted = "C:\\ProgramData\\Poker Clock\\config.toml HOST\\mallory:(F)\n\
                       NT AUTHORITY\\SYSTEM:(I)(F)\n\
                       BUILTIN\\Users:(I)(RX)\n";
        assert_eq!(
            icacls_untrusted_writer(planted, r"C:\ProgramData\Poker Clock\config.toml").as_deref(),
            Some("HOST\\mallory")
        );
        // Inherited Users read/execute is not a writer.
        let inherited = "C:\\x BUILTIN\\Users:(I)(RX)\nCREATOR OWNER:(OI)(CI)(IO)(F)\n";
        assert_eq!(icacls_untrusted_writer(inherited, r"C:\x"), None);
        // Everyone with modify is a writer.
        assert_eq!(
            icacls_untrusted_writer("C:\\x Everyone:(M)\n", r"C:\x").as_deref(),
            Some("Everyone")
        );
        assert_eq!(
            icacls_principals(planted, r"C:\ProgramData\Poker Clock\config.toml"),
            vec!["HOST\\mallory", "NT AUTHORITY\\SYSTEM", "BUILTIN\\Users"]
        );
    }

    #[test]
    fn helper_paths_are_absolute() {
        for os in [OsKind::Linux, OsKind::MacOs, OsKind::Windows] {
            for name in ["systemctl", "launchctl", "chown", "id", "netsh", "icacls"] {
                for candidate in helper_candidates(os, name) {
                    let text = candidate.to_string_lossy();
                    assert!(
                        text.starts_with('/') || text.contains(":\\"),
                        "{os:?} {name}: {text} not absolute"
                    );
                }
            }
        }
        assert_eq!(
            helper_candidates(OsKind::MacOs, "launchctl"),
            vec![PathBuf::from("/bin/launchctl")]
        );
    }

    #[test]
    fn versioned_package_paths_detected() {
        assert!(versioned_package_path(Path::new(
            "/opt/homebrew/Cellar/poker-clock/0.6.0/bin/poker-clock"
        )));
        assert!(versioned_package_path(Path::new(
            r"C:\Users\host\scoop\apps\poker-clock\0.6.0\poker-clock.exe"
        )));
        assert!(!versioned_package_path(Path::new(
            "/usr/local/bin/poker-clock"
        )));
        assert!(!versioned_package_path(Path::new(
            "/opt/homebrew/bin/poker-clock"
        )));
    }

    #[test]
    fn registration_parsing_uses_program_arguments_and_last_exec() {
        // A --config string elsewhere in the plist is ignored.
        let plist = "<dict><key>Label</key><string>com.pokerclock.server</string>\
                     <key>EnvironmentVariables</key><dict><key>X</key>\
                     <string>--config</string><string>/evil.toml</string></dict>\
                     <key>ProgramArguments</key><array>\
                     <string>/usr/local/bin/poker-clock</string><string>serve</string>\
                     <string>--config</string><string>/real/config.toml</string>\
                     </array></dict>";
        let args = plist_program_args(plist);
        assert_eq!(args[0], "/usr/local/bin/poker-clock");
        assert_eq!(
            config_from_args(&args).unwrap(),
            PathBuf::from("/real/config.toml")
        );
        // Last non-empty ExecStart wins.
        let unit = "[Service]\nExecStart=/old serve --config /old.toml\n\
                    ExecStart=\nExecStart=/new serve --config /new.toml\n";
        let args = systemd_exec_args(unit).unwrap();
        assert_eq!(args[0], "/new");
        assert_eq!(config_from_args(&args).unwrap(), PathBuf::from("/new.toml"));
    }

    #[test]
    fn xml_escape_strips_control_characters() {
        assert_eq!(xml_escape("a\u{1}b\u{0}c"), "abc");
        assert_eq!(xml_escape("a<&>\"b"), "a&lt;&amp;&gt;&quot;b");
    }
}
