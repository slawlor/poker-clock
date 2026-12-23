# Troubleshooting

Find your symptom, check the cause, apply the fix. If none of these
match, start with [Where are the logs?](#where-are-the-logs) and raise
the log level before trying again.

- [The server will not start](#the-server-will-not-start)
- [Phones or the TV cannot reach the server](#phones-or-the-tv-cannot-reach-the-server)
- [pokerclock.local does not resolve](#pokerclocklocal-does-not-resolve)
- [Certificate warnings](#certificate-warnings)
- [No install prompt for the app](#no-install-prompt-for-the-app)
- [The service will not start or stay up](#the-service-will-not-start-or-stay-up)
- [Admin login problems](#admin-login-problems)
- [Clock screen or sounds misbehave](#clock-screen-or-sounds-misbehave)
- [Update banner](#update-banner)
- [Import is rejected](#import-is-rejected)
- [Where are the logs?](#where-are-the-logs)
- [Healthcheck fails](#healthcheck-fails)

## The server will not start

### "Address already in use" / port already in use

**Cause:** something else is already listening on the port (default
3000), or Poker Clock is already running.

**Fix:**

- If you started with `poker-clock run` and did not pin a port, it
  already falls back to the next free port (trying up to 20 ports) and
  logs e.g. `port 3000 was busy; using 3001`. Use the URL it prints —
  note the printed port, not 3000. Pinning `--port` disables the
  fallback.
- `poker-clock serve` (and a bare `poker-clock`) fails fast instead.
  Either stop whatever holds the port, or choose another:
  `poker-clock serve --port 8080`. If it is the installed service
  holding the port, use that instance, or stop it first with
  `poker-clock service stop` — see
  [A second copy refuses to start](#a-second-copy-refuses-to-start-single-instance-lock).
- With `--tls`, the plain-HTTP TV port (default 3001) must also be
  free; change it with `--http-port` or disable it with
  `--http-port 0`. The main port and `--http-port` must differ.

### "flags before the 'serve' subcommand would be ignored"

**Cause:** you put serve flags before the subcommand, as in
`poker-clock --admin-pin 9999 serve`. Those flags would silently not
apply, so the command is rejected instead of running unauthenticated
on defaults.

**Fix:** move the flags after the subcommand —
`poker-clock serve --admin-pin 9999` — or drop the subcommand and
serve with them: `poker-clock --admin-pin 9999`. Environment variables
are exempt: `ADMIN_PIN=9999 poker-clock serve` works. See
[CLI reference](12-cli-reference.md).

### Empty PIN error at startup

**Cause:** the admin PIN is set but empty — `admin_pin = ""` in the
config file, `ADMIN_PIN=` in the environment, or `--admin-pin ""`. An
empty PIN is a startup error, never treated as "no PIN", so a typo
cannot silently drop authentication.

**Fix:** set a real PIN, or remove the setting entirely if you truly
want no PIN. Run `poker-clock config check` to see the same errors
without starting the server.

### Config errors at startup

**Cause:** an unknown key, a bad value (for example
`database_path = ":memory:"`, which is rejected because it would
silently lose data on restart), or a missing TLS key/cert pair.

**Fix:** run `poker-clock config check` — it validates the same
flag/env/config layer `serve` would run with and prints the effective
bind, port and database. `poker-clock config path` shows which file
would be loaded; remember `./poker-clock.toml` in the working
directory is picked up first, so check you are not loading a stray
file from the directory you launched in. See
[Configuration](03-configuration.md).

### Database locked, or the directory is not writable

**Cause:** the SQLite file's containing directory must be writable —
SQLite also creates WAL and shared-memory sidecar files next to the
database. Common cases: running from a read-only directory, a Docker
host directory not writable by the container user (UID/GID
`10001:10001`), or a service whose data directory is owned by someone
else. "Database is locked" style errors can also mean another process
is holding the file — usually a second Poker Clock instance (next
section) or a restore in progress.

**Fix:**

- Point `--database-path` at a file in a directory the server user can
  write to, and mount/keep the whole directory, not just the file, so
  the sidecars can be created.
- For a Docker host directory, give it to the container user, e.g.
  `sudo chown -R 10001:10001 <dir>` — do not `chmod 777`.
- Do not run two instances against one database; see below. Backups
  are safe while serving, but `restore` refuses while a server holds
  the database — stop the server first.

### A second copy refuses to start (single-instance lock)

**Cause:** a server already holds the single-instance lock next to
that database file. Two processes on one database would run two clock
engines, so the second copy refuses and says so. This usually means
the installed service is already running.

**Fix:** use the running instance's URL, or check and stop it:

```sh
poker-clock service status
poker-clock service stop
```

If you genuinely want a second, separate game, give it its own
database (`--database-path other.db`) and its own port
(`--port 3002`). `--ephemeral` instances take no lock and can run in
parallel, but their data disappears on exit.

## Phones or the TV cannot reach the server

Work through these in order; the first that fails is your problem.

1. **Same network.** The device must be on the same Wi-Fi/LAN as the
   server. A guest SSID, a separate VLAN, or **AP/client isolation**
   on the access point will block device-to-device traffic even though
   both devices have internet. Turn isolation off for that SSID, or
   put everyone on the main network.
2. **Right address and port.** Use the LAN IP URL printed at startup
   (or by `run` mode), not `localhost` — on a phone, `localhost` is
   the phone. Check the port: `run` mode may have fallen back to a
   different port, and with `--tls` phones use the HTTPS port while
   TVs use the plain-HTTP port (default 3001).
3. **Bind address.** If the server was started with
   `--bind 127.0.0.1`, it only listens on the host itself. The default
   `0.0.0.0` listens on all interfaces. `poker-clock config check`
   prints the effective bind address.
4. **Docker localhost-only binding.** The compose example publishes
   `127.0.0.1:3000:3000` by default, so only the host can reach it.
   For LAN access, set `ADMIN_PIN` first, then switch the binding to
   `3000:3000` (and publish `3001:3001` too if you use the TV port).
5. **Firewall.** Allow inbound TCP on the server port (and the TV port
   when TLS is on), plus UDP 5353 if you want the `.local` name. A
   Windows service install adds named "Poker Clock" rules for the
   configured ports; if you later change the port in the config,
   re-run `poker-clock service install` so the rule follows. On macOS,
   grant the binary **Local Network** permission when asked (System
   Settings → Privacy & Security → Local Network); without it, LAN
   access and `pokerclock.local` will not work.

## pokerclock.local does not resolve

The friendly name is advertised over mDNS/Bonjour and is **best effort
by design**: if multicast is blocked, startup logs one warning and
everything still works via the IP URLs. The IP URL is always the
reliable fallback.

- **Check the name actually registered.** If another device already
  uses `pokerclock.local`, the server registers a suffixed name such as
  `pokerclock-2.local` and prints a warning with the real name. Pick a
  unique `--mdns-name` to avoid the clash. Startup prints the `.local`
  URLs next to the IP URLs — use exactly those.
- **Loopback bind.** mDNS is skipped with `--bind 127.0.0.1`, where the
  name could not reach the server anyway. Bind `0.0.0.0` (the default)
  for LAN use.
- **Platform support.** macOS/iOS resolve `.local` natively. Chrome on
  Android 12+ generally does, but some versions and OEM builds are
  flaky — use the IP URL once and install the app; the installed app
  keeps working either way. Windows 11 resolves `.local` natively;
  older Windows needs Bonjour (bundled with iTunes). Fire TV Silk's
  support is spotty and Chromecast has no browser, so for TVs use the
  IP URL.
- **Docker.** mDNS is multicast and does not cross the default bridge
  network; registration is a no-op there. Use the host's IP URL, switch
  to host networking on Linux (`network_mode: host`, dropping the
  ports mapping), or pass `--no-mdns` to silence it.
- **Network filtering.** Client isolation, multicast filtering and
  separate VLANs/SSIDs block mDNS between devices. Same Wi-Fi, no
  isolation, and the name should work.
- **Name resolves but the browser warns about the certificate.** A
  certificate generated before the mDNS name was configured does not
  cover it. Run once with `--tls-regenerate` — devices must then
  re-trust the new certificate (see
  [Certificate warnings](#certificate-warnings)).

## Certificate warnings

### "Your connection is not private" on every phone

**Cause:** with `--tls` and no bring-your-own certificate, the server
generates a self-signed certificate. Browsers warn until each device
trusts it. That warning is expected — once per device.

**Fix:** trust the certificate once per phone/tablet. **Admin →
HTTPS** has the certificate download and the steps; the short version
and the platform details are in [Mobile and PWA](09-mobile-and-pwa.md).
After trusting, the warning disappears and the install prompt appears.

### The fingerprint does not match

**Cause:** the browser is showing a different certificate than the one
your server generated — the wrong host, a stale trust entry, or
something intercepting the connection.

**Fix:** compare the fingerprint in the browser warning with the
SHA-256 fingerprint printed at startup and shown in Admin → HTTPS.
Only trust it if they match exactly. If they do not, stop and work out
what you actually connected to before entering the admin PIN.

### Warnings came back after regenerating

**Cause:** `--tls-regenerate` replaces the certificate; every device
must re-trust the new one, and the fingerprint changes.

**Fix:** repeat the trust steps on each device. Only regenerate when
you need to — for example to cover a new mDNS name, or to replace an
old certificate (next item).

### Startup warns about an old, unconstrained certificate

**Cause:** certificates generated by older versions were unconstrained
CAs: a device that trusted one would accept it for any site, not just
this server. Current certificates are name-constrained to this
server's own names (`localhost`, hostname, `hostname.local`, the mDNS
name, LAN IPs).

**Fix:** run once with `--tls-regenerate` to replace it, then re-trust
on each device. Never commit the `tls` directory or `key.pem` to git;
a leaked key lets its holder impersonate this server to every device
that trusted the certificate.

### TV cannot open the HTTPS page

**Cause:** TV browsers (Fire TV Silk, Google TV) cannot click through
self-signed warnings with a remote.

**Fix:** point the TV at the plain-HTTP listener instead:
`http://<host>:3001/clock/<tournament-id>` (default `--http-port`
3001). That side is public/read-only — clock, dashboard, standings —
which is all a TV needs. Chromecast has no browser: use the
**Cast to TV** card in the control room or Admin home (see
[Casting](06-running-the-clock.md#casting-to-a-chromecast-or-google-tv)),
or open the HTTP URL — or the `/tv` picker — in a Google TV /
Fire TV browser. If the TV port does not answer, check `--http-port` is not
`0` (disabled) and that the port is published through Docker/firewall
if applicable.

## No install prompt for the app

**Cause:** the install prompt and offline shell need a *secure
context* — HTTPS, or `localhost` on the host machine itself. Over
plain `http://192.168.…` on the LAN, Android Chrome will not offer
**Install app** and the service worker will not register. Everything
else works exactly as before.

**Fix:**

- Run the server with `--tls`, trust the certificate on the device
  (see [Certificate warnings](#certificate-warnings)), then open
  `https://<host>:3000` (or `https://pokerclock.local:3000`) and use
  **Install app** / Chrome's ⋮ menu → **Install app**.
- On iPhone/iPad, **Share → Add to Home Screen** works over HTTP too,
  just without the offline shell; HTTPS gives the full experience.
- If you dismissed the install suggestion card, use the browser menu
  entry instead — the card stays dismissed.

See [Mobile and PWA](09-mobile-and-pwa.md) for the full flow.

## The service will not start or stay up

Start with the status command — its exit code is scriptable:

```sh
poker-clock service status   # 0 running, 3 installed but not running, 4 not installed
```

- **Exit 4:** not installed (or the state could not be determined).
  Run `poker-clock service install` — with `--system` for a
  system-wide service, plain for per-user on Linux/macOS.
- **Exit 3:** installed but not running. Read the logs (below), fix
  the cause, then `poker-clock service start`.
- **Exit 0 but unreachable:** the service is up; work through
  [Phones or the TV cannot reach the server](#phones-or-the-tv-cannot-reach-the-server).

Then check, in order:

1. **Config.** `poker-clock config check` validates what the service
   would load. The usual culprits are the empty-PIN error and a
   database path the service user cannot write. After editing the
   config, restart with `service stop` then `service start`.
2. **Logs.** Linux: `journalctl --user -u poker-clock.service -f`
   (drop `--user` for a system unit). macOS:
   `~/Library/Logs/Poker Clock/poker-clock.log` (`/Library/Logs/…` for
   the system daemon). Windows:
   `%ProgramData%\Poker Clock\logs\poker-clock.log`. `service status`
   prints the exact config/data/log locations.
3. **Linux `--system` refuses to install.** The binary and config must
   be root-owned and not group/world-writable — a system service
   executing a user-writable binary is a privilege-escalation path.
   Install the binary somewhere like `/usr/local/bin`, owned by root.
   Keep the database in `/var/lib/poker-clock`; the hardened unit only
   makes the data directory writable.
4. **Linux user service stops at logout.** A per-user service only
   runs while you have a session. On a headless box run
   `loginctl enable-linger $USER`, or install `--system`.
5. **macOS `--system` refuses to run as root.** The daemon needs a
   hidden `_pokerclock` account; install prints the exact `dscl`
   commands to create it. Create the account, then re-run install.
   Also grant **Local Network** permission on first start.
6. **Windows install fails or does nothing.** Run it from an elevated
   terminal (PowerShell → Run as Administrator); the service is
   system-wide and needs it. Install fails rather than falling back to
   LocalSystem if it cannot set up the `NT SERVICE\PokerClock` virtual
   account, and refuses a pre-existing config that non-admin users can
   write. Do not remove the `[logging] file` lines from the generated
   config — the rotating log file is the only log.
7. **It starts, then a manual copy will not.** That is the
   [single-instance lock](#a-second-copy-refuses-to-start-single-instance-lock)
   doing its job. Stop the service before running a copy by hand
   against the same database, or use the service's URL.

Re-running `service install` after replacing the binary is the upgrade
path: it updates the registration in place, restarts the service, and
never overwrites your existing config. See
[Running as a service](04-running-as-a-service.md).

## Admin login problems

### Login loops back to the login page

**Cause:** the session cookie is not sticking. Sessions are
server-side, stored in the database, with a 30-day inactivity expiry;
the cookie is `Secure` when you log in over HTTPS, so it will not be
sent back over plain HTTP.

**Fix:**

- Log in on the same scheme and host you will use afterwards —
  ideally the HTTPS URL on phones. Switching between the IP URL, the
  `.local` name and `localhost` also switches cookie jars; pick one
  address and stick to it.
- Make sure the browser accepts cookies for the site (private/incognito
  windows drop them on close).
- If everyone was signed out at once, the PIN was changed (below) or
  the `<database>.secret` file was deleted or replaced — deleting it
  signs every device out by design.

### Everyone got signed out

**Cause:** changing the admin PIN signs every device out, deliberately.
Restoring a backup whose PIN secret does not match also forces fresh
logins.

**Fix:** log in again with the current PIN on each device. There is no
way to keep old sessions across a PIN change.

### Admin pages return 403 on the TV port

**Cause:** by design. With `--tls`, the plain-HTTP listener (default
port 3001) is public/read-only: admin pages, login and mutations there
are refused with 403 and cookies are ignored, so the PIN and session
cookie never cross the LAN in cleartext. A sniffed session would be
valid on the HTTPS side too.

**Fix:** do admin work over HTTPS. Only if you fully trust the network
and really need admin over HTTP, restart with `--http-admin` (startup
warns). Without `--tls` there is only the HTTP listener and admin works
there as before.

### Mutations fail with 403 in the browser

**Cause:** cross-origin protection. Browser mutations whose
`Origin`/`Referer` host does not match the request host are refused,
so another website cannot ride your admin cookie.

**Fix:** use the admin UI from the server's own address. If you put
Poker Clock behind a reverse proxy, make sure the proxy passes the
original host through so the addresses match.

## Clock screen or sounds misbehave

### Clock screen looks stale or frozen

**Cause:** clock screens stay in sync over a WebSocket and reconnect
automatically with backoff. A screen can look stale if the device
lost Wi-Fi, the server restarted, or the browser tab was suspended
(some TV browsers freeze background tabs).

**Fix:** wait a few seconds for the reconnect, check the device is
still on the same Wi-Fi, then reload the clock page. The clock itself
is server-authoritative and persisted, so a tournament in progress
resumes correctly after a server restart — reloading a screen never
loses time.

### The clock runs off the TV screen

Cast again after updating so the receiver loads the new layout. In a
browser, reset zoom to 100% and enter full screen. For HDMI input,
check the TV's picture size and try **Just Scan** or the equivalent
setting that disables overscan.

If only the [seat QR code](06-running-the-clock.md#seat-lookup-qr-code)
is clipped, toggle **Seat-lookup QR** in the control room. You can
leave it off and still share the seat link from the dashboard.

### The TV goes to sleep

Keep the server running and the clock visible. After a restart, cast
again to reconnect the receiver. Check the TV's sleep timer, automatic
power-off and energy saving settings. For a browser display, try
trusted HTTPS to allow a [screen wake lock](09-mobile-and-pwa.md#keeping-screens-awake).

### Sounds or voice announcements are silent

1. Select **Sound on TV** and cast again. Listen for a short startup
   chime. **Voice on TV** is separate. **Voice unavailable** means the
   TV cannot speak announcements. It can still play tones.
2. If there is no chime, check the volume and mute controls. Select
   **Enable sound** with the remote if prompted. In a regular browser
   tap **Sound** on that screen. If the receiver shows **Audio unavailable**
   or cannot accept input, try the TV browser or a second screen.
3. If the chime plays, check **Event sounds** for the specific event.
   Choose a mode with a tone or custom clip. *Voice only* stays silent
   on a receiver without speech support, and *Off* is silent everywhere.

See [Casting to a Chromecast or Google TV](06-running-the-clock.md#casting-to-a-chromecast-or-google-tv).

## Update banner

**Cause:** once a day at most, the server checks GitHub Releases and
shows a dismissible banner in Admin when a newer version exists.
Nothing is downloaded or installed automatically; the check is a
single unauthenticated HTTPS GET with no identifiers or usage data.

**Fix:**

- **Dismiss** the banner to hide it for that version.
- To stop checking entirely (fully offline host), restart with
  `--no-update-check`, set `UPDATE_CHECK=false`, or in the config:

  ```toml
  [updates]
  check = false
  ```

- If the banner never appears on an offline host, that is expected:
  failures back off for a day and no banner is shown. Prereleases are
  only offered to hosts already running a prerelease.

## Import is rejected

### Starter data from another system

Check the [starter format](10-data-and-backups.md#import-from-another-system)
and keep the same source and external IDs on retries. A message such
as `players[0]` points to the first player. For a 400, check field types
and enabled modules. For a 409, check for an existing name, a changed
record under the same key or a credit account that already has entries.
Review the local record before changing the file. A 413 means the batch
exceeds 16 MiB. Split by player, keeping each player's ledger together.

### Poker Clock archives

Imports are previewed first (**Preview import**) and saved atomically
(**Import records**); a rejected import changes nothing. Common
reasons:

- **Money does not reconcile.** Imported entry amounts must match the
  tournament settings, and a finished tournament's positions, payouts,
  bounties and points must add up to its pools and formulas. A file
  edited by hand usually fails here. Re-export from the source instead
  of editing the JSON.
- **Tournament conflict.** A tournament with the same name, scheduled
  date and creation timestamp but changed contents is reported as a
  conflict. Import a separate copy only if you want a second event.
  Matching tournaments can receive newer cash payout marks without
  creating a copy. Check the [import preview](10-data-and-backups.md#json-import).
- **File too large.** Imports are limited to 64 MiB per request. Split
  the export (for example per season) or trim custom sounds, which
  travel in all-data exports.
- **Credit data skipped.** If the file carries credit data but the
  credit module is off, the ledger is skipped (the import report says
  so) and everything else imports. Enable the module and import again
  to bring the ledger in. See [Credit ledger](08-credit-ledger.md).
- **Statement import rejected.** Seeding a credit account from a
  statement `.txt` validates every running balance; any mismatch
  rejects the whole file. The account must also be empty. See
  [Import an existing statement](08-credit-ledger.md#import-an-existing-statement).

Running clocks arrive paused with the time left at export — resume
them from the control room. See [Data and backups](10-data-and-backups.md).

## Game night checks

- **No published promotions** means the TV has no visible funds. In
  **Admin → Promotions**, select the fund and choose **Publish on TV**.
  After a journal restore, publish again.
- **Missing high hand award button.** A timed round needs a qualifying
  claim and must reach its deadline. Check the server clock and review
  the completed round. The next timer can run during review.
- **Drawer short or over.** Check the counted float, marked payouts and
  full cash-outs. Check whether the float already includes a contribution.
  [Reconcile the drawer](14-game-night.md#cash-count) again before saving.
- **Conflicting edit.** Refresh the host page and check the latest journal
  or guest list before retrying. Another screen may already have saved it.

## Where are the logs?

Diagnostics go to **stderr**; stdout stays clean for the listening
line, `run`-mode URLs/QR code and subcommand output.

| How you run it | Where the logs are |
| --- | --- |
| Foreground (`serve` / `run`) | The terminal's stderr. Redirect if you need a file: `poker-clock serve 2>poker-clock.log`. |
| Linux service | journald: `journalctl [--user] -u poker-clock.service -f` |
| macOS service | `~/Library/Logs/Poker Clock/poker-clock.log` (rotating; `/Library/Logs/…` for the system daemon) |
| Windows service | `%ProgramData%\Poker Clock\logs\poker-clock.log` (rotating) |
| Docker | `docker logs <container>` |
| `--log-file` / `[logging] file` | Also appended to that file (parent directories created; rotates at 10 MiB, keeping 3 backups). A log file that cannot be opened fails startup, naming the path. |

`poker-clock service status` prints the exact locations for an
installed service.

### Raise the log level for diagnosis

Restart with more detail, reproduce the problem, then set it back:

```sh
poker-clock serve --log-level debug
```

Levels are `error`, `warn`, `info` (default), `debug`, `trace`. For
per-target control, use `RUST_LOG`-style directives, which override
the level:

```sh
RUST_LOG=poker_clock=debug,mdns_sd=warn poker-clock serve
# or: poker-clock serve --log-filter "poker_clock=debug,mdns_sd=warn"
```

`--log-format json` (or `[logging] format = "json"`) emits JSON lines
for log collectors. For a service, put the setting in the config
file's `[logging]` section and restart the service.

> **Warning:** `debug` and `trace` logs are verbose and may include
> request details. Share them only with people you trust, and turn the
> level back down when you are done.

## Healthcheck fails

`poker-clock healthcheck` exits `0` and prints `ok` when a running
instance answers `/health` with HTTP 200; otherwise it exits non-zero
and says why. It is what the Docker `HEALTHCHECK` runs.

- **Connection refused / cannot connect:** nothing is listening on
  that port. Check the server is actually running
  (`poker-clock service status`, or the terminal you started it in)
  and that the port matches. The default URL is derived from your
  config/flags as `http://127.0.0.1:<port>/health`; override with
  `--port` or a full `--url`.
- **Wrong port after a change:** if you changed the port in the config
  or environment, the healthcheck must derive the same one. In Docker,
  change the port via the `PORT` environment variable (not a `--port`
  flag) so the image healthcheck follows.
- **HTTPS URL rejected:** the healthcheck only speaks plain HTTP — a
  self-signed LAN certificate cannot be verified by a bare check
  anyway. With `--tls`, point it at the plain-HTTP listener:
  `poker-clock healthcheck --url http://127.0.0.1:3001/health`.
  URLs with whitespace or control characters are also rejected.
- **Non-200 response:** something answered, but not a healthy Poker
  Clock — check you are pointing at the right host and port, and read
  the server logs.

---
[← Manual home](README.md) · [Previous: Data and backups](10-data-and-backups.md) · [Next: CLI reference](12-cli-reference.md)
