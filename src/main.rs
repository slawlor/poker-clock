//! Poker tournament clock: single binary, SQLite, web UI + WebSocket clock.

mod api;
mod auth;
#[cfg(test)]
mod bindings;
mod cash;
mod cast;
mod config;
mod credit;
mod db;
mod help;
mod limits;
mod logging;
mod mdns;
mod modules;
mod money;
mod ops;
mod pages;
mod service;
mod settle;
mod state;
mod structure;
mod tls;
mod updates;

use axum::routing::{delete, get, patch, post, put};
use axum::Router;
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use config::{Loaded, LogFormat, LogLevel, Overrides, Settings};
use state::AppState;
use std::net::IpAddr;
use std::path::PathBuf;

/// Poker tournament clock. With no subcommand this serves exactly as
/// it always has (`poker-clock --port 8080`); `run` is the one-time
/// game-night mode, `config`/`backup`/`restore`/`healthcheck` are
/// ops helpers. Settings come from flags > env > TOML config file >
/// defaults (see `poker-clock config path`).
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(flatten)]
    serve: ServeArgs,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Persistent server (the default; same as no subcommand).
    Serve(ServeArgs),
    /// One-time foreground game night: persistent per-user database,
    /// port fallback if busy, QR code + browser open, TLS off unless
    /// configured or flagged.
    Run(RunArgs),
    /// Inspect or create the TOML config file.
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
    /// Consistent backup bundle (database + secret + TLS dir).
    Backup(BackupArgs),
    /// Restore a backup bundle (refuses while a server holds the DB).
    Restore(RestoreArgs),
    /// Check a running instance's /health endpoint (exit 0 = healthy).
    Healthcheck(HealthcheckArgs),
    /// Install/manage the OS service (systemd / launchd /
    /// Windows Service) that runs `serve` at boot or login.
    Service {
        #[command(subcommand)]
        action: ServiceAction,
    },
    /// Print version and exit.
    Version,
    /// Generate the man page / shell completions from the CLI
    /// definition (used by the Linux/macOS packaging; hidden
    /// because it is a build-time helper, not a user command).
    #[command(hide = true)]
    Generate {
        #[command(subcommand)]
        action: GenerateAction,
    },
}

#[derive(Subcommand)]
enum GenerateAction {
    /// Write the poker-clock(1) man page (roff) to stdout.
    Man,
    /// Write shell completions for the given shell to stdout.
    Completions {
        /// bash, elvish, fish, powershell or zsh.
        shell: clap_complete::Shell,
    },
}

#[derive(Subcommand)]
enum ConfigAction {
    /// Write a commented example config (refuses to overwrite
    /// without --force).
    Init {
        /// Where to write (default: the per-user config location;
        /// with --service, the system/service location).
        #[arg(long)]
        path: Option<PathBuf>,
        /// Use the system/service config + state locations.
        #[arg(long)]
        service: bool,
        #[arg(long)]
        force: bool,
    },
    /// Parse and validate the config that would be loaded,
    /// including flag/env overrides (same layer `serve` uses).
    Check {
        #[command(flatten)]
        serve: Box<ServeArgs>,
    },
    /// Print which config file would be loaded.
    Path {
        #[arg(long, env = "POKER_CLOCK_CONFIG")]
        config: Option<PathBuf>,
        #[arg(long)]
        no_config: bool,
    },
}

#[derive(Subcommand)]
enum ServiceAction {
    /// Register the service (creating the platform config/data
    /// directories if needed; an existing config is never
    /// overwritten), enable it at boot/login, and start it.
    /// Re-running upgrades the registration in place.
    Install {
        #[command(flatten)]
        scope: ScopeArgs,
        /// Config file the service should use (default: the
        /// platform service location; created if absent).
        #[arg(long, env = "POKER_CLOCK_CONFIG")]
        config: Option<PathBuf>,
        /// Register and enable, but do not start now.
        #[arg(long)]
        no_start: bool,
    },
    /// Stop and deregister the service. Config, data and logs
    /// are kept unless --purge is given.
    Uninstall {
        #[command(flatten)]
        scope: ScopeArgs,
        /// Also delete the config file, database and logs.
        #[arg(long)]
        purge: bool,
    },
    /// Start the installed service.
    Start {
        #[command(flatten)]
        scope: ScopeArgs,
    },
    /// Stop the installed service (it stays installed and will
    /// start again at boot/login).
    Stop {
        #[command(flatten)]
        scope: ScopeArgs,
    },
    /// Show installed/running state and config/data/log
    /// locations. Exit codes: 0 running, 3 installed but not
    /// running, 4 not installed.
    Status {
        #[command(flatten)]
        scope: ScopeArgs,
    },
}

/// Which registration to manage. Default: per-user on
/// Linux/macOS (systemd user unit / LaunchAgent, no admin
/// rights, starts at login); system-wide on Windows (the only
/// kind) and with --system elsewhere (systemd system unit /
/// LaunchDaemon, starts at boot, needs sudo/Administrator).
#[derive(clap::Args, Clone)]
struct ScopeArgs {
    /// System-wide service (needs sudo / Administrator).
    #[arg(long, conflicts_with = "user")]
    system: bool,
    /// Per-user service (the default on Linux/macOS).
    #[arg(long)]
    user: bool,
}

#[derive(clap::Args, Clone)]
struct RunArgs {
    #[command(flatten)]
    serve: ServeArgs,
    /// Do not print the terminal QR code.
    #[arg(long)]
    no_qr: bool,
    /// Do not open the admin page in the default browser.
    #[arg(long)]
    no_open: bool,
}

#[derive(clap::Args, Clone)]
struct BackupArgs {
    /// Backup bundle directory to create (default:
    /// ./poker-clock-backup-<timestamp>).
    path: Option<PathBuf>,
    #[command(flatten)]
    locate: LocateArgs,
}

#[derive(clap::Args, Clone)]
struct RestoreArgs {
    /// Backup bundle directory created by `backup`.
    path: PathBuf,
    /// Overwrite an existing database.
    #[arg(long)]
    force: bool,
    #[command(flatten)]
    locate: LocateArgs,
}

#[derive(clap::Args, Clone)]
struct HealthcheckArgs {
    /// Full health URL to check (default: derived from config/flags,
    /// http://127.0.0.1:<port>/health).
    #[arg(long)]
    url: Option<String>,
    #[command(flatten)]
    locate: LocateArgs,
}

/// Config/database location flags shared by the ops subcommands.
#[derive(clap::Args, Clone)]
struct LocateArgs {
    /// TOML config file to load (default: discovered; see
    /// `config path`).
    #[arg(long, env = "POKER_CLOCK_CONFIG")]
    config: Option<PathBuf>,
    /// Do not load any config file.
    #[arg(long)]
    no_config: bool,
    /// SQLite file (overrides config/env).
    #[arg(long, env = "DATABASE_PATH",
          value_parser = clap::builder::NonEmptyStringValueParser::new())]
    database_path: Option<String>,
    /// Port for healthcheck URL derivation.
    #[arg(short, long, env = "PORT")]
    port: Option<u16>,
}

#[derive(clap::Args, Clone)]
struct ServeArgs {
    /// TOML config file to load (default: discovered — ./poker-clock.toml,
    /// then the per-user, then the system config location).
    #[arg(long, env = "POKER_CLOCK_CONFIG")]
    config: Option<PathBuf>,

    /// Do not load any config file; flags/env/defaults only.
    #[arg(long, conflicts_with = "config")]
    no_config: bool,

    /// Network interface to listen on.
    #[arg(long, env = "BIND_ADDRESS")]
    bind: Option<IpAddr>,

    /// HTTP and WebSocket port.
    #[arg(short, long, env = "PORT")]
    port: Option<u16>,

    /// SQLite file. The containing directory must be writable.
    #[arg(long, env = "DATABASE_PATH",
          value_parser = clap::builder::NonEmptyStringValueParser::new())]
    database_path: Option<String>,

    /// Use in-memory SQLite and discard all data on exit.
    #[arg(long, conflicts_with = "database_path")]
    ephemeral: bool,

    /// Require a PIN to access the admin pages and modify data.
    #[arg(long, env = "ADMIN_PIN", hide_env_values = true)]
    admin_pin: Option<String>,

    /// Serve HTTPS instead of HTTP. Without --tls-cert/--tls-key a
    /// self-signed certificate is generated on first run and reused.
    /// Needed for the PWA install prompt on a LAN (secure context).
    #[arg(long, env = "TLS", num_args = 0..=1, default_missing_value = "true",
          value_parser = clap::builder::BoolishValueParser::new())]
    tls: Option<bool>,

    /// Do not serve HTTPS (overrides config/env).
    #[arg(long = "no-tls")]
    no_tls: bool,

    /// TLS certificate PEM file (bring your own, e.g. mkcert).
    /// Implies --tls; requires --tls-key (either may come from config).
    #[arg(long, env = "TLS_CERT")]
    tls_cert: Option<PathBuf>,

    /// TLS private key PEM file. Implies --tls; requires --tls-cert.
    #[arg(long, env = "TLS_KEY")]
    tls_key: Option<PathBuf>,

    /// Directory holding the generated self-signed cert.pem/key.pem.
    /// Defaults to a `tls` directory next to the database file.
    #[arg(long, env = "TLS_DIR")]
    tls_dir: Option<PathBuf>,

    /// Regenerate the self-signed certificate (devices must re-trust).
    #[arg(long)]
    tls_regenerate: bool,

    /// With --tls, also serve plain HTTP on this port. TV displays
    /// (Chromecast / Fire Stick browsers) can't click through
    /// self-signed warnings with a remote, so they use HTTP while
    /// phones use HTTPS. The HTTP listener is public/read-only
    /// (clock, dashboard, standings) unless --http-admin is given.
    /// 0 disables the HTTP listener.
    #[arg(long, env = "HTTP_PORT")]
    http_port: Option<u16>,

    /// Also allow admin pages, login and mutations on the plain-HTTP
    /// listener. Off by default with --tls: the admin PIN and session
    /// cookie would cross the LAN in cleartext, and a sniffed session
    /// is valid on the HTTPS side too. Only enable on a network you
    /// fully trust. (Without --tls, HTTP is the only listener and
    /// admin works there as before.)
    #[arg(long, env = "HTTP_ADMIN", num_args = 0..=1,
          default_missing_value = "true",
          value_parser = clap::builder::BoolishValueParser::new())]
    http_admin: Option<bool>,

    /// Do not allow admin on the plain-HTTP listener (overrides config).
    #[arg(long = "no-http-admin")]
    no_http_admin: bool,

    /// mDNS/Bonjour host name to advertise on the LAN, so devices
    /// can use e.g. https://pokerclock.local:3000 instead of a LAN
    /// IP. Best effort: if multicast is blocked, startup continues
    /// and the IP URLs still work. A single label; ".local" is
    /// added for you.
    #[arg(long, env = "MDNS_NAME", value_parser = mdns::parse_name)]
    mdns_name: Option<String>,

    /// Advertise an mDNS/Bonjour name (the default; overrides config).
    #[arg(long, env = "MDNS_ENABLED", num_args = 0..=1,
          default_missing_value = "true",
          value_parser = clap::builder::BoolishValueParser::new())]
    mdns: Option<bool>,

    /// Do not advertise an mDNS/Bonjour name (overrides config/env;
    /// the NO_MDNS env var also disables it).
    #[arg(long = "no-mdns", num_args = 0..=1,
          default_missing_value = "true",
          value_parser = clap::builder::BoolishValueParser::new())]
    no_mdns: Option<bool>,

    /// Enable the tournaments module: clock, profiles/templates,
    /// structure planner, seating (the default). Disable it for a
    /// cash-only deployment: tournament pages and routes return
    /// 404, the UI hides them, exports omit tournament data, and
    /// seasons/casting turn off with it. Existing data is kept.
    /// Env: TOURNAMENTS_ENABLED (empty means unset; a flag
    /// overrides it without parsing it).
    #[arg(long, num_args = 0..=1,
          default_missing_value = "true",
          value_parser = clap::builder::BoolishValueParser::new())]
    tournaments: Option<bool>,

    /// Disable the tournaments module (overrides config/env).
    #[arg(long = "no-tournaments")]
    no_tournaments: bool,

    /// Enable the cash-game module: cash sessions with seats,
    /// waitlist, buy-ins, top-ups and cash-outs (the default).
    /// When off, cash routes return 404, the admin UI hides cash
    /// entirely, and exports omit cash data (existing cash tables
    /// and data are left untouched, so re-enabling restores them).
    /// Env: CASH_ENABLED (empty means unset; a flag overrides
    /// it without parsing it).
    #[arg(long, num_args = 0..=1,
          default_missing_value = "true",
          value_parser = clap::builder::BoolishValueParser::new())]
    cash: Option<bool>,

    /// Disable the cash-game module (overrides config/env).
    #[arg(long = "no-cash")]
    no_cash: bool,

    /// Enable the optional host credit ledger module (player bank:
    /// deposits, borrowing, repayments, statements). Off by
    /// default; most deployments never need it. When off, credit
    /// routes return 404, the admin UI hides credit entirely, and
    /// exports omit credit data (existing credit tables and data
    /// are left untouched, so re-enabling restores them).
    /// Env: CREDIT_ENABLED (empty means unset; a flag overrides
    /// it without parsing it).
    #[arg(long, num_args = 0..=1,
          default_missing_value = "true",
          value_parser = clap::builder::BoolishValueParser::new())]
    credit: Option<bool>,

    /// Disable the host credit ledger module (overrides config/env).
    #[arg(long = "no-credit")]
    no_credit: bool,

    /// Enable the seasons module: points formulas and standings
    /// (the default). Needs the tournaments module; with
    /// tournaments off, seasons are off too. When off, season
    /// pages and routes return 404 and exports omit seasons.
    /// Env: SEASONS_ENABLED (empty means unset; a flag overrides
    /// it without parsing it).
    #[arg(long, num_args = 0..=1,
          default_missing_value = "true",
          value_parser = clap::builder::BoolishValueParser::new())]
    seasons: Option<bool>,

    /// Disable the seasons module (overrides config/env).
    #[arg(long = "no-seasons")]
    no_seasons: bool,

    /// Enable the casting module: send the clock to a TV (the
    /// default). Needs the tournaments module; with tournaments
    /// off, casting is off too. Env: CASTING_ENABLED (empty
    /// means unset; a flag overrides it without parsing it).
    #[arg(long, num_args = 0..=1,
          default_missing_value = "true",
          value_parser = clap::builder::BoolishValueParser::new())]
    casting: Option<bool>,

    /// Disable the casting module (overrides config/env).
    #[arg(long = "no-casting")]
    no_casting: bool,

    /// Log level: error, warn, info, debug or trace. Logs go to
    /// stderr (plus the log file, if set); CLI output stays stdout.
    #[arg(long, env = "LOG_LEVEL", value_parser = LogLevel::parse)]
    log_level: Option<LogLevel>,

    /// RUST_LOG-style filter directives (e.g.
    /// "poker_clock=debug,mdns_sd=warn"); overrides --log-level
    /// and [logging] level/filter.
    #[arg(long, env = "RUST_LOG")]
    log_filter: Option<String>,

    /// Log format: text or json.
    #[arg(long, env = "LOG_FORMAT", value_parser = LogFormat::parse)]
    log_format: Option<LogFormat>,

    /// Also append log lines to this file (parent directories are
    /// created; rotates at 10 MiB keeping 3 backups).
    #[arg(long, env = "LOG_FILE")]
    log_file: Option<PathBuf>,

    /// Check GitHub Releases once a day for a newer version and
    /// show a banner in Admin (the default). One unauthenticated
    /// HTTPS GET; nothing is downloaded automatically.
    #[arg(long = "update-check", env = "UPDATE_CHECK", num_args = 0..=1,
          default_missing_value = "true",
          value_parser = clap::builder::BoolishValueParser::new())]
    update_check: Option<bool>,

    /// Never check for updates (fully offline host).
    #[arg(long = "no-update-check")]
    no_update_check: bool,

    /// Internal: run under the Windows Service Control Manager.
    /// Set by `service install` in the service registration;
    /// not for console use.
    #[arg(long, hide = true)]
    windows_service: bool,
}

impl ServeArgs {
    fn overrides(&self) -> anyhow::Result<Overrides> {
        Ok(Overrides {
            bind: self.bind,
            port: self.port,
            database_path: self.database_path.clone(),
            admin_pin: self.admin_pin.clone(),
            tls: if self.no_tls { Some(false) } else { self.tls },
            tls_cert: self.tls_cert.clone(),
            tls_key: self.tls_key.clone(),
            tls_dir: self.tls_dir.clone(),
            http_port: self.http_port,
            http_admin: if self.no_http_admin {
                Some(false)
            } else {
                self.http_admin
            },
            mdns_enabled: if let Some(no_mdns) = self.no_mdns {
                Some(!no_mdns)
            } else if self.mdns.is_some() {
                self.mdns
            } else {
                // NO_MDNS env, read here rather than env-folded by
                // clap (see the field). Invalid values are rejected
                // in load() before this is consulted for serving.
                std::env::var("NO_MDNS")
                    .ok()
                    .and_then(|v| parse_boolish(&v))
                    .map(|no_mdns| !no_mdns)
            },
            mdns_name: self.mdns_name.clone(),
            // Module env vars are read manually here, not folded
            // by clap: clap parses the env value before the
            // --no-* escape hatch can override it, so an empty or
            // typo'd CASH_ENABLED in a templated unit defeated
            // --no-cash. Now a flag (either spelling) wins without
            // the env value being parsed at all, an empty value
            // means unset, and an unparsable value with no flag
            // is a loud startup error (see module_override).
            modules: modules::ModuleOverrides {
                tournaments: module_override(
                    self.tournaments,
                    self.no_tournaments,
                    "TOURNAMENTS_ENABLED",
                    "--tournaments",
                    "--no-tournaments",
                )?,
                cash: module_override(
                    self.cash,
                    self.no_cash,
                    "CASH_ENABLED",
                    "--cash",
                    "--no-cash",
                )?,
                credit: module_override(
                    self.credit,
                    self.no_credit,
                    "CREDIT_ENABLED",
                    "--credit",
                    "--no-credit",
                )?,
                seasons: module_override(
                    self.seasons,
                    self.no_seasons,
                    "SEASONS_ENABLED",
                    "--seasons",
                    "--no-seasons",
                )?,
                casting: module_override(
                    self.casting,
                    self.no_casting,
                    "CASTING_ENABLED",
                    "--casting",
                    "--no-casting",
                )?,
            },
            log_level: self.log_level,
            log_file: self.log_file.clone(),
            log_format: self.log_format,
            // An empty RUST_LOG (common in templated service
            // units) means "unset", not "silence everything".
            log_filter: self
                .log_filter
                .clone()
                .filter(|filter| !filter.trim().is_empty()),
            update_check: if self.no_update_check {
                Some(false)
            } else {
                self.update_check
            },
        })
    }

    fn load(&self) -> anyhow::Result<Loaded> {
        if self.no_mdns.is_none() && self.mdns.is_none() {
            if let Ok(value) = std::env::var("NO_MDNS") {
                if !value.trim().is_empty() && parse_boolish(&value).is_none() {
                    anyhow::bail!(
                        "NO_MDNS={value:?} is not a boolean (use true/false, yes/no, on/off or 1/0)"
                    );
                }
            }
        }
        load_settings(self.config.clone(), self.no_config, &self.overrides()?)
    }
}

/// Resolve one module switch from flag / --no-* flag / env.
/// Precedence: --no-* wins over the positive flag (documented),
/// either flag wins over the environment *without parsing it*
/// (the escape hatch must rescue an empty or typo'd env value),
/// an empty/whitespace env value means unset (templated service
/// units), and an unparsable env value with no flag to override
/// it is an error naming the variable and both flags.
fn module_override(
    flag: Option<bool>,
    no_flag: bool,
    env_key: &str,
    flag_name: &str,
    no_flag_name: &str,
) -> anyhow::Result<Option<bool>> {
    resolve_module_override(
        flag,
        no_flag,
        std::env::var(env_key).ok().as_deref(),
        env_key,
        flag_name,
        no_flag_name,
    )
}

/// Pure core of `module_override` (env value injected for tests).
fn resolve_module_override(
    flag: Option<bool>,
    no_flag: bool,
    env_value: Option<&str>,
    env_key: &str,
    flag_name: &str,
    no_flag_name: &str,
) -> anyhow::Result<Option<bool>> {
    if no_flag {
        return Ok(Some(false));
    }
    if flag.is_some() {
        return Ok(flag);
    }
    match env_value {
        None => Ok(None),
        Some(value) if value.trim().is_empty() => Ok(None),
        Some(value) => parse_boolish(value).map(Some).ok_or_else(|| {
            anyhow::anyhow!(
                "{}={:?} is not a boolean (use true/false, yes/no, on/off or 1/0); fix or unset it, or pass {} / {} to override it",
                env_key, value, flag_name, no_flag_name
            )
        }),
    }
}

/// Boolean spellings accepted for env vars clap does not fold
/// (NO_MDNS and the module switches), matching clap's
/// BoolishValueParser.
fn on_off(enabled: bool) -> &'static str {
    if enabled {
        "on"
    } else {
        "off"
    }
}

fn parse_boolish(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" | "y" | "t" => Some(true),
        "false" | "no" | "off" | "0" | "n" | "f" => Some(false),
        _ => None,
    }
}

fn env_lookup(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

fn load_settings(
    explicit: Option<PathBuf>,
    no_config: bool,
    overrides: &Overrides,
) -> anyhow::Result<Loaded> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let source =
        config::resolve_source(explicit, no_config, config::current_os(), &env_lookup, &cwd)
            .map_err(anyhow::Error::msg)?;
    config::load(source, overrides).map_err(anyhow::Error::msg)
}

fn locate_settings(locate: &LocateArgs) -> anyhow::Result<Loaded> {
    let overrides = Overrides {
        database_path: locate.database_path.clone(),
        port: locate.port,
        ..Default::default()
    };
    let loaded = load_settings(locate.config.clone(), locate.no_config, &overrides)?;
    // Surface warnings (notably the cwd-config trust warning: it
    // decides which database backup/restore will touch). Semantic
    // config errors do not block ops commands — a rescue backup
    // must work even with a broken PIN/port setting; `config
    // check` and `serve` are where those fail.
    for warning in &loaded.warnings {
        eprintln!("warning: {warning}");
    }
    Ok(loaded)
}

fn print_config_banner(loaded: &Loaded) {
    match loaded.source.path() {
        Some(path) => {
            if loaded.overridden > 0 {
                tracing::info!(
                    "config: {} ({} key{} overridden by env/flags)",
                    path.display(),
                    loaded.overridden,
                    if loaded.overridden == 1 { "" } else { "s" }
                );
            } else {
                tracing::info!("config: {}", path.display());
            }
        }
        None => tracing::info!("config: none (flags/env/defaults)"),
    }
}

/// Take the advisory single-instance lock next to the database file.
pub(crate) fn acquire_instance_lock(database_path: &str) -> anyhow::Result<std::fs::File> {
    // Canonical spelling, so a symlinked alias of the database
    // derives the same lock file as the real path.
    let canonical = ops::canonical_database_path(database_path);
    acquire_lock_file(
        &format!("{canonical}.lock"),
        &format!("another poker-clock instance is already using {canonical}"),
    )
}

/// Advisory lock on `lock_path`, held for the life of the returned
/// file and released by the OS on exit (including kill -9).
fn acquire_lock_file(lock_path: &str, held_message: &str) -> anyhow::Result<std::fs::File> {
    if let Some(parent) = std::path::Path::new(lock_path)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent).map_err(|e| {
            anyhow::anyhow!(
                "cannot create the directory {} for the single-instance lock: {e}",
                parent.display()
            )
        })?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(lock_path)
        .map_err(|e| {
            anyhow::anyhow!(
                "cannot open the single-instance lock file {lock_path}: {e} \
                 (is the database directory writable by this user? if the \
                 service is installed, it runs as its own account — use \
                 `poker-clock service status` instead of a second copy)"
            )
        })?;
    file.try_lock().map_err(|_| {
        anyhow::anyhow!(
            "{held_message} \
             (lock file {lock_path}); if the service is installed it is probably running — check `poker-clock service status`, stop it with `poker-clock service stop`, or just use the running instance's URL"
        )
    })?;
    Ok(file)
}

/// Serialize TLS setup between ephemeral instances sharing a TLS
/// directory. Parallel throwaway instances are supported, but two
/// of them generating/repairing the self-signed pair at the same
/// moment can interleave cert/key writes and leave one with a
/// mismatched pair. The lock is held only for setup, then released
/// so both can serve; it does not stop an explicit
/// --tls-regenerate against a running ephemeral instance.
fn acquire_tls_setup_lock(tls_dir: &std::path::Path) -> anyhow::Result<std::fs::File> {
    std::fs::create_dir_all(tls_dir)?;
    let lock_path = tls_dir.join(".poker-clock-setup.lock");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(_) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(err) => {
                anyhow::bail!(
                    "another poker-clock instance is setting up TLS in {} ({err}); \
                     try again shortly",
                    tls_dir.display()
                );
            }
        }
    }
}

/// Per-route handler budget for `request_guard`. Cast start/stop
/// get a raised budget: a legitimate start (connect + status +
/// stop-wait + a 30s DashCast launch, plus stopping the previous
/// device) can exceed the default 60s, and the user should get
/// the real result instead of a 408 for a cast that succeeded.
/// (State correctness does not depend on this — cast operations
/// record their result from the blocking task — it only keeps
/// the response honest.) Discovery stays on the default budget:
/// it is a 1.5s browse.
fn request_budget(path: &str) -> std::time::Duration {
    match path {
        "/api/data/import" | "/api/data/bootstrap" => std::time::Duration::from_secs(300),
        "/api/data/export" => std::time::Duration::from_secs(120),
        "/api/cast/start" | "/api/cast/stop" => std::time::Duration::from_secs(150),
        _ => std::time::Duration::from_secs(60),
    }
}

/// Bound in-flight requests and handler time. Without this, slow or
/// numerous clients could queue unboundedly behind the global DB
/// mutex and starve the clock engine. Excess load gets a fast 503;
/// handlers exceeding their budget get 408. (Partial-header
/// slow-loris is bounded by hyper/axum-server defaults, not here;
/// WebSocket sockets themselves are capped in pages.rs — the permit
/// is only held for the upgrade request.)
async fn request_guard(
    axum::extract::State(state): axum::extract::State<AppState>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let Ok(_permit) = state.request_semaphore.clone().try_acquire_owned() else {
        return (
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            axum::Json(serde_json::json!({"error": "server busy; try again shortly"})),
        )
            .into_response();
    };
    let budget = request_budget(request.uri().path());
    match tokio::time::timeout(budget, next.run(request)).await {
        Ok(response) => response,
        Err(_) => (
            axum::http::StatusCode::REQUEST_TIMEOUT,
            axum::Json(serde_json::json!({"error": "request timed out"})),
        )
            .into_response(),
    }
}

/// Names the self-signed certificate must cover for mDNS: the
/// advertised `name.local`, unless mDNS is disabled.
fn mdns_cert_names(name: &str, disabled: bool) -> Vec<String> {
    if disabled {
        Vec::new()
    } else {
        vec![format!("{name}.local")]
    }
}

/// Best-effort mDNS registration. Never blocks startup: disabled,
/// loopback-only and multicast failures all just mean no friendly
/// name this run (the IP URLs still work).
fn register_mdns(
    name: &str,
    disabled: bool,
    bind: IpAddr,
    services: &[mdns::AdvertisedService],
) -> Option<mdns::Advertiser> {
    if disabled {
        return None;
    }
    if bind.is_loopback() {
        tracing::info!(
            "  mDNS: skipped (bound to loopback; {name}.local would not reach this server)"
        );
        return None;
    }
    match mdns::start(name, bind, services) {
        Ok(advertiser) => Some(advertiser),
        Err(err) => {
            tracing::warn!(
                "mDNS registration failed ({err}); \
                 use the IP URLs above (--no-mdns silences this)"
            );
            None
        }
    }
}

/// Ctrl-C everywhere, SIGTERM on Unix (systemd/launchd/Docker
/// stop), plus an explicit request from the Windows SCM control
/// handler (see service::request_shutdown).
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
        _ = service::wait_shutdown() => {}
    }
}

fn main() -> std::process::ExitCode {
    match run_cli() {
        Ok(code) => std::process::ExitCode::from(code),
        Err(err) => {
            eprintln!("error: {err:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// Parse the command line, rejecting serve flags placed *before* a
/// subcommand (`poker-clock --admin-pin 9999 serve`). The flattened
/// top-level `ServeArgs` exists so the bare invocation keeps working
/// (`poker-clock --port 8080`); with a subcommand present those
/// top-level values would otherwise be silently discarded, and an
/// operator who believed they had set a PIN, TLS or a database path
/// would be running an unauthenticated server on the defaults.
/// Rejecting (rather than merging) is deliberate: for non-serve
/// subcommands most serve flags are meaningless, and for `serve`/
/// `run` a flag given twice with different values has no obvious
/// winner. Values from the environment are exempt — `ADMIN_PIN=x
/// poker-clock serve` must keep working, and the subcommand's own
/// args read the same environment.
fn parse_cli() -> Cli {
    parse_cli_from(std::env::args_os()).unwrap_or_else(|err| err.exit())
}

fn parse_cli_from<I, T>(args: I) -> Result<Cli, clap::Error>
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let mut cmd = Cli::command();
    let matches = cmd.clone().try_get_matches_from(args)?;
    if let Some((subcommand, _)) = matches.subcommand() {
        let misplaced: Vec<String> = cmd
            .get_arguments()
            .filter(|arg| !matches!(arg.get_id().as_str(), "help" | "version"))
            .filter(|arg| {
                matches.value_source(arg.get_id().as_str())
                    == Some(clap::parser::ValueSource::CommandLine)
            })
            .map(|arg| {
                format!(
                    "--{}",
                    arg.get_long().unwrap_or_else(|| arg.get_id().as_str())
                )
            })
            .collect();
        if !misplaced.is_empty() {
            return Err(cmd.error(
                clap::error::ErrorKind::ArgumentConflict,
                format!(
                    "flags before the '{subcommand}' subcommand would be ignored: {}. \
                     Move them after the subcommand (for example \
                     `poker-clock {subcommand} {}`), or drop the subcommand to \
                     serve with them",
                    misplaced.join(", "),
                    misplaced.join(" ")
                ),
            ));
        }
    }
    Cli::from_arg_matches(&matches)
}

/// Returns the process exit code (0 except `service status`,
/// which is scriptable: 0 running, 3 installed-not-running,
/// 4 not installed).
fn run_cli() -> anyhow::Result<u8> {
    let cli = parse_cli();
    match cli.command {
        None => serve_entry(cli.serve, None),
        Some(Command::Serve(args)) => serve_entry(args, None),
        Some(Command::Run(args)) => {
            let run = RunOpts {
                no_qr: args.no_qr,
                no_open: args.no_open,
            };
            serve_entry(args.serve, Some(run))
        }
        Some(Command::Config { action }) => match action {
            ConfigAction::Init {
                path,
                service,
                force,
            } => ops::config_init(path, service, force),
            ConfigAction::Check { serve } => {
                let loaded = serve.load()?;
                ops::config_check(&loaded)
            }
            ConfigAction::Path { config, no_config } => ops::config_path(config, no_config),
        }
        .map(|()| 0),
        Some(Command::Backup(args)) => {
            let loaded = locate_settings(&args.locate)?;
            ops::backup(&loaded.settings.database_path, args.path).map(|()| 0)
        }
        Some(Command::Restore(args)) => {
            let loaded = locate_settings(&args.locate)?;
            ops::restore(&args.path, &loaded.settings.database_path, args.force).map(|()| 0)
        }
        Some(Command::Healthcheck(args)) => {
            let url = match args.url {
                Some(url) => url,
                None => {
                    let loaded = locate_settings(&args.locate)?;
                    format!("http://127.0.0.1:{}/health", loaded.settings.port)
                }
            };
            if ops::healthcheck(&url)? {
                println!("ok");
                Ok(0)
            } else {
                anyhow::bail!("unhealthy: {url} did not return HTTP 200")
            }
        }
        Some(Command::Service { action }) => match action {
            ServiceAction::Install {
                scope,
                config,
                no_start,
            } => service::install(scope.system, scope.user, config, no_start).map(|()| 0),
            ServiceAction::Uninstall { scope, purge } => {
                service::uninstall(scope.system, scope.user, purge).map(|()| 0)
            }
            ServiceAction::Start { scope } => service::start(scope.system, scope.user).map(|()| 0),
            ServiceAction::Stop { scope } => service::stop(scope.system, scope.user).map(|()| 0),
            ServiceAction::Status { scope } => service::status(scope.system, scope.user),
        },
        Some(Command::Version) => {
            println!("poker-clock {}", env!("CARGO_PKG_VERSION"));
            Ok(0)
        }
        Some(Command::Generate { action }) => {
            use std::io::Write;
            let mut cmd = Cli::command();
            let stdout = std::io::stdout();
            let mut out = stdout.lock();
            match action {
                GenerateAction::Man => {
                    clap_mangen::Man::new(cmd).render(&mut out)?;
                }
                GenerateAction::Completions { shell } => {
                    let name = cmd.get_name().to_string();
                    clap_complete::generate(shell, &mut cmd, name, &mut out);
                }
            }
            out.flush()?;
            Ok(0)
        }
    }
}

/// Serve entry point: console (Ctrl-C/SIGTERM) normally, or under
/// the Windows Service Control Manager when the registration
/// passed `--windows-service`. The SCM path must own the thread
/// that builds the tokio runtime, so the runtime is created here
/// rather than by `#[tokio::main]`.
fn serve_entry(args: ServeArgs, run: Option<RunOpts>) -> anyhow::Result<u8> {
    if args.windows_service {
        #[cfg(windows)]
        {
            service::run_as_windows_service(Box::new(move || serve_blocking(args, run)))?;
            return Ok(0);
        }
        #[cfg(not(windows))]
        anyhow::bail!(
            "--windows-service is only valid on Windows, when launched by the \
             Service Control Manager; use `poker-clock serve` in a console"
        );
    }
    serve_blocking(args, run).map(|()| 0)
}

fn serve_blocking(args: ServeArgs, run: Option<RunOpts>) -> anyhow::Result<()> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(serve(args, run))
}
struct RunOpts {
    no_qr: bool,
    no_open: bool,
}

/// Bind the main listener. `run` mode falls back to the next free
/// port (unless --port pinned it); `serve` fails fast as before.
fn bind_main(
    settings: &Settings,
    run: &Option<RunOpts>,
    port_explicit: bool,
) -> anyhow::Result<std::net::TcpListener> {
    if run.is_some() && !port_explicit {
        let mut last_err = None;
        for offset in 0..20u16 {
            let Some(port) = settings.port.checked_add(offset) else {
                break;
            };
            match std::net::TcpListener::bind((settings.bind, port)) {
                Ok(listener) => {
                    if offset > 0 {
                        tracing::info!("port {} was busy; using {port}", settings.port);
                    }
                    return Ok(listener);
                }
                Err(err) => last_err = Some(err),
            }
        }
        anyhow::bail!(
            "no free port in {}..={}: {}",
            settings.port,
            settings.port.saturating_add(19),
            last_err.map(|e| e.to_string()).unwrap_or_default()
        );
    }
    Ok(std::net::TcpListener::bind((settings.bind, settings.port))?)
}

/// Game-night banner extras: LAN URLs, QR code, browser open.
fn run_banner(run: &Option<RunOpts>, scheme: &str, port: u16) {
    let Some(run) = run else { return };
    let lan = tls::lan_ips();
    for ip in &lan {
        println!("  dashboard:      {scheme}://{ip}:{port}/");
        println!("  admin:          {scheme}://{ip}:{port}/admin");
    }
    let host = lan
        .first()
        .map(|ip| ip.to_string())
        .unwrap_or_else(|| "localhost".into());
    let admin_url = format!("{scheme}://{host}:{port}/admin");
    if !run.no_qr {
        ops::print_qr(&admin_url);
    }
    if !run.no_open {
        let url = format!("{scheme}://localhost:{port}/admin");
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            ops::open_browser(&url);
        });
    }
    println!("press Ctrl-C to stop");
}

async fn serve(args: ServeArgs, run: Option<RunOpts>) -> anyhow::Result<()> {
    let ephemeral = args.ephemeral;
    let tls_regenerate = args.tls_regenerate;
    let mut loaded = args.load()?;
    if !loaded.errors.is_empty() {
        // A service (Windows especially) may have no console:
        // if a log file is configured, put the errors there too.
        if loaded.settings.log_file.is_some() {
            let _ = logging::init(&loaded.settings);
            for error in &loaded.errors {
                tracing::error!("config error: {error}");
            }
        }
        for error in &loaded.errors {
            eprintln!("error: {error}");
        }
        anyhow::bail!(
            "{} config error(s); run `poker-clock config check`",
            loaded.errors.len()
        );
    }
    // `run` defaults: persistent per-user database (never ephemeral
    // by default — that would silently eat results).
    if run.is_some() && !ephemeral && !loaded.database_explicit {
        if let Some(state_dir) = config::user_state_dir(config::current_os(), &env_lookup) {
            std::fs::create_dir_all(&state_dir)?;
            loaded.settings.database_path = state_dir
                .join("poker-clock.db")
                .to_string_lossy()
                .into_owned();
        }
    }
    if !ephemeral {
        // One canonical spelling for the DB file and everything
        // derived from it (lock, secret, WAL, TLS dir), so
        // symlinked aliases cannot split them.
        loaded.settings.database_path =
            ops::canonical_database_path(&loaded.settings.database_path);
    }
    let settings = loaded.settings.clone();
    // The cwd-config trust warning must survive log filtering
    // (RUST_LOG= etc.) and show even if the instance lock below
    // refuses startup: stderr, unconditionally, before logging is
    // initialized (which happens after the lock, so a refused
    // second instance creates no log file). All warnings are
    // also logged via tracing once logging is up.
    if loaded.source.is_cwd_discovered() {
        for warning in &loaded.warnings {
            if warning.starts_with("WARNING:") {
                eprintln!("warning: {warning}");
            }
        }
    }
    let db_path_owned;
    let db_path = if ephemeral {
        ":memory:"
    } else {
        db_path_owned = settings.database_path.clone();
        &db_path_owned
    };
    let tls_enabled = settings.tls || settings.tls_cert.is_some();
    let tls_dir = settings.tls_dir.clone().unwrap_or_else(|| {
        if ephemeral {
            PathBuf::from("./poker-clock-tls")
        } else {
            PathBuf::from(&settings.database_path)
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .map(|parent| parent.join("tls"))
                .unwrap_or_else(|| PathBuf::from("./tls"))
        }
    });

    // Single-instance guard, taken before anything mutates disk —
    // TLS setup (a second instance with --tls-regenerate used to
    // overwrite the running server's cert/key and only then fail
    // this lock), log-file creation, database migrations and secret
    // creation. Two processes on one DB file would run two clock
    // engines with only per-process mutexes between them.
    // Ephemeral mode has no database file to guard and parallel
    // throwaway instances are a supported pattern, so it takes no
    // instance lock; TLS setup itself is serialized separately
    // below.
    let _instance_lock = if ephemeral {
        None
    } else {
        Some(acquire_instance_lock(&settings.database_path)?)
    };

    logging::init(&settings)?;
    // The listening line stays plain stdout (first-line contract
    // scripts parse); everything else logs to stderr via tracing.
    for warning in &loaded.warnings {
        tracing::warn!("{warning}");
    }
    let _tls_setup_lock = if ephemeral && tls_enabled {
        Some(acquire_tls_setup_lock(&tls_dir)?)
    } else {
        None
    };
    let tls_setup = if tls_enabled {
        Some(
            tls::setup(
                &tls_dir,
                settings.tls_cert.clone(),
                settings.tls_key.clone(),
                tls_regenerate,
                settings.bind,
                &mdns_cert_names(&settings.mdns_name, !settings.mdns_enabled),
            )
            .await?,
        )
    } else {
        None
    };
    // Setup done: parallel ephemeral instances may now serve.
    drop(_tls_setup_lock);
    let conn = db::open_with_modules(db_path, settings.modules)?;

    // Admin sessions (tower-sessions) in the same SQLite file, so
    // logins survive restarts. Ephemeral mode gets its own in-memory
    // store. Expired rows are swept hourly.
    let session_conn = if ephemeral {
        tower_sessions_rusqlite_store::tokio_rusqlite::Connection::open_in_memory().await?
    } else {
        tower_sessions_rusqlite_store::tokio_rusqlite::Connection::open(&settings.database_path)
            .await?
    };
    // Same busy_timeout as the main connection: a session write
    // colliding with an import/clock write must wait, not fail.
    session_conn
        .call_raw(|conn| conn.execute_batch("PRAGMA busy_timeout = 5000;"))
        .await??;
    let session_store = tower_sessions_rusqlite_store::RusqliteStore::new(session_conn);
    session_store.migrate().await?;
    if !ephemeral {
        // The session store may have (re)created WAL/SHM sidecars.
        db::tighten_permissions(&settings.database_path);
    }

    // PIN epoch + verifier (see auth.rs): the verifier is HMACed
    // under a secret kept outside the database, and a PIN change
    // rotates the epoch and deletes stored sessions — which is why
    // this loads after the session store has migrated.
    let secret = auth::server_secret(db_path)?;
    let admin_auth = auth::AdminAuth::load(
        &conn,
        // Empty PINs are a config error (see config::validate);
        // never silently downgrade them to "no PIN".
        settings.admin_pin.clone(),
        &secret,
    )?;
    let app_state = AppState::builder()
        .db(conn)
        .maybe_db_path(if ephemeral {
            None
        } else {
            Some(settings.database_path.clone())
        })
        .auth(std::sync::Arc::new(admin_auth))
        .maybe_tls(tls_setup.as_ref().map(|setup| setup.info.clone()))
        .modules(settings.modules)
        .update_check(settings.update_check)
        .build();
    {
        let store = session_store.clone();
        tokio::spawn(async move {
            use tower_sessions::ExpiredDeletion;
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(3600));
            loop {
                tick.tick().await;
                let _ = store.delete_expired().await;
            }
        });
    }

    tokio::spawn(state::run_engine(app_state.clone()));

    // Public routes: clock/dashboard/standings and read-only API.
    let public = Router::new()
        .route("/", get(pages::index))
        .route("/promotions", get(pages::promotions))
        .route("/api/promotions/board", get(api::promotions::board))
        .route("/rotation/{id}", get(pages::rotation))
        .route("/api/nights/{id}/rotation", get(api::nights::display))
        .route("/tv", get(pages::tv))
        .route("/api/qr.svg", get(api::cast::qr_svg))
        .route("/clock/{id}", get(pages::clock))
        .route("/seat/{id}", get(pages::seat))
        .route("/tournaments/{id}/structure", get(pages::structure_sheet))
        .route("/profiles/{id}/structure", get(pages::structure_sheet))
        .route("/players/{id}", get(pages::player))
        .route("/seasons/{id}", get(pages::season))
        .route("/static/app.css", get(pages::app_css))
        .route("/static/app.js", get(pages::app_js))
        .route("/static/structure.js", get(pages::structure_js))
        // Built-in help: the docs/ manual, embedded and searchable.
        // Public on purpose (see src/help.rs).
        .route("/help", get(help::help_home))
        .route("/help/search", get(help::help_search_page))
        .route("/help/screenshots/{name}", get(help::help_screenshot))
        .route("/help/{chapter}", get(help::help_chapter))
        .route("/static/help.js", get(help::help_js))
        .route("/api/help/search", get(help::help_search_api))
        // PWA (installable web app; the server still runs on the LAN host)
        .route("/manifest.webmanifest", get(pages::manifest))
        .route("/sw.js", get(pages::service_worker))
        .route("/offline.html", get(pages::offline))
        .route("/static/icons/icon-192.png", get(pages::icon_192))
        .route("/static/icons/icon-512.png", get(pages::icon_512))
        .route(
            "/static/icons/icon-maskable-512.png",
            get(pages::icon_maskable_512),
        )
        .route(
            "/static/icons/apple-touch-icon.png",
            get(pages::apple_touch_icon),
        )
        .route("/health", get(pages::health))
        .route("/api/tls", get(tls::status))
        .route("/api/features", get(api::features))
        .route("/cert.pem", get(tls::download_cert))
        .route("/favicon.ico", get(api::branding::favicon))
        // WebSocket clock feed
        .route("/ws/tournaments/{id}", get(pages::tournament_ws))
        // Read-only JSON API
        .route("/api/dashboard", get(api::dashboard))
        .route("/api/players", get(api::list_players))
        .route("/api/players/{id}", get(api::get_player))
        .route("/api/players/{id}/stats", get(api::player_stats))
        .route("/api/profiles", get(api::list_profiles))
        .route("/api/profiles/{id}", get(api::get_profile))
        .route("/api/seasons", get(api::list_seasons))
        .route("/api/seasons/{id}/standings", get(api::get_standings))
        .route(
            "/api/seasons/{id}/standings.csv",
            get(api::season_standings_csv),
        )
        .route("/api/tournaments", get(api::list_tournaments))
        .route("/api/tournaments/{id}", get(api::get_tournament))
        .route("/api/tournaments/{id}/state", get(api::get_state))
        .route("/api/tournaments/{id}/seats", get(api::get_seats))
        .route(
            "/api/tournaments/{id}/results.csv",
            get(api::tournament_results_csv),
        )
        .route("/api/tournaments/{id}/deal", get(api::get_deal))
        .route("/api/branding", get(api::branding::branding_status))
        .route("/api/branding/logo", get(api::branding::serve_logo))
        // Custom event sounds: clock screens are public, so serving
        // is too; listing/uploading/deleting is admin-only below.
        .route("/api/sounds/{id}", get(api::sounds::serve))
        // Module guard: a disabled module's public pages/routes
        // (clock, standings, read-only API) are plain 404s too.
        .route_layer(axum::middleware::from_fn_with_state(
            app_state.clone(),
            api::require_modules_enabled,
        ));

    // Login/logout: public routes, but the POSTs are CSRF-guarded
    // like every other mutation.
    let auth_routes = Router::new()
        .route("/admin/login", get(pages::login).post(auth::login))
        .route("/admin/logout", post(auth::logout))
        .route_layer(axum::middleware::from_fn(auth::csrf_guard))
        // Login/logout are admin surface: blocked on the
        // public-only HTTP listener by construction (see auth.rs).
        .route_layer(axum::middleware::from_fn(auth::block_on_http_public_only));

    // Admin pages: redirect to /admin/login without a session.
    let admin_pages = Router::new()
        .merge(
            utoipa_swagger_ui::SwaggerUi::new("/admin/api").config(
                utoipa_swagger_ui::Config::new(["/api/openapi.json"])
                    .validator_url("")
                    .filter(true)
                    .doc_expansion("none")
                    .query_config_enabled(false),
            ),
        )
        .merge(
            utoipa_swagger_ui::SwaggerUi::new("/admin/bootstrap").config(
                utoipa_swagger_ui::Config::new(["/api/data/bootstrap/openapi.json"])
                    .validator_url("")
                    .query_config_enabled(false),
            ),
        )
        .route("/admin", get(pages::admin_home))
        .route("/admin/data", get(pages::admin_data))
        .route("/admin/promotions", get(pages::admin_promotions))
        .route("/admin/nights", get(pages::admin_nights))
        .route("/admin/players", get(pages::admin_players))
        .route("/admin/profiles", get(pages::admin_profiles))
        .route("/admin/profiles/new", get(pages::admin_profile_edit))
        .route("/admin/profiles/{id}", get(pages::admin_profile_edit))
        .route("/admin/seasons", get(pages::admin_seasons))
        .route("/admin/sounds", get(pages::admin_sounds))
        .route("/admin/credit", get(pages::admin_credit))
        .route("/admin/event-credit", get(pages::admin_event_credit))
        .route("/admin/cash/drawer", get(pages::drawer))
        .route("/admin/cash", get(pages::admin_cash))
        .route("/admin/tournaments", get(pages::admin_tournaments))
        .route("/admin/tournaments/{id}", get(pages::admin_control))
        .route_layer(axum::middleware::from_fn_with_state(
            app_state.clone(),
            auth::require_admin_page,
        ))
        // Module guard runs before auth: a disabled module's
        // admin page is a plain 404, signed in or not.
        .route_layer(axum::middleware::from_fn_with_state(
            app_state.clone(),
            api::require_modules_enabled,
        ))
        // Outermost: on the public-only HTTP listener every
        // admin page is the HTTPS-only 403, module state aside.
        .route_layer(axum::middleware::from_fn(auth::block_on_http_public_only));

    // Protected API: mutations, check-in desk, data transfer.
    // 401 JSON without a session.
    let admin_api = Router::new()
        .route(
            "/api/nights",
            get(api::nights::list).post(api::nights::save),
        )
        .route(
            "/api/promotions",
            get(api::promotions::book).post(api::promotions::change),
        )
        .route("/api/promotions/export", get(api::promotions::export))
        .route(
            "/api/promotions/restore",
            post(api::promotions::restore)
                .layer(axum::extract::DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route("/api/openapi.json", get(api::openapi::document))
        .route("/api/data/export", get(api::transfer::export))
        .route(
            "/api/data/bootstrap/openapi.json",
            get(api::bootstrap::openapi),
        )
        .route(
            "/api/data/bootstrap",
            post(api::bootstrap::import)
                .layer(axum::extract::DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route(
            "/api/data/import",
            post(api::transfer::import)
                .layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024)),
        )
        .route("/api/players", post(api::create_player))
        .route("/api/players/{id}/reactivate", post(api::reactivate_player))
        .route(
            "/api/players/{id}",
            put(api::update_player).delete(api::delete_player),
        )
        .route("/api/profiles", post(api::create_profile))
        .route(
            "/api/profiles/{id}",
            put(api::update_profile).delete(api::delete_profile),
        )
        .route("/api/profiles/{id}/duplicate", post(api::duplicate_profile))
        .route("/api/seasons", post(api::create_season))
        .route(
            "/api/seasons/{id}",
            put(api::update_season).delete(api::delete_season),
        )
        .route("/api/tournaments", post(api::create_tournament))
        .route("/api/tournaments/{id}", delete(api::delete_tournament))
        .route(
            "/api/tournaments/{id}/duplicate",
            post(api::duplicate_tournament),
        )
        .route(
            "/api/tournaments/{id}/desk",
            get(api::arrivals).post(api::desk_action),
        )
        .route("/api/tournaments/{id}/clock", post(api::clock_control))
        .route("/api/tournaments/{id}/register", post(api::register_player))
        .route(
            "/api/tournaments/{id}/entries",
            post(api::add_entry_endpoint),
        )
        .route("/api/tournaments/{id}/bust", post(api::bust_player))
        .route("/api/tournaments/{id}/undo_bust", post(api::undo_bust))
        .route(
            "/api/tournaments/{id}/undo_bust/{token}",
            post(api::undo_specific_bust),
        )
        .route("/api/tournaments/{id}/set_finish", post(api::set_finish))
        .route("/api/tournaments/{id}/finalize", post(api::finalize))
        .route(
            "/api/tournaments/{id}/chip_counts",
            post(api::set_chip_counts),
        )
        .route("/api/tournaments/{id}/deal/apply", post(api::apply_deal))
        .route("/api/structure/generate", post(api::generate_structure))
        .route("/api/structure/plan", post(api::plan_structure))
        .route(
            "/api/branding/logo",
            post(api::branding::upload_logo)
                .delete(api::branding::remove_logo)
                .layer(axum::extract::DefaultBodyLimit::max(
                    api::branding::MAX_LOGO_BYTES + 64 * 1024,
                )),
        )
        .route(
            "/api/sounds",
            get(api::sounds::list).post(api::sounds::upload).layer(
                axum::extract::DefaultBodyLimit::max(api::sounds::MAX_SOUND_BYTES + 64 * 1024),
            ),
        )
        .route("/api/sounds/{id}", delete(api::sounds::delete))
        .route("/api/update", get(updates::status))
        .route("/api/update/dismiss", post(updates::dismiss))
        .route("/api/event-credit", get(api::event_credit::overview))
        .route(
            "/api/event-credit/players/{id}",
            get(api::event_credit::player_detail),
        )
        .route(
            "/api/event-credit/adjustments",
            post(api::event_credit::create_adjustment),
        )
        .route("/api/credit", get(api::credit::overview))
        .route("/api/credit/settings", put(api::credit::update_settings))
        .route(
            "/api/credit/statements.txt",
            get(api::credit::statements_all),
        )
        .route("/api/credit/players/{id}", get(api::credit::player_detail))
        .route(
            "/api/credit/players/{id}/account",
            put(api::credit::update_account),
        )
        .route(
            "/api/credit/players/{id}/transactions",
            post(api::credit::create_transaction),
        )
        .route(
            "/api/credit/players/{id}/transactions/{txn}/void",
            post(api::credit::void_transaction),
        )
        .route(
            "/api/credit/players/{id}/post-interest",
            post(api::credit::post_interest),
        )
        .route(
            "/api/credit/players/{id}/statement.txt",
            get(api::credit::statement),
        )
        .route(
            "/api/credit/players/{id}/import-statement",
            post(api::credit::import_statement),
        )
        .route(
            "/api/tournaments/{id}/credit",
            get(api::credit::tournament_credit),
        )
        .route(
            "/api/cash/drawer",
            get(api::drawer::history).post(api::drawer::count),
        )
        .route(
            "/api/cash/sessions",
            get(api::cash::list_sessions).post(api::cash::create_session),
        )
        .route(
            "/api/cash/sessions/{id}",
            get(api::cash::get_session)
                .patch(api::cash::update_session)
                .delete(api::cash::delete_session),
        )
        .route("/api/cash/sessions/{id}/seats", post(api::cash::add_seat))
        .route(
            "/api/cash/sessions/{id}/seats/{seat}/admit",
            post(api::cash::admit_seat),
        )
        .route(
            "/api/cash/sessions/{id}/seats/{seat}",
            delete(api::cash::remove_seat),
        )
        .route(
            "/api/cash/sessions/{id}/entries",
            post(api::cash::create_entry),
        )
        .route(
            "/api/cash/sessions/{id}/entries/{entry}",
            patch(api::cash::update_entry),
        )
        .route(
            "/api/cash/sessions/{id}/entries/{entry}/void",
            post(api::cash::void_entry),
        )
        .route(
            "/api/cash/sessions/{id}/close",
            post(api::cash::close_session),
        )
        .route(
            "/api/cash/sessions/{id}/reopen",
            post(api::cash::reopen_session),
        )
        // Cash extras: per-player history summaries for the admin
        // roster, and session CSV exports. Under /api/cash/, so
        // the module guard 404s them with cash off; admin-only
        // like the rest of this router.
        .route("/api/cash/players/stats", get(api::cash::list_player_stats))
        .route(
            "/api/cash/sessions/{id}/entries.csv",
            get(api::cash::entries_csv),
        )
        .route(
            "/api/cash/sessions/{id}/summary.csv",
            get(api::cash::summary_csv),
        )
        // Settle-up: each source's endpoints live under its own
        // module prefix, so the module guard gates them per
        // source (cash settle needs cash, tournament settle needs
        // tournaments). Admin-only like the rest of this router.
        .route(
            "/api/cash/sessions/{id}/settle",
            get(api::settle::get_cash_settle),
        )
        .route(
            "/api/cash/sessions/{id}/settle/generate",
            post(api::settle::generate_cash_settle),
        )
        .route(
            "/api/cash/sessions/{id}/settle/transfers/{settlement}/paid",
            post(api::settle::mark_cash_paid),
        )
        .route(
            "/api/cash/sessions/{id}/settle/transfers/{settlement}/record-credit",
            post(api::settle::record_cash_credit),
        )
        .route(
            "/api/cash/sessions/{id}/settle.txt",
            get(api::settle::cash_recap),
        )
        .route(
            "/api/tournaments/{id}/payouts",
            get(api::payouts::get).put(api::payouts::update),
        )
        .route(
            "/api/tournaments/{id}/settle",
            get(api::settle::get_tournament_settle),
        )
        .route(
            "/api/tournaments/{id}/settle/generate",
            post(api::settle::generate_tournament_settle),
        )
        .route(
            "/api/tournaments/{id}/settle/transfers/{settlement}/paid",
            post(api::settle::mark_tournament_paid),
        )
        .route(
            "/api/tournaments/{id}/settle/transfers/{settlement}/record-credit",
            post(api::settle::record_tournament_credit),
        )
        .route(
            "/api/tournaments/{id}/settle.txt",
            get(api::settle::tournament_recap),
        )
        // Casting: device discovery + DashCast launch/stop. Under
        // /api/cast/, so the module guard 404s it unless casting
        // (and tournaments) are enabled.
        .route("/api/cast/devices", get(api::cast::list_devices))
        .route("/api/cast/start", post(api::cast::start))
        .route("/api/cast/stop", post(api::cast::stop))
        // Mixed nights: a cash session linked to a tournament.
        // Every route lives under /api/mixed/, which the module
        // guard 404s unless BOTH cash and tournaments are on.
        .route("/api/mixed/tournaments/{id}", get(api::mixed::get_overview))
        .route(
            "/api/mixed/tournaments/{id}/cash-sessions",
            post(api::mixed::open_linked_session),
        )
        .route(
            "/api/mixed/tournaments/{id}/link",
            post(api::mixed::link_session),
        )
        .route(
            "/api/mixed/tournaments/{id}/unlink",
            post(api::mixed::unlink_session),
        )
        .route(
            "/api/mixed/tournaments/{id}/cash-sessions/{session}/seat-busted",
            post(api::mixed::seat_busted),
        )
        .route(
            "/api/mixed/cash-sessions/{id}/combined",
            get(api::mixed::get_combined),
        )
        .route(
            "/api/mixed/cash-sessions/{id}/settle",
            get(api::settle::get_mixed_settle),
        )
        .route(
            "/api/mixed/cash-sessions/{id}/settle/generate",
            post(api::settle::generate_mixed_settle),
        )
        .route(
            "/api/mixed/cash-sessions/{id}/settle/transfers/{settlement}/paid",
            post(api::settle::mark_mixed_paid),
        )
        .route(
            "/api/mixed/cash-sessions/{id}/settle/transfers/{settlement}/record-credit",
            post(api::settle::record_mixed_credit),
        )
        .route(
            "/api/mixed/cash-sessions/{id}/settle.txt",
            get(api::settle::mixed_recap),
        )
        .route_layer(axum::middleware::from_fn_with_state(
            app_state.clone(),
            auth::require_admin,
        ))
        // CSRF: cross-origin mutations are refused before auth, so a
        // hostile page cannot ride the admin's cookie (see auth.rs).
        .route_layer(axum::middleware::from_fn(auth::csrf_guard))
        // Module guard runs before auth/CSRF: a disabled
        // module's API routes are plain 404s, signed in or not.
        .route_layer(axum::middleware::from_fn_with_state(
            app_state.clone(),
            api::require_modules_enabled,
        ))
        // Outermost: on the public-only HTTP listener every
        // admin API route — GETs included, present and future —
        // is the HTTPS-only 403 by construction, not by a path
        // denylist (see auth::block_on_http_public_only).
        .route_layer(axum::middleware::from_fn(auth::block_on_http_public_only));

    let app = public
        .merge(auth_routes)
        .merge(admin_pages)
        .merge(admin_api)
        .layer(axum::middleware::from_fn_with_state(
            app_state.clone(),
            request_guard,
        ))
        .with_state(app_state.clone());

    if let Some(setup) = tls_setup {
        let listener = bind_main(&settings, &run, loaded.port_explicit)?;
        let addr = listener.local_addr()?;
        let port = addr.port();
        // Casting origin: HTTPS until/unless the plain-HTTP TV
        // listener binds below (DashCast prefers HTTP; see cast.rs).
        app_state.cast.set_origin(cast::ServerOrigin {
            https: true,
            bind: settings.bind,
            port,
        });
        println!("poker-clock listening on https://{addr}  (db: {db_path})");
        print_config_banner(&loaded);
        tracing::info!(
            "  modules: tournaments={} cash={} credit={} seasons={} casting={}",
            on_off(settings.modules.tournaments),
            on_off(settings.modules.cash),
            on_off(settings.modules.credit),
            on_off(settings.modules.seasons_effective()),
            on_off(settings.modules.casting_effective())
        );
        for ip in tls::lan_ips() {
            tracing::info!("  phones (installable app): https://{ip}:{port}/");
            if settings.http_port != 0 {
                tracing::info!(
                    "  TV displays (plain HTTP): http://{ip}:{}/clock/<tournament-id>",
                    settings.http_port
                );
            }
        }
        tracing::info!("  clock display:  https://<this-machine>:{port}/clock/<tournament-id>");
        tracing::info!("  admin:          https://<this-machine>:{port}/admin");
        tracing::info!(
            "  certificate:    {} ({})",
            setup.cert_path.display(),
            if setup.info.generated {
                "self-signed"
            } else {
                "provided"
            }
        );
        tracing::info!("  SHA-256 fingerprint: {}", setup.info.fingerprint);
        if setup.info.generated {
            tracing::info!("  Devices warn until they trust it once: Admin -> HTTPS has");
            tracing::info!("  the certificate download and per-device instructions.");
        }
        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
        let mut http_bound_port = None;
        if settings.http_port != 0 {
            // Dual publish: plain HTTP for TV browsers that can't
            // handle self-signed warnings. No redirect — TVs must
            // reach HTTP directly. By default the HTTP side is
            // public/read-only: admin, login and mutations are
            // HTTPS-only so the PIN and session cookie never cross
            // the LAN in cleartext (--http-admin opts back in).
            match tokio::net::TcpListener::bind((settings.bind, settings.http_port)).await {
                Ok(http_listener) => {
                    let http_addr = http_listener.local_addr()?;
                    http_bound_port = Some(http_addr.port());
                    // The TV listener is what DashCast should load.
                    app_state.cast.set_origin(cast::ServerOrigin {
                        https: false,
                        bind: settings.bind,
                        port: http_addr.port(),
                    });
                    if settings.http_admin {
                        tracing::info!(
                            "  also serving plain HTTP on http://{http_addr} (TV displays + admin)"
                        );
                        tracing::warn!(
                            "--http-admin allows admin login over plain HTTP; \
                             the PIN and session cookie cross the network in cleartext \
                             and a sniffed session is valid on HTTPS too"
                        );
                    } else {
                        tracing::info!(
                            "  also serving plain HTTP on http://{http_addr} \
                             (TV displays, public/read-only; admin is HTTPS-only)"
                        );
                    }
                    // Guard outside the session layer so it can strip
                    // cookies before sessions are read. Disabled only
                    // by the explicit --http-admin opt-in.
                    let http_app = app
                        .clone()
                        .layer(auth::session_layer(session_store.clone(), false))
                        .layer(axum::middleware::from_fn_with_state(
                            (port, !settings.http_admin),
                            auth::http_public_only_guard,
                        ))
                        .into_make_service_with_connect_info::<std::net::SocketAddr>();
                    let mut http_shutdown = shutdown_rx.clone();
                    tokio::spawn(async move {
                        let served = axum::serve(http_listener, http_app)
                            .with_graceful_shutdown(async move {
                                let _ = http_shutdown.wait_for(|stop| *stop).await;
                            })
                            .await;
                        if let Err(err) = served {
                            tracing::warn!("HTTP listener stopped: {err}");
                        }
                    });
                }
                Err(err) => {
                    tracing::warn!(
                        "could not bind HTTP port {} ({err}); \
                         HTTPS only — TV displays unavailable",
                        settings.http_port
                    );
                }
            }
        }
        // mDNS: friendly name for both listeners (best effort).
        let mut services = vec![mdns::AdvertisedService { tls: true, port }];
        if let Some(http_port) = http_bound_port {
            services.push(mdns::AdvertisedService {
                tls: false,
                port: http_port,
            });
        }
        run_banner(&run, "https", port);
        let advertiser = register_mdns(
            &settings.mdns_name,
            !settings.mdns_enabled,
            settings.bind,
            &services,
        );
        if let Some(advertiser) = &advertiser {
            tracing::info!(
                "  phones (installable app): https://{}:{port}/",
                advertiser.hostname
            );
            if let Some(http_port) = http_bound_port {
                tracing::info!(
                    "  TV displays (plain HTTP): http://{}:{http_port}/clock/<tournament-id>",
                    advertiser.hostname
                );
            }
        }
        let https_app = app.layer(auth::session_layer(session_store, true));
        let handle = axum_server::Handle::new();
        {
            let handle = handle.clone();
            tokio::spawn(async move {
                shutdown_signal().await;
                let _ = shutdown_tx.send(true);
                handle.graceful_shutdown(Some(std::time::Duration::from_secs(10)));
            });
        }
        let acceptor =
            axum_server::tls_rustls::RustlsAcceptor::new(setup.config).acceptor(tls::RedirectHttp);
        let served = axum_server::from_tcp(listener)?
            .acceptor(acceptor)
            .handle(handle)
            .serve(https_app.into_make_service_with_connect_info::<std::net::SocketAddr>())
            .await;
        if let Some(advertiser) = advertiser {
            advertiser.shutdown();
        }
        served?;
    } else {
        let std_listener = bind_main(&settings, &run, loaded.port_explicit)?;
        std_listener.set_nonblocking(true)?;
        let listener = tokio::net::TcpListener::from_std(std_listener)?;
        let addr = listener.local_addr()?;
        let port = addr.port();
        app_state.cast.set_origin(cast::ServerOrigin {
            https: false,
            bind: settings.bind,
            port,
        });
        println!("poker-clock listening on http://{addr}  (db: {db_path})");
        print_config_banner(&loaded);
        tracing::info!(
            "  modules: tournaments={} cash={} credit={} seasons={} casting={}",
            on_off(settings.modules.tournaments),
            on_off(settings.modules.cash),
            on_off(settings.modules.credit),
            on_off(settings.modules.seasons_effective()),
            on_off(settings.modules.casting_effective())
        );
        tracing::info!("  clock display:  http://<this-machine>:{port}/clock/<tournament-id>");
        tracing::info!("  admin:          http://<this-machine>:{port}/admin");
        run_banner(&run, "http", port);
        let advertiser = register_mdns(
            &settings.mdns_name,
            !settings.mdns_enabled,
            settings.bind,
            &[mdns::AdvertisedService { tls: false, port }],
        );
        if let Some(advertiser) = &advertiser {
            tracing::info!(
                "  mDNS name:      http://{}:{port}/  (clock: /clock/<tournament-id>)",
                advertiser.hostname
            );
        }
        let http_app = app.layer(auth::session_layer(session_store, false));
        let served = axum::serve(
            listener,
            http_app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown_signal())
        .await;
        if let Some(advertiser) = advertiser {
            advertiser.shutdown();
        }
        served?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        parse_cli_from(std::iter::once("poker-clock").chain(args.iter().copied()))
    }

    #[test]
    fn cast_operations_outlive_the_default_request_budget() {
        // A legitimate cast start can exceed 60s (launch alone
        // may take 30s); the guard must not 408 it. Discovery is
        // a short browse and stays on the default budget.
        use std::time::Duration;
        assert_eq!(request_budget("/api/cast/start"), Duration::from_secs(150));
        assert_eq!(request_budget("/api/cast/stop"), Duration::from_secs(150));
        assert_eq!(request_budget("/api/cast/devices"), Duration::from_secs(60));
        assert_eq!(request_budget("/api/data/import"), Duration::from_secs(300));
        assert_eq!(request_budget("/api/clock"), Duration::from_secs(60));
    }

    #[test]
    fn flags_before_a_subcommand_are_rejected_not_discarded() {
        // Regression (H1): these used to parse cleanly and then serve
        // with no PIN, the default bind/port and the default database.
        for args in [
            &["--admin-pin", "9999", "--port", "31997", "serve"][..],
            &["--tls=true", "serve"],
            &["--database-path", "x.db", "run"],
            &["--admin-pin", "9999", "backup"],
            &["--port", "31997", "healthcheck"],
            &["--credit=true", "version"],
            &["--no-tournaments", "version"],
            &["--cash=false", "serve"],
        ] {
            let err = parse(args).err().expect("misplaced flags must error");
            assert_eq!(err.exit_code(), 2, "{args:?}");
            let text = err.to_string();
            assert!(text.contains("would be ignored"), "{args:?}: {text}");
        }
        // The error names the misplaced flags.
        let err = parse(&["--admin-pin", "9999", "--tls=true", "serve"])
            .err()
            .unwrap();
        let text = err.to_string();
        assert!(
            text.contains("--admin-pin") && text.contains("--tls"),
            "{text}"
        );
        assert!(text.contains("poker-clock serve"), "{text}");
    }

    #[test]
    fn bare_flags_and_flags_after_subcommand_still_parse() {
        // Bare invocation (back-compat) and the documented forms.
        let cli = parse(&["--admin-pin", "9999", "--port", "31997"]).unwrap();
        assert!(cli.command.is_none());
        assert_eq!(cli.serve.admin_pin.as_deref(), Some("9999"));
        assert_eq!(cli.serve.port, Some(31997));
        let cli = parse(&["serve", "--admin-pin", "9999", "--port", "31997"]).unwrap();
        match cli.command {
            Some(Command::Serve(args)) => {
                assert_eq!(args.admin_pin.as_deref(), Some("9999"));
                assert_eq!(args.port, Some(31997));
            }
            _ => panic!("expected serve subcommand"),
        }
        assert!(parse(&["run", "--port", "31997", "--no-qr"]).is_ok());
        assert!(parse(&["version"]).is_ok());
        assert!(parse(&[]).is_ok());
    }

    #[test]
    fn module_env_empty_is_unset_and_flags_rescue_invalid_env() {
        // Regression (Dec 21 audit M12): clap folded the module
        // env vars, so `CASH_ENABLED= poker-clock --no-cash`
        // failed parsing '' before the escape hatch could win.
        let resolve = |flag, no_flag, env| {
            resolve_module_override(flag, no_flag, env, "CASH_ENABLED", "--cash", "--no-cash")
        };
        // Empty/whitespace env means unset, flag or not.
        assert_eq!(resolve(None, false, Some("")).unwrap(), None);
        assert_eq!(resolve(None, false, Some("  ")).unwrap(), None);
        assert_eq!(resolve(None, true, Some("")).unwrap(), Some(false));
        // --no-* wins over an unparsable env value...
        assert_eq!(resolve(None, true, Some("banana")).unwrap(), Some(false));
        // ...and so does an explicit positive flag, either way.
        assert_eq!(
            resolve(Some(true), false, Some("banana")).unwrap(),
            Some(true)
        );
        assert_eq!(
            resolve(Some(false), false, Some("banana")).unwrap(),
            Some(false)
        );
        // Both spellings: --no-* wins, env never consulted.
        assert_eq!(
            resolve(Some(true), true, Some("banana")).unwrap(),
            Some(false)
        );
        // No flag: valid env parses, invalid env is a loud error
        // naming the variable and the overriding flags.
        assert_eq!(resolve(None, false, Some("yes")).unwrap(), Some(true));
        assert_eq!(resolve(None, false, Some("0")).unwrap(), Some(false));
        assert_eq!(resolve(None, false, None).unwrap(), None);
        let err = resolve(None, false, Some("banana")).unwrap_err();
        let text = err.to_string();
        assert!(
            text.contains("CASH_ENABLED") && text.contains("--no-cash"),
            "{text}"
        );
    }
}
