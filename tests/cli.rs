use std::process::Command;

fn command() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_poker-clock"));
    for key in [
        "ADMIN_PIN",
        "PORT",
        "BIND_ADDRESS",
        "DATABASE_PATH",
        "CREDIT_ENABLED",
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
