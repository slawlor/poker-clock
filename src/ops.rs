//! Ops subcommands: `config init|check|path`, `backup`, `restore`,
//! `healthcheck`, plus `run`-mode helpers (QR code, browser open).

use crate::config::{self, Loaded};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

// ---- config ---------------------------------------------------------------

pub fn config_path(explicit: Option<PathBuf>, no_config: bool) -> anyhow::Result<()> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let source = config::resolve_source(
        explicit,
        no_config,
        config::current_os(),
        &|key| std::env::var(key).ok(),
        &cwd,
    )
    .map_err(anyhow::Error::msg)?;
    match source.path() {
        Some(path) => println!("{}", path.display()),
        None => println!("none — using flags/env/defaults"),
    }
    Ok(())
}

pub fn config_check(loaded: &Loaded) -> anyhow::Result<()> {
    match loaded.source.path() {
        Some(path) => println!("config: {}", path.display()),
        None => println!("config: none — using flags/env/defaults"),
    }
    for warning in &loaded.warnings {
        println!("warning: {warning}");
    }
    if loaded.settings.credit {
        println!("note: host credit module is enabled");
    }
    if loaded.errors.is_empty() {
        println!("ok");
        Ok(())
    } else {
        for error in &loaded.errors {
            eprintln!("error: {error}");
        }
        anyhow::bail!("{} config error(s)", loaded.errors.len())
    }
}

pub fn config_init(path: Option<PathBuf>, service: bool, force: bool) -> anyhow::Result<()> {
    let os = config::current_os();
    let env = |key: &str| std::env::var(key).ok();
    let (config_dir, state_dir) = if service {
        (
            config::service_config_dir(os, &env),
            config::service_state_dir(os, &env),
        )
    } else {
        (
            config::user_config_dir(os, &env),
            config::user_state_dir(os, &env),
        )
    };
    let target = match path {
        Some(p) => p,
        None => config_dir
            .ok_or_else(|| anyhow::anyhow!("cannot determine the config directory on this OS"))?
            .join("config.toml"),
    };
    if target.exists() && !force {
        anyhow::bail!(
            "{} already exists; pass --force to overwrite",
            target.display()
        );
    }
    let state_dir = state_dir
        .ok_or_else(|| anyhow::anyhow!("cannot determine the state directory on this OS"))?;
    std::fs::create_dir_all(&state_dir)?;
    if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let database_path = state_dir.join("poker-clock.db");
    std::fs::write(&target, config::example_config(&database_path))?;
    println!("wrote {}", target.display());
    println!("database will live at {}", database_path.display());
    Ok(())
}

// ---- backup / restore ------------------------------------------------------
//
// A backup is a directory bundle:
//   poker-clock.db          consistent SQLite copy (VACUUM INTO)
//   poker-clock.db.secret   admin-PIN server secret, if present
//   tls/                    generated cert/key, if present next to the DB
//   MANIFEST.txt            what/when, for humans

fn timestamp() -> String {
    // Seconds since epoch keeps this dependency-free; the manifest
    // also records it. Sortable and unambiguous.
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    secs.to_string()
}

pub fn backup(database_path: &str, target: Option<PathBuf>) -> anyhow::Result<()> {
    let source = Path::new(database_path);
    if !source.is_file() {
        anyhow::bail!("database not found: {database_path}");
    }
    let bundle =
        target.unwrap_or_else(|| PathBuf::from(format!("poker-clock-backup-{}", timestamp())));
    if bundle.exists() {
        anyhow::bail!("{} already exists", bundle.display());
    }
    std::fs::create_dir_all(&bundle)?;
    let dest_db = bundle.join("poker-clock.db");
    // VACUUM INTO takes a consistent snapshot even while a server is
    // running in WAL mode; the destination must not pre-exist.
    let conn =
        rusqlite::Connection::open_with_flags(source, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let dest_str = dest_db.to_string_lossy().replace('\'', "''");
    conn.execute_batch(&format!("VACUUM INTO '{dest_str}'"))?;
    drop(conn);
    crate::db::tighten_permissions(&dest_db.to_string_lossy());

    let secret = PathBuf::from(format!("{database_path}.secret"));
    if secret.is_file() {
        let dest = bundle.join("poker-clock.db.secret");
        std::fs::copy(&secret, &dest)?;
        crate::db::tighten_permissions(&dest.to_string_lossy());
    }
    let tls_dir = source
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.join("tls"))
        .unwrap_or_else(|| PathBuf::from("tls"));
    if tls_dir.is_dir() {
        let dest = bundle.join("tls");
        std::fs::create_dir_all(&dest)?;
        for entry in std::fs::read_dir(&tls_dir)? {
            let entry = entry?;
            if entry.file_type()?.is_file() {
                let to = dest.join(entry.file_name());
                std::fs::copy(entry.path(), &to)?;
                crate::db::tighten_permissions(&to.to_string_lossy());
            }
        }
    }
    std::fs::write(
        bundle.join("MANIFEST.txt"),
        format!(
            "poker-clock backup\ncreated (unix seconds): {}\nsource database: {}\n",
            timestamp(),
            database_path
        ),
    )?;
    println!("backup written to {}", bundle.display());
    Ok(())
}

fn validate_database(path: &Path) -> anyhow::Result<()> {
    let conn =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| {
                anyhow::anyhow!("{} is not a readable SQLite database: {e}", path.display())
            })?;
    let integrity: String = conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(|e| anyhow::anyhow!("integrity check failed on {}: {e}", path.display()))?;
    if integrity != "ok" {
        anyhow::bail!("integrity check failed on {}: {integrity}", path.display());
    }
    let tables: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type='table' AND name IN ('players','tournaments')",
        [],
        |row| row.get(0),
    )?;
    if tables < 2 {
        anyhow::bail!(
            "{} does not look like a poker-clock database (missing core tables)",
            path.display()
        );
    }
    Ok(())
}

pub fn restore(bundle: &Path, database_path: &str, force: bool) -> anyhow::Result<()> {
    let bundle_db = bundle.join("poker-clock.db");
    if !bundle_db.is_file() {
        anyhow::bail!(
            "{} is not a backup bundle (no poker-clock.db inside)",
            bundle.display()
        );
    }
    validate_database(&bundle_db)?;
    let target = Path::new(database_path);
    if target.exists() && !force {
        anyhow::bail!("{database_path} already exists; pass --force to overwrite it");
    }
    // Refuse while a server holds the instance lock.
    let _lock = crate::acquire_instance_lock(database_path).map_err(|_| {
        anyhow::anyhow!("a poker-clock instance is using {database_path}; stop it before restoring")
    })?;
    if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    // Copy to a temp file in the same directory, then rename over.
    let tmp = PathBuf::from(format!("{database_path}.restore-tmp"));
    std::fs::copy(&bundle_db, &tmp)?;
    crate::db::tighten_permissions(&tmp.to_string_lossy());
    std::fs::rename(&tmp, target)?;
    for suffix in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{database_path}{suffix}"));
    }
    crate::db::tighten_permissions(database_path);

    let bundle_secret = bundle.join("poker-clock.db.secret");
    if bundle_secret.is_file() {
        let dest = PathBuf::from(format!("{database_path}.secret"));
        std::fs::copy(&bundle_secret, &dest)?;
        crate::db::tighten_permissions(&dest.to_string_lossy());
    }
    let bundle_tls = bundle.join("tls");
    if bundle_tls.is_dir() {
        let dest = target
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.join("tls"))
            .unwrap_or_else(|| PathBuf::from("tls"));
        std::fs::create_dir_all(&dest)?;
        for entry in std::fs::read_dir(&bundle_tls)? {
            let entry = entry?;
            if entry.file_type()?.is_file() {
                let to = dest.join(entry.file_name());
                std::fs::copy(entry.path(), &to)?;
                crate::db::tighten_permissions(&to.to_string_lossy());
            }
        }
    }
    println!("restored {} from {}", database_path, bundle.display());
    Ok(())
}

// ---- healthcheck -----------------------------------------------------------

/// GET the health URL over plain HTTP. Returns Ok(true) on HTTP 200.
/// HTTPS URLs are refused with a clear message: the self-signed LAN
/// cert can't be verified by a bare healthcheck anyway — point it at
/// the plain-HTTP listener or /health over HTTP.
pub fn healthcheck(url: &str) -> anyhow::Result<bool> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| anyhow::anyhow!("healthcheck URL must start with http:// (got {url})"))?;
    let (host_port, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/health"),
    };
    let mut stream = std::net::TcpStream::connect(host_port)
        .map_err(|e| anyhow::anyhow!("cannot connect to {host_port}: {e}"))?;
    stream.set_read_timeout(Some(std::time::Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(std::time::Duration::from_secs(2)))?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\n\r\n"
    )?;
    let mut response = String::new();
    let mut buf = [0u8; 1024];
    let n = stream.read(&mut buf)?;
    response.push_str(&String::from_utf8_lossy(&buf[..n]));
    Ok(response.starts_with("HTTP/1.1 200") || response.starts_with("HTTP/1.0 200"))
}

// ---- run-mode helpers ------------------------------------------------------

pub fn print_qr(url: &str) {
    match qrcode::QrCode::new(url) {
        Ok(code) => {
            let rendered = code
                .render::<qrcode::render::unicode::Dense1x2>()
                .quiet_zone(true)
                .build();
            println!("{rendered}");
            println!("  scan to open {url}");
        }
        Err(err) => eprintln!("warning: could not render QR code: {err}"),
    }
}

pub fn open_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").arg(url).spawn();
    #[cfg(windows)]
    let result = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn();
    #[cfg(not(any(target_os = "macos", windows)))]
    let result = std::process::Command::new("xdg-open").arg(url).spawn();
    if let Err(err) = result {
        eprintln!("warning: could not open browser ({err}); open {url} yourself");
    }
}
