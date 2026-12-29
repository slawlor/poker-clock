//! Ops subcommands: `config init|check|path`, `backup`, `restore`,
//! `healthcheck`, plus `run`-mode helpers (QR code, browser open).

use crate::config::{self, Loaded};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

// ---- path helpers ----------------------------------------------------------

/// Resolve a database path to the one canonical spelling used for
/// the database file and everything derived from it (instance
/// lock, PIN secret, WAL/SHM sidecars, TLS dir). Without this, a
/// symlinked alias (`link.db -> game.db`) derived a different lock
/// file and a second server could run two clock engines on one
/// database; restore's lock check had the same hole.
///
/// Existing files canonicalize directly. For a not-yet-created
/// database the parent directory is canonicalized and the file
/// name appended; a dangling symlink is resolved lexically so the
/// target it points at is the file that gets created.
pub(crate) fn canonical_database_path(database_path: &str) -> String {
    if database_path == ":memory:" {
        return database_path.to_string();
    }
    canonical_path(Path::new(database_path), 0)
        .to_string_lossy()
        .into_owned()
}

fn canonical_path(path: &Path, depth: usize) -> PathBuf {
    if let Ok(resolved) = std::fs::canonicalize(path) {
        return resolved;
    }
    // Dangling symlink: follow it lexically (bounded, like the OS).
    if depth < 40 {
        if let Ok(meta) = std::fs::symlink_metadata(path) {
            if meta.file_type().is_symlink() {
                if let Ok(target) = std::fs::read_link(path) {
                    let joined = if target.is_absolute() {
                        target
                    } else {
                        path.parent()
                            .filter(|p| !p.as_os_str().is_empty())
                            .map(|parent| parent.join(&target))
                            .unwrap_or(target)
                    };
                    return canonical_path(&joined, depth + 1);
                }
            }
        }
    }
    // Not-yet-created file: canonical parent + file name.
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let parent = std::fs::canonicalize(parent).unwrap_or_else(|_| {
        if parent.is_absolute() {
            parent.to_path_buf()
        } else {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(parent)
        }
    });
    match path.file_name() {
        Some(name) => parent.join(name),
        None => parent,
    }
}

fn random_suffix() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!(
        "{}-{}-{}",
        std::process::id(),
        nanos,
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

/// Create a fresh temp file next to `dest` with `create_new` and a
/// random suffix. A pre-planted symlink at a predictable temp name
/// (the old `{db}.restore-tmp`) can therefore never redirect the
/// write onto its target: the temp is always a new regular file
/// we created, and the final rename replaces `dest` itself rather
/// than following any symlink there.
fn create_temp_sibling(dest: &Path, label: &str) -> anyhow::Result<(PathBuf, std::fs::File)> {
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stem = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "poker-clock".into());
    for _ in 0..16 {
        let candidate = parent.join(format!(".{stem}.{label}-{}", random_suffix()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&candidate) {
            Ok(file) => return Ok((candidate, file)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err.into()),
        }
    }
    anyhow::bail!("cannot create a temporary file next to {}", dest.display())
}

fn fsync_dir(dir: &Path) {
    // Best-effort durability for the rename itself; Windows has no
    // directory fsync equivalent through std.
    #[cfg(unix)]
    {
        if let Ok(file) = std::fs::File::open(dir) {
            let _ = file.sync_all();
        }
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Copy `source` into a fresh temp file next to `dest` and fsync
/// it, ready for [`commit_prepared`]. Nothing at `dest` is touched
/// yet, so restore can prepare the database, secret and TLS files
/// before swapping any of them in.
fn prepare_copy(source: &Path, dest: &Path) -> anyhow::Result<PathBuf> {
    let (tmp, mut file) = create_temp_sibling(dest, "restore-tmp")?;
    let result = (|| -> anyhow::Result<()> {
        let mut input = std::fs::File::open(source)?;
        std::io::copy(&mut input, &mut file)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    crate::db::tighten_permissions(&tmp.to_string_lossy());
    Ok(tmp)
}

/// Rename a prepared temp file over `dest` (replacing `dest`
/// itself, never following a symlink there) and fsync the parent.
fn commit_prepared(tmp: &Path, dest: &Path) -> anyhow::Result<()> {
    std::fs::rename(tmp, dest)?;
    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        fsync_dir(parent);
    }
    crate::db::tighten_permissions(&dest.to_string_lossy());
    Ok(())
}

fn cleanup_temps(temps: &[PathBuf]) {
    for tmp in temps {
        let _ = std::fs::remove_file(tmp);
    }
}

/// Write `contents` to `dest` atomically via a fresh temp file:
/// a symlink at `dest` is replaced, not followed/truncated
/// through. Owner-only on Unix (the config template invites
/// adding an admin PIN).
fn write_file_atomically(dest: &Path, contents: &str) -> anyhow::Result<()> {
    let (tmp, mut file) = create_temp_sibling(dest, "write-tmp")?;
    let result = (|| -> anyhow::Result<()> {
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    commit_prepared(&tmp, dest)
}

#[cfg(unix)]
fn set_dir_owner_only(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
fn set_dir_owner_only(_dir: &Path) {}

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
    // The effective settings after flag/env overrides — what
    // `serve` would actually run with (PIN value never printed).
    let settings = &loaded.settings;
    println!("bind: {}", settings.bind);
    println!("port: {}", settings.port);
    println!("database: {}", settings.database_path);
    println!(
        "admin_pin: {}",
        if settings.admin_pin.is_some() {
            "set"
        } else {
            "not set"
        }
    );
    println!(
        "tls: {}",
        if settings.tls || settings.tls_cert.is_some() {
            "on"
        } else {
            "off"
        }
    );
    println!(
        "modules: tournaments={} cash={} credit={} seasons={} casting={}",
        if settings.modules.tournaments {
            "on"
        } else {
            "off"
        },
        if settings.modules.cash { "on" } else { "off" },
        if settings.modules.credit { "on" } else { "off" },
        if settings.modules.seasons_effective() {
            "on"
        } else {
            "off"
        },
        if settings.modules.casting_effective() {
            "on"
        } else {
            "off"
        }
    );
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
    let custom_path = path.is_some();
    let target = match path {
        Some(p) => p,
        None => config_dir
            .ok_or_else(|| anyhow::anyhow!("cannot determine the config directory on this OS"))?
            .join("config.toml"),
    };
    // symlink_metadata: a dangling symlink at the target counts as
    // existing (and --force replaces the link, never its target).
    if std::fs::symlink_metadata(&target).is_ok() && !force {
        anyhow::bail!(
            "{} already exists; pass --force to overwrite",
            target.display()
        );
    }
    let state_dir = state_dir
        .ok_or_else(|| anyhow::anyhow!("cannot determine the state directory on this OS"))?;
    if !custom_path {
        std::fs::create_dir_all(&state_dir)?;
    }
    if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let database_path = state_dir.join("poker-clock.db");
    write_file_atomically(&target, &config::example_config(&database_path))?;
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
    if database_path == ":memory:" {
        anyhow::bail!("cannot back up an in-memory database; pass --database-path <file>");
    }
    let canonical = canonical_database_path(database_path);
    let source = Path::new(&canonical);
    if !source.is_file() {
        anyhow::bail!("database not found: {database_path}");
    }
    let bundle =
        target.unwrap_or_else(|| PathBuf::from(format!("poker-clock-backup-{}", timestamp())));
    if std::fs::symlink_metadata(&bundle).is_ok() {
        anyhow::bail!("{} already exists", bundle.display());
    }
    if let Some(parent) = bundle.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    // create_dir (not _all) so a racing symlink/dir at the bundle
    // path fails instead of being written into.
    std::fs::create_dir(&bundle)?;
    set_dir_owner_only(&bundle);
    let result = backup_into(source, &canonical, &bundle);
    if let Err(err) = result {
        // Never leave a partial bundle behind to block the retry.
        let _ = std::fs::remove_dir_all(&bundle);
        return Err(err);
    }
    println!("backup written to {}", bundle.display());
    Ok(())
}

fn backup_into(source: &Path, canonical: &str, bundle: &Path) -> anyhow::Result<()> {
    let dest_db = bundle.join("poker-clock.db");
    // VACUUM INTO takes a consistent snapshot even while a server is
    // running in WAL mode; the destination must not pre-exist.
    let conn =
        rusqlite::Connection::open_with_flags(source, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let dest_str = dest_db.to_string_lossy().replace('\'', "''");
    conn.execute_batch(&format!("VACUUM INTO '{dest_str}'"))?;
    drop(conn);
    crate::db::tighten_permissions(&dest_db.to_string_lossy());

    let mut included: Vec<String> = vec!["poker-clock.db".into()];
    let mut skipped: Vec<String> = Vec::new();

    let secret = PathBuf::from(format!("{canonical}.secret"));
    if secret.is_file() {
        let dest = bundle.join("poker-clock.db.secret");
        std::fs::copy(&secret, &dest)?;
        crate::db::tighten_permissions(&dest.to_string_lossy());
        included.push("poker-clock.db.secret".into());
    } else if std::fs::symlink_metadata(&secret).is_ok() {
        skipped.push(format!("{} (not a regular file)", secret.display()));
    }
    let tls_dir = source
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.join("tls"))
        .unwrap_or_else(|| PathBuf::from("tls"));
    if tls_dir.is_dir() {
        let dest = bundle.join("tls");
        std::fs::create_dir_all(&dest)?;
        set_dir_owner_only(&dest);
        for entry in std::fs::read_dir(&tls_dir)? {
            let entry = entry?;
            // fs::metadata follows symlinks (DirEntry::metadata
            // does not): a symlinked cert/key (common with
            // mkcert/Let's Encrypt layouts) is copied by content
            // instead of being silently omitted.
            match std::fs::metadata(entry.path()) {
                Ok(meta) if meta.is_file() => {
                    let to = dest.join(entry.file_name());
                    std::fs::copy(entry.path(), &to)?;
                    crate::db::tighten_permissions(&to.to_string_lossy());
                    included.push(format!("tls/{}", entry.file_name().to_string_lossy()));
                }
                _ => skipped.push(format!(
                    "tls/{} (not a regular file)",
                    entry.file_name().to_string_lossy()
                )),
            }
        }
    }
    for skip in &skipped {
        eprintln!("warning: backup skipped {skip}");
    }
    let manifest = bundle.join("MANIFEST.txt");
    std::fs::write(
        &manifest,
        format!(
            "poker-clock backup\ncreated (unix seconds): {}\nsource database: {}\n\
             included: {}\nskipped: {}\n\
             note: the database is a consistent VACUUM INTO snapshot; the PIN \
             secret and TLS files are copied immediately afterwards, so avoid \
             rotating the PIN or regenerating certificates during the backup \
             if an exact match matters.\n",
            timestamp(),
            canonical,
            included.join(", "),
            if skipped.is_empty() {
                "none".to_string()
            } else {
                skipped.join(", ")
            },
        ),
    )?;
    crate::db::tighten_permissions(&manifest.to_string_lossy());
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

/// (source path, file name) pairs for bundle TLS files.
type BundleTlsFiles = Vec<(PathBuf, String)>;

/// Regular files in a bundle TLS dir (symlinks followed by
/// content), plus names skipped as non-files.
fn bundle_tls_files(bundle_tls: &Path) -> anyhow::Result<(BundleTlsFiles, Vec<String>)> {
    let mut files = Vec::new();
    let mut skipped = Vec::new();
    if bundle_tls.is_dir() {
        for entry in std::fs::read_dir(bundle_tls)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            match std::fs::metadata(entry.path()) {
                Ok(meta) if meta.is_file() => files.push((entry.path(), name)),
                _ => skipped.push(name),
            }
        }
    }
    files.sort_by(|a, b| a.1.cmp(&b.1));
    Ok((files, skipped))
}

pub fn restore(bundle: &Path, database_path: &str, force: bool) -> anyhow::Result<()> {
    if database_path == ":memory:" {
        anyhow::bail!("cannot restore into an in-memory database; pass --database-path <file>");
    }
    let bundle_db = bundle.join("poker-clock.db");
    if !bundle_db.is_file() {
        anyhow::bail!(
            "{} is not a backup bundle (no poker-clock.db inside)",
            bundle.display()
        );
    }
    validate_database(&bundle_db)?;
    // Canonical spelling: restoring through a symlinked alias
    // restores the real database, and the lock/secret/WAL paths
    // all agree with a server started on either spelling.
    let canonical = canonical_database_path(database_path);
    let target = Path::new(&canonical);
    if target.exists() && !force {
        anyhow::bail!("{database_path} already exists; pass --force to overwrite it");
    }
    let bundle_secret = bundle.join("poker-clock.db.secret");
    let secret_dest = PathBuf::from(format!("{canonical}.secret"));
    // The dangerous mismatch is a bundle *without* a secret
    // restored over an existing one: the old secret would be
    // silently retained against the restored database. (A bundle
    // with a secret restored to a fresh path is the normal case;
    // its secret simply lands alongside.)
    let secret_mismatch = !bundle_secret.is_file()
        && (secret_dest.is_file() || std::fs::symlink_metadata(&secret_dest).is_ok());
    if secret_mismatch && !force {
        anyhow::bail!(
            "the backup contains no PIN secret but {} exists; restoring \
             would leave a mismatched secret (sessions/PIN verifier). \
             Pass --force to restore anyway (the old secret will be removed)",
            secret_dest.display(),
        );
    }
    let bundle_tls = bundle.join("tls");
    let (tls_files, tls_skipped) = bundle_tls_files(&bundle_tls)?;
    let has_cert = tls_files.iter().any(|(_, name)| name == "cert.pem");
    let has_key = tls_files.iter().any(|(_, name)| name == "key.pem");
    if has_cert != has_key {
        anyhow::bail!(
            "the backup TLS directory contains {} without {}; refusing to \
             restore a mismatched certificate/key pair",
            if has_cert { "cert.pem" } else { "key.pem" },
            if has_cert { "key.pem" } else { "cert.pem" },
        );
    }
    for skip in &tls_skipped {
        eprintln!("warning: restore skipped tls/{skip} (not a regular file)");
    }
    // Refuse while a server holds the instance lock.
    let _lock = crate::acquire_instance_lock(&canonical).map_err(|_| {
        anyhow::anyhow!("a poker-clock instance is using {database_path}; stop it before restoring")
    })?;
    if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let tls_dest_dir = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.join("tls"))
        .unwrap_or_else(|| PathBuf::from("tls"));

    // Prepare every replacement as a fresh temp file first; only
    // then swap them in. A planted symlink at any destination (or
    // at a predictable temp name) is replaced, never followed.
    let mut temps: Vec<PathBuf> = Vec::new();
    // (database temp, secret temp, [(tls temp, tls destination)])
    type PreparedRestore = (PathBuf, Option<PathBuf>, Vec<(PathBuf, PathBuf)>);
    let prepared = (|| -> anyhow::Result<PreparedRestore> {
        let db_tmp = prepare_copy(&bundle_db, target)?;
        temps.push(db_tmp.clone());
        let secret_tmp = if bundle_secret.is_file() {
            let tmp = prepare_copy(&bundle_secret, &secret_dest)?;
            temps.push(tmp.clone());
            Some(tmp)
        } else {
            None
        };
        let mut tls_tmps = Vec::new();
        if !tls_files.is_empty() {
            std::fs::create_dir_all(&tls_dest_dir)?;
            set_dir_owner_only(&tls_dest_dir);
            for (source, name) in &tls_files {
                let dest = tls_dest_dir.join(name);
                let tmp = prepare_copy(source, &dest)?;
                temps.push(tmp.clone());
                tls_tmps.push((tmp, dest));
            }
        }
        Ok((db_tmp, secret_tmp, tls_tmps))
    })();
    let (db_tmp, secret_tmp, tls_tmps) = match prepared {
        Ok(prepared) => prepared,
        Err(err) => {
            cleanup_temps(&temps);
            return Err(err);
        }
    };

    // Delete the old database's WAL/SHM/journal *before* the new
    // file lands, so a crash can never replay the old WAL onto
    // the restored database. (The instance lock is held and the
    // restore was forced/confirmed, so the old WAL is disposable.)
    for spelling in [canonical.as_str(), database_path] {
        for suffix in ["-wal", "-shm", "-journal"] {
            let _ = std::fs::remove_file(format!("{spelling}{suffix}"));
        }
    }
    commit_prepared(&db_tmp, target)?;
    match secret_tmp {
        Some(tmp) => commit_prepared(&tmp, &secret_dest)?,
        None => {
            if secret_dest.is_file() || std::fs::symlink_metadata(&secret_dest).is_ok() {
                // Bundle has no secret: remove the mismatched old
                // one so a fresh secret is generated for the
                // restored database instead of silently retaining it.
                eprintln!(
                    "warning: removed {} — the backup contains no PIN secret, \
                     so a new one will be generated (all devices sign out)",
                    secret_dest.display()
                );
                std::fs::remove_file(&secret_dest)?;
                if let Some(parent) = secret_dest.parent() {
                    fsync_dir(parent);
                }
            }
        }
    }
    if tls_tmps.is_empty() && tls_dest_dir.is_dir() {
        eprintln!(
            "note: the backup contains no TLS files; keeping the existing {}",
            tls_dest_dir.display()
        );
    }
    for (tmp, dest) in &tls_tmps {
        commit_prepared(tmp, dest)?;
    }
    println!("restored {} from {}", canonical, bundle.display());
    Ok(())
}

// ---- healthcheck -----------------------------------------------------------

/// GET the health URL over plain HTTP. Returns Ok(true) on HTTP 200.
/// HTTPS URLs are refused with a clear message: the self-signed LAN
/// cert can't be verified by a bare healthcheck anyway — point it at
/// the plain-HTTP listener or /health over HTTP.
pub fn healthcheck(url: &str) -> anyhow::Result<bool> {
    if url.chars().any(|c| c.is_control() || c == ' ') {
        anyhow::bail!("healthcheck URL contains whitespace/control characters: {url:?}");
    }
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| anyhow::anyhow!("healthcheck URL must start with http:// (got {url})"))?;
    let (host_port, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/health"),
    };
    if host_port.is_empty() {
        anyhow::bail!("healthcheck URL has no host: {url}");
    }
    use std::net::ToSocketAddrs;
    let addrs: Vec<std::net::SocketAddr> = host_port
        .to_socket_addrs()
        .map_err(|e| anyhow::anyhow!("cannot resolve {host_port}: {e}"))?
        .collect();
    if addrs.is_empty() {
        anyhow::bail!("cannot resolve {host_port}");
    }
    let timeout = std::time::Duration::from_secs(2);
    let mut last_err = None;
    let mut stream = None;
    for addr in &addrs {
        match std::net::TcpStream::connect_timeout(addr, timeout) {
            Ok(connected) => {
                stream = Some(connected);
                break;
            }
            Err(err) => last_err = Some(err),
        }
    }
    let mut stream = stream.ok_or_else(|| {
        anyhow::anyhow!(
            "cannot connect to {host_port}: {}",
            last_err.map(|e| e.to_string()).unwrap_or_default()
        )
    })?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\n\r\n"
    )?;
    // Read until the header block ends (a status line split across
    // packets must not read as unhealthy), bounded.
    let mut response = Vec::new();
    let mut buf = [0u8; 1024];
    while response.len() < 8192 && !response.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => response.extend_from_slice(&buf[..n]),
            Err(err) if response.is_empty() => return Err(err.into()),
            Err(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&response);
    let status_line = text.lines().next().unwrap_or_default();
    let mut parts = status_line.split_whitespace();
    let version_ok = matches!(parts.next(), Some("HTTP/1.1") | Some("HTTP/1.0"));
    Ok(version_ok && parts.next() == Some("200"))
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
        Err(err) => tracing::warn!("could not render QR code: {err}"),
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
        tracing::warn!("could not open browser ({err}); open {url} yourself");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "poker-clock-ops-test-{label}-{}-{}",
                std::process::id(),
                random_suffix()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn make_bundle(dir: &Path, with_secret: bool) -> PathBuf {
        let bundle = dir.join("bundle");
        std::fs::create_dir_all(&bundle).unwrap();
        let db_path = bundle.join("poker-clock.db");
        let conn = crate::db::open(&db_path.to_string_lossy()).unwrap();
        drop(conn);
        if with_secret {
            std::fs::write(bundle.join("poker-clock.db.secret"), "abcd\n").unwrap();
        }
        bundle
    }

    #[test]
    fn canonical_path_resolves_symlink_aliases() {
        let dir = TempDir::new("canonical");
        let real = dir.path().join("game.db");
        std::fs::write(&real, b"db").unwrap();
        assert_eq!(
            canonical_database_path(&real.to_string_lossy()),
            std::fs::canonicalize(&real).unwrap().to_string_lossy()
        );
        // Not-yet-created file in an existing directory.
        let fresh = dir.path().join("fresh.db");
        assert_eq!(
            canonical_database_path(&fresh.to_string_lossy()),
            std::fs::canonicalize(dir.path())
                .unwrap()
                .join("fresh.db")
                .to_string_lossy()
        );
        #[cfg(unix)]
        {
            let link = dir.path().join("link.db");
            std::os::unix::fs::symlink(&real, &link).unwrap();
            assert_eq!(
                canonical_database_path(&link.to_string_lossy()),
                canonical_database_path(&real.to_string_lossy()),
                "symlink alias must derive the same lock/secret paths"
            );
            // Dangling symlink resolves to its target.
            let dangling = dir.path().join("dangling.db");
            let target = dir.path().join("elsewhere.db");
            std::os::unix::fs::symlink(&target, &dangling).unwrap();
            assert_eq!(
                canonical_database_path(&dangling.to_string_lossy()),
                canonical_database_path(&target.to_string_lossy())
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn instance_lock_collides_across_symlink_alias() {
        let dir = TempDir::new("lock-alias");
        let real = dir.path().join("game.db");
        std::fs::write(&real, b"db").unwrap();
        let link = dir.path().join("link.db");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let _held = crate::acquire_instance_lock(&real.to_string_lossy()).unwrap();
        assert!(
            crate::acquire_instance_lock(&link.to_string_lossy()).is_err(),
            "second instance via symlinked alias must be refused"
        );
    }

    #[cfg(unix)]
    #[test]
    fn restore_ignores_planted_restore_tmp_symlink() {
        let dir = TempDir::new("restore-symlink");
        let bundle = make_bundle(dir.path(), true);
        let target = dir.path().join("target.db");
        std::fs::write(&target, b"old").unwrap();
        let victim = dir.path().join("victim.txt");
        std::fs::write(&victim, b"precious").unwrap();
        // The old fixed temp name, pre-planted as a symlink.
        std::os::unix::fs::symlink(&victim, dir.path().join("target.db.restore-tmp")).unwrap();
        restore(&bundle, &target.to_string_lossy(), true).unwrap();
        assert_eq!(std::fs::read(&victim).unwrap(), b"precious");
        assert!(
            !std::fs::symlink_metadata(&target)
                .unwrap()
                .file_type()
                .is_symlink(),
            "restored database must be a regular file, not a symlink"
        );
        validate_database(&target).unwrap();
        assert!(dir.path().join("target.db.secret").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn config_init_force_replaces_symlink_not_its_target() {
        let dir = TempDir::new("config-symlink");
        let victim = dir.path().join("victim.txt");
        std::fs::write(&victim, b"precious").unwrap();
        let target = dir.path().join("config.toml");
        std::os::unix::fs::symlink(&victim, &target).unwrap();
        // Without --force the symlink counts as existing.
        assert!(config_init(Some(target.clone()), false, false).is_err());
        config_init(Some(target.clone()), false, true).unwrap();
        assert_eq!(std::fs::read(&victim).unwrap(), b"precious");
        assert!(!std::fs::symlink_metadata(&target)
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(std::fs::read_to_string(&target)
            .unwrap()
            .contains("[server]"));
    }

    #[test]
    fn restore_secret_mismatch_refuses_then_force_removes() {
        let dir = TempDir::new("restore-secret");
        let bundle = make_bundle(dir.path(), false);
        let target = dir.path().join("game.db");
        // Fresh target path, but an orphan secret sits next to it.
        std::fs::write(dir.path().join("game.db.secret"), "oldsecret\n").unwrap();
        std::fs::write(dir.path().join("game.db-wal"), b"stale wal").unwrap();
        let err = restore(&bundle, &target.to_string_lossy(), false).unwrap_err();
        assert!(err.to_string().contains("PIN secret"), "{err}");
        assert!(!target.exists(), "refused restore must not write the DB");
        restore(&bundle, &target.to_string_lossy(), true).unwrap();
        assert!(target.is_file());
        assert!(
            !dir.path().join("game.db.secret").exists(),
            "mismatched secret removed, not silently retained"
        );
        assert!(
            !dir.path().join("game.db-wal").exists(),
            "stale WAL removed before the restored DB landed"
        );
    }

    #[test]
    fn restore_rejects_partial_tls_pair() {
        let dir = TempDir::new("restore-tls");
        let bundle = make_bundle(dir.path(), false);
        std::fs::create_dir_all(bundle.join("tls")).unwrap();
        std::fs::write(bundle.join("tls/cert.pem"), "cert").unwrap();
        let target = dir.path().join("game.db");
        let err = restore(&bundle, &target.to_string_lossy(), true).unwrap_err();
        assert!(err.to_string().contains("key.pem"), "{err}");
        assert!(!target.exists());
    }

    #[cfg(unix)]
    #[test]
    fn backup_follows_symlinked_tls_files() {
        let dir = TempDir::new("backup-tls");
        let db_path = dir.path().join("game.db");
        let conn = crate::db::open(&db_path.to_string_lossy()).unwrap();
        drop(conn);
        let tls = dir.path().join("tls");
        std::fs::create_dir_all(&tls).unwrap();
        let real_key = dir.path().join("real-key.pem");
        std::fs::write(&real_key, "KEYDATA").unwrap();
        std::os::unix::fs::symlink(&real_key, tls.join("key.pem")).unwrap();
        std::fs::write(tls.join("cert.pem"), "CERTDATA").unwrap();
        // Dangling symlink is skipped with a warning, not fatal.
        std::os::unix::fs::symlink(dir.path().join("gone.pem"), tls.join("gone.pem")).unwrap();
        let bundle = dir.path().join("bundle");
        backup(&db_path.to_string_lossy(), Some(bundle.clone())).unwrap();
        assert_eq!(
            std::fs::read_to_string(bundle.join("tls/key.pem")).unwrap(),
            "KEYDATA",
            "symlinked TLS key must be copied by content"
        );
        assert!(bundle.join("tls/cert.pem").is_file());
        assert!(!bundle.join("tls/gone.pem").exists());
        let manifest = std::fs::read_to_string(bundle.join("MANIFEST.txt")).unwrap();
        assert!(manifest.contains("tls/key.pem"), "{manifest}");
        assert!(manifest.contains("gone.pem"), "{manifest}");
    }

    #[test]
    fn healthcheck_rejects_crlf_and_bad_status() {
        assert!(healthcheck("http://127.0.0.1:1/health\r\nInjected: x").is_err());
        assert!(healthcheck("https://127.0.0.1/health").is_err());
        assert!(healthcheck("http:///health").is_err());
    }
}
