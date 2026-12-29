# Running as a service

Run Poker Clock as an OS service so it starts automatically at login or boot, restarts on crashes, and persists clock state across stops and reboots.

For occasional game nights, use `poker-clock run` instead (see [Quick start](02-quick-start.md)). For config options, see [Configuration](03-configuration.md).

## Install, start, stop, status, uninstall

The same commands manage systemd (Linux), launchd (macOS), and Windows Service Control Manager:

```sh
poker-clock service install            # register, enable, and start
poker-clock service status             # state + config/data/log paths
poker-clock service stop               # stop (stays installed)
poker-clock service start              # start again
poker-clock service uninstall          # deregister; keeps config, data, and logs
poker-clock service uninstall --purge  # deregister and delete config, database, and logs
```

`service install` creates the platform config file (with an absolute database path) and data/log directories if missing, never overwrites an existing config, registers the service, and starts it.

`service status` exit codes:

| Exit code | Meaning |
| --- | --- |
| `0` | Running |
| `3` | Installed, not running |
| `4` | Not installed |

> **Warning:** `service uninstall --purge` permanently deletes your config, database, and logs. Back up first if needed. Paths outside the service directories are left untouched and reported.

## Options

Every `service` subcommand accepts `--user` or `--system`:

- `--user` (default on Linux/macOS): starts at login, no `sudo` needed (systemd user unit / LaunchAgent).
- `--system`: starts at boot before login (systemd system unit / LaunchDaemon; default and only scope on Windows). Needs `sudo` or an elevated PowerShell.

Always pass the same scope (`--system` or `--user`) to `status`, `start`, `stop`, and `uninstall`.

Extra `install` options:

- `--no-start` — register and enable without starting immediately.
- `--config <path>` — use a specific config file (created if absent).

## Upgrading

Install never overwrites an existing config. After replacing the binary (or installing a newer package), re-run `poker-clock service install` with the same scope to update the registration and restart the service. Databases upgrade in place on startup — see [Database upgrades](10-data-and-backups.md#database-upgrades).

On Windows, also re-run `service install` after changing the port so firewall rules follow the new port.

## Where things live, per operating system

Run `poker-clock service status` to print the exact paths on your machine.

| | Linux (systemd) | macOS (launchd) | Windows (Service) |
| --- | --- | --- | --- |
| Default scope | `--user` (login) | `--user` LaunchAgent (login) | System service (boot, delayed start) |
| System scope | `--system` (`sudo`, `DynamicUser`, boot) | `--system` LaunchDaemon (`sudo`, boot) | Always system |
| Registration | `~/.config/systemd/user/poker-clock.service` or `/etc/systemd/system/poker-clock.service` | `~/Library/LaunchAgents/com.pokerclock.server.plist` or `/Library/LaunchDaemons/…` | SCM service `PokerClock` |
| Config | `~/.config/poker-clock/config.toml` or `/etc/poker-clock/config.toml` | `~/Library/Application Support/Poker Clock/config.toml` or `/Library/Application Support/Poker Clock/config.toml` | `%ProgramData%\Poker Clock\config.toml` |
| Database | `~/.local/state/poker-clock/` or `/var/lib/poker-clock/` | Same folder as config | `%ProgramData%\Poker Clock\data\` |
| Logs | `journalctl [--user] -u poker-clock.service -f` | `~/Library/Logs/Poker Clock/poker-clock.log` (`/Library/Logs/…` for daemon) | `%ProgramData%\Poker Clock\logs\poker-clock.log` |
| Runs as | You (`--user`) / dynamic user (`--system`) | You (agent) / `_pokerclock` (daemon) | `NT SERVICE\PokerClock` |
| Crash restart | `Restart=on-failure` | `KeepAlive` | SCM recovery (5s / 15s / 60s) |

## Linux notes

- **Headless user service:** A user unit stops at logout unless you run `loginctl enable-linger $USER` (or install with `--system`).
- **System permissions:** `--system` requires a root-owned binary and config that are not group/world-writable (e.g. `/usr/local/bin/poker-clock`).
- **Secrets:** Put `ADMIN_PIN=...` in `/etc/poker-clock/poker-clock.env` (mode `0600`), not in the world-readable system config.
- **Hardening:** The system unit restricts writes to `/var/lib/poker-clock`, so keep the database there.

## macOS notes

- **Local Network permission:** Grant **Local Network** access when macOS prompts (System Settings → Privacy & Security → Local Network), or LAN devices and `pokerclock.local` will not connect.
- **System daemon account:** `--system` refuses to run as root and requires a hidden `_pokerclock` service account (`service install --system` prints the exact `dscl` commands to create it).

## Windows notes

- Run `install` and `uninstall` from an elevated PowerShell (**Run as Administrator**).
- Install creates scoped inbound firewall rules — **"Poker Clock"** (TCP configured port + HTTP TV port if TLS is on) and **"Poker Clock (mDNS)"** (UDP 5353) — and uninstall removes them.
- The service runs as `NT SERVICE\PokerClock` with a protected ACL on `%ProgramData%\Poker Clock` (SYSTEM, Administrators, and the service account only).
- Keep the generated `[logging] file` lines in `config.toml`; Windows services have no console or Event Log output.

## Editing the config

1. Check the config path with `poker-clock service status`.
2. Edit the file and run `poker-clock config check`.
3. Restart with `poker-clock service stop && poker-clock service start` (add `--system` if installed system-wide).

## One server per database

A single-instance lock prevents two processes from opening the same SQLite file at once. If a second copy refuses to start, either use the running service, stop it first, or point the second copy at a different `--database-path` and `--port`.

## Health checks

`poker-clock healthcheck` exits `0` (`ok`) when `/health` returns HTTP 200:

```sh
poker-clock healthcheck
poker-clock healthcheck --url http://127.0.0.1:3001/health
```

Without `--url`, the port comes from your config/flags. Plain `http://` only — with `--tls`, point it at the plain-HTTP TV port (default `3001`). Docker's built-in `HEALTHCHECK` runs this command automatically (see [Docker volumes](10-data-and-backups.md#docker-volumes)).

## Backups and restores

- **Back up while running:** `poker-clock backup [dir]` writes a consistent bundle of the database, PIN secret, and TLS files (see [Back up the whole bundle](10-data-and-backups.md#back-up-the-whole-bundle)).
- **Restore with the service stopped:**

  ```sh
  poker-clock service stop
  poker-clock restore /path/to/bundle --force
  poker-clock service start
  ```

  > **Warning:** `--force` overwrites the existing database. Back it up first if needed. See [Restore a bundle](10-data-and-backups.md#restore-a-bundle).

## Stopping during a tournament

Clock state is persisted in SQLite. If you stop the service or reboot mid-game, restarting resumes the tournament where it left off and connected screens reconnect automatically.

---
[← Manual home](README.md) · [Previous: Configuration](03-configuration.md) · [Next: Tournaments](05-tournaments.md)
