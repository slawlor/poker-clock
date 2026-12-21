# Cash games

The cash module runs cash-game sessions alongside (or instead of)
tournaments: seats and a waitlist, buy-ins, top-ups and cash-outs on
one ledger, per-player nets, and a balancing chip count before you
close. It is **on by default**; `--no-cash` (or `CASH_ENABLED=0`, or
`cash = false` under `[modules]`) turns it off — its pages and API
then return 404 and it disappears from the navigation. See
[Configuration](03-configuration.md#modules) for the module
switches, including running cash-only with `--no-tournaments`.

Cash sessions are admin-only. Nothing about them appears on the
clock, the TV view or any public page.

## Opening a session

**Admin → Cash games → New session.** Give it a name, an optional
stakes label ("1/2 NLHE"), blinds, an optional buy-in range and the
number of seats (2–20, default 9). A buy-in outside the stated range
is not blocked — the page asks you to confirm it, so a deliberate
exception (a short stack, a straddle fund) still records cleanly.

## Seats and the waitlist

Add players from the roster. A player takes the next free seat (or a
specific one), and when the table is full — or you tick the waitlist
box — they join the waitlist in arrival order. **Admit** seats the
player when a chair opens; **Remove** marks them as having left.
Removing never deletes anything: their seat row and ledger entries
stay as the night's history, and a player who left can be added
again later (as a fresh row) if they come back.

## The ledger

Every money movement is an entry:

- **Buy-in** — first money in. Must be within the session's range,
  or confirmed past the warning.
- **Top-up** — additional money in while seated.
- **Cash out** — the counted cash value of the chips a player
  leaves with; the optional chip count is stored alongside for
  reference. Cash-outs are allowed for seated players and for
  players who already left (record the count when you get it).
- **Adjustment** — a signed correction to a player's net that does
  not move chips (covering someone's pizza, forgiving a short
  stack). Adjustments count toward net but are excluded from the
  balancing check, because no chips changed hands.

Entries can be **edited** (amount, chip count, note) and **voided**.
Voiding stamps the entry and keeps it visible in the ledger, struck
through — it stops counting everywhere, but the audit trail stays.
Entries are never hard-deleted, so a session with any entries cannot
be deleted either; close it instead. (An empty session — opened by
mistake — can be deleted.)

Per player the page shows **in** (buy-ins + top-ups), **out**
(cash-outs) and **net** (`out + adjustments − in`). The session
totals show total in, total out and **money on table** (`in − out`):
the cash value of the chips that should still be in play.

## Balancing and closing

Before closing, count the chips still on the table and enter their
cash value under **Balancing**. The check compares the count against
the money on table:

- equal — the session balances;
- counted less — chips (or a cash-out record) are missing;
- counted more — someone was under-recorded coming in.

**Close session** with a discrepancy asks for explicit confirmation
and records both the count and the discrepancy on the closed
session, so the difference stays visible afterwards. Closing with
everyone cashed out and nothing on the table needs no confirmation.
A closed session refuses seat and entry changes; **Reopen** unlocks
it (the last close count is kept until the next close). A closed
session's name, notes and tournament link can still be edited.

## Data files

Cash sessions, seats and entries travel in **All data** exports
while the module is enabled, and merge by content on import —
re-importing the same file never doubles the ledger. While the
module is disabled, exports omit cash data and imports skip it with
a note in the report. See
[Data, backups and restore](10-data-and-backups.md).

## Turning it off

Disabling the module never deletes data: sessions and entries stay
in the database and come back when you re-enable it. A fresh
database created while cash is disabled has no cash tables until
the module is first enabled.
