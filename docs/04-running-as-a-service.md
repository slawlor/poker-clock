# Running as a service

Run Poker Clock as an OS service when you want it to start at boot or
login, restart if it crashes, and stop gracefully. A tournament in
progress resumes from the database on the next start — clock state is
persisted, so stopping the service mid-tournament does not lose the
event (see [Stopping during a tournament](#stopping-during-a-tournament)).

If you only run a game now and then, you do not need a service; see
[Quick start](02-quick-start.md). For the settings the service reads,
see [Configuration](03-configuration.md).

## Contents

- [Install, start, stop, status, uninstall](#install-start-stop-status-uninstall)
- [Options: `--system`, `--user`, `--no-start`, `--config`, `--purge`](#options---system---user---no-start---config---purge)
- [Upgrading](#upgrading)
- [Where things live, per operating system](#where-things-live-per-operating-system)
- [Linux notes](#linux-notes)
- [macOS notes](#macos-notes)
- [Windows notes](#windows-notes)
- [Editing the config](#editing-the-config)
- [One server per database](#one-server-per-database)
- [Health checks](#health-checks)
- [Backups and restores](#backups-and-restores)
- [Stopping during a tournament](#stopping-during-a-tournament)

## Install, start, stop, status, uninstall

The same commands work on Linux (systemd), macOS (launchd) and
Windows (Service Control Manager):

```sh
poker-clock service install            # register + enable + start
poker-clock service status             # state + config/data/log locations
poker-clock service stop               # stop (stays installed)
poker-clock service start              # start it again
poker-clock service uninstall          # deregister; config/data/logs kept
poker-clock service uninstall --purge  # …and delete config, database, logs
```

1. Run `poker-clock service install`. It creates the platform config
   file (with an absolute database path) and the data/log directories
   if they do not exist, registers the service, enables it at
   boot/login, and starts it.
2. Run `poker-clock service status` to confirm it is running and to
   see where the config, database and logs are.
3. Open the clock in a browser to check it answers.

`service status` exit codes are scriptable:

| Exit code | Meaning |
| --- | --- |
| `0` | Running |
| `3` | Installed but not running |
| `4` | Not installed |

> **Warning:** `service uninstall --purge` deletes the config file,
> database and logs. That database is your players, tournaments,
> results and money records. Take a backup first (see
> [Backups and restores](#backups-and-restores) and
> [Data and backups](10-data-and-backups.md)). Paths outside the
> service directories are kept and reported, so purge never deletes
> files elsewhere on disk — delete those manually if you mean to.

Plain `service uninstall` (no `--purge`) only deregisters the
service. Your config, database and logs stay where they are, so
reinstalling later picks up where you left off.

## Options: `--system`, `--user`, `--no-start`, `--config`, `--purge`

Every `service` subcommand accepts `--system` or `--user` to say
which registration you mean:

- `--user` (the default on Linux and macOS): a per-user service that
  starts at login and needs no administrator rights — a systemd user
  unit on Linux, a LaunchAgent on macOS.
- `--system`: a system-wide service that starts at boot, before
  anyone logs in — a systemd system unit on Linux, a LaunchDaemon on
  macOS. Needs `sudo` (Linux/macOS) or an elevated terminal
  (Windows).
- Windows has only the system-wide kind, so it is the default there.

Install has two extra options:

- `service install --no-start` registers and enables the service
  without starting it now. Start it later with `service start`.
- `service install --config <path>` points the service at a config
  file of your choosing. The file is created if it does not exist.

Uninstall has one:

- `service uninstall --purge` also deletes the config, database and
  logs (see the warning above).

Examples:

```sh
sudo poker-clock service install --system        # start at boot
poker-clock service install --no-start           # register only
poker-clock service install --config /path/to/config.toml
sudo poker-clock service status --system
sudo poker-clock service uninstall --system --purge
```

Always pass the same `--system`/`--user` scope to `status`, `start`,
`stop` and `uninstall` that you used at install, or you will be
looking at a different (probably nonexistent) registration.

## Upgrading

Install **never overwrites an existing config**. Re-running install
after replacing the binary is the upgrade path:

1. Replace the `poker-clock` binary with the new version (or install
   the new package).
2. Re-run `poker-clock service install` with the same scope
   (`--system` if that is what you installed).
3. It updates the registration and restarts the service. Your config
   and database are untouched, and an older database is upgraded in
   place on startup (see
   [Data and backups](10-data-and-backups.md#database-upgrades)).

On Windows, if you change the port in the config, re-run
`service install` so the firewall rule follows the new port (see
[Windows notes](#windows-notes)).

## Where things live, per operating system

| | Linux (systemd) | macOS (launchd) | Windows (Service) |
| --- | --- | --- | --- |
| Default install | per-user unit, starts at login, no sudo | LaunchAgent, starts at login, no sudo | system service, delayed auto-start at boot, needs Administrator |
| System-wide | `service install --system` (sudo): hardened unit, `DynamicUser`, starts at boot | `service install --system` (sudo): LaunchDaemon, starts at boot | — (already system-wide) |
| Registration | `~/.config/systemd/user/poker-clock.service` or `/etc/systemd/system/poker-clock.service` | `~/Library/LaunchAgents/com.pokerclock.server.plist` or `/Library/LaunchDaemons/…` | service `PokerClock` ("Poker Clock") in the SCM |
| Config | `~/.config/poker-clock/config.toml` or `/etc/poker-clock/config.toml` | `~/Library/Application Support/Poker Clock/config.toml` or `/Library/Application Support/Poker Clock/config.toml` | `%ProgramData%\Poker Clock\config.toml` |
| Database | `~/.local/state/poker-clock/` or `/var/lib/poker-clock/` | next to the config | `%ProgramData%\Poker Clock\data\` |
| Logs | journald: `journalctl [--user] -u poker-clock.service -f` | `~/Library/Logs/Poker Clock/poker-clock.log` (rotating; `/Library/Logs/…` for the daemon) | `%ProgramData%\Poker Clock\logs\poker-clock.log` (rotating) |
| Runs as | you (user unit) / a dynamic user (system unit) | you (agent) / `_pokerclock` service account (daemon; install refuses to run it as root) | virtual service account `NT SERVICE\PokerClock` |
| Restart on failure | `Restart=on-failure` | `KeepAlive` on crash | SCM recovery: restart after 5s/15s/60s |

`poker-clock service status` prints the actual paths for your
install, so check there before editing or backing anything up.

## Linux notes

- **Headless boxes:** a user service only runs while you have a
  session, unless you enable lingering:

  ```sh
  loginctl enable-linger $USER
  ```

  Without it, the clock stops when you log out and does not start at
  boot. For an always-on machine, either enable linger or install
  with `--system`.
- **System installs need a root-owned binary and config.** For
  `--system`, the binary and config must be root-owned and not
  group/world-writable; install refuses otherwise, because a system
  service executing a user-writable binary is a
  privilege-escalation path. Put the binary somewhere like
  `/usr/local/bin`.
- **Keep secrets out of the system config.** The system config is
  world-readable. Put secrets such as `ADMIN_PIN` in
  `poker-clock.env` next to the config, with mode `0600`; the unit
  loads it via `EnvironmentFile`.
- **The system unit is hardened** (`ProtectSystem=strict`,
  `PrivateTmp`, `NoNewPrivileges`, empty capability set unless you
  configure a port below 1024, only the data directory writable).
  Keep the database in `/var/lib/poker-clock`; a database path
  elsewhere will not be writable by the service.
- **Logs** go to the journal:

  ```sh
  journalctl --user -u poker-clock.service -f   # user unit
  journalctl -u poker-clock.service -f          # system unit
  ```

- If systemd is unavailable, install still writes the config and
  unit and tells you how to finish by hand.

## macOS notes

- **LaunchAgent (default)** starts at login and runs as you. It is
  the right default for a laptop or desktop that sleeps.
- **LaunchDaemon (`--system`)** starts at boot and serves before
  anyone logs in. Use it for an always-on machine.
- **Local Network permission:** on first start, macOS may ask for
  Local Network permission for the binary (System Settings →
  Privacy & Security → Local Network). Grant it — LAN access and the
  `pokerclock.local` name need it. If phones cannot reach the clock
  or the `.local` name does not resolve, check this setting first.
- **The daemon never runs as root.** `--system` requires a hidden
  `_pokerclock` service account; install refuses to run the daemon
  as root and prints the exact `dscl` commands to create the
  account. It chowns the data/log directories and the config
  (mode `0600`) to that account.

## Windows notes

- **Use an elevated terminal** for install and uninstall:
  PowerShell → Run as Administrator.
- **Firewall rules** are added at install and removed at uninstall
  (only rules Poker Clock created):
  - **"Poker Clock"** — inbound TCP on your configured port, plus
    the plain-HTTP TV port when TLS is on.
  - **"Poker Clock (mDNS)"** — inbound UDP 5353, so
    `pokerclock.local` can be advertised.
  
  Both are limited to the private/domain profiles and scoped to the
  poker-clock binary. If you change the port in the config, re-run
  `service install` so the rule follows.
- **Runs as a virtual service account,** `NT SERVICE\PokerClock`.
  Install fails rather than falling back to LocalSystem.
- **Protected data directory:** the `%ProgramData%\Poker Clock`
  directories get a protected ACL (SYSTEM/Administrators/service
  account only). A pre-existing config there that non-admin users
  can write is refused, in case it was pre-planted.
- **Logs:** there is no console or Event Log source. The rotating
  log file at `%ProgramData%\Poker Clock\logs\poker-clock.log` is
  the log, and the generated config points at it — do not remove
  the `[logging] file` lines from the config, or you will have no
  logs at all.

## Editing the config

1. Find your config path with `poker-clock service status` (or see
   the table above).
2. Edit the file. See [Configuration](03-configuration.md) for every
   key.
3. Restart the service so it picks the change up:

   ```sh
   poker-clock service stop
   poker-clock service start
   ```

   Add `--system` (and `sudo`/an elevated terminal) if that is how
   you installed it.

On Linux `--system` installs, remember that secrets belong in
`poker-clock.env` next to the config, not in the config itself (see
[Linux notes](#linux-notes)). On Windows, keep the `[logging] file`
lines (see [Windows notes](#windows-notes)).

## One server per database

Only one Poker Clock process may use a database at a time. While the
service is running, a second copy pointed at the same database
refuses to start and says so (single-instance lock). This protects
your data from two clocks writing at once.

If you see that refusal:

- Check whether the service is already running:
  `poker-clock service status`.
- If you meant to run a one-off copy, stop the service first, or
  point the copy at a different database.
- The same lock is why `restore` refuses while a server holds the
  database — stop the service before restoring (see below).

## Health checks

`poker-clock healthcheck` asks a running instance whether it is
healthy and reports the answer as an exit code:

```sh
poker-clock healthcheck                          # checks http://127.0.0.1:<port>/health
poker-clock healthcheck --url http://127.0.0.1:3000/health
```

- Exit `0` (and prints `ok`) if the instance answers `/health` with
  HTTP 200; a non-zero exit otherwise.
- With no `--url`, the port is derived from your config/flags, so
  the check follows a configured port.
- The URL must be plain `http://`. An HTTPS URL is refused — the
  self-signed LAN certificate cannot be verified by a bare
  healthcheck. When TLS is on, point the check at the plain-HTTP
  listener (the TV port, default `3001`) instead.

Use it wherever something supervises the process:

- **Docker:** the published image and the compose example wire the
  container healthcheck to `poker-clock healthcheck`. If you change
  the port, use the `PORT` environment variable (not a `--port`
  flag) so the healthcheck derives the same port. See
  [Data and backups](10-data-and-backups.md#docker-volumes).
- **systemd / scripts:** call `poker-clock healthcheck` and branch
  on the exit code, the same way you would with
  `service status` (0 running, 3 installed but not running,
  4 not installed).

## Backups and restores

- **Back up any time, even while the service is running:**

  ```sh
  poker-clock backup              # creates ./poker-clock-backup-<timestamp>
  poker-clock backup /path/to/bundle
  ```

  The bundle is a consistent snapshot of the database plus the PIN
  secret and TLS files. See
  [Data and backups](10-data-and-backups.md#back-up-the-whole-bundle)
  for what is inside and how to point the command at the service's
  database/config.
- **Restore only with the service stopped.** Restore refuses while a
  server holds the database:

  ```sh
  poker-clock service stop
  poker-clock restore /path/to/bundle --force
  poker-clock service start
  ```

  > **Warning:** `--force` overwrites the existing database. The
  > records currently in it are replaced by the bundle's. Back up
  > the current database first if there is anything in it you might
  > want back. Details and the PIN-secret rules are in
  > [Data and backups](10-data-and-backups.md#restore-a-bundle).

## Stopping during a tournament

You can stop the service mid-tournament — for an upgrade, a config
change, or a reboot. Clock state is persisted in the database, and
the tournament resumes from the database on the next start.

1. Stop the service (`poker-clock service stop`, with `--system` if
   needed), or just reboot; the service stops gracefully.
2. Do your upgrade or edit.
3. Start the service again and reopen the control room and clock
   screens. Screens reconnect on their own; the tournament is where
   you left it.

Still, do upgrades and config edits between games when you can —
players staring at a frozen clock screen will not care how clean
the resume is. For running the event itself, see
[Running the clock](06-running-the-clock.md).

---
[← Manual home](README.md) · [Previous: Configuration](03-configuration.md) · [Next: Tournaments](05-tournaments.md)
