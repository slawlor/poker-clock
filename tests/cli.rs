use std::process::Command;

fn command() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_poker-clock"));
    for key in [
        "ADMIN_PIN",
        "PORT",
        "BIND_ADDRESS",
        "DATABASE_PATH",
        "CREDIT_ENABLED",
        "TOURNAMENTS_ENABLED",
        "CASH_ENABLED",
        "SEASONS_ENABLED",
        "CASTING_ENABLED",
        "TLS",
        "HTTP_ADMIN",
        "HTTP_PORT",
        "NO_MDNS",
        "MDNS_ENABLED",
        "MDNS_NAME",
        "TLS_CERT",
        "TLS_KEY",
        "TLS_DIR",
        "POKER_CLOCK_CONFIG",
        "LOG_LEVEL",
        "LOG_FILE",
        "LOG_FORMAT",
        "RUST_LOG",
    ] {
        command.env_remove(key);
    }
    command
}

#[test]
fn help_describes_storage_and_hides_pin() {
    let output = command()
        .env("ADMIN_PIN", "private-test-pin")
        .arg("--help")
        .output()
        .unwrap();
    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).unwrap();
    assert!(help.contains("--database-path") && help.contains("--ephemeral"));
    assert!(help.contains("--mdns-name") && help.contains("--no-mdns"));
    assert!(help.contains("--credit") && help.contains("CREDIT_ENABLED"));
    for flag in [
        "--tournaments",
        "--no-tournaments",
        "--cash",
        "--no-cash",
        "--seasons",
        "--no-seasons",
        "--casting",
        "--no-casting",
        "TOURNAMENTS_ENABLED",
        "CASH_ENABLED",
        "SEASONS_ENABLED",
        "CASTING_ENABLED",
    ] {
        assert!(help.contains(flag), "help missing {flag}");
    }
    assert!(help.contains("ADMIN_PIN") && !help.contains("private-test-pin"));
}

#[test]
fn invalid_configuration_exits_before_opening_the_database() {
    for args in [
        &["--port", "70000"][..],
        &["--bind", "invalid"],
        &["--database-path", ""],
        &["--database-path", ":memory:", "--ephemeral"],
        &["--mdns-name", "bad name!"],
        &["--mdns-name", "two.labels"],
        &["--mdns-name", "-leading-hyphen"],
    ] {
        let result = command().args(args).output().unwrap();
        assert_eq!(result.status.code(), Some(2), "{args:?}");
    }
    // CREDIT_ENABLED takes the usual boolean spellings, and only
    // those: an unparsable value with no flag to override it is a
    // loud startup error naming the variable (manual env reading
    // moved this from clap's exit 2 to the config-error exit 1).
    let result = command()
        .env("CREDIT_ENABLED", "banana")
        .arg("--ephemeral")
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("CREDIT_ENABLED"),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

// ---- Phase 1: config file + subcommands -----------------------------------

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, Stdio};

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "poker-clock-cli-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn spawn_server(args: &[&str], cwd: &std::path::Path) -> Child {
    command()
        .args(args)
        .current_dir(cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

fn wait_healthy(port: u16) {
    for _ in 0..100 {
        if let Ok(mut stream) = std::net::TcpStream::connect(("127.0.0.1", port)) {
            let _ =
                stream.write_all(b"GET /health HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
            let mut buf = [0u8; 64];
            if let Ok(n) = stream.read(&mut buf) {
                if String::from_utf8_lossy(&buf[..n]).contains("200") {
                    return;
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("server on {port} never became healthy");
}

#[test]
fn subcommands_in_help_and_version() {
    let help = command().arg("--help").output().unwrap();
    let help = String::from_utf8(help.stdout).unwrap();
    for name in [
        "serve",
        "run",
        "config",
        "backup",
        "restore",
        "healthcheck",
        "version",
    ] {
        assert!(help.contains(name), "help missing {name}");
    }
    assert!(
        help.contains("--config") && help.contains("--no-credit") && help.contains("--tls-cert")
    );
    let version = command().arg("version").output().unwrap();
    assert!(version.status.success());
    assert!(String::from_utf8(version.stdout)
        .unwrap()
        .starts_with("poker-clock "));
    // The packaging helper stays out of --help (the word itself
    // appears in --tls-regenerate, so match the command line).
    assert!(
        !help
            .lines()
            .any(|line| line.trim_start().starts_with("generate ")),
        "{help}"
    );
}

#[test]
fn generate_man_page_and_completions() {
    let man = command().args(["generate", "man"]).output().unwrap();
    assert!(man.status.success());
    let man = String::from_utf8(man.stdout).unwrap();
    assert!(man.contains(".TH poker-clock 1"), "{man:.200}");
    assert!(man.contains("database\\-path"));
    for shell in ["bash", "zsh", "fish"] {
        let out = command()
            .args(["generate", "completions", shell])
            .output()
            .unwrap();
        assert!(out.status.success(), "{shell}");
        let out = String::from_utf8(out.stdout).unwrap();
        assert!(
            out.contains("poker-clock") || out.contains("poker__clock"),
            "{shell}"
        );
    }
}

#[test]
fn config_init_check_path_round_trip() {
    let dir = temp_dir("config");
    let cfg = dir.join("config.toml");
    let out = command()
        .args(["config", "init", "--path"])
        .arg(&cfg)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // Refuses to overwrite without --force.
    let out = command()
        .args(["config", "init", "--path"])
        .arg(&cfg)
        .output()
        .unwrap();
    assert!(!out.status.success());
    let out = command()
        .args(["config", "init", "--force", "--path"])
        .arg(&cfg)
        .output()
        .unwrap();
    assert!(out.status.success());
    // check + path agree.
    let out = command()
        .args(["config", "check", "--config"])
        .arg(&cfg)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = command()
        .args(["config", "path", "--config"])
        .arg(&cfg)
        .output()
        .unwrap();
    assert!(String::from_utf8(out.stdout)
        .unwrap()
        .contains("config.toml"));
    // Unknown key is a clean error naming the file.
    std::fs::write(&cfg, "[server]\nprot = 3000\n").unwrap();
    let out = command()
        .args(["config", "check", "--config"])
        .arg(&cfg)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("config.toml"));
    // Explicit missing file errors; --no-config path prints none.
    let out = command()
        .args(["config", "check", "--config", "/nonexistent/nope.toml"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let out = command()
        .args(["config", "path", "--no-config"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(String::from_utf8(out.stdout).unwrap().starts_with("none"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn bare_flags_and_serve_both_run() {
    let dir = temp_dir("serve");
    for prefix in [&[][..], &["serve"][..]] {
        let port = free_port();
        let port_s = port.to_string();
        let mut args: Vec<&str> = prefix.to_vec();
        args.extend(["--no-config", "--ephemeral", "--no-mdns", "--port", &port_s]);
        let mut child = spawn_server(&args, &dir);
        wait_healthy(port);
        let out = command()
            .args([
                "healthcheck",
                "--url",
                &format!("http://127.0.0.1:{port}/health"),
            ])
            .output()
            .unwrap();
        assert!(out.status.success());
        child.kill().unwrap();
        child.wait().unwrap();
    }
    // Healthcheck against a dead port fails non-zero.
    let out = command()
        .args([
            "healthcheck",
            "--url",
            &format!("http://127.0.0.1:{}/health", free_port()),
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn run_mode_falls_back_to_next_free_port() {
    let dir = temp_dir("run");
    let busy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let busy_port = busy.local_addr().unwrap().port();
    // Config pins the busy port; run mode (no --port flag) falls back.
    let cfg = dir.join("config.toml");
    std::fs::write(
        &cfg,
        format!("[server]\nbind = \"127.0.0.1\"\nport = {busy_port}\n[mdns]\nenabled = false\n"),
    )
    .unwrap();
    let mut child = command()
        .args(["run", "--config"])
        .arg(&cfg)
        .args(["--ephemeral", "--no-open", "--no-qr"])
        .current_dir(&dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    wait_healthy(busy_port + 1);
    child.kill().unwrap();
    let out = child.wait_with_output().unwrap();
    // Diagnostics log to stderr now; stdout keeps the listening
    // line and run-mode URLs only.
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("was busy"), "{stderr}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("listening on"), "{stdout}");
    drop(busy);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn backup_restore_round_trip_and_lock_refusal() {
    let dir = temp_dir("backup");
    let db = dir.join("game.db");
    let port = free_port();
    let port_s = port.to_string();
    let mut child = spawn_server(
        &[
            "--no-config",
            "--no-mdns",
            "--port",
            &port_s,
            "--database-path",
            db.to_str().unwrap(),
        ],
        &dir,
    );
    wait_healthy(port);
    // Backup while the server runs (WAL-consistent snapshot).
    let bundle = dir.join("bundle");
    let out = command()
        .args(["backup"])
        .arg(&bundle)
        .args(["--no-config", "--database-path"])
        .arg(&db)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(bundle.join("poker-clock.db").is_file());
    assert!(bundle.join("poker-clock.db.secret").is_file());
    // Restore over the running server's DB is refused (lock held).
    let out = command()
        .args(["restore"])
        .arg(&bundle)
        .args(["--force", "--no-config", "--database-path"])
        .arg(&db)
        .output()
        .unwrap();
    assert!(!out.status.success());
    child.kill().unwrap();
    child.wait().unwrap();
    // Restore to a fresh path, then refuse without --force.
    let restored = dir.join("restored.db");
    let out = command()
        .args(["restore"])
        .arg(&bundle)
        .args(["--no-config", "--database-path"])
        .arg(&restored)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(restored.is_file());
    assert!(dir.join("restored.db.secret").is_file());
    let out = command()
        .args(["restore"])
        .arg(&bundle)
        .args(["--no-config", "--database-path"])
        .arg(&restored)
        .output()
        .unwrap();
    assert!(!out.status.success());
    // A non-bundle directory is rejected cleanly.
    let out = command()
        .args(["restore"])
        .arg(&dir)
        .args(["--force", "--no-config", "--database-path"])
        .arg(dir.join("x.db"))
        .output()
        .unwrap();
    assert!(!out.status.success());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn logging_stderr_file_filter_and_json() {
    let dir = temp_dir("logging");
    let log = dir.join("nested/pc.log");
    // Config: level=error (info banner suppressed), file sink on.
    // RUST_LOG overrides the config level back to info.
    let cfg = dir.join("config.toml");
    std::fs::write(
        &cfg,
        format!(
            "[logging]\nlevel = \"error\"\nfile = \"{}\"\n",
            log.display()
        ),
    )
    .unwrap();
    let port = free_port();
    let port_s = port.to_string();
    let mut child = command()
        .args(["--config"])
        .arg(&cfg)
        .args(["--ephemeral", "--no-mdns", "--port", &port_s])
        .env("RUST_LOG", "poker_clock=info")
        .current_dir(&dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    wait_healthy(port);
    child.kill().unwrap();
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("listening on"), "{stdout}");
    assert!(
        !stdout.contains("config:"),
        "logs leaked to stdout: {stdout}"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("INFO") && stderr.contains("config:"),
        "{stderr}"
    );
    // File sink got the same lines, parent dirs created.
    let filed = std::fs::read_to_string(&log).unwrap();
    assert!(filed.contains("config:"), "{filed}");

    // Without RUST_LOG, config level=error suppresses the banner;
    // JSON format makes stderr lines parse as JSON.
    let mut child = command()
        .args(["--config"])
        .arg(&cfg)
        .args([
            "--ephemeral",
            "--no-mdns",
            "--port",
            &port_s,
            "--log-level",
            "info",
            "--log-format",
            "json",
        ])
        .current_dir(&dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    wait_healthy(port);
    child.kill().unwrap();
    let out = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    let first = stderr.lines().next().expect(&stderr);
    assert!(
        first.starts_with('{') && first.contains("\"level\":\"INFO\""),
        "{first}"
    );
    // File appended, not truncated.
    let filed = std::fs::read_to_string(&log).unwrap();
    assert!(filed.matches("config:").count() >= 2, "{filed}");

    // A log path that cannot be opened fails startup, naming it.
    let out = command()
        .args(["--no-config", "--ephemeral", "--no-mdns", "--log-file"])
        .arg(&dir) // a directory, not a file
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("cannot open log file"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    std::fs::remove_dir_all(&dir).ok();
}

// ---- Phase 2: service integration ------------------------------------------

#[test]
fn service_subcommand_help_and_flag_validation() {
    let help = command().args(["service", "--help"]).output().unwrap();
    assert!(help.status.success());
    let help = String::from_utf8(help.stdout).unwrap();
    for name in ["install", "uninstall", "start", "stop", "status"] {
        assert!(help.contains(name), "service help missing {name}: {help}");
    }
    let install_help = command()
        .args(["service", "install", "--help"])
        .output()
        .unwrap();
    let install_help = String::from_utf8(install_help.stdout).unwrap();
    assert!(install_help.contains("--system") && install_help.contains("--no-start"));
    // Conflicting scopes are a clap error, before touching the OS.
    for args in [
        &["service", "install", "--system", "--user"][..],
        &["service", "status", "--system", "--user"][..],
        &["service", "bogus"][..],
    ] {
        let out = command().args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
    }
    // The internal SCM flag is a clean error off Windows, and is
    // hidden from help everywhere.
    let serve_help = command().args(["serve", "--help"]).output().unwrap();
    assert!(!String::from_utf8(serve_help.stdout)
        .unwrap()
        .contains("windows-service"));
    #[cfg(not(windows))]
    {
        let out = command()
            .args(["serve", "--windows-service", "--no-config", "--ephemeral"])
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("only valid on Windows"));
    }
}

#[cfg(not(windows))]
#[test]
fn service_status_start_uninstall_when_not_installed() {
    // A temp HOME means no registration exists, on Linux or macOS.
    let dir = temp_dir("service-absent");
    let run = |args: &[&str]| {
        command()
            .args(args)
            .env("HOME", &dir)
            .env("XDG_CONFIG_HOME", dir.join(".config"))
            .env("XDG_STATE_HOME", dir.join(".local/state"))
            .current_dir(&dir)
            .output()
            .unwrap()
    };
    let out = run(&["service", "status"]);
    assert_eq!(out.status.code(), Some(4), "status exit code: {out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("installed: no"), "{stdout}");
    assert!(stdout.contains("config:"), "{stdout}");
    assert!(stdout.contains("logs:"), "{stdout}");

    let out = run(&["service", "start"]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("service install"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = run(&["service", "stop"]);
    assert!(!out.status.success());

    // Uninstall is idempotent, with and without --purge.
    let out = run(&["service", "uninstall"]);
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8(out.stdout)
        .unwrap()
        .contains("not installed"));
    let out = run(&["service", "uninstall", "--purge"]);
    assert!(out.status.success(), "{out:?}");
    std::fs::remove_dir_all(&dir).ok();
}

fn http_json(port: u16, method: &str, path: &str, body: Option<&str>) -> serde_json::Value {
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let body = body.unwrap_or("");
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (headers, payload) = response.split_once("\r\n\r\n").expect(&response);
    assert!(headers.contains(" 200"), "{method} {path}: {headers}");
    let payload = if headers
        .to_lowercase()
        .contains("transfer-encoding: chunked")
    {
        // Minimal chunked decoding: hex size lines + chunks.
        let mut decoded = String::new();
        let mut rest = payload;
        loop {
            let (size, tail) = rest.split_once("\r\n").expect(payload);
            let size = usize::from_str_radix(size.trim(), 16).unwrap();
            if size == 0 {
                break;
            }
            decoded.push_str(&tail[..size]);
            rest = &tail[size + 2..];
        }
        decoded
    } else {
        payload.to_string()
    };
    serde_json::from_str(&payload).unwrap_or_else(|e| panic!("{method} {path}: {e}: {payload}"))
}

/// Stop-during-tournament: the clock state is DB-backed, so a
/// service stop/start (or crash/restart) mid-level resumes the
/// same level with the same absolute end time. Also covers the
/// single-instance lock conflict a second copy hits while the
/// service is running.
#[test]
fn clock_resumes_after_restart_and_second_instance_is_refused() {
    let dir = temp_dir("resume");
    let db = dir.join("game.db");
    // Let each instance bind its own port. A probe that releases the
    // port before spawn can race another test or a client connection.
    let args = [
        "--no-config",
        "--no-mdns",
        "--bind",
        "127.0.0.1",
        "--port",
        "0",
        "--database-path",
        db.to_str().unwrap(),
    ];
    let start = || {
        use std::io::{BufRead, BufReader};
        let mut child = spawn_server(&args, &dir);
        let mut banner = String::new();
        BufReader::new(child.stdout.as_mut().unwrap())
            .read_line(&mut banner)
            .unwrap();
        let port = banner
            .strip_prefix("poker-clock listening on http://127.0.0.1:")
            .and_then(|tail| tail.split_whitespace().next())
            .and_then(|n| n.parse().ok())
            .unwrap_or_else(|| panic!("missing listening port in {banner:?}"));
        wait_healthy(port);
        (child, port)
    };
    let (mut child, port) = start();

    let out = command().args(args).current_dir(&dir).output().unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("already using"), "{stderr}");
    assert!(stderr.contains("service status"), "{stderr}");

    // Start a tournament clock.
    let profiles = http_json(port, "GET", "/api/profiles", None);
    let profile_id = profiles["profiles"][0]["id"].as_i64().unwrap();
    let created = http_json(
        port,
        "POST",
        "/api/tournaments",
        Some(&format!(
            "{{\"profile_id\":{profile_id},\"name\":\"resume test\"}}"
        )),
    );
    let tid = created["tournament"]["id"].as_i64().unwrap();
    for name in ["Player One", "Player Two"] {
        let player = http_json(
            port,
            "POST",
            "/api/players",
            Some(&format!("{{\"name\":\"{name}\"}}")),
        );
        let player_id = player["player"]["id"].as_i64().unwrap();
        http_json(
            port,
            "POST",
            &format!("/api/tournaments/{tid}/register"),
            Some(&format!("{{\"player_id\":{player_id}}}")),
        );
    }
    http_json(
        port,
        "POST",
        &format!("/api/tournaments/{tid}/clock"),
        Some("{\"action\":\"start\"}"),
    );
    let before = http_json(port, "GET", &format!("/api/tournaments/{tid}/state"), None);
    assert_eq!(before["status"], "running", "{before}");
    let ends_at = before["level_ends_at"].as_i64().unwrap();
    let remaining_before = before["seconds_remaining"].as_i64().unwrap();
    assert!(remaining_before > 0, "{before}");

    // Stop the "service" (SIGTERM on Unix, like systemd/launchd;
    // hard kill elsewhere) and start it again on the same DB.
    #[cfg(unix)]
    {
        let pid = child.id().to_string();
        let out = Command::new("kill").args(["-TERM", &pid]).output().unwrap();
        assert!(out.status.success());
    }
    #[cfg(not(unix))]
    child.kill().unwrap();
    let _status = child.wait().unwrap();
    #[cfg(unix)]
    assert!(_status.success(), "graceful SIGTERM exit: {_status}");

    let (mut child, port) = start();
    let after = http_json(port, "GET", &format!("/api/tournaments/{tid}/state"), None);
    assert_eq!(after["status"], "running", "{after}");
    assert_eq!(after["level_ends_at"].as_i64().unwrap(), ends_at, "{after}");
    assert_eq!(
        after["current_play_level"], before["current_play_level"],
        "{after}"
    );
    let remaining_after = after["seconds_remaining"].as_i64().unwrap();
    assert!(
        remaining_after <= remaining_before && remaining_after > remaining_before - 60,
        "remaining {remaining_before} -> {remaining_after}"
    );
    child.kill().unwrap();
    child.wait().unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn flags_before_subcommand_error_instead_of_being_ignored() {
    // Regression (H1): `--admin-pin 9999 serve` used to serve with
    // no PIN on the default port/database, silently.
    let dir = temp_dir("misplaced-flags");
    for args in [
        &["--admin-pin", "9999", "--port", "31997", "serve"][..],
        &["--tls=true", "serve"],
        &["--database-path", "x.db", "run"],
        &["--admin-pin", "9999", "backup"],
    ] {
        let out = command().args(args).current_dir(&dir).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("would be ignored"), "{args:?}: {stderr}");
    }
    // Nothing was started or created as a side effect.
    assert!(!dir.join("poker-clock.db").exists());
    assert!(!dir.join("x.db").exists());

    // Environment-sourced values are not misplaced flags:
    // ADMIN_PIN in the environment plus `serve` still runs.
    let port = free_port();
    let port_s = port.to_string();
    let mut child = command()
        .env("ADMIN_PIN", "9999")
        .args([
            "serve",
            "--no-config",
            "--ephemeral",
            "--no-mdns",
            "--bind",
            "127.0.0.1",
            "--port",
            &port_s,
        ])
        .current_dir(&dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    wait_healthy(port);
    child.kill().unwrap();
    child.wait().unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn second_instance_cannot_regenerate_running_servers_certificate() {
    // Regression (M4): TLS setup ran before the single-instance
    // lock, so a second instance with --tls-regenerate overwrote
    // the running server's cert/key and only then exited.
    let dir = temp_dir("tls-lock");
    let db = dir.join("game.db");
    let port = free_port();
    let port_s = port.to_string();
    let args = [
        "--no-config",
        "--no-mdns",
        "--tls",
        "--bind",
        "127.0.0.1",
        "--port",
        &port_s,
        "--database-path",
        db.to_str().unwrap(),
    ];
    let mut child = spawn_server(&args, &dir);
    let cert = dir.join("tls").join("cert.pem");
    for _ in 0..200 {
        if cert.is_file() && std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(cert.is_file(), "TLS server never created its certificate");
    let before = std::fs::read(&cert).unwrap();
    assert!(!before.is_empty());

    let out = command()
        .args(args)
        .arg("--tls-regenerate")
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("already using"), "{stderr}");
    assert_eq!(
        std::fs::read(&cert).unwrap(),
        before,
        "second instance overwrote the running server's certificate"
    );
    child.kill().unwrap();
    child.wait().unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

fn http_get(port: u16, path: &str) -> String {
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").as_bytes(),
        )
        .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response
}

#[test]
fn no_flags_override_env_and_empty_pin_is_an_error() {
    let dir = temp_dir("no-flags");
    // --no-credit works even when CREDIT_ENABLED is set (either way):
    // it is the documented escape hatch for service units.
    for env_value in ["true", "false"] {
        let port = free_port();
        let port_s = port.to_string();
        let mut child = command()
            .env("CREDIT_ENABLED", env_value)
            .env("TLS", "true")
            .env("NO_MDNS", "true")
            .args([
                "--no-config",
                "--ephemeral",
                "--bind",
                "127.0.0.1",
                "--no-credit",
                "--no-tls",
                "--mdns",
                "--port",
                &port_s,
            ])
            .current_dir(&dir)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        wait_healthy(port);
        let features = http_get(port, "/api/features");
        assert!(
            features.contains("\"credit\":false"),
            "CREDIT_ENABLED={env_value} with --no-credit: {features}"
        );
        child.kill().unwrap();
        child.wait().unwrap();
    }
    // The other --no-* flags likewise override their env vars
    // (checked via config check, which shares serve's flag layer).
    for (env_key, flag) in [
        ("HTTP_ADMIN", "--no-http-admin"),
        ("UPDATE_CHECK", "--no-update-check"),
        ("CREDIT_ENABLED", "--no-credit"),
        ("TOURNAMENTS_ENABLED", "--no-tournaments"),
        ("CASH_ENABLED", "--no-cash"),
        ("SEASONS_ENABLED", "--no-seasons"),
        ("CASTING_ENABLED", "--no-casting"),
        ("TLS", "--no-tls"),
        ("MDNS_ENABLED", "--no-mdns"),
    ] {
        let out = command()
            .env(env_key, "true")
            .args(["config", "check", "--no-config", flag])
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{env_key}=true with {flag}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    // Regression (Dec 21 audit M12): an empty or unparsable
    // module env var must not defeat the --no-* escape hatch
    // (templated units commonly set CASH_ENABLED=), and empty
    // alone means unset. Checked via config check for every
    // module; the resolved switch must read off.
    for (env_key, flag, label) in [
        ("TOURNAMENTS_ENABLED", "--no-tournaments", "tournaments"),
        ("CASH_ENABLED", "--no-cash", "cash"),
        ("CREDIT_ENABLED", "--no-credit", "credit"),
        ("SEASONS_ENABLED", "--no-seasons", "seasons"),
        ("CASTING_ENABLED", "--no-casting", "casting"),
    ] {
        for env_value in ["", "banana"] {
            let out = command()
                .env(env_key, env_value)
                .args(["config", "check", "--no-config", flag])
                .current_dir(&dir)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{env_key}={env_value:?} with {flag}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                stdout.contains(&format!("{label}=off")),
                "{env_key}={env_value:?} with {flag}: {stdout}"
            );
        }
        // Empty env with no flag: unset, so the default applies
        // (config check succeeds either way).
        let out = command()
            .env(env_key, "")
            .args(["config", "check", "--no-config"])
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{env_key}= (empty) alone: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    // The exact audit repro: empty CASH_ENABLED + --no-cash.
    let out = command()
        .env("CASH_ENABLED", "")
        .args(["config", "check", "--no-config", "--no-cash"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // --no-mdns beats MDNS_ENABLED; invalid NO_MDNS is a clean error.
    let out = command()
        .env("NO_MDNS", "banana")
        .args(["--no-config", "--ephemeral"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("NO_MDNS"));

    // Empty PIN: config file, env and flag all error, never "no PIN".
    let cfg = dir.join("empty-pin.toml");
    std::fs::write(&cfg, "[server]\nadmin_pin = \"\"\n").unwrap();
    for args in [
        vec!["config", "check", "--config", cfg.to_str().unwrap()],
        vec!["config", "check", "--no-config", "--admin-pin", ""],
    ] {
        let out = command().args(&args).current_dir(&dir).output().unwrap();
        assert!(!out.status.success(), "{args:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("admin_pin is empty"),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let out = command()
        .env("ADMIN_PIN", "")
        .args(["config", "check", "--no-config"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("admin_pin is empty"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn config_check_sees_env_overrides_and_semantic_errors() {
    let dir = temp_dir("config-check");
    // :memory: database and port 0 are errors, not "ok".
    let cfg = dir.join("bad.toml");
    std::fs::write(&cfg, "[server]\ndatabase_path = \":memory:\"\nport = 0\n").unwrap();
    let out = command()
        .args(["config", "check", "--config"])
        .arg(&cfg)
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains(":memory:"), "{stderr}");
    // Env overrides are part of what check validates: PORT=0 is
    // legal but warned about, not silently blessed.
    let out = command()
        .env("PORT", "0")
        .args(["config", "check", "--no-config"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("port = 0"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    // A bad config value overridden by env does not fail the check.
    let cfg = dir.join("stale.toml");
    std::fs::write(&cfg, "[logging]\nfilter = \"poker_clock=banana\"\n").unwrap();
    let out = command()
        .args(["config", "check", "--config"])
        .arg(&cfg)
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(!out.status.success(), "bad filter alone must fail");
    let out = command()
        .env("RUST_LOG", "poker_clock=info")
        .args(["config", "check", "--config"])
        .arg(&cfg)
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "overridden bad filter: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("port: 3000"), "{stdout}");
    assert!(stdout.trim_end().ends_with("ok"), "{stdout}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn cwd_config_trust_warning_is_loud() {
    let dir = temp_dir("cwd-config");
    std::fs::write(
        dir.join("poker-clock.toml"),
        "[server]\nadmin_pin = \"9999\"\n[modules]\ncredit = true\n[mdns]\nenabled = false\n",
    )
    .unwrap();
    let port = free_port();
    let port_s = port.to_string();
    let mut child = command()
        .env("RUST_LOG", "")
        .args(["--ephemeral", "--port", &port_s])
        .current_dir(&dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    wait_healthy(port);
    child.kill().unwrap();
    let out = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("WARNING"), "{stderr}");
    assert!(stderr.contains("current directory"), "{stderr}");
    assert!(stderr.contains("admin_pin"), "{stderr}");
    assert!(!stderr.contains("9999"), "PIN leaked: {stderr}");
    std::fs::remove_dir_all(&dir).ok();
}
