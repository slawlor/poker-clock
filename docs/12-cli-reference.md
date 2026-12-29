# CLI reference

Complete reference for the `poker-clock` CLI. `poker-clock --help`, `poker-clock <command> --help`, and `man poker-clock` (installed by Linux/macOS packages) are generated directly from the binary.

- [Usage and rules that apply everywhere](#usage-and-rules-that-apply-everywhere)
- [Server options](#server-options)
- [`serve`](#serve)
- [`run`](#run)
- [`config`](#config)
- [`backup`](#backup)
- [`restore`](#restore)
- [`healthcheck`](#healthcheck)
- [`service`](#service)
- [`version`](#version)
- [`generate` (hidden)](#generate-hidden)

## Usage and rules that apply everywhere

```text
poker-clock [OPTIONS] [COMMAND]
```

- **Default command:** Running with no subcommand runs `serve`.
- **Precedence:** CLI flag > environment variable > config file > default (see [Configuration](03-configuration.md)).
- **Flag placement:** Put flags **after** the subcommand (`poker-clock serve --port 8080`, not `poker-clock --port 8080 serve`). Env vars work anywhere.
- **Booleans:** Flags accept `--tls`, `--tls=true`, `--tls=false`, or `--no-tls`. Env vars accept `1/true/yes/on` or `0/false/no/off`. `--no-*` flags override both config and env vars (and win if paired with the positive flag). Empty module env vars (`CASH_ENABLED=`) mean unset.
- **Streams & exit codes:** Logs go to stderr; structured/user output goes to stdout. Commands exit `0` on success, `2` on usage errors, and non-zero on failure (`service status` exits `0` running, `3` stopped, `4` not installed).

## Server options

Accepted by bare `poker-clock`, `serve`, `run`, and `config check`:

| Flag | Env var | Default | Purpose |
| --- | --- | --- | --- |
| `--config <path>` | `POKER_CLOCK_CONFIG` | discovered | TOML config file (`--no-config` disables all config loading) |
| `--bind <address>` | `BIND_ADDRESS` | `0.0.0.0` | Listen IP (`127.0.0.1` for local only; skips mDNS) |
| `-p`, `--port <port>` | `PORT` | `3000` | Main HTTP/WebSocket port (`0` = OS-assigned) |
| `--database-path <path>` | `DATABASE_PATH` | `./poker-clock.db` | SQLite file path (`run` defaults to per-user dir) |
| `--ephemeral` | — | off | In-memory SQLite; discards all data on exit (no lock) |
| `--admin-pin <pin>` | `ADMIN_PIN` | unset | Admin PIN (empty = startup error; prefer env var) |
| `--tls [<bool>]` / `--no-tls` | `TLS` | off | Serve HTTPS (generates self-signed cert if no cert/key given) |
| `--tls-cert <path>` / `--tls-key <path>` | `TLS_CERT` / `TLS_KEY` | unset | Custom PEM cert and key (paired; implies `--tls`) |
| `--tls-dir <path>` | `TLS_DIR` | `tls/` next to DB | Directory for generated `cert.pem` / `key.pem` |
| `--tls-regenerate` | — | off | Regenerate self-signed cert (devices must re-trust) |
| `--http-port <port>` | `HTTP_PORT` | `3001` | Read-only plain-HTTP TV port under `--tls` (`0` disables) |
| `--http-admin [<bool>]` / `--no-http-admin` | `HTTP_ADMIN` | off | Allow admin over plain HTTP under `--tls` (cleartext PIN) |
| `--mdns [<bool>]` / `--no-mdns [<bool>]` | `MDNS_ENABLED` / `NO_MDNS` | on | Advertise `<name>.local` via mDNS/Bonjour |
| `--mdns-name <name>` | `MDNS_NAME` | `pokerclock` | Single host label (`.local` appended) |
| `--tournaments [<bool>]` / `--no-tournaments` | `TOURNAMENTS_ENABLED` | on | Tournaments module (clock, profiles, seating, sounds, event credit) |
| `--cash [<bool>]` / `--no-cash` | `CASH_ENABLED` | on | Cash-game sessions and cash drawer |
| `--credit [<bool>]` / `--no-credit` | `CREDIT_ENABLED` | off | Optional host credit ledger |
| `--seasons [<bool>]` / `--no-seasons` | `SEASONS_ENABLED` | on | Seasons and standings (requires tournaments) |
| `--casting [<bool>]` / `--no-casting` | `CASTING_ENABLED` | on | Cast to Chromecast / Google TV (requires tournaments) |
| `--log-level <level>` | `LOG_LEVEL` | `info` | `error`, `warn`, `info`, `debug`, or `trace` |
| `--log-filter <directives>` | `RUST_LOG` | unset | `RUST_LOG`-style per-target filter (overrides `--log-level`) |
| `--log-format <format>` | `LOG_FORMAT` | `text` | `text` or `json` |
| `--log-file <path>` | `LOG_FILE` | unset | Rotating log file (10 MiB, 3 backups) |
| `--update-check [<bool>]` / `--no-update-check` | `UPDATE_CHECK` | on | Daily GitHub Releases check for Admin banner |
| `-h`, `--help` / `-V`, `--version` | — | — | Help or version |

## `serve`

```text
poker-clock serve [OPTIONS]
```

Persistent server (same as bare `poker-clock`). Accepts all [server options](#server-options). Fails fast on port or database-lock conflicts.

## `run`

```text
poker-clock run [OPTIONS] [--no-qr] [--no-open]
```

Interactive game-night mode. Accepts all [server options](#server-options) plus `--no-qr` (skip terminal QR) and `--no-open` (skip opening browser). Defaults to a persistent per-user database, falls back up to 20 ports if port 3000 is busy (unless `--port` is pinned), and prints LAN URLs. See [Quick start](02-quick-start.md).

## `config`

- `poker-clock config init [--path <path>] [--service] [--force]` — write a commented example config (`--force` overwrites).
- `poker-clock config check [OPTIONS]` — validate config + flag/env overrides and print effective settings.
- `poker-clock config path [--config <path>] [--no-config]` — print the config file that would load.

## `backup`

```text
poker-clock backup [--config <path> | --no-config] [--database-path <path>] [PATH]
```

Creates a consistent backup bundle (DB snapshot, PIN secret, TLS files, `MANIFEST.txt`) at `PATH` (default `./poker-clock-backup-<timestamp>`). Safe while serving. See [Data and backups](10-data-and-backups.md).

## `restore`

```text
poker-clock restore [--force] [--config <path> | --no-config] [--database-path <path>] <PATH>
```

Restores a backup bundle atomically (refuses while a server holds the DB lock). `--force` overwrites an existing database and removes a mismatched PIN secret.

## `healthcheck`

```text
poker-clock healthcheck [--url <http-url>] [--config <path> | --no-config] [-p <port>]
```

Checks `http://127.0.0.1:<port>/health` (or `--url`; plain HTTP only). Prints `ok` and exits `0` on HTTP 200.

## `service`

Manage the OS service (`systemd`, `launchd`, or Windows Service). Every subcommand accepts `--user` (default on Linux/macOS) or `--system` (boot-time; only mode on Windows):

- `poker-clock service install [--system|--user] [--config <path>] [--no-start]` — register, enable, and start (re-running upgrades in place without overwriting config).
- `poker-clock service uninstall [--system|--user] [--purge]` — stop and deregister (`--purge` also deletes config, DB, and logs inside service dirs).
- `poker-clock service start|stop [--system|--user]` — start or stop.
- `poker-clock service status [--system|--user]` — print state/paths and exit `0` (running), `3` (stopped), or `4` (not installed).

See [Running as a service](04-running-as-a-service.md).

## `version`

```text
poker-clock version
```

Prints `poker-clock <version>` (same as `-V` / `--version`).

## `generate` (hidden)

Build-time packaging helpers (write to stdout):

- `poker-clock generate man` — roff man page (`poker-clock(1)`).
- `poker-clock generate completions <bash|elvish|fish|powershell|zsh>` — shell completion script.

---
[← Manual home](README.md) · [Previous: Troubleshooting](11-troubleshooting.md) · [Next: Cash games](13-cash-games.md)
