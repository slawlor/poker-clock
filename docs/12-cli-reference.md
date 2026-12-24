# CLI reference

Complete reference for the `poker-clock` command line. This page is
generated from the actual CLI; `poker-clock --help` and
`poker-clock <command> --help` on your installed binary are
authoritative if they ever differ. Where the installers put a man page
in place (the Linux `.deb`/`.rpm` and the macOS `.pkg`), `man
poker-clock` shows the same reference.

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

With no subcommand, Poker Clock serves — `poker-clock --port 8080` is
the same as `poker-clock serve --port 8080`.

**Settings precedence:** command-line flag > environment variable >
config file > built-in default. See [Configuration](03-configuration.md)
for the config file itself.

**Flags go after the subcommand.** Serve flags placed before a
subcommand would be silently ignored, so they are rejected:

```sh
poker-clock --admin-pin 9999 serve   # error: flags before the 'serve' subcommand
poker-clock serve --admin-pin 9999   # correct
poker-clock --admin-pin 9999         # also correct: no subcommand = serve
```

Environment variables are exempt: `ADMIN_PIN=9999 poker-clock serve`
works.

**Boolean options** that show an optional value in `--help` accept
three forms: the bare flag means true, or give the value explicitly:

```sh
poker-clock serve --tls
poker-clock serve --tls=true
poker-clock serve --tls=false
```

This applies to `--tls`, `--http-admin`, `--mdns`, `--no-mdns`,
the module flags (`--tournaments`, `--cash`, `--credit`,
`--seasons`, `--casting`) and `--update-check`. Boolean environment variables accept
`1/true/yes/on` and `0/false/no/off`.

**`--no-*` overrides.** `--no-tls`, `--no-http-admin`, `--no-mdns`,
the module `--no-*` flags and `--no-update-check` override both
the config file
and the corresponding environment variable, so they work as an escape
hatch in service units and compose files that set the variable. If
both spellings are given, the `--no-*` form wins. For module
switches an empty env value (`CASH_ENABLED=`) means unset, and a
module flag overrides even an unparsable env value without parsing
it; an unparsable value with no flag is a startup error naming the
variable.

**Exit codes.** Commands exit `0` on success and non-zero on error,
with the error on stderr, except `service status`, which is scriptable
(0 running, 3 installed but not running, 4 not installed), and
argument-parsing errors, which exit `2` with usage text. Logs go to
stderr; stdout carries the listening line, `run`-mode URLs/QR code and
subcommand output.

## Server options

These options are accepted by the bare invocation, `serve`, `run`, and
`config check`. Defaults below are the built-in defaults, before any
config file, environment variable or flag.

| Flag | Environment | Default | Purpose |
| --- | --- | --- | --- |
| `--config <path>` | `POKER_CLOCK_CONFIG` | discovered | TOML config file to load. Discovery: `./poker-clock.toml`, then the per-user, then the system config location. |
| `--no-config` | — | off | Do not load any config file; flags/env/defaults only. |
| `--bind <address>` | `BIND_ADDRESS` | `0.0.0.0` | Network interface to listen on. `127.0.0.1` restricts access to this machine (and skips mDNS). |
| `-p`, `--port <port>` | `PORT` | `3000` | HTTP and WebSocket port. `0` lets the OS assign a free port (`config check` warns: clients and healthcheck cannot know it in advance). |
| `--database-path <path>` | `DATABASE_PATH` | `./poker-clock.db` | SQLite file. The containing directory must be writable. |
| `--ephemeral` | — | off | Use in-memory SQLite and discard all data on exit. Takes no single-instance lock. |
| `--admin-pin <pin>` | `ADMIN_PIN` | unset | Require a PIN for the admin pages and data-changing API calls. An empty PIN is a startup error, never "no PIN". Prefer the env var so the PIN stays out of process listings. |
| `--tls [<bool>]` | `TLS` | off | Serve HTTPS instead of HTTP. Without `--tls-cert`/`--tls-key`, a self-signed certificate is generated on first run and reused. Needed for the PWA install prompt on a LAN (secure context). |
| `--no-tls` | — | — | Do not serve HTTPS; overrides config/env. |
| `--tls-cert <path>` | `TLS_CERT` | unset | Your own TLS certificate PEM file (e.g. from mkcert). Implies `--tls`; requires `--tls-key` (either may come from config). |
| `--tls-key <path>` | `TLS_KEY` | unset | Your own TLS private key PEM file. Implies `--tls`; requires `--tls-cert`. |
| `--tls-dir <path>` | `TLS_DIR` | `tls/` next to the database | Directory holding the generated self-signed `cert.pem`/`key.pem`. |
| `--tls-regenerate` | — | off | Regenerate the self-signed certificate. Devices must re-trust it. |
| `--http-port <port>` | `HTTP_PORT` | `3001` | With `--tls`, also serve plain HTTP on this port for TV displays, which cannot click through self-signed warnings. Public/read-only (admin pages, login, mutations and admin-only reads refused) unless `--http-admin` is given. `0` disables the HTTP listener. Must differ from `--port`. |
| `--http-admin [<bool>]` | `HTTP_ADMIN` | off | Also allow admin pages, login and mutations on the plain-HTTP listener. The PIN and session cookie would cross the LAN in cleartext, and a sniffed session is valid on the HTTPS side too — only enable on a network you fully trust. Without `--tls`, HTTP is the only listener and admin works there as before. |
| `--no-http-admin` | — | — | Do not allow admin on the plain-HTTP listener; overrides config. |
| `--mdns-name <name>` | `MDNS_NAME` | `pokerclock` | mDNS/Bonjour host name to advertise, so devices can use e.g. `https://pokerclock.local:3000`. A single label; `.local` is added for you. Best effort: if multicast is blocked, startup continues and the IP URLs still work. |
| `--mdns [<bool>]` | `MDNS_ENABLED` | on | Advertise an mDNS/Bonjour name; overrides config. |
| `--no-mdns [<bool>]` | `NO_MDNS` | — | Do not advertise an mDNS/Bonjour name; overrides config/env. Setting the `NO_MDNS` env var also disables it. |
| `--tournaments [<bool>]` | `TOURNAMENTS_ENABLED` | on | Tournaments module: clock, profiles/templates, structure planner, seating, custom-sounds admin. When off, its pages/routes return 404, the UI hides them, exports omit tournament data, and seasons/casting turn off with it; existing data is kept. |
| `--no-tournaments` | — | — | Disable the tournaments module; overrides config/env. |
| `--cash [<bool>]` | `CASH_ENABLED` | on | Cash-game module: cash sessions with seats, waitlist, buy-ins, top-ups, cash-outs. When off, cash routes return 404, the UI hides cash, and exports omit cash data; existing data is kept. |
| `--no-cash` | — | — | Disable the cash-game module; overrides config/env. |
| `--credit [<bool>]` | `CREDIT_ENABLED` | off | Enable the optional host credit ledger module. When off, credit routes return 404, the admin UI hides credit entirely, and exports omit credit data; existing credit data is left untouched. See [Credit ledger](08-credit-ledger.md). |
| `--no-credit` | — | — | Disable the credit ledger module; overrides config/env. |
| `--seasons [<bool>]` | `SEASONS_ENABLED` | on | Seasons module: points formulas and standings. Needs tournaments; with tournaments off, seasons are off too (startup warns). |
| `--no-seasons` | — | — | Disable the seasons module; overrides config/env. |
| `--casting [<bool>]` | `CASTING_ENABLED` | on | Casting module: send the clock to a TV. Needs tournaments; with tournaments off, casting is off too (startup warns). |
| `--no-casting` | — | — | Disable the casting module; overrides config/env. |
| `--log-level <level>` | `LOG_LEVEL` | `info` | Log level: `error`, `warn`, `info`, `debug` or `trace`. Logs go to stderr (plus the log file, if set). |
| `--log-filter <directives>` | `RUST_LOG` | unset | `RUST_LOG`-style filter directives, e.g. `poker_clock=debug,mdns_sd=warn`. Overrides `--log-level` and the config's `[logging] level`/`filter`. |
| `--log-format <format>` | `LOG_FORMAT` | `text` | Log format: `text` or `json`. |
| `--log-file <path>` | `LOG_FILE` | unset | Also append log lines to this file. Parent directories are created; rotates at 10 MiB keeping 3 backups. A file that cannot be opened fails startup. |
| `--update-check [<bool>]` | `UPDATE_CHECK` | on | Check GitHub Releases once a day for a newer version and show a banner in Admin. One unauthenticated HTTPS GET; nothing is downloaded automatically. |
| `--no-update-check` | — | — | Never check for updates (fully offline host). |
| `-h`, `--help` | — | — | Print help. Available on every command. |
| `-V`, `--version` | — | — | Print version (top level only; see also [`version`](#version)). |

Use either a database path or `--ephemeral`:
`database_path = ":memory:"` in a config file is an error, because it
would silently lose data on restart.

## `serve`

```text
poker-clock serve [OPTIONS]
```

Persistent server — the default, and the same as no subcommand. Takes
all [server options](#server-options). Fails fast if the port is taken
or another instance already holds the database lock. This is what the
installed service runs. Stop it with Ctrl-C (or `service stop`); a
tournament in progress resumes from the database on the next start.

## `run`

```text
poker-clock run [OPTIONS]
```

One-time foreground game night. Takes all
[server options](#server-options), plus:

| Flag | Purpose |
| --- | --- |
| `--no-qr` | Do not print the terminal QR code. |
| `--no-open` | Do not open the admin page in the default browser. |

Differences from `serve`:

- Uses a persistent per-user database by default (unless you set a
  database path or `--ephemeral`), so results survive the night.
- If the port is busy and you did not pin `--port`, it falls back to
  the next free port (up to 20 tries) and logs which port it took.
- Prints LAN URLs and a terminal QR code for the admin page, and opens
  the admin page in your browser. Press Ctrl-C to stop.
- TLS is off unless configured or flagged.

See [Quick start](02-quick-start.md).

## `config`

```text
poker-clock config <COMMAND>
```

Inspect or create the TOML config file.

### `config init`

```text
poker-clock config init [--path <path>] [--service] [--force]
```

Writes a commented example config. Refuses to overwrite an existing
file without `--force`.

| Flag | Purpose |
| --- | --- |
| `--path <path>` | Where to write. Default: the per-user config location; with `--service`, the system/service location. |
| `--service` | Use the system/service config and state locations. |
| `--force` | Overwrite an existing file. |

### `config check`

```text
poker-clock config check [OPTIONS]
```

Parses and validates the config that would be loaded, including
flag/env overrides — the same layer `serve` uses — and prints the
effective bind, port and database. Takes all
[server options](#server-options), so you can test an override without
starting the server: `poker-clock config check --port 8080`. Exits
non-zero and lists every error if the configuration is invalid.

### `config path`

```text
poker-clock config path [--config <path>] [--no-config]
```

Prints which config file would be loaded. `--config` (env
`POKER_CLOCK_CONFIG`) tests a specific file; `--no-config` reports
that none would be loaded.

## `backup`

```text
poker-clock backup [OPTIONS] [PATH]
```

Writes a consistent backup bundle: database snapshot, PIN secret and
TLS directory. Safe to run while the server is serving.

| Argument / flag | Purpose |
| --- | --- |
| `[PATH]` | Bundle directory to create. Default: `./poker-clock-backup-<timestamp>`. |
| `--config <path>` | Config file to load (env `POKER_CLOCK_CONFIG`; default: discovered). |
| `--no-config` | Do not load any config file. |
| `--database-path <path>` | SQLite file to back up; overrides config/env (env `DATABASE_PATH`). |
| `-p`, `--port <port>` | Port for healthcheck URL derivation (env `PORT`). |

Symlinked cert/key files are copied by content; any skipped entries
are named in the bundle's `MANIFEST.txt`.

> **Warning:** a backup contains player emails, notes, sessions and —
> if present — the credit ledger. Treat it as private. See
> [Data and backups](10-data-and-backups.md).

## `restore`

```text
poker-clock restore [OPTIONS] <PATH>
```

Restores a backup bundle created by [`backup`](#backup). Refuses while
a server holds the database — stop the server (or service) first.
Files are replaced atomically without following symlinks.

| Argument / flag | Purpose |
| --- | --- |
| `<PATH>` | Backup bundle directory to restore from. Required. |
| `--force` | Overwrite an existing database. Also removes an old PIN secret that does not match the bundle, so a fresh one is generated (everyone logs in again). Without `--force`, restore refuses to silently keep a mismatched secret. |
| `--config <path>` | Config file to load (env `POKER_CLOCK_CONFIG`; default: discovered). |
| `--no-config` | Do not load any config file. |
| `--database-path <path>` | SQLite file to restore over; overrides config/env (env `DATABASE_PATH`). |
| `-p`, `--port <port>` | Port for healthcheck URL derivation (env `PORT`). |

## `healthcheck`

```text
poker-clock healthcheck [--url <url>] [OPTIONS]
```

Checks a running instance's `/health` endpoint. Prints `ok` and exits
`0` when it answers HTTP 200; exits non-zero with the reason
otherwise. This is what the Docker `HEALTHCHECK` runs.

| Flag | Purpose |
| --- | --- |
| `--url <url>` | Full health URL to check. Default: derived from config/flags, `http://127.0.0.1:<port>/health`. Must start with `http://` — HTTPS URLs are refused, since a self-signed LAN certificate cannot be verified by a bare check. With `--tls`, point it at the plain-HTTP listener, e.g. `--url http://127.0.0.1:3001/health`. |
| `--config <path>` | Config file to load for URL derivation (env `POKER_CLOCK_CONFIG`; default: discovered). |
| `--no-config` | Do not load any config file. |
| `--database-path <path>` | SQLite file; overrides config/env (env `DATABASE_PATH`). |
| `-p`, `--port <port>` | Port for healthcheck URL derivation (env `PORT`). |

## `service`

```text
poker-clock service <COMMAND>
```

Installs and manages the OS service (systemd on Linux, launchd on
macOS, Windows Service) that runs `serve` at boot or login. See
[Running as a service](04-running-as-a-service.md) for locations per
platform.

Every `service` subcommand accepts:

| Flag | Purpose |
| --- | --- |
| `--system` | System-wide service. Needs sudo (Linux/macOS) or an elevated terminal (Windows, where the service is always system-wide). |
| `--user` | Per-user service. The default on Linux/macOS. |

### `service install`

```text
poker-clock service install [--system|--user] [--config <path>] [--no-start]
```

Registers the service, creating the platform config/data directories
if needed, enables it at boot/login, and starts it. An existing config
is never overwritten. Re-running upgrades the registration in place
and restarts the service — that is the upgrade path after replacing
the binary, and how firewall rules follow a port change on Windows.

| Flag | Purpose |
| --- | --- |
| `--config <path>` | Config file the service should use (env `POKER_CLOCK_CONFIG`). Default: the platform service location; created if absent. |
| `--no-start` | Register and enable, but do not start now. |

### `service uninstall`

```text
poker-clock service uninstall [--system|--user] [--purge]
```

Stops and deregisters the service. Config, data and logs are kept
unless `--purge` is given.

| Flag | Purpose |
| --- | --- |
| `--purge` | Also delete the config file, database and logs. Paths outside the service directories are kept and reported. |

> **Warning:** `--purge` deletes the database. Take a
> [`backup`](#backup) first if you might want the data back.

### `service start` / `service stop`

```text
poker-clock service start [--system|--user]
poker-clock service stop [--system|--user]
```

Start or stop the installed service. A stopped service stays installed
and starts again at boot/login. After editing the config, restart with
`stop` then `start`.

### `service status`

```text
poker-clock service status [--system|--user]
```

Shows installed/running state and the config, data and log locations.
Exit codes are scriptable:

| Exit code | Meaning |
| --- | --- |
| `0` | Installed and running. |
| `3` | Installed but not running. |
| `4` | Not installed (or state could not be determined). |

## `version`

```text
poker-clock version
poker-clock --version
poker-clock -V
```

Prints the version, e.g. `poker-clock 0.9.0`, and exits.

## `generate` (hidden)

```text
poker-clock generate man
poker-clock generate completions <SHELL>
```

Hidden build-time helper, used by the Linux/macOS packaging; it does
not appear in `poker-clock --help`. Both forms write to stdout.

| Command | Purpose |
| --- | --- |
| `generate man` | Writes the `poker-clock(1)` man page (roff) to stdout, e.g. `poker-clock generate man > poker-clock.1`. The `.deb`, `.rpm` and macOS `.pkg` install this page, so `man poker-clock` works after installing one of those. |
| `generate completions <SHELL>` | Writes shell completions for `<SHELL>` to stdout. `<SHELL>` is one of `bash`, `elvish`, `fish`, `powershell`, `zsh`. The Linux packages install the bash/zsh/fish completions; the macOS package does the same. |

---
[← Manual home](README.md) · [Previous: Troubleshooting](11-troubleshooting.md)
