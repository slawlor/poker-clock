# Cash games

Track cash-game tables, waitlists, buy-ins, cash-outs, balancing, and optional settle-up alongside or instead of tournaments. Enabled by default (`--no-cash`, `CASH_ENABLED=0`, or `cash = false` under `[modules]` turns it off; see [Configuration](03-configuration.md#modules)).

Cash sessions are **admin-only** — nothing appears on the clock or public pages.

## Opening a session

Go to **Admin → Cash games → New session**. Set a name, optional stakes label (`1/2 NLHE`), blinds (small ≤ big), optional buy-in range, seats (`2–20`, default `9`), and optional season link.

Amounts outside the buy-in range are never blocked outright — the UI asks for confirmation instead. Confirmation also triggers on top-ups above the max, cumulative buy-ins crossing the max for the first time, edits past the range, and cash-outs larger than total money on the table.

## Seats and the waitlist

Add active players from the roster (inactive players cannot take a seat or buy in, though a player deactivated mid-session can still cash out). Players take the next free chair (or a chosen seat) or join the waitlist in arrival order. Use **Admit** to seat a waitlisted player and **Remove** to mark them left (history stays intact, and they can rejoin later as a new stint).

## The ledger

Every money movement is recorded as one of four entry types:

- **Buy-in** — initial chips in (must be seated).
- **Top-up** — extra chips in while seated.
- **Cash out** — counted cash value redeemed (optional chip count stored alongside). Allowed while seated or after leaving, not for waitlist-only names.
- **Adjustment** — signed net correction that moves no chips (excluded from table balancing).

Entries can be **edited** (keeping `original_amount` and `edited_at` plus a **Change history** log) or **voided** (struck through, stops counting, kept for audit). Entries are never deleted; empty sessions with zero entries can be deleted, otherwise close them.

Per player: `net = out + adjustments − in`. Table total: `money on table = in − out`.

## Timers, seated time and hourly rate

- **Elapsed time** runs from open to close, excluding any time spent closed before a reopen.
- **Seated time** sums every seated stint (excluding waitlist time); closing marks everyone left at the close timestamp.
- **Hourly rate** (`net / seated hours`) displays live once a player has at least 15 minutes seated.

## Player cash history

For logged-in admins (while cash is enabled):

- **Admin → Players** shows cash sessions, net, and hourly rate columns.
- Each player's page gains a **Cash games** card with totals, best/worst sessions, and per-session history (waitlist-only appearances are excluded).

## CSV export

- **Ledger CSV:** One row per entry (`entry_id`, `created_at_unix`, `player`, `kind`, `amount`, `chips`, `note`, `voided`, `voided_at_unix`, `edited_at_unix`, `original_amount`).
- **Summary CSV:** One row per player (`in`, `out`, `adjustments`, `net`, `seated_hours`, `seated_secs`, `hourly`, `entries`, `voided_entries`).

Both files include a UTF-8 BOM for Excel compatibility.

## Seasons

Linking a session to a season adds an admin-only **Cash net** column and **Cash games** section to the [season page](07-players-and-seasons.md#standings) (including cash-only players). Tournament points, ranks, and Standings CSV remain tournament-only. Deleting a season unlinks its sessions without deleting them.

## Balancing and closing

Before closing, enter the cash value of chips left on the table under **Balancing** and compare against `money on table`:

- **Equal** — balanced.
- **Short** — missing chips or an unrecorded cash-out.
- **Over** — an under-recorded buy-in or top-up.

**Close session** requires confirmation if there is a discrepancy, anyone is still seated, or chips remain unallocated (**Cash-outs pending** vs **Cashed out**). Closing records the count/discrepancy, marks seated/waitlisted players left at close, and locks entries. **Reopen** unlocks the ledger, clears the old close count, banks the closed gap so timers stay accurate, and starts with nobody seated.

## Counting a stack and the drawer

Expand **Count chips by denomination** to multiply chip values by quantities (e.g. 58 chips = $217), then click **Fill cash-out** or **Use for table count**.

![Denomination counts totaling 58 chips and $217 above the seated players](screenshots/chip-count.png)

Use [Reconcile cash drawer](14-game-night.md#cash-count) to verify physical cash held by the host across sessions, tournaments, and promotions. Check **Change history** if a total looks off. API edits/voids should pass `revision` to avoid overwriting concurrent changes (`409` on conflict).

## Settle up

When players paid cash for chips, record each player's **Cash out** and pay them from the bank — you are done. Do **not** also run net transfers for cash already exchanged.

For **deferred payments only**, expand **Optional · Settle deferred payments** (`net = out + adjustments − in`):

- **Fewest transfers:** Shortest peer-to-peer transfer list (exact up to 18 nonzero players; subset + greedy for larger fields).
- **Host is the bank:** Winners are paid by the host; losers pay the host (host need not have played).
- **Save paid checklist:** Persists paid marks across reloads. Only **one active checklist exists per night** — saving an overlapping mode or combined checklist asks before replacing paid or credit-recorded marks (identical transfers keep their marks). Cash-only and tournament-only checklists settle disjoint pools and may coexist. Stale checklists must be regenerated before marking paid.
- **Residuals & event credit:** Unmatched sums (chips on table, adjustments, promo/house slices) show as **residual** unless you tick **Host absorbs the remaining residual** or use host-is-bank. On tournament and combined checklists, withheld **event credit** is always collected by the host (plain fewest-transfers requires picking a host first); only the promo/house remainder stays residual.

Roster payment handles (PayPal.Me amount links, Interac e-Transfer instructions, or free text) appear next to each transfer, with **Copy recap**, **Email recap**, and **Recap .txt**. When host credit is enabled, saved transfers can also be posted via **Record in credit ledger** (payer repayment + recipient withdrawal; once only).

Paid tournament or mixed checklists block tournament deletion until reconciled. See also [Tournaments → Settle up](05-tournaments.md#settle-up).

## Mixed nights

Link a cash session to a tournament (requires both modules enabled) to seat busted players in one tap while keeping each game's accounting separate. On a cash-paid night, pay tournament prizes with [Cash payouts](05-tournaments.md#cash-payouts) and cash chips with **Cash out**.

Link from either the control room's **Mixed night — cash game** card or the cash session's **Mixed night** section. A session links to at most one tournament (unlink before relinking elsewhere). Multiple cash sessions can link to one tournament; combined views count the tournament once across all linked sessions. **Unlink** removes only the link — sessions, ledgers, and any tournament-keyed combined checklist stay intact.

### Seating busted players

Click **Seat in cash** beside any busted player (or any player once finalized) in the control room. Enter an optional buy-in (blank seats without buying in; waitlisted players buy in when admitted).

### Combined nets and settle-up

Only if payments were deferred in **both** games, expand **Optional · Deferred payments across both games**. Combined nets sum the tournament net (once) plus all linked cash sessions per player (provisional before tournament finalize; **Combined settle up** unlocks at finalize).

Generating a combined checklist replaces overlapping cash-only/tournament-only checklists (with confirmation when marks exist). Withheld event credit is collected in full by the host even if a cash surplus offsets it in the combined total. Paid mixed checklists continue to cover unlinked sessions in drawer checks and exports.

## Data files

Cash sessions (including portable IDs, closed gaps, and edit trails) travel in **All data** JSON exports while the cash module is enabled. Re-importing stale files preserves newer edits, voids, closes, and transfer marks instead of duplicating rows (payment-mark ties stay unpaid; seating conflicts that strand a buy-in abort the import atomically). Settle-up checklists travel whenever their source is exported, including non-playing hosts; credit-recorded marks travel only when the credit ledger travels too. See [Data and backups](10-data-and-backups.md).

## Turning it off

Disabling `--no-cash` hides routes and UI without deleting existing tables or history; re-enabling restores everything.

---
[← Manual home](README.md) · [Previous: CLI reference](12-cli-reference.md) · [Next: Promotions and game night](14-game-night.md)
