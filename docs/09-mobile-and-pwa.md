# Mobile, tablets, TVs and the installable app

Poker Clock is a web app: the server runs on one machine on your
network (a laptop, a small always-on box, whatever runs the binary),
and phones, tablets and TV screens connect to it over Wi-Fi. This
chapter covers driving the game from a phone, installing Poker
Clock as an app on the home screen, HTTPS on your LAN, the friendly
`pokerclock.local` name, TV displays, and the admin PIN that keeps
the control room yours.

New here? Start with [Quick start](02-quick-start.md) and
[Running the clock](06-running-the-clock.md).

## Contents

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

Open the admin pages on your phone and pick the tournament; the
control room becomes a one-thumb remote:

- A **pinned clock header** keeps the level, blinds and countdown in
  view while you scroll, with summary chips under it.
- **Stack-sorted player cards** with big actions for rebuys,
  re-entries, add-ons and busts.
- **Bust out** records a regular elimination in one tap. In a bounty
  event, pick the player who won the bounty in the bottom sheet.
  Search appears when more than ten players are eligible.
- A **12-second undo strip** after a bust, so a mis-tap is one tap
  to take back.
- A **bottom thumb bar** for the main clock controls, where your
  thumb already is.

| Dashboard | Control room | Bust sheet | Clock |
| --- | --- | --- | --- |
| ![Phone dashboard with the Happening now card and the Install the app suggestion](screenshots/dashboard-mobile.png) | ![Phone control room with pinned clock header, summary chips and bottom thumb bar](screenshots/control-room-mobile.png) | ![Bust-out bottom sheet asking who busted the player, for the bounty](screenshots/bust-sheet-mobile.png) | ![Tournament clock on a phone, showing level, blinds, players left and prize pool](screenshots/clock-mobile.png) |

Everything stays in sync: run the clock from your phone, show it on
the TV, and let players check standings on theirs. The dashboard,
clock and standings are public pages; the control room is behind
the admin PIN if you set one (see
[Admin PIN and sessions](#admin-pin-and-sessions)).

## Install as an app

Poker Clock is an installable web app (a PWA): phones and tablets
can add it to the home screen — as **Poker Clock**, short for
Poker Clock — home game manager — and open it full-screen with its
own icon, like a native app. The server still runs on your LAN host —
the installed app is just a client, and the device still needs to
be on the same Wi-Fi as the server. If the server is unreachable,
the app says so instead of showing a browser error.

**Android (Chrome):**

1. Open the dashboard on the phone.
2. Tap **Install app** when the card appears, or use Chrome's ⋮
   menu → **Install app** / **Add to Home screen**.

**iPhone/iPad (Safari):**

1. Open the dashboard.
2. Tap **Share**, then **Add to Home Screen**.

Whether the install prompt appears at all depends on the next
section.

## The secure-context rule

Browsers only offer the install prompt and the offline shell in a
*secure context*: HTTPS, or `localhost` on the host machine itself.

- Over plain `http://192.168.…` on the LAN, Android Chrome will not
  offer the install prompt and the service worker will not
  register. Everything else — dashboard, control room, clock —
  works exactly as before; you just use it in the browser tab.
- iOS home-screen adds work over HTTP, just without the offline
  shell.
- For the full install experience on the LAN, run the server with
  `--tls` (next section) and trust its certificate once per device.

## HTTPS with `--tls`

`--tls` makes the binary serve HTTPS directly, with a self-signed
certificate it generates on first run and reuses after that:

```sh
poker-clock --tls
```

- The certificate and key live in a `tls/` directory next to the
  database. Move it with `--tls-dir <path>`; replace the
  certificate with `--tls-regenerate` (devices must re-trust it —
  see [Trust the certificate](#trust-the-certificate-on-each-device)).
- The certificate covers `localhost`, the machine's hostname,
  `hostname.local`, its LAN IP addresses, and the mDNS name
  (`pokerclock.local` by default), so the friendly name validates
  once trusted. A certificate generated before the mDNS name was
  configured will not cover it — run once with `--tls-regenerate`
  to replace it.
- Startup prints the URLs plus the certificate's SHA-256
  fingerprint. Keep that fingerprint handy for the trust step.
- The private key never leaves the host and is stored with
  owner-only permissions. Only the public certificate is
  downloadable.

If the server runs as a service, put TLS in the config instead of
on the command line; see [Configuration](03-configuration.md) and
[Running as a service](04-running-as-a-service.md#editing-the-config).

## Phones on HTTPS, TVs on HTTP

With `--tls`, both ports serve at once, split by who is connecting:

- **Phones/tablets (installable app):** `https://<host>:3000` —
  HTTPS is what unlocks the install prompt and offline shell.
  If you open `http://pokerclock.local:3000/clock/5` on the TLS port,
  the browser redirects to HTTPS with the same path and query. Use
  HTTPS directly for sensitive links and API writes. The initial HTTP
  request travels in clear text, and the server rejects HTTP writes
  on this port.
  Admin pages, login and mutations live here.
- **TV displays:** `http://<host>:3001/clock/<tournament-id>` —
  plain HTTP on `--http-port` (default `3001`; `--http-port 0`
  disables it). TV browsers cannot click through self-signed
  warnings with a remote, so they never see one.

The HTTP side is **public/read-only**: clock, dashboard and
standings only. Admin pages, login, mutations and admin-only
reads (cash sessions, settle-up checklists and recaps, credit
statements, exports, cast discovery, …) are refused there
(403) and cookies are ignored, so the PIN, the session cookie
and admin data never cross the LAN in cleartext — including
in no-PIN mode, where everyone is admin on the HTTPS side. That matters because a session is valid
on both listeners — logging in over HTTP would put the PIN and a
30-day session cookie on the wire for any passive sniffer to replay
over HTTPS.

> **Warning:** `--http-admin` opts back into full admin over the
> plain-HTTP port. Only use it on a network you fully trust:
> anyone who can sniff that traffic can replay your admin session.
> Startup warns when it is on. Without `--tls` there is only the
> HTTP listener and admin works there as before — set an admin PIN,
> and disable the TV port with `--http-port 0` if it is reachable
> beyond your LAN.

WebSocket updates work on both sides, and everyone must be on the
same Wi-Fi.

## Trust the certificate on each device

Until a device trusts the self-signed certificate, the browser
warns — that is expected. You trust it once per phone/tablet.
**Admin → HTTPS** has the certificate download and the steps; in
short:

**Android:**

1. Download the certificate from **Admin → HTTPS**.
2. Open Settings → Security & privacy → More security settings →
   Install a certificate → CA certificate.
3. Pick the downloaded file.

**iPhone/iPad:**

1. Open the downloaded certificate file and install the profile
   (Settings → General → VPN & Device Management).
2. Go to Settings → General → About → Certificate Trust Settings.
3. Enable full trust for Poker Clock.

After that the warning disappears and **Install app** appears.

**Check the fingerprint.** If the browser shows a certificate
fingerprint, check it matches the one printed at startup / shown in
Admin. That match is how you know it is really your server and not
something else on the network answering in its place.

**What you are trusting.** The generated certificate is a
name-constrained CA: it is only valid for this server's own names
(`localhost`, hostname, `hostname.local`, the mDNS name, LAN IPs),
so trusting it does not let it vouch for any other site.
Certificates generated by older versions were unconstrained;
startup warns about those — run once with `--tls-regenerate` to
replace one, then re-trust on each device.

> **Warning:** never commit the `tls/` directory or `key.pem` to
> git, and treat backups containing them as private. A leaked key
> lets its holder impersonate this server to every device that
> trusted the certificate. See
> [Data and backups](10-data-and-backups.md).

**Regenerating means re-trusting.** `--tls-regenerate` replaces the
certificate (for example after renaming the host or changing the
mDNS name). Every device must repeat the trust steps above, and
the fingerprint changes — check the new one against startup/Admin
as before.

## Bring your own certificate

`--tls-cert` and `--tls-key` take your own PEM pair (they imply
`--tls`, and each needs the other):

```sh
poker-clock --tls-cert cert.pem --tls-key key.pem
```

For example, [mkcert](https://github.com/FiloSottile/mkcert) gives
you a local CA that is nicer to trust if you already use it: issue
a certificate for your host's names/IPs with mkcert, point the two
flags at the files, and trust mkcert's CA on each device once.

Even if your cert file is a combined cert+key bundle, only the
certificate blocks are served for download — the key is never
handed out.

## Reverse proxy and Tailscale alternatives

If the server has a real domain name, a reverse proxy with a
public certificate is cleanest: no per-device trust step at all.
For example, with Caddy:

```
clock.example.com {
    reverse_proxy localhost:3000
}
```

Run Poker Clock **without** `--tls` behind the proxy; the proxy
terminates HTTPS and forwards to the plain-HTTP listener.

Or use Tailscale Serve if everyone who needs access is on your
tailnet.

> **Warning:** the admin PIN is LAN-grade auth for a single shared
> PIN (see [Admin PIN and sessions](#admin-pin-and-sessions)). A
> public-internet deployment would want multi-tenant auth instead —
> think hard before exposing the admin pages beyond your LAN or
> tailnet.

## The friendly name: `pokerclock.local`

On startup the server advertises itself over mDNS/Bonjour as
**`pokerclock.local`**, so nobody has to remember or retype a LAN
IP that changes with DHCP:

- **Phones/tablets:** `https://pokerclock.local:3000/` with
  `--tls` (the generated certificate covers the name), or
  `http://pokerclock.local:3000/` without it.
- **TV displays:** `http://pokerclock.local:3001/clock/<tournament-id>`
  on the plain-HTTP port.

Change the name with `--mdns-name game-night` (advertised as
`game-night.local`), or turn advertising off with `--no-mdns`.
Startup prints the `.local` URLs next to the IP URLs. If another
device already uses the name, the server registers a suffixed name
(`pokerclock-2.local`) and prints a warning with the actual name;
pick a unique `--mdns-name` to avoid that.

Registration is **best effort by design**: if multicast is blocked
it logs one warning and everything else works exactly as before via
the IP URLs. It is skipped when bound to loopback
(`--bind 127.0.0.1`), where the name could not reach the server
anyway.

Platform reality, roughly:

- **macOS / iOS:** `.local` resolution is built in (Bonjour). On
  macOS, grant the binary Local Network permission or the name and
  LAN access will fail — see
  [Running as a service](04-running-as-a-service.md#macos-notes).
- **Android:** Chrome on Android 12+ generally resolves `.local`;
  some versions and OEM builds are flaky. If the name fails, use
  the IP URL once and install the app — the installed app keeps
  working either way.
- **Windows:** Windows 11 resolves `.local` natively; older
  Windows needs Bonjour (bundled with iTunes) installed. The
  Windows service install adds a **"Poker Clock (mDNS)"** firewall
  rule (UDP 5353) so the server can advertise.
- **Fire TV / Chromecast:** Silk's `.local` support is spotty and
  Chromecast has no browser, so for TV displays the **IP URL
  remains the reliable path**; try the name, fall back to the IP.
- **Docker:** mDNS is multicast, so the container needs host
  networking (`--network host`, or `network_mode: host` in compose)
  for the name to reach the LAN. In the default bridge mode
  registration is a no-op in practice — use the IP URLs, or
  `--no-mdns` to silence it.
- **Networks:** some Wi-Fi setups (client isolation, multicast
  filtering, separate VLANs/SSIDs) block mDNS between devices.
  Same Wi-Fi, no isolation, and the name should just work.

## TV screens

Put the clock on the big screen and drive it from your phone:

1. Open `http://<host>:3001/clock/<tournament-id>` in the TV's
   browser (Fire TV Silk, Google TV), using the host's IP address
   if `pokerclock.local` does not resolve there. With no `--tls`,
   the clock is on the main port instead:
   `http://<host>:3000/clock/<tournament-id>`.
2. Leave it there. Every screen stays in sync over WebSocket,
   server-authoritative and auto-reconnecting, so a Wi-Fi hiccup
   heals itself.

Chromecast has no browser: use the **Cast to TV** card in the
control room or Admin home instead (it launches the DashCast
receiver on the device — see
[Casting](06-running-the-clock.md#casting-to-a-chromecast-or-google-tv)),
or open the HTTP URL — or the `/tv` picker — in a Google TV /
Fire TV browser.

The plain-HTTP TV port is public/read-only, so a TV can never be
used to open the admin pages — that is deliberate (see
[Phones on HTTPS, TVs on HTTP](#phones-on-https-tvs-on-http)).

## Keeping screens awake

A visible clock asks for a screen wake lock when the browser supports
it. The page retries after a release and when you return to the clock.
Use trusted HTTPS on a tablet. A clock loaded over LAN HTTP usually
cannot request a wake lock.

While casting, the server sends a heartbeat to the most recent receiver
every five seconds. Cast again after a server restart. A heartbeat
keeps that connection active, but the TV controls its own sleep timer.
See [The TV goes to sleep](11-troubleshooting.md#the-tv-goes-to-sleep).

## Admin PIN and sessions

Set an admin PIN and the admin pages plus all mutating API calls
require it, while the clock, dashboard and standings stay public —
handy on a home LAN:

```sh
ADMIN_PIN=123456 poker-clock
```

Prefer the `ADMIN_PIN` environment variable (or the config file)
over a `--admin-pin` flag, to keep the PIN out of process listings.
An empty PIN is a startup error, never "no PIN". See
[Configuration](03-configuration.md).

How sessions work:

- Logging in creates a **server-side session** stored in the same
  SQLite database, with a **30-day inactivity expiry**. The cookie
  is **HttpOnly**, and **`Secure` when you log in over HTTPS**.
- The PIN itself is never stored in the browser or the database.
  Sessions carry a random epoch; the change-detection verifier is
  keyed by a secret in `<database>.secret`, next to the database
  with owner-only permissions, like the database file itself.
- **Changing the PIN signs every device out.** Everyone logs in
  again with the new PIN.
- **Admin → Session → Log out** ends your session server-side, not
  just in the browser.
- **CSRF guard:** mutations reject cross-origin browser requests
  (`Origin`/`Referer` must match the host), so another website
  cannot ride your admin cookie.
- Player email/notes are admin-only when a PIN is set; the public
  API serves name/nickname only.

> **Warning:** this is LAN-grade auth for a single shared PIN: **no
> login rate limiting and no user accounts, by design.** Anyone on
> the network can keep guessing, so use a longer PIN (6+ digits, or
> a passphrase), keep admin on HTTPS where you can, and do not
> expose the admin pages to the public internet. See also the
> `--http-admin` warning in
> [Phones on HTTPS, TVs on HTTP](#phones-on-https-tvs-on-http).

Deleting `<database>.secret` signs every device out (a fresh secret
is generated); backing it up lets logins survive a restore. See
[Data and backups](10-data-and-backups.md#what-lives-where).

---
[← Manual home](README.md) · [Previous: Credit ledger](08-credit-ledger.md) · [Next: Data and backups](10-data-and-backups.md)
