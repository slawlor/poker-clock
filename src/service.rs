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
    layout_for(config::current_os(), scope, &env_lookup).map_err(anyhow::Error::msg)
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

fn current_exe() -> anyhow::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let resolved = std::fs::canonicalize(&exe).unwrap_or(exe);
    Ok(PathBuf::from(strip_verbatim_prefix(
        &resolved.to_string_lossy(),
    )))
}

// ---- config preparation ----------------------------------------------------

pub struct Prepared {
    pub config_path: PathBuf,
    pub settings: Settings,
}

/// Create data/log/config directories and the config file (only
/// if absent — an existing config is kept byte-for-byte and
/// validated). The generated config pins an absolute database
/// path in the platform data directory, plus the rotating log
/// file on macOS/Windows.
fn prepare(layout: &Layout, explicit_config: Option<PathBuf>) -> anyhow::Result<Prepared> {
    let config_path = absolutize(&explicit_config.unwrap_or_else(|| layout.config_path.clone()));
    let hint = privilege_hint(layout.os, layout.scope);
    let mkdir = |dir: &Path| -> anyhow::Result<()> {
        std::fs::create_dir_all(dir)
            .map_err(|e| anyhow::anyhow!("cannot create {}: {e} ({hint})", dir.display()))
    };
    mkdir(&layout.data_dir)?;
    if let Some(log_dir) = &layout.log_dir {
        mkdir(log_dir)?;
    }
    if let Some(parent) = config_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        mkdir(parent)?;
    }

    if config_path.is_file() {
        println!("keeping existing config {}", config_path.display());
    } else {
        let database_path = layout.data_dir.join("poker-clock.db");
        let text = config::example_config_with_log(&database_path, layout.log_file.as_deref());
        std::fs::write(&config_path, text)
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
            let (file_mode, dir_mode) = match layout.scope {
                Scope::System => (0o644, 0o755),
                Scope::User => (0o600, 0o700),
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
    // The database and log parents may be custom paths from an
    // existing config; make sure they exist so first start works.
    if let Some(parent) = Path::new(&settings.database_path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
    {
        mkdir(parent)?;
    }
    if let Some(log_file) = &settings.log_file {
        if let Some(parent) = log_file.parent().filter(|p| !p.as_os_str().is_empty()) {
            mkdir(parent)?;
        }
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
        if file_mode & 0o004 == 0 || dir_mode & 0o001 == 0 {
            println!(
                "warning: {} (mode {:o}) or its directory (mode {:o}) is not                  readable by other users; the service account may not be able                  to read the config. If it contains no secrets, chmod 644 the                  file and 755 the directory",
                config_path.display(),
                file_mode & 0o777,
                dir_mode & 0o777
            );
        }
    }
    warn_about_settings(layout, &settings);
    Ok(Prepared {
        config_path,
        settings,
    })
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

fn systemd_escape_percent(value: &str) -> String {
    value.replace('%', "%%")
}

pub struct UnitSpec<'a> {
    pub exe: &'a Path,
    pub config_path: &'a Path,
    pub scope: Scope,
    pub data_dir: &'a Path,
    pub writable_dirs: &'a [PathBuf],
    pub port: u16,
    pub http_port: u16,
    pub tls: bool,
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
        systemd_escape_percent(&spec.data_dir.to_string_lossy())
    ));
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
        unit.push_str(&format!(
            "ReadWritePaths={}\n",
            systemd_quote(&dir.to_string_lossy())
        ));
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
    value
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
         <plist version=\"1.0\">\n<dict>\n",
    );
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
    plist.push_str(&format!(
        "  <key>StandardOutPath</key>\n  <string>{}</string>\n",
        xml_escape(
            &spec
                .log_dir
                .join("poker-clock.stdout.log")
                .to_string_lossy()
        )
    ));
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

/// `netsh advfirewall` argument vectors (without the `netsh`
/// program name) to add the named inbound rules. Private/domain
/// profiles only: this is a LAN tool, and the public profile is
/// for untrusted networks.
#[cfg_attr(not(windows), allow(dead_code))] // Windows backend only; unit-tested everywhere
pub fn firewall_add_args(ports: &[u16]) -> Vec<Vec<String>> {
    let localport = ports
        .iter()
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join(",");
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
            "profile=private,domain".into(),
            "description=Poker Clock tournament server (LAN)".into(),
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
            "profile=private,domain".into(),
            "description=Poker Clock mDNS/Bonjour name (pokerclock.local)".into(),
        ],
    ]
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
    unit_text
        .lines()
        .find_map(|line| line.strip_prefix("ExecStart="))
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
            let strings = plist_strings(&text);
            // Label, then ProgramArguments: exe, serve, --config, path.
            let binary = strings
                .iter()
                .position(|s| s == "serve")
                .and_then(|i| i.checked_sub(1))
                .map(|i| PathBuf::from(&strings[i]));
            (binary, config_from_args(&strings))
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

fn run_command(program: &str, args: &[String]) -> Result<CmdOutput, String> {
    match std::process::Command::new(program).args(args).output() {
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
        if arg.contains(char::is_whitespace) {
            parts.push(format!("\"{arg}\""));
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
    let prepared = prepare(&layout, config)?;
    match os {
        OsKind::Linux => install_systemd(&layout, &exe, &prepared, no_start),
        OsKind::MacOs => install_launchd(&layout, &exe, &prepared, no_start),
        OsKind::Windows => windows::install(&layout, &exe, &prepared, no_start),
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
    std::fs::write(&path, contents).map_err(|e| {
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
    if layout.scope == Scope::System && (exe.starts_with("/home") || exe.starts_with("/root")) {
        println!(
            "warning: the binary is under a home directory ({}); the hardened unit runs as a dynamic user, which often cannot traverse a home directory (mode 0750) to execute it. Installing the binary to /usr/local/bin and re-running `service install --system` from there is recommended",
            exe.display()
        );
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
        let mut state = String::new();
        let mut active_checks = 0;
        for _ in 0..24 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            if let Ok(out) = run_command(
                "systemctl",
                &systemctl_args(layout.scope, &["is-active", SYSTEMD_UNIT]),
            ) {
                state = out.stdout.trim().to_string();
                if state == "active" {
                    active_checks += 1;
                    if active_checks >= 3 {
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
    // A LaunchDaemon runs as root unless a dedicated account
    // exists; use `_pokerclock` when present rather than creating
    // users behind the admin's back.
    let daemon_user = if layout.scope == Scope::System && user_exists("_pokerclock") {
        Some("_pokerclock")
    } else {
        None
    };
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
    if layout.scope == Scope::System {
        match daemon_user {
            Some(user) => {
                let mut args = vec!["-R".to_string(), user.to_string()];
                for dir in writable_dirs(layout, &prepared.settings) {
                    args.push(dir.to_string_lossy().into_owned());
                }
                if let Err(e) = run_ok("chown", &args, "re-run with sudo") {
                    println!("warning: could not chown data/log dirs to {user}: {e}");
                }
            }
            None => println!(
                "warning: no `_pokerclock` user exists, so the daemon will run \
                 as root. To drop privileges, create a hidden `_pokerclock` \
                 account and re-run `sudo poker-clock service install --system`"
            ),
        }
    }
    let uid = current_uid()?;
    let domain = launchctl_domain(layout.scope, uid);
    let target = format!("{domain}/{LAUNCHD_LABEL}");
    if no_start {
        print_summary(layout, prepared, "installed (not started)");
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
    let _ = run_command("launchctl", &["bootout".into(), target.clone()]);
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
        // Already loaded (race with RunAtLoad): kick it instead.
        run_ok(
            "launchctl",
            &["kickstart".into(), "-k".into(), target.clone()],
            &format!(
                "launchctl bootstrap failed: {}\n{}",
                bootstrap.stderr,
                if layout.scope == Scope::System {
                    "LaunchDaemons need root: re-run with sudo"
                } else {
                    "a logged-in GUI session is required for a LaunchAgent"
                }
            ),
        )?;
    }
    print_summary(layout, prepared, "installed and started");
    println!(
        "  note: macOS may ask for Local Network permission for this binary \
         on first start (System Settings > Privacy & Security > Local \
         Network); mDNS/Bonjour and LAN access need it granted"
    );
    Ok(())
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
            let out = run_command("launchctl", &["bootout".into(), target])
                .map_err(anyhow::Error::msg)?;
            if out.success {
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
    if registration.is_file() {
        match layout.os {
            OsKind::Linux => {
                let _ = run_command(
                    "systemctl",
                    &systemctl_args(layout.scope, &["stop", SYSTEMD_UNIT]),
                );
                let _ = run_command(
                    "systemctl",
                    &systemctl_args(layout.scope, &["disable", SYSTEMD_UNIT]),
                );
                std::fs::remove_file(&registration).map_err(|e| {
                    anyhow::anyhow!(
                        "cannot remove {}: {e} ({})",
                        registration.display(),
                        privilege_hint(layout.os, layout.scope)
                    )
                })?;
                let _ = run_command(
                    "systemctl",
                    &systemctl_args(layout.scope, &["daemon-reload"]),
                );
                let _ = run_command(
                    "systemctl",
                    &systemctl_args(layout.scope, &["reset-failed", SYSTEMD_UNIT]),
                );
            }
            _ => {
                let domain = launchctl_domain(layout.scope, current_uid()?);
                let _ = run_command(
                    "launchctl",
                    &["bootout".into(), format!("{domain}/{LAUNCHD_LABEL}")],
                );
                std::fs::remove_file(&registration).map_err(|e| {
                    anyhow::anyhow!(
                        "cannot remove {}: {e} ({})",
                        registration.display(),
                        privilege_hint(layout.os, layout.scope)
                    )
                })?;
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
    // Database files first (they may live outside the data dir):
    // the DB, WAL/SHM sidecars, instance lock, PIN secret, TLS dir.
    if let Some(db) = &database {
        for suffix in ["", "-wal", "-shm", ".lock", ".secret"] {
            let file = PathBuf::from(format!("{db}{suffix}"));
            if file.is_file() && std::fs::remove_file(&file).is_ok() {
                removed.push(file);
            }
        }
        if let Some(parent) = Path::new(db).parent() {
            let tls = parent.join("tls");
            if tls.is_dir() && std::fs::remove_dir_all(&tls).is_ok() {
                removed.push(tls);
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
        if !dir.is_dir() || !safe_purge_dir(&dir) {
            continue;
        }
        // systemd DynamicUser makes the state dir a symlink into
        // /var/lib/private/…; remove the target as well as the
        // link, or an empty private dir is left behind.
        let target = std::fs::symlink_metadata(&dir)
            .ok()
            .filter(|m| m.file_type().is_symlink())
            .and_then(|_| std::fs::canonicalize(&dir).ok())
            .filter(|t| safe_purge_dir(t));
        let mut ok = true;
        if let Some(target) = &target {
            if let Err(e) = std::fs::remove_dir_all(target) {
                println!("warning: could not remove {}: {e}", target.display());
                ok = false;
            }
        }
        let remove = if target.is_some() {
            std::fs::remove_file(&dir)
        } else {
            std::fs::remove_dir_all(&dir)
        };
        match remove {
            Ok(()) if ok => removed.push(dir),
            Ok(()) => {}
            Err(e) => println!("warning: could not remove {}: {e}", dir.display()),
        }
    }
    if removed.is_empty() {
        println!("nothing to purge (no config, data or logs found)");
    } else {
        for path in &removed {
            println!("removed {}", path.display());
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

    fn firewall(ports: &[u16], add: bool) {
        // Best effort with a printed manual fallback: a disabled
        // firewall service should not fail the whole install, but
        // the user must know the LAN ports may be blocked.
        let rules = if add {
            firewall_add_args(ports)
        } else {
            firewall_delete_args()
        };
        for args in rules {
            match run_command("netsh", &args) {
                Ok(out) if out.success => {}
                Ok(out) if !add => {
                    let _ = out; // deleting an absent rule is fine
                }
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

    fn grant_acl(account: &str, path: &Path, rights: &str, recursive: bool) {
        let mut args = vec![
            path.to_string_lossy().into_owned(),
            "/grant".to_string(),
            format!("{account}:{rights}"),
            "/Q".to_string(),
        ];
        if recursive {
            args.push("/T".to_string());
        }
        match run_command("icacls", &args) {
            Ok(out) if out.success => {}
            Ok(out) => println!(
                "warning: could not grant {account} access to {}: {}",
                path.display(),
                out.stderr
            ),
            Err(e) => println!("warning: {e}"),
        }
    }

    pub fn install(
        layout: &Layout,
        exe: &Path,
        prepared: &Prepared,
        no_start: bool,
    ) -> anyhow::Result<()> {
        let manager = manager(true)?;
        let virtual_account = format!("NT SERVICE\\{WINDOWS_SERVICE_NAME}");
        let (service, account) = match open_existing(&manager)? {
            Some(service) => {
                // Reinstall/upgrade: point the registration at
                // this binary + config, keep everything else.
                service
                    .change_config(&service_info(
                        exe,
                        &prepared.config_path,
                        Some(OsString::from(&virtual_account)),
                    ))
                    .map_err(|e| win_error("cannot update the existing service", e))?;
                (service, Some(virtual_account.clone()))
            }
            None => {
                match manager.create_service(
                    &service_info(
                        exe,
                        &prepared.config_path,
                        Some(OsString::from(&virtual_account)),
                    ),
                    ACCESS,
                ) {
                    Ok(service) => (service, Some(virtual_account.clone())),
                    Err(first) => {
                        // Virtual service accounts exist on every
                        // supported Windows, but if creation is
                        // refused, fall back to LocalSystem rather
                        // than failing the install outright.
                        println!(
                            "warning: creating the service as {virtual_account} \
                             failed ({}); falling back to LocalSystem",
                            win_error("create service", first)
                        );
                        let service = manager
                            .create_service(&service_info(exe, &prepared.config_path, None), ACCESS)
                            .map_err(|e| win_error("cannot create the service", e))?;
                        (service, None)
                    }
                }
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
        // exists, so ACLs are granted after creation: modify on
        // data/log dirs, read on the config file.
        if let Some(account) = &account {
            for dir in writable_dirs(layout, &prepared.settings) {
                grant_acl(account, &dir, "(OI)(CI)M", true);
            }
            grant_acl(account, &layout.config_dir, "(OI)(CI)RX", false);
            grant_acl(account, &prepared.config_path, "R", false);
        }

        let tls = prepared.settings.tls || prepared.settings.tls_cert.is_some();
        let ports = firewall_ports(prepared.settings.port, prepared.settings.http_port, tls);
        firewall(&[], false); // clear any stale rules first
        firewall(&ports, true);

        if no_start {
            print_summary(layout, prepared, "installed (not started)");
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
        println!(
            "  account:  {}",
            account.as_deref().unwrap_or("LocalSystem (fallback)")
        );
        println!(
            "  firewall: inbound TCP {} + UDP 5353 (mDNS), private/domain \
             profiles, rules \"{FIREWALL_RULE}\" / \"{FIREWALL_RULE_MDNS}\"",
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
        let service =
            open_existing(&manager)?.ok_or_else(|| not_installed_error(layout, "start"))?;
        start_service(&service)?;
        println!("started {WINDOWS_SERVICE_NAME} ({})", layout.manager);
        Ok(())
    }

    pub fn stop(layout: &Layout) -> anyhow::Result<()> {
        let manager = manager(false)?;
        let service =
            open_existing(&manager)?.ok_or_else(|| not_installed_error(layout, "stop"))?;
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
        // Capture the registered config before deleting anything.
        let report = status(layout)?;
        let config_path = report.config_path.clone();
        let settings = load_settings_if_present(&config_path);
        match open_existing(&manager)? {
            Some(service) => {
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
        firewall(&[], false);
        println!("removed firewall rules \"{FIREWALL_RULE}\" / \"{FIREWALL_RULE_MDNS}\"");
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
            "ReadWritePaths=\"/var/lib/poker-clock\"",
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
            "<string>/Users/host/Library/Logs/Poker Clock/poker-clock.stdout.log</string>",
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

        let add = firewall_add_args(&[3000, 3001]);
        assert_eq!(add.len(), 2);
        let tcp = add[0].join(" ");
        assert!(tcp.contains("name=Poker Clock"), "{tcp}");
        assert!(tcp.contains("protocol=TCP"), "{tcp}");
        assert!(tcp.contains("localport=3000,3001"), "{tcp}");
        assert!(tcp.contains("profile=private,domain"), "{tcp}");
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
}
