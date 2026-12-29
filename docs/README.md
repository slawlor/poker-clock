# Poker Clock — home game manager manual

Poker Clock is a self-hosted home game manager in one binary and one SQLite file. It runs the tournament clock, cash games, promotions, payouts, season standings, TV casting, and an optional host credit ledger (off by default). No account, no cloud, and no internet connection needed on game night.

This manual is for the **host** running the server and anyone helping run the room. Players only need a browser URL: the dashboard, clock, and standings are public on your LAN, while admin pages can be locked behind a PIN.

> **Reading in the app?** The full manual is built into the binary at `/help` (**Help** in the navigation) with offline full-text search and no PIN required. Press `/` or `Ctrl-K` to search.

## Quick links

- **First game night in 10 minutes** — [Quick start](02-quick-start.md) (need to install first? Start at [Installation](01-installation.md)).
- **Game night tools** — [Schedule a game](14-game-night.md#schedule-a-game), [run a high hand or jackpot](14-game-night.md#promotions), and [count the drawer](14-game-night.md#cash-count).
- **Pay out the night** — [Tournament cash payouts](05-tournaments.md#cash-payouts) and [cash-game chip redemptions](13-cash-games.md#settle-up).
- **Set up the TV** — [Running the clock](06-running-the-clock.md) and [TV troubleshooting](11-troubleshooting.md#clock-screen-or-sounds-misbehave).
- **Run as a service** — [Running as a service](04-running-as-a-service.md) for systemd, launchd, and Windows Service.
- **Docker** — [Installation → Docker](01-installation.md#docker) and [Docker volumes](10-data-and-backups.md#docker-volumes).
- **Automate or migrate** — [REST API and Swagger UI](10-data-and-backups.md#rest-api-and-swagger-ui) and [Import from another system](10-data-and-backups.md#import-from-another-system).

## Chapters

1. [Installation](01-installation.md) — installers, archives, Docker, verification, and updating.
2. [Quick start](02-quick-start.md) — `run` mode, QR code, TV and phones, and your first tournament.
3. [Configuration](03-configuration.md) — TOML config, precedence, modules, logging, update check, and admin PIN.
4. [Running as a service](04-running-as-a-service.md) — systemd, launchd, Windows Service, paths, health checks, and upgrades.
5. [Tournaments](05-tournaments.md) — profiles, structure planner, buy-in splits, event credit, bounties, seating, deals, payouts, and finalize.
6. [Running the clock](06-running-the-clock.md) — layouts, themes, branding, rotating panels, sounds, voice, casting, `/tv`, and seat QR codes.
7. [Players & seasons](07-players-and-seasons.md) — roster, stats pages, points formulas, standings, and CSV import.
8. [Credit ledger](08-credit-ledger.md) — optional host credit module: deposits, borrowing, ageing, interest, and statements.
9. [Mobile & PWA](09-mobile-and-pwa.md) — phone control room, app install, LAN HTTPS, `pokerclock.local`, TVs, and sessions.
10. [Data & backups](10-data-and-backups.md) — backups, restores, JSON import/export, starter migration, REST API, CSVs, and Docker volumes.
11. [Troubleshooting](11-troubleshooting.md) — ports, LAN access, `.local` names, certificates, services, TVs, audio, imports, and logs.
12. [CLI reference](12-cli-reference.md) — every subcommand, flag, environment variable, and default.
13. [Cash games](13-cash-games.md) — tables, waitlists, ledger entries, balancing, mixed nights, and settle-up.
14. [Promotions & game night](14-game-night.md) — promotion funds, high hands, bad beats, draws, cash drawer, RSVPs, mixed rotations, and pot tools.

## Conventions

- Shell examples use Linux/macOS syntax; on Windows PowerShell, use `.\poker-clock.exe` if the binary is not on `PATH` (the MSI adds it).
- `<host>` in a URL means your server's LAN IP or hostname (often `pokerclock.local`).
- **Warnings** mark actions where money or data is at stake.
- `poker-clock --help` and `man poker-clock` are generated directly from the binary and win any disagreement.
