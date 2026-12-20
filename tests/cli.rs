use std::process::Command;

fn command() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_poker-clock"));
    for key in [
        "ADMIN_PIN",
        "PORT",
        "BIND_ADDRESS",
        "DATABASE_PATH",
        "CREDIT_ENABLED",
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
    // CREDIT_ENABLED takes the usual boolean spellings, and only those.
    let result = command()
        .env("CREDIT_ENABLED", "banana")
        .arg("--ephemeral")
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(2));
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
