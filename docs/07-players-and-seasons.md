# Players and seasons

Manage the roster, public player stats, season standings, and player CSV imports. For tournaments, see [Tournaments](05-tournaments.md).

- [The roster](#the-roster)
- [Quick-add at registration](#quick-add-at-registration)
- [Player stats pages](#player-stats-pages)
- [Seasons](#seasons)
- [Points formulas](#points-formulas)
- [Best-N results](#best-n-results)
- [Standings](#standings)
- [Player CSV import and export](#player-csv-import-and-export)

## The roster

Manage players under **Admin → Players**. Each record holds:

- **Name** (required) and **Nickname** — shown publicly.
- **Email**, **Notes**, and **Payment method / handle** (PayPal.Me, Interac e-Transfer, or free text for [Settle up](13-cash-games.md#settle-up)) — admin-only when a PIN is set.
- **Active status** — **Deactivate** hides a player from pickers while preserving all history and balances. To restore them, check **Show inactive** and click **Reactivate**.

> **Warning:** Emails, notes, and payment handles are included in exports and CSV downloads. Keep those files private.

## Quick-add at registration

In the control room's **Register player** card, enter a new name in **…or quick-add new player name** to create and register a player in one step. Add nicknames or contact info later under **Admin → Players**.

## Player stats pages

Each player has a public stats page (`/players/<id>`) listing finished tournament totals (events, wins, cashes, points, bounties, net) and full event history. Email, notes, and payment handles are never shown publicly.

Logged-in admins (when the cash module is enabled) also see a **Cash games** summary card on the player page and cash columns on **Admin → Players**. See [Player cash history](13-cash-games.md#player-cash-history).

## Seasons

Create seasons under **Admin → Seasons → New season** with a name, optional start/end dates, optional points formula override, and optional best-N limit.

The tournament form defaults to the first active season alphabetically (or **None** if none match today's local date). Points lock on finalize and update standings immediately; unassigned tournaments still record points on player stats pages. Cash sessions can link to a season for admin-only cash columns without affecting tournament standings (see [Cash games → Seasons](13-cash-games.md#seasons)).

## Points formulas

Set per profile (**Payouts & points → Points formula**) or override per season. Every formula adds flat **Participation points** to every entrant.

| Formula | Earned points (before participation) |
| --- | --- |
| **Square root** (default: base 10, participation 1) | `round(base × √(entries ÷ place))` |
| **Inverse** | `entries − place + 1` |
| **Fixed table** | Fixed points by place (e.g. `100, 70, 50, 35, 25`); 0 beyond the list |
| **Linear** | `max(0, first − decay × (place − 1))` (default: 50, decay 5) |

### Per-season override

Choosing a formula on a season replaces the profile's formula for every tournament created in that season (snapshotted at creation; later edits do not alter existing tournaments).

## Best-N results

Set **Best N results count** (`0` = all) to sum only each player's highest N point finishes toward standings. Event counts, wins, cashes, and money totals still reflect the full season.

## Standings

Season pages (`/seasons/<id>`) rank players across finished tournaments. Ties break by:

1. Wins
2. Top-3 finishes
3. Total money won (prizes + bounties)

Both season boundary dates are inclusive (blank = open-ended). The dashboard and Quick Start check active seasons using your browser's local date (`GET /api/dashboard?today=YYYY-MM-DD`, defaulting to UTC). The dashboard shows rank movement arrows since the latest finished event.

- **Standings CSV:** Downloads `rank,player,points,events,wins,top3,cashes,spent,won,net` (tournament-only).
- **Admin cash view:** When cash sessions link to a season, admins also see a **Cash net** column and a **Cash games** section (including cash-only players, without giving them tournament ranks).

## Player CSV import and export

For migrating payment handles, seasons, or external IDs, use [starter JSON](10-data-and-backups.md#import-from-another-system) instead.

For simple rosters, use **Admin → Import & export** (includes **Download blank CSV**). Format is UTF-8 with header:

```csv
name,nickname,email,notes,active,created_at
```

Only `name` is required; `active` is `true`/`false`, and `created_at` is Unix seconds. CSV transfers roster fields only. To invite players from the roster to a game night, see [Schedule a game](14-game-night.md#schedule-a-game) (RSVPs stay separate from tournament registrations).

---
[← Manual home](README.md) · [Previous: Running the clock](06-running-the-clock.md) · [Next: Credit ledger](08-credit-ledger.md)
