# Troubleshooting

Match your symptom below. If you still need detail, check [Where are the logs?](#where-are-the-logs) and raise the log level.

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
- [Game night checks](#game-night-checks)
- [Where are the logs?](#where-are-the-logs)
- [Healthcheck fails](#healthcheck-fails)

## The server will not start

### "Address already in use" / port already in use

Another process (or the installed Poker Clock service) is already using port 3000 (or `--http-port` 3001 with `--tls`).

- `poker-clock run` automatically tries the next free port (up to 20) unless `--port` is pinned — use the printed port.
- In `serve` mode, stop the existing instance (`poker-clock service stop`) or pass `--port 8080` (and ensure `--http-port` differs from `--port`, or set `--http-port 0`).

### "flags before the 'serve' subcommand would be ignored"

Place flags **after** the subcommand (`poker-clock serve --admin-pin 9999`), omit `serve` (`poker-clock --admin-pin 9999`), or use env vars (`ADMIN_PIN=9999 poker-clock serve`).

### Empty PIN error at startup

`admin_pin = ""`, `ADMIN_PIN=`, or `--admin-pin ""` is rejected so a blank config cannot silently disable auth. Set a non-empty PIN or remove the setting completely.

### Config errors at startup

Run `poker-clock config check` to list every error and see effective values, and `poker-clock config path` to check whether a stray `./poker-clock.toml` in your working directory is being loaded. Remember `database_path = ":memory:"` is invalid (use `--ephemeral`).

### Database locked, or the directory is not writable

SQLite needs write access to the database's **directory** for WAL/SHM sidecars.

- Point `--database-path` to a writable directory.
- In Docker bind mounts, run `sudo chown -R 10001:10001 <dir>` and mount the whole folder.
- Stop the running server before running `poker-clock restore`.

### A second copy refuses to start (single-instance lock)

Only one server may open a database at once. Check `poker-clock service status` and either use the running instance, stop it, or pass a separate `--database-path` and `--port`.

## Phones or the TV cannot reach the server

Check in order:

1. **Same network:** Join the same Wi-Fi/VLAN and disable guest/AP client isolation.
2. **Right URL and port:** Use the LAN IP printed at startup (never `localhost` on another device). With `--tls`, phones use HTTPS (`:3000`) and TVs use plain HTTP (`:3001`).
3. **Bind address:** Confirm `--bind` is `0.0.0.0`, not `127.0.0.1` (`poker-clock config check`).
4. **Docker ports:** `docker-compose.yml` binds `127.0.0.1:3000:3000` by default — set `ADMIN_PIN` first, then switch to `3000:3000` (and `3001:3001` for TLS TVs).
5. **Firewall / macOS permission:** Allow inbound TCP on the server port (and UDP 5353 for mDNS). On Windows, re-run `poker-clock service install` after changing ports. On macOS, enable **System Settings → Privacy & Security → Local Network**.

## pokerclock.local does not resolve

mDNS is best-effort; the LAN IP URL always works as fallback.

- Check startup output — collisions register `pokerclock-2.local`.
- Skipped on `--bind 127.0.0.1` and across default Docker bridge networks (use `--network host` on Linux or use the IP URL).
- Fire TV, Chromecast, and some Android builds resolve `.local` unreliably — use the IP URL.
- Ensure Wi-Fi client isolation and multicast filtering are off.
- If `.local` resolves with a TLS warning, run `--tls-regenerate` once and re-trust on devices.

## Certificate warnings

- **"Your connection is not private":** Expected until each phone/tablet trusts the self-signed certificate from **Admin → HTTPS** (see [Mobile & PWA](09-mobile-and-pwa.md)).
- **Fingerprint mismatch:** Compare the browser's SHA-256 fingerprint against startup / Admin → HTTPS. Do not trust or enter your PIN if they differ.
- **Warnings returned after `--tls-regenerate`:** Re-trust the new certificate on each device.
- **Unconstrained certificate warning:** Run `--tls-regenerate` once to replace an older certificate with a name-constrained CA, then re-trust on each device.
- **TV cannot open HTTPS:** Point TVs to the plain-HTTP listener (`http://<host>:3001/clock/<id>` or `/tv`), or use **Cast to TV** for Chromecast (see [Casting](06-running-the-clock.md#casting-to-a-chromecast-or-google-tv)).

## No install prompt for the app

Android Chrome requires HTTPS (or `localhost`) for PWA install and offline caching. Run with `--tls`, trust `cert.pem`, open `https://<host>:3000`, and tap **Install app** (or Chrome `⋮` → **Install app**). On iPhone/iPad, use **Share → Add to Home Screen**.

## The service will not start or stay up

Run `poker-clock service status` (`0` running, `3` stopped, `4` not installed), then check:

1. **Config:** `poker-clock config check` (then `service stop && service start` after fixes).
2. **Logs:** See [Where are the logs?](#where-are-the-logs).
3. **Linux `--system`:** Binary and config must be root-owned and not group/world-writable; keep the DB in `/var/lib/poker-clock`.
4. **Linux `--user` stops on logout:** Run `loginctl enable-linger $USER` or use `--system`.
5. **macOS `--system`:** Create the `_pokerclock` account using the `dscl` commands printed by install, and grant **Local Network** permission.
6. **Windows:** Run install/uninstall in an elevated PowerShell and keep `[logging] file` in `config.toml`.

## Admin login problems

- **Login loops back:** Stick to one URL (scheme + host), allow cookies, and use HTTPS when `--tls` is on (`Secure` cookies do not travel over HTTP).
- **Everyone signed out:** Happens by design when `ADMIN_PIN` changes or `<database>.secret` is deleted/replaced.
- **403 on the TV port (`:3001`):** By design — the plain-HTTP listener is public/read-only under `--tls`. Use HTTPS for admin (or opt in with `--http-admin` on a trusted LAN).
- **403 on browser mutations:** CSRF protection checks `Origin`/`Referer` against `Host`. If behind a reverse proxy, forward the original `Host` header.

## Clock screen or sounds misbehave

### Clock screen looks stale or frozen

Check Wi-Fi and reload the page. Because the server owns clock timing in SQLite, reloading or restarting never loses time.

### The clock runs off the TV screen

Re-cast after updating, reset browser zoom to 100%, enter fullscreen, or disable TV overscan (**Just Scan**). If only the [seat QR code](06-running-the-clock.md#seat-lookup-qr-code) clips, toggle **Seat-lookup QR** off in the control room.

### The TV goes to sleep

Keep the server running and re-cast after server restarts so Cast heartbeats resume. Adjust the TV's sleep/power-saving timer, and use trusted HTTPS in browsers to allow a [screen wake lock](09-mobile-and-pwa.md#keeping-screens-awake).

### Sounds or voice announcements are silent

1. Select **Sound on TV** (and separately **Voice on TV**) before casting and listen for the startup chime. **Voice unavailable** means the TV lacks speech synthesis; tones still play.
2. Check TV volume/mute, click **Enable sound** with the remote (or tap **Sound** in a browser), or try the TV browser / a second screen.
3. Verify the event's mode under **Event sounds** is not *Off* (or *Voice only* on a device without speech). See [Casting](06-running-the-clock.md#casting-to-a-chromecast-or-google-tv).

## Update banner

Click **Dismiss** to hide a version, or disable daily checks with `--no-update-check`, `UPDATE_CHECK=false`, or `[updates] check = false`. Offline hosts fail silently and never show a banner.

## Import is rejected

### Starter data from another system

Check [Import from another system](10-data-and-backups.md#import-from-another-system). Messages like `players[0]` identify the failing row: `400` = invalid field or disabled module; `409` = duplicate name, changed payload for an existing `external_id`, or non-empty credit account; `413` = exceeds 16 MiB (split by player, keeping each player's credit history together).

### Poker Clock archives

Imports are atomic — a rejected file changes nothing:

- **Money does not reconcile:** Re-export from the source instead of hand-editing JSON.
- **Tournament conflict:** Tick **Import changed tournaments as separate copies** only if you want a duplicate event (see [JSON import](10-data-and-backups.md#json-import)).
- **File too large (>64 MiB):** Export smaller scopes or trim custom sounds.
- **Credit skipped:** Enable `--credit` and re-import.
- **Statement import rejected:** Account must be empty and every running balance must match (see [Import an existing statement](08-credit-ledger.md#import-an-existing-statement)).

## Game night checks

- **No published promotions on TV:** Select the fund in **Admin → Promotions** and click **Publish on TV** (re-publish after a journal restore).
- **Missing high hand award button:** Timed rounds need a qualifying claim and must pass their deadline.
- **Drawer short or over:** Verify float, paid payouts, full cash-outs, and whether external promo cash belongs in this drawer, then [reconcile again](14-game-night.md#cash-count).
- **Conflicting edit:** Refresh the page — another device already updated the record.

## Where are the logs?

| Mode | Log location |
| --- | --- |
| Foreground (`serve` / `run`) | Terminal stderr |
| Linux service | `journalctl [--user] -u poker-clock.service -f` |
| macOS service | `~/Library/Logs/Poker Clock/poker-clock.log` (`/Library/Logs/…` for `--system`) |
| Windows service | `%ProgramData%\Poker Clock\logs\poker-clock.log` |
| Docker | `docker logs <container>` |
| `--log-file` / `[logging] file` | Specified file (rotates at 10 MiB, keeps 3 backups) |

Raise verbosity temporarily to diagnose issues, then turn it back down:

```sh
poker-clock serve --log-level debug
# or targeted: RUST_LOG=poker_clock=debug,mdns_sd=warn poker-clock serve
```

> **Warning:** `debug` and `trace` logs may contain request details; share only with trusted people.

## Healthcheck fails

`poker-clock healthcheck` checks `http://127.0.0.1:<port>/health` (or `--url`).

- **Connection refused:** Verify the server is running and listening on that port (in Docker, change ports via `PORT`, not `--port`).
- **HTTPS URL rejected:** Healthcheck speaks plain HTTP only; with `--tls`, pass `--url http://127.0.0.1:3001/health`.

---
[← Manual home](README.md) · [Previous: Data and backups](10-data-and-backups.md) · [Next: CLI reference](12-cli-reference.md)
