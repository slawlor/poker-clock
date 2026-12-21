# Configuration

Poker Clock runs happily with no configuration at all: start it
and it listens on port 3000 with a database next to where you ran
it (or in the per-user location in `run` mode — see
[Quick start](02-quick-start.md#where-your-data-lives)). This
chapter is for when you want to change something: a different
port, an admin PIN, HTTPS, a log file, which feature modules
run, or turning the update check off.

Every setting can be given three ways — a command-line flag, an
environment variable, or a TOML config file — and this chapter
covers how they interact, where the config file lives, and every
setting in turn. The same flags are listed compactly in the
[CLI reference](12-cli-reference.md).

## Precedence

Settings resolve with this precedence, highest first:

1. **Command-line flag** — for example `--port 8080`
2. **Environment variable** — for example `PORT=8080`
3. **Config file** — for example `port = 8080` under `[server]`
4. **Built-in default** — for example port `3000`

```sh
# Config file says port = 8080, environment says 9000,
# flag says 7000  →  the server listens on 7000.
PORT=9000 poker-clock --port 7000
```

With no config file present, behaviour is exactly the
flag/env-only behaviour. The startup banner names the config file
used (if any) and how many of its keys a flag or environment
variable overrode, so you can always tell which layer won.

Two refinements worth knowing:

- A config value that a flag or environment variable overrides is
  not parsed or validated at all. A stale bad value in the file
  will not fail startup while you are overriding it — but it will
  bite again once you stop overriding it, so fix it in the file.
- The `--no-*` flags (`--no-tournaments`, `--no-cash`,
  `--no-credit`, `--no-seasons`, `--no-casting`, `--no-tls`,
  `--no-mdns`, `--no-http-admin`, `--no-update-check`) override
  both the config
  file and the corresponding environment variable. They are an
  escape hatch for service units and compose files that set the
  environment variable: adding `--no-credit` to the command line
  wins over `CREDIT_ENABLED=1` in the unit. If both spellings are
  given (`--credit --no-credit`), the `--no-*` form wins.

### Boolean spellings

Boolean **environment variables** accept the usual spellings,
case-insensitively: `1`, `true`, `yes`, `on` (also `y`, `t`) for
true, and `0`, `false`, `no`, `off` (also `n`, `f`) for false.
Anything else is a startup error naming the variable — a typo
like `CREDIT_ENABLED=treu` fails loudly instead of silently
meaning "off". For the module switches (`*_ENABLED`) two
refinements apply: an empty value (`CASH_ENABLED=`, common in
templated service units) means unset, and a module flag —
`--no-cash` above all — overrides the environment without the
value being parsed at all, so the escape hatch rescues even a
typo'd value.

Boolean **flags** work bare or with an explicit value:
`--tls` means true, `--tls=false` means false. The `--no-*`
forms above are usually clearer for turning something off.

In the **config file**, booleans are TOML booleans — write
`credit = true`, not `credit = "true"`. A quoted string where a
boolean belongs is a parse error.

## Where the config file lives

The config file is TOML. Every key is optional, and **unknown
keys are errors** — a typo like `prot = 8080` fails startup with
the file and key named, instead of being silently ignored. Files
larger than 1 MiB are refused.

Discovery order — the first file that exists wins:

1. The path given by `--config <path>` or the
   `POKER_CLOCK_CONFIG` environment variable. An explicit path
   **must exist**; a missing one is a startup error, not a
   fall-through to discovery.
2. `./poker-clock.toml` in the working directory.
3. The per-user location.
4. The system location.

| | Linux | macOS | Windows |
| --- | --- | --- | --- |
| Per-user | `$XDG_CONFIG_HOME/poker-clock/config.toml`, or `~/.config/poker-clock/config.toml` | `~/Library/Application Support/Poker Clock/config.toml` | `%APPDATA%\Poker Clock\config.toml` |
| System | `/etc/poker-clock/config.toml` | `/Library/Application Support/Poker Clock/config.toml` | `%ProgramData%\Poker Clock\config.toml` |

On Linux, `$XDG_CONFIG_HOME` is honoured only when it is an
absolute path (per the XDG specification); a relative value is
ignored and `~/.config` is used instead.

Pass `--no-config` to load no config file at all — flags,
environment and defaults only. `--config` and `--no-config`
together are an error.

### The working-directory trust warning

> ⚠️ `./poker-clock.toml` in the working directory is trusted
> wholesale. It can set the admin PIN, the database/TLS/log
> paths, the bind address and the modules. Only run the binary in
> directories you trust — not inside an extracted archive someone
> sent you or a shared folder — or pass `--config <path>` /
> `--no-config` to take the working directory out of the picture.

When a working-directory config sets security-relevant keys
(`admin_pin`, `database_path`, `bind`, `tls_cert`, `tls_key`,
`tls_dir`, `log_file`, the module switches, `http_admin`) that you have not
overridden, startup prints a loud warning naming them. The
warning goes to stderr unconditionally, so log filtering cannot
hide it.

### Relative paths

Relative paths **in the config file** (`database_path`,
`tls.cert`, `tls.key`, `tls.dir`, `logging.file`) resolve
relative to the **config file's directory**, not the working
directory. So a config at `/etc/poker-clock/config.toml` with
`database_path = "game.db"` means `/etc/poker-clock/game.db`,
wherever you start the binary from. Relative paths given by flag
or environment variable resolve against the working directory, as
usual.

## Creating and checking a config file

Three subcommands manage the file:

```sh
poker-clock config init            # commented example, per-user location
poker-clock config init --service  # system/service locations
poker-clock config check           # validate what would be loaded
poker-clock config path            # which file would be loaded
```

**`config init`** writes a commented example config (the same
text as [the annotated example](#annotated-example) below) with
the database path filled in for your platform, creates the
config directory (and, for the default locations, the state
directory) if needed, and prints where it wrote the file and
where the database will live. It refuses to
overwrite an existing file; pass `--force` to replace it.

> ⚠️ `config init --force` replaces the whole file. If your
> existing config holds an admin PIN or custom paths, copy it
> aside first.

`config init --path <path>` writes to a location of your
choosing instead. Note that the `database_path` written into the
file still points at the per-user (or, with `--service`, the
service) state directory, not next to your custom config path —
edit it if you want the database somewhere else.

**`config check`** parses and validates exactly what `serve`
would run with, including the flag/environment override layer.
It prints the config file used, any warnings, and the effective
bind, port, database, whether an admin PIN is set (never the PIN
itself), and whether TLS is on — then `ok`, or the list of
errors with a non-zero exit. Run it after every config edit,
before restarting a service:

```sh
poker-clock config check
poker-clock config check --port 8080   # check with an override applied
```

**`config path`** prints the file that would be loaded, or
`none — using flags/env/defaults` when no file would be found.
It honours `--config` / `POKER_CLOCK_CONFIG` and `--no-config`,
so it answers "what will *this* invocation load?", not just
"what exists?".

## Annotated example

This is the example shipped in the repo as
`docs/poker-clock.example.toml` and written by `config init`
(with the database path filled in for your platform). Every key
is shown with its default; delete or comment out anything you do
not need.

```toml
# poker-clock configuration — every key is optional.
# Precedence: command-line flag > environment variable > this file > default.
# Relative paths resolve relative to this file's directory.

[server]
bind = "0.0.0.0"          # --bind / BIND_ADDRESS
port = 3000               # --port / PORT
database_path = "/var/lib/poker-clock/poker-clock.db"  # --database-path / DATABASE_PATH
# admin_pin = "..."       # --admin-pin / ADMIN_PIN — prefer the env var.
                          # A system service config may be readable by
                          # other local users; on Linux put ADMIN_PIN in
                          # poker-clock.env next to this file instead.

[tls]
enabled = false           # --tls / TLS
# cert = "/path/cert.pem" # --tls-cert / TLS_CERT (implies enabled)
# key  = "/path/key.pem"  # --tls-key  / TLS_KEY
# dir  = "/path/tls"      # --tls-dir / TLS_DIR (default: tls/ next to the DB)
http_port = 3001          # --http-port / HTTP_PORT (0 disables the TV listener)
http_admin = false        # --http-admin / HTTP_ADMIN (cleartext admin!)

[mdns]
enabled = true            # --mdns / --no-mdns / NO_MDNS
name = "pokerclock"       # --mdns-name / MDNS_NAME (<name>.local)

[modules]
# Major features per deployment. Everything is on by default
# except the host credit ledger. A disabled module's pages and
# API routes return 404 and its data is omitted from exports;
# existing data is kept, so re-enabling restores it. Seasons and
# casting need tournaments.
tournaments = true        # --tournaments / TOURNAMENTS_ENABLED (clock, profiles)
cash = true               # --cash / CASH_ENABLED (cash-game sessions)
credit = false            # --credit / CREDIT_ENABLED (host credit ledger)
seasons = true            # --seasons / SEASONS_ENABLED (points, standings)
casting = true            # --casting / CASTING_ENABLED (cast clock to a TV)

[logging]
level = "info"            # error|warn|info|debug|trace (--log-level / LOG_LEVEL)
# filter = "poker_clock=debug"  # RUST_LOG-style directives; overrides level
# format = "text"         # text|json (--log-format / LOG_FORMAT)
# stderr = true           # set false to log only to the file below
# file = "/var/log/poker-clock.log"  # also append logs here (--log-file / LOG_FILE);
                          # parent directories are created; the file rotates
                          # at 10 MiB keeping 3 backups. Default: stderr only.

[updates]
check = true              # daily GitHub Releases check for the Admin
                          # "update available" banner (--update-check /
                          # --no-update-check / UPDATE_CHECK). One HTTPS
                          # GET a day, nothing downloaded automatically;
                          # set false for a fully offline host.
```

A minimal real config might be just:

```toml
[server]
port = 8080
database_path = "/var/lib/poker-clock/poker-clock.db"
```

with the PIN supplied by the environment (see
[The admin PIN](#the-admin-pin)).

## Every setting

### `[server]`

| Key | Flag | Environment | Default | Meaning |
| --- | --- | --- | --- | --- |
| `bind` | `--bind` | `BIND_ADDRESS` | `0.0.0.0` | Listening address for HTTP and WebSockets. `0.0.0.0` means all interfaces (reachable from the LAN); `127.0.0.1` means this machine only. Must be a valid IP address. |
| `port` | `-p`, `--port` | `PORT` | `3000` | Listening port. See the `port = 0` warning below. |
| `database_path` | `--database-path` | `DATABASE_PATH` | `./poker-clock.db` | SQLite file, in a writable directory. In `run` mode, when nothing sets it explicitly, a persistent per-user location is used instead (see [Quick start](02-quick-start.md#where-your-data-lives)). |
| `admin_pin` | `--admin-pin` | `ADMIN_PIN` | Unset | PIN for the admin UI and protected API calls. Prefer the environment variable — see [The admin PIN](#the-admin-pin). |

```sh
./poker-clock --port 8080 --database-path /var/lib/poker-clock/game.db
./poker-clock --bind 127.0.0.1 --ephemeral
```

Warnings and errors in this section:

> ⚠️ **Empty PIN:** `admin_pin = ""`, `ADMIN_PIN=` or
> `--admin-pin ""` is a startup error, never "no PIN". That is
> deliberate — a templating mistake that blanks the PIN must not
> silently turn into a wide-open admin. To run without a PIN,
> remove the setting entirely.

> ⚠️ **`database_path = ":memory:"` is an error.** It would
> silently lose all data on restart. Use a file path, or
> `--ephemeral` for a deliberate throwaway in-memory run.

> ⚠️ **`port = 0`** lets the OS assign a free port at startup.
> It is legal, and the listening line prints the port chosen,
> but clients and `poker-clock healthcheck` cannot know it in
> advance — `config check` warns about it. Use a real port for
> anything players connect to. (Contrast `http_port = 0` below,
> which *disables* that listener.)

An empty `database_path` is also an error. If the database
directory does not exist yet, `config check` warns; serve
creates/opens what it can and fails with the OS error if it
truly cannot.

### `[tls]`

HTTPS on your LAN is what unlocks the installable-app experience
on phones, while TVs keep using plain HTTP. The full story —
trusting the certificate, the dual publish model, bring-your-own
certificates — is in [Mobile & PWA](09-mobile-and-pwa.md). The
settings:

| Key | Flag | Environment | Default | Meaning |
| --- | --- | --- | --- | --- |
| `enabled` | `--tls` / `--no-tls` | `TLS` | `false` | Serve HTTPS with a generated self-signed certificate (created on first run, reused after). |
| `cert` | `--tls-cert` | `TLS_CERT` | Unset | Your own TLS certificate PEM. Implies `enabled`; needs `key`. |
| `key` | `--tls-key` | `TLS_KEY` | Unset | Your own TLS private key PEM. Needs `cert`. |
| `dir` | `--tls-dir` | `TLS_DIR` | `tls/` next to the DB | Where the generated `cert.pem`/`key.pem` live. |
| `http_port` | `--http-port` | `HTTP_PORT` | `3001` | With TLS on, the plain-HTTP TV port. `0` disables that listener. |
| `http_admin` | `--http-admin` / `--no-http-admin` | `HTTP_ADMIN` | `false` | Allow admin over the plain-HTTP port. Cleartext PIN/session — see below. |

Rules the validator enforces:

- `cert` and `key` must be given together, and both files must
  exist. One without the other, or a path that is not a file, is
  a startup error. Either may come from a different layer (for
  example `cert` in the file, `--tls-key` on the command line).
- With TLS on, `http_port` must not equal `port` — the
  plain-HTTP TV listener cannot bind the same port. Set it to a
  different port, or `0` to disable it.
- Empty `cert`/`key`/`dir` paths are errors.

> ⚠️ **`http_admin = true` puts your PIN and session cookie on
> the LAN in cleartext**, and a sniffed session is valid on the
> HTTPS side too. That is why the HTTP listener is
> public/read-only by default — every admin page and admin API
> route, reads included, is refused there. Only enable it on a
> network you fully trust; startup warns when you do. With TLS off,
> `http_admin` does nothing (there is only the HTTP listener,
> and admin works there as before) and `config check` says so.

`--tls-regenerate` (flag only, no config key) regenerates the
self-signed certificate on that run. Devices that trusted the
old one must re-trust the new one.

### `[mdns]`

| Key | Flag | Environment | Default | Meaning |
| --- | --- | --- | --- | --- |
| `enabled` | `--mdns` / `--no-mdns` | `MDNS_ENABLED` / `NO_MDNS` | `true` | Advertise an mDNS/Bonjour name so devices can use `pokerclock.local` instead of a LAN IP. |
| `name` | `--mdns-name` | `MDNS_NAME` | `pokerclock` | The name to advertise, as a single label; `.local` is added for you (`--mdns-name game-night` → `game-night.local`). |

Registration is best effort: if multicast is blocked, startup
logs one warning and everything works via the IP URLs. It is
skipped when bound to loopback (`--bind 127.0.0.1`), where the
name could not reach the server anyway. If another device
already uses the name, a suffixed name (`pokerclock-2.local`) is
registered and a warning prints the actual name. Platform
quirks (Android, Fire TV, Docker bridge networking) are covered
in [Mobile & PWA](09-mobile-and-pwa.md).

For the environment variables: `NO_MDNS=1` disables advertising.
If both `MDNS_ENABLED` and `NO_MDNS` are set, `MDNS_ENABLED`
wins; a `--mdns`/`--no-mdns` flag wins over both. An invalid
`NO_MDNS` value is a startup error (unless a flag already
decided the setting, in which case it is not consulted).

### `[modules]`

Major features are modules you can switch per deployment.
**Everything is enabled by default except the host credit
ledger**, which most deployments never need. Players/roster,
auth, help, data transfer and the club logo are core, not
modules.

| Key | Flag | Environment | Default | Meaning |
| --- | --- | --- | --- | --- |
| `tournaments` | `--tournaments` / `--no-tournaments` | `TOURNAMENTS_ENABLED` | `true` | Tournament clock, profiles/templates, structure planner, seating, custom-sounds admin. Turn it off for a cash-only deployment. |
| `cash` | `--cash` / `--no-cash` | `CASH_ENABLED` | `true` | [Cash-game sessions](13-cash-games.md): seats, waitlist, buy-ins, top-ups, cash-outs, balancing. |
| `credit` | `--credit` / `--no-credit` | `CREDIT_ENABLED` | `false` | Host credit ledger (player bank: deposits, borrowing, repayments, statements). See [Credit ledger](08-credit-ledger.md). |
| `seasons` | `--seasons` / `--no-seasons` | `SEASONS_ENABLED` | `true` | Seasons: points formulas and standings. Needs `tournaments`. |
| `casting` | `--casting` / `--no-casting` | `CASTING_ENABLED` | `true` | Casting the clock to a TV. Needs `tournaments`. |

Gating is uniform. A disabled module's pages and API routes
return **404** (before the PIN check, so they look like routes
that do not exist), its navigation links and admin cards are
hidden, exports omit its data, and imports skip its sections
with a note in the import report — re-enable the module and
import again to pick them up. Existing data is never deleted:
turning a module back on restores it. The add-on modules
(credit, cash) also create their database tables only while
enabled, so a fresh database with credit off has no credit
tables at all.

Retained data stays hidden, not just unrouted: with
tournaments off, player pages show no tournament history or
summary (and the dashboard shows a cash-games card instead),
season points read as zero with seasons off, and no path can
create a new season link while seasons are off (setting one
is a 404; duplicating a tournament drops its link). The clock
engine also stops with the tournaments module: a clock that
was running when you switch to cash-only is not advanced
behind the 404s, and re-enabling tournaments resumes from
the stored level/end time, with the usual behind-schedule
notice if it is stale.

Dependencies: `seasons` and `casting` need `tournaments`
(standings derive from tournament results; casting sends the
clock page). Switching either on while tournaments are off
prints a startup warning and serves it as off. `cash` and
`credit` stand alone.

```toml
# A cash-only deployment: no clock, no seasons, no casting.
[modules]
tournaments = false
```

The startup banner and `poker-clock config check` print the
resolved module switches, and `GET /api/features` reports them
(seasons/casting as their effective state).

### `[logging]`

| Key | Flag | Environment | Default | Meaning |
| --- | --- | --- | --- | --- |
| `level` | `--log-level` | `LOG_LEVEL` | `info` | `error`, `warn`, `info`, `debug` or `trace`. |
| `filter` | `--log-filter` | `RUST_LOG` | Unset | `RUST_LOG`-style per-target directives; overrides `level`. |
| `format` | `--log-format` | `LOG_FORMAT` | `text` | `text` or `json` log lines. |
| `stderr` | — | — | `true` | Set `false` to log only to `file`. Config-file only; no flag or environment variable. |
| `file` | `--log-file` | `LOG_FILE` | Unset | Also append log lines to this file. Default: stderr only. |

The deep dive is in [Logging](#logging) below.

### `[updates]`

| Key | Flag | Environment | Default | Meaning |
| --- | --- | --- | --- | --- |
| `check` | `--update-check` / `--no-update-check` | `UPDATE_CHECK` | `true` | Daily GitHub Releases check for the Admin "update available" banner. |

See [Update check](#update-check) for exactly what it sends and
how to turn it off.

### Settings with no config key

A few flags deliberately have no config-file equivalent:

| Flag | Environment | Default | Meaning |
| --- | --- | --- | --- |
| `--config <path>` | `POKER_CLOCK_CONFIG` | Discovered | TOML config file to load (see [discovery](#where-the-config-file-lives)). |
| `--no-config` | — | Off | Do not load any config file. |
| `--ephemeral` | — | Off | In-memory SQLite for the lifetime of the process. Conflicts with `--database-path`. |
| `--tls-regenerate` | — | Off | Regenerate the self-signed certificate (devices must re-trust). |

> ⚠️ `--ephemeral` discards all data on exit. It is for demos
> and throwaway games, never for a real game whose results you
> want to keep.

## Logging

Diagnostics go to **stderr** — timestamped and level-gated, with
colours only when stderr is a real terminal, so piped, journald
and Docker output stays plain. Stdout stays clean for the
listening line, the `run`-mode URLs and QR code, and subcommand
output, which makes `poker-clock config path` and friends safe to
script.

### Level and filter

Set the level with `--log-level`, `LOG_LEVEL` or
`[logging] level`: `error`, `warn`, `info` (the default),
`debug` or `trace`. The level is scoped to Poker Clock itself;
warnings and errors from dependencies still surface, so a broken
mDNS or TLS stack does not fail silently.

For per-target control, use `RUST_LOG`-style filter directives
via `--log-filter`, the `RUST_LOG` environment variable, or
`[logging] filter`:

```sh
RUST_LOG=poker_clock=debug,mdns_sd=warn poker-clock
```

A filter overrides the level entirely — it can raise one target
to `debug` while silencing another, or silence everything below
`error` regardless of the configured level. Flag/environment
beats the config file, as usual. An empty `RUST_LOG` (common in
templated service units) means "unset", not "silence
everything". Invalid directives are a clean startup error naming
the filter, not a panic.

### Format

`[logging] format = "json"` (or `--log-format json` /
`LOG_FORMAT=json`) emits one JSON object per line, for log
collectors. The default `text` format is the human-readable
timestamped line. The format applies to both the stderr and file
sinks.

### Log file

`[logging] file = "/path/pc.log"` (or `--log-file` / `LOG_FILE`)
also appends log lines to a file:

- Parent directories are created for you.
- The file is appended to, never truncated on startup.
- It **rotates by size at 10 MiB**, keeping three backups:
  `pc.log.1`, `pc.log.2`, `pc.log.3`. The current file plus the
  three backups is the most log data kept (about 40 MiB).
- On Unix it is created owner-only (`0600`), and a pre-existing
  world-readable log file is tightened to `0600`. A symlink at
  the log path is refused rather than followed — replace it with
  a regular file.
- Stderr stays on as well, unless you set
  `[logging] stderr = false`.

> ⚠️ A log file that cannot be opened **fails startup**, naming
> the path. That is deliberate: silently dropping the file sink
> a service config asked for would hide exactly the logs someone
> went looking for. If startup fails this way, check the
> directory exists and is writable by the user the service runs
> as (see [Running as a service](04-running-as-a-service.md)).

`stderr = false` with no `file` set discards log output
entirely; `config check` warns about that combination. It is
only sensible paired with a file — which is exactly what the
Windows and macOS service installs do, since those service
managers give the process no usable stderr. Systemd installs log
to the journal via stderr instead and do not use the file sink
by default:

```sh
journalctl -u poker-clock.service -f          # system unit
journalctl --user -u poker-clock.service -f   # per-user unit
```

> ⚠️ On Windows, the generated config points `[logging] file`
> at `%ProgramData%\Poker Clock\logs\poker-clock.log` with
> `stderr = false`. There is no console or Event Log source —
> that rotating file **is** the log. Do not remove those lines.

Where logs live per platform is tabulated in
[Running as a service](04-running-as-a-service.md); what to look
for in them is in [Troubleshooting](11-troubleshooting.md).

## Update check

Once a day at most, the server checks whether a newer release
exists and shows a dismissible banner in Admin linking to it.
Nothing is downloaded or installed automatically — updating is
always a step you take (see
[Installation](01-installation.md#updating)).

Exactly what it sends: a single unauthenticated HTTPS GET to
`api.github.com/repos/slawlor/poker-clock/releases?per_page=20`
with a `User-Agent: poker-clock/<version>` header. No
identifiers, no usage data, no request body. Redirects are not
followed and proxy environment variables (`ALL_PROXY`,
`HTTPS_PROXY`, …) are ignored, so the request only ever goes
directly to that endpoint. The result — and the attempt time, so
an offline host does not retry on every Admin page load — is
cached in the database. Failures are silent and back off for a
day; offline hosts simply never see a banner. Prereleases are
only offered to hosts already running a prerelease.

Turn it off for a fully offline host, any of these ways:

```toml
[updates]
check = false
```

```sh
poker-clock --no-update-check
UPDATE_CHECK=false poker-clock
```

## The admin PIN

Set a PIN and the admin pages plus all mutating API calls
require it. The clock, dashboard and standings stay public —
handy on a home LAN. Login creates a server-side session (30-day
inactivity expiry, HttpOnly cookie, `Secure` when you log in
over HTTPS); the PIN itself is never stored in the browser or
the database. Changing the PIN signs every device out, and
**Admin → Session → Log out** ends a session server-side.

This is LAN-grade auth for a single shared PIN: no login rate
limiting and no user accounts, by design. A longer PIN (6+
digits, or a passphrase) is still a good idea, and a
public-internet deployment would want multi-tenant auth instead.
Session details are in [Mobile & PWA](09-mobile-and-pwa.md).

Where to put the PIN, best first:

1. **Environment variable** — `ADMIN_PIN`. This is the
   recommended home for it.
2. **Config file** — `admin_pin` under `[server]`. Workable for
   a per-user config only you can read; `config check` warns if
   the file containing it is group/world-readable (on Unix:
   `chmod 600` it, or move the PIN to the environment).
3. **Command-line flag** — `--admin-pin`. Avoid it: the PIN
   shows up in process listings for every local user to see.

> ⚠️ A system service config may be readable by other local
> users — on Linux the system config is world-readable by
> necessity, because the service runs as a dynamic user. Never
> put the PIN in `/etc/poker-clock/config.toml`. Put
> `ADMIN_PIN=<your-pin>` in `poker-clock.env` next to the config
> instead (mode `0600`, loaded by systemd via `EnvironmentFile`;
> `service install` creates a commented stub there and never
> overwrites it), and remove `admin_pin` from the config.
> `service install` warns if it finds a PIN in a world-readable
> config. See [Running as a service](04-running-as-a-service.md).

Remember the empty-PIN rule from [`[server]`](#server): an empty
PIN from any source is a startup error, never "no PIN". And in
Docker, `ADMIN_PIN` passed as an environment variable is visible
via `docker inspect` to anyone with Docker access on that host
(see [Installation](01-installation.md#docker)).

## Putting it together

A typical always-on Linux host:

- `/etc/poker-clock/config.toml` — bind, port, database path,
  maybe TLS and modules. No PIN.
- `/etc/poker-clock/poker-clock.env` — `ADMIN_PIN=…`, mode
  `0600`.
- After any edit: `poker-clock config check`, then restart the
  service (`poker-clock service stop` + `service start`, or
  `systemctl restart poker-clock`).

A typical laptop game night needs no file at all:

```sh
ADMIN_PIN=123456 poker-clock run
```

Next: [Running as a service](04-running-as-a-service.md) for
starting at boot/login, or the
[CLI reference](12-cli-reference.md) for every flag in one table.

---
[← Manual home](README.md) · [Previous: Quick start](02-quick-start.md) · [Next: Running as a service](04-running-as-a-service.md)
