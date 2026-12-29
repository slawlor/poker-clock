# Mobile, tablets, TVs and the installable app

Run the server on one machine on your Wi-Fi and connect phones, tablets, and TVs over the browser. New here? Start with [Quick start](02-quick-start.md) and [Running the clock](06-running-the-clock.md).

- [Your phone is the control room](#your-phone-is-the-control-room)
- [Install as an app](#install-as-an-app)
- [The secure-context rule](#the-secure-context-rule)
- [HTTPS with `--tls`](#https-with---tls)
- [Phones on HTTPS, TVs on HTTP](#phones-on-https-tvs-on-http)
- [Trust the certificate on each device](#trust-the-certificate-on-each-device)
- [Bring your own certificate](#bring-your-own-certificate)
- [Reverse proxy and Tailscale alternatives](#reverse-proxy-and-tailscale-alternatives)
- [The friendly name: `pokerclock.local`](#the-friendly-name-pokerclocklocal)
- [TV screens](#tv-screens)
- [Keeping screens awake](#keeping-screens-awake)
- [Admin PIN and sessions](#admin-pin-and-sessions)

## Your phone is the control room

On phones, the tournament control room switches to a one-thumb remote with a pinned clock header, summary chips, stack-sorted player cards, a bust bottom sheet (with search for >10 players), a 12-second undo strip, and a bottom thumb bar for clock controls.

| Dashboard | Control room | Bust sheet | Clock |
| --- | --- | --- | --- |
| ![Phone dashboard with live tournament and install suggestion](screenshots/dashboard-mobile.png) | ![Phone control room with pinned header and thumb bar](screenshots/control-room-mobile.png) | ![Bust-out bottom sheet for bounty attribution](screenshots/bust-sheet-mobile.png) | ![Tournament clock on a phone](screenshots/clock-mobile.png) |

## Install as an app

Phones and tablets can install Poker Clock to the home screen (PWA) to open full-screen with its own icon. The server still runs on your LAN host, so the device must stay on the same Wi-Fi.

- **Android (Chrome):** Tap **Install app** on the dashboard (or Chrome `⋮` → **Install app** / **Add to Home screen**).
- **iPhone / iPad (Safari):** Tap **Share → Add to Home Screen**.

## The secure-context rule

Browsers require HTTPS (or `localhost`) for the PWA install prompt and offline shell:

- Over plain LAN HTTP (`http://192.168.…`), Android Chrome skips the install prompt and service worker, though all pages still work in a normal tab. iOS adds to the home screen without the offline shell.
- For the full app install experience on your LAN, run with `--tls`.

## HTTPS with `--tls`

```sh
poker-clock --tls
```

- Generates and reuses a self-signed certificate in `tls/` next to the database (`--tls-dir` to move it, `--tls-regenerate` to replace it).
- Covers `localhost`, hostname, `hostname.local`, LAN IPs, and the mDNS name (`pokerclock.local`). Regenerate with `--tls-regenerate` if you change the mDNS name.
- Prints URLs and the SHA-256 fingerprint at startup. The private key stays owner-only on disk and is never served.

## Phones on HTTPS, TVs on HTTP

With `--tls`, Poker Clock serves two ports simultaneously:

- **Phones/tablets (HTTPS, default port `3000`):** Full app, admin pages, login, mutations, and PWA install. Plain HTTP GET requests on port 3000 redirect to HTTPS; HTTP writes are rejected.
- **TV displays (plain HTTP, `--http-port`, default `3001`, `0` disables):** Public, read-only pages only (clock, dashboard, standings, `/tv`, `/seat`), so TV browsers never face self-signed warnings.

Admin routes return `403` and ignore cookies on the plain-HTTP listener so your PIN and session never cross the LAN in cleartext.

> **Warning:** `--http-admin` re-enables admin over plain HTTP. Only use it on a network you completely trust — a sniffed session works on HTTPS too. Disable `--http-port 0` if the TV port could be reached outside your LAN.

## Trust the certificate on each device

Trust the self-signed certificate once per phone/tablet (download from **Admin → HTTPS**):

- **Android:** Download `cert.pem` → **Settings → Security & privacy → More security settings → Install a certificate → CA certificate**.
- **iPhone / iPad:** Open `cert.pem` → install the profile (**Settings → General → VPN & Device Management**) → **Settings → General → About → Certificate Trust Settings** → enable full trust for Poker Clock.

Verify the SHA-256 fingerprint matches startup / Admin before trusting. The generated CA is name-constrained (path-length 0) to this server's own LAN names only. If startup warns about an older unconstrained certificate, run `--tls-regenerate` once and re-trust on each device.

> **Warning:** Never commit `tls/` or `key.pem` to git, and keep backups private — anyone with `key.pem` can impersonate your server to devices that trusted it.

## Bring your own certificate

Pass your own PEM pair (e.g. from [mkcert](https://github.com/FiloSottile/mkcert)):

```sh
poker-clock --tls-cert cert.pem --tls-key key.pem
```

Even if the cert file bundles a private key, `/cert.pem` serves certificate blocks only.

## Reverse proxy and Tailscale alternatives

With a real domain, terminate HTTPS in a reverse proxy (e.g. Caddy) in front of Poker Clock **without** `--tls` — no device trust step needed:

```text
clock.example.com {
    reverse_proxy localhost:3000
}
```

Tailscale Serve is another clean option for a private tailnet.

> **Warning:** The shared admin PIN has no user accounts or login rate limiting; avoid exposing admin pages to the public internet.

## The friendly name: `pokerclock.local`

Poker Clock advertises `<name>.local` via mDNS/Bonjour (`pokerclock.local` by default; change with `--mdns-name`, disable with `--no-mdns`). Collisions fall back to `pokerclock-2.local` with a warning. Skipped when bound to `127.0.0.1`.

Platform support:

- **macOS / iOS:** Built-in (grant macOS **Local Network** permission when prompted — see [macOS notes](04-running-as-a-service.md#macos-notes)).
- **Android:** Works on most Android 12+ Chrome builds; if flaky, use the LAN IP once and install the app.
- **Windows:** Built-in on Windows 11; older versions need Bonjour. Service install opens UDP 5353 automatically.
- **Fire TV / Chromecast:** Use the **IP URL** (more reliable than `.local`).
- **Docker:** Requires `--network host` on Linux; otherwise use the host IP and `--no-mdns`.
- **Wi-Fi:** Requires same SSID/VLAN without client isolation or multicast filtering.

## TV screens

Open `http://<host>:3001/clock/<id>` (or `:3000` without `--tls`) in a TV browser, or open `/tv` for a kiosk tournament picker. For Chromecast (no browser), use **Cast to TV** in the control room or Admin home (see [Casting](06-running-the-clock.md#casting-to-a-chromecast-or-google-tv)).

## Keeping screens awake

Visible clock pages request a browser wake lock where supported (trusted HTTPS or `localhost`) and re-acquire it when returning to the tab. While casting, the server sends 5-second heartbeats to keep the Cast session alive (re-cast after a server restart). TV hardware sleep timers can still override both — see [The TV goes to sleep](11-troubleshooting.md#the-tv-goes-to-sleep).

## Admin PIN and sessions

Set `ADMIN_PIN=123456` to protect admin pages and mutating API routes while keeping the clock, dashboard, and standings public.

- Sessions store in SQLite (30-day inactivity expiry, `HttpOnly`, `Secure` over HTTPS).
- The PIN is never stored; sessions hold a random epoch checked against `<database>.secret` (owner-only). Changing the PIN or deleting `<database>.secret` signs every device out (see [What lives where](10-data-and-backups.md#what-lives-where)).
- **Admin → Session → Log out** ends the current browser's session server-side.
- A CSRF guard rejects cross-origin browser mutations (`Origin`/`Referer` must match `Host`).

> **Warning:** Use a 6+ digit PIN or passphrase (no login rate limiting by design) and keep admin on HTTPS.

---
[← Manual home](README.md) · [Previous: Credit ledger](08-credit-ledger.md) · [Next: Data and backups](10-data-and-backups.md)
