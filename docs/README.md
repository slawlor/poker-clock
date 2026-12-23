# Poker Clock — home game manager manual

Poker Clock is a home game manager for poker night: one
self-contained binary that runs the tournament clock (buy-ins, rebuys,
re-entries, add-ons, bounties and payouts), cash games, optional deferred payments,
season-long points standings, and casting the clock to a TV — plus an
optional host credit ledger, off by default. Everything lives in a
single SQLite file, served as a web UI you put on the TV and drive
from your phone. No account, no cloud, no internet connection
required on game night.

This manual is for the **host** who installs and runs the binary,
and for anyone helping run the room. Players mostly need a URL:
the dashboard and clock screens are public on your LAN, and the
admin pages can be locked behind a PIN.

> **Reading this in the app?** The whole manual is built into
> the binary: open `/help` on your Poker Clock server (the
> **Help** link in the navigation) for the same chapters with
> full-text search — no internet needed, and no admin PIN. Press
> `/` or Ctrl-K to search.

## Start here

- [Schedule a game](14-game-night.md#schedule-a-game), collect RSVPs and
  set up a mixed-game rotation.
- [Run a high hand or jackpot](14-game-night.md#promotions), publish
  the leading hand on TV and record awards.
- [Count the drawer](14-game-night.md#cash-count) after cash-outs.

- **First game night in 10 minutes** —
  [Quick start](02-quick-start.md): run `poker-clock run`, scan
  the QR code, put the clock on the TV, register players, start.
  (Haven't downloaded it yet? [Installation](01-installation.md)
  first.)
- **Automate game management** — [REST API and Swagger UI](10-data-and-backups.md#rest-api-and-swagger-ui)
  covers signing in, fetching the API definition and managing live data.
- **Move from another system** — [Starter data and Swagger UI](10-data-and-backups.md#import-from-another-system)
  covers loading just the templates, players, seasons or credit history you need.
- **Pay out the night** — [Tournament cash payouts](05-tournaments.md#cash-payouts)
  and [cash-game chip redemptions](13-cash-games.md#settle-up) explain
  how to pay players once and keep profit figures separate.
- **Set up the TV** — [Running the clock](06-running-the-clock.md)
  covers casting, seat lookup, sound and voice. See
  [troubleshooting](11-troubleshooting.md#clock-screen-or-sounds-misbehave)
  for screen fit and sleep settings.
- **Run it as a service** — [Running as a service](04-running-as-a-service.md):
  install once and the clock starts at boot or login on Linux,
  macOS or Windows, with config, data and logs in the platform's
  usual places.
- **Docker** — [Installation → Docker](01-installation.md#docker)
  for the published GHCR image and the compose example, then
  [Data & backups](10-data-and-backups.md#docker-volumes) for
  keeping the database safe across container replacements.

## Chapters

1. [Installation](01-installation.md) — installers and archives
   per OS, Docker, the unsigned-download click-through, verifying
   checksums and signatures, updating.
2. [Quick start](02-quick-start.md) — `run` mode, QR code and
   URLs, TV and phones, your first tournament end to end.
3. [Configuration](03-configuration.md) — the TOML config file,
   precedence, every setting, environment variables and flags,
   logging, the update-check opt-out.
4. [Running as a service](04-running-as-a-service.md) — systemd,
   launchd and Windows Service; where config, data and logs live;
   firewall and mDNS; backup, restore and health checks.
5. [Tournaments](05-tournaments.md) — profiles and templates, the
   structure planner, blinds, antes, breaks and colour-ups,
   bounty types, re-entries, late registration, seating,
   hand-for-hand, payouts and ICM deals.
6. [Running the clock](06-running-the-clock.md) — Hero and
   Broadcast layouts, themes and branding, rotating panels,
   tones, voice announcements and custom sounds, chip counts,
   casting to a Chromecast / Google TV and the `/tv` picker.
7. [Players & seasons](07-players-and-seasons.md) — the roster,
   player stats pages, points formulas and standings, CSV
   import.
8. [Credit ledger](08-credit-ledger.md) — the optional host
   credit module: deposits, borrowing and repayment, statements
   and payment notices, interest, limits.
9. [Mobile & PWA](09-mobile-and-pwa.md) — driving the room from
   your phone, installing the app, HTTPS and the self-signed
   certificate, TV screens, the admin PIN and sessions.
10. [Data & backups](10-data-and-backups.md) — JSON import and
    export, CSV downloads, backup bundles, moving to a new
    machine, Docker volumes.
11. [Troubleshooting](11-troubleshooting.md) — port conflicts,
    unreachable phones and TVs, `.local` names, certificate
    warnings, services that won't start, silent sounds, and
    where the logs are.
12. [CLI reference](12-cli-reference.md) — every subcommand and
    flag, with environment variables and defaults.
13. [Cash games](13-cash-games.md) — cash sessions: seats and a
    waitlist, buy-ins, top-ups, cash-outs, per-player nets, the
    balancing check before closing, and settle-up for cash and
    tournaments.
14. [Promotions and game night tools](14-game-night.md) — shared funds,
    payouts, chip and drawer counts, invitations, game rotations,
    pot calculators and results.

## Conventions

- Commands are shown for Linux/macOS shells; on Windows use
  `.\poker-clock.exe` in PowerShell where the binary isn't on
  your `PATH` (the MSI adds it).
- `<host>` in a URL means the name or LAN IP of the machine
  running Poker Clock — often `pokerclock.local`, see
  [Mobile & PWA](09-mobile-and-pwa.md).
- **Warnings** marked ⚠️ are places where money or data is at
  stake. Read those before clicking.
- The manual describes the current release line. `poker-clock
  --help` and `man poker-clock` (where the package installs it)
  are generated from the binary itself and win any disagreement.
