# Players and seasons

This chapter covers the player roster, each player's public stats
page, seasons and points standings, and moving the roster in and out
as CSV. Creating and running the tournaments themselves is covered
in [Tournaments](05-tournaments.md).

- [The roster](#the-roster)
- [Quick-add at registration](#quick-add-at-registration)
- [Player stats pages](#player-stats-pages)
- [Seasons](#seasons)
- [Points formulas](#points-formulas)
- [Best-N results](#best-n-results)
- [Standings](#standings)
- [Player CSV import and export](#player-csv-import-and-export)

## The roster

Manage players under **Admin → Players**. **Add player** creates a
roster entry; **Edit** changes one. Each player has:

- **Name** (required) — shown everywhere.
- **Nickname** — shown alongside the name.
- **Email** and **Notes** — admin-only details. When an admin PIN is
  set, email and notes are only served to logged-in admin callers;
  the public API and pages expose name and nickname only. With no
  PIN set there is no admin boundary, so treat the whole interface
  as trusted (see [Configuration](03-configuration.md)).
- **Payment method and handle** — admin-only, like email. Used by
  settle-up (see [Cash games](13-cash-games.md#settle-up)):
  PayPal.Me name or URL, Interac e-Transfer email/phone, or free
  text. Never shown on public pages.
- **Active** flag — **Deactivate** removes a player from the active
  roster and keeps their results, points, stats and balances.
  To bring a player back, go to **Admin → Players**, check **Show inactive**
  above the roster, and click **Reactivate** next to their name. The same
  profile will appear in tournament and cash game pickers again.

> **Warning:** email addresses, notes and payment handles are
> private. They travel in
> exports and CSV downloads — treat those files as private (see
> [Data and backups](10-data-and-backups.md)).

## Quick-add at registration

You do not need a complete roster before game night. In the control
room's **Register player** section, either pick an existing player
or use **…or quick-add new player name** to create and register a
player by name in one step. Fill in nickname, email, and notes later
under **Admin → Players**.

## Player stats pages

Every player gets a public stats page (linked from the roster and
the standings) showing, across all finished tournaments:

- Events played, wins, and cashes.
- Total points and bounties won.
- Net (prizes plus bounties, minus everything spent on entries).
- Full history: date, tournament, finish, spent, won, net, and
  points for each event.

The page is public — anyone who can reach the server can view it —
but it never shows email or notes.

For a logged-in admin (or anyone, when no PIN is set) the page also
gains a **Cash games** card while the cash module is enabled:
sessions played, cash net, seated hours, hourly rate, best/worst
session and per-session history. Cash data is admin-only, so a
public caller never sees the card, and **Admin → Players** shows
the same cash totals as roster columns. See
[Cash games](13-cash-games.md#player-cash-history).

## Seasons

A season is a series of tournaments with points standings. Create
one under **Admin → Seasons → New season** with a name, optional
start/end dates, an optional points formula (below), and an
optional best-N limit.

The **Season (optional)** picker defaults to the first active season
alphabetically. Choose **None** to leave the tournament unassigned.
When no season is active, **None** is already selected. Points are computed and
locked when a tournament is finalized, and the season standings
update immediately. Tournaments with no season still record points
on each player's stats page; they just do not feed a standings
table.

Cash sessions can attach to a season too (see
[Cash games](13-cash-games.md#seasons)). That only affects the
admin-only cash figures on the season page below — points and
standings remain tournament-only.

## Points formulas

Points for a finish depend on the formula, the number of entries,
and the finishing place. Set the formula on the profile
(**Payouts & points** → **Points formula**), or override it per
season (below). Every formula also adds **Participation points
(everyone)** — a flat amount every entrant earns, whatever their
finish.

| Formula | Points for a finish (before participation) |
| --- | --- |
| **Square root: base × √(entries ÷ place)** | `round(base × √(entries ÷ place))`. Default base 10. Rewards winning big fields; the winner of a 20-entry event earns `round(10 × √20)` = 45. |
| **Inverse: entries − place + 1** | One point per player you outlast, plus one. Last place earns 1; the winner earns the entry count. |
| **Fixed table by place** | Your list, by place — for example `100, 70, 50, 35, 25`. Places beyond the table earn 0 (plus participation). Field size does not matter. |
| **Linear: first place minus decay** | `max(0, first − decay × (place − 1))`. Defaults: 50 for 1st, decaying 5 per place, so 2nd earns 45, 3rd 40, and 11th or worse earns 0. |

The out-of-the-box default is square root with base 10 and 1
participation point.

### Per-season override

A season can carry its own formula: in the season editor choose
**Season formula: square root** (or inverse, fixed table, linear)
instead of **Use each tournament profile's formula**. The season's
formula is snapshotted into each tournament created in that season,
replacing the profile's formula for that event. Changing the
season's formula later affects tournaments created after the change,
not ones already created or finished.

## Best-N results

Set **Best N results count (0 = all)** on a season to count only
each player's N highest points results toward the standings — a
player who misses a few weeks is not buried by players who never
miss. 0 (the default) counts every result. Best-N applies to the
standings total only; events, wins, cashes, and money columns still
cover the whole season.

## Standings

The season page (linked from the dashboard and **Admin → Seasons**)
shows the standings table: rank, player, points, events, wins,
top-3 finishes, cashes, spent, won, and net, plus the season's
tournaments. Only finished tournaments count.

Ties on points break in this order:

1. More wins.
2. More top-3 finishes.
3. More total money won (prizes plus bounties).

The new-tournament form, dashboard and Quick Start use the browser's local date. Both season
boundaries are inclusive. A blank boundary leaves that end open. If several
seasons match, the first name alphabetically wins, ignoring case. When none
match, Quick Start leaves the tournament unassigned. API clients can supply
`GET /api/dashboard?today=2026-12-22`. The default date is UTC.

The dashboard's season card shows the same standings with movement
arrows — each player's rank change since the most recent finished
event — so the room can see who is climbing.

**Standings CSV** on the season page downloads the table
(`rank,player,points,events,wins,top3,cashes,spent,won,net`) with
money as plain decimals for spreadsheets. The CSV stays
tournament-only even when cash sessions are linked to the season.

When cash sessions are linked to the season and the cash module is
enabled, an admin caller also sees a **Cash net** column in the
standings table and a **Cash games** section under it: the linked
sessions and cash net by player, including players who only played
cash (they do not gain a standings row). A public caller sees
neither — cash figures are admin-only.

## Player CSV import and export

For a migration that includes payment details, seasons or old player IDs,
use [starter JSON](10-data-and-backups.md#import-from-another-system).
Keep the old IDs to link later credit imports to the right players.

The roster moves in and out as CSV from **Admin → Import & export**
(the Data page), which also offers a blank CSV to start from. The
format is UTF-8 with a header row:

```csv
name,nickname,email,notes,active,created_at
```

- Only `name` is required; the other columns are optional and may
  be omitted from the header entirely.
- `active` takes `true` or `false`.
- `created_at` is Unix seconds.
- CSV transfers roster information only — no results, seasons, or
  tournaments.

Use the roster to [invite guests](14-game-night.md#schedule-a-game).
A yes reply does not count toward attendance, results or season points.
Enter the player in the tournament when they buy in.

For the full import/export story — all-data JSON, per-record
exports, preview and conflict handling, and backups — see
[Data and backups](10-data-and-backups.md).

---
[← Manual home](README.md) · [Previous: Running the clock](06-running-the-clock.md) · [Next: Credit ledger](08-credit-ledger.md)
