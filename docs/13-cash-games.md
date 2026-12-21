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

## Settle up

The **Settle up** panel on a session turns the ledger into
who-pays-whom transfers from each player's net
(`out + adjustments − in`):

- **Fewest transfers** pairs the biggest losers with the biggest
  winners until everyone is square — the shortest list that
  settles the night.
- **Host is the bank** settles every player with the host alone:
  winners are paid by the host, losers pay the host. Pick the
  host from the roster; they need not have played.
- **Save paid checklist** persists the transfers so you can tick
  them off as money moves; the marks survive reloads. If the
  ledger changes afterwards the panel flags the checklist as
  stale, and regenerating asks for confirmation before it clears
  any paid marks — they are never wiped silently.
- If the nets do not sum to zero (chips still on the table, a
  net-changing adjustment), the unmatched remainder shows as the
  **residual** instead of being invented or hidden. Tick **Host
  absorbs the residual** to fold it into the host's net, or use
  host-is-bank, where the host absorbs it by construction.

Payment handles recorded on the roster (Admin → Players,
admin-only like email) ride along: a PayPal.Me handle becomes an
amount link (`paypal.me/name/25.50`), an Interac handle becomes a
"send $X by Interac e-Transfer to …" instruction (Interac has no
prefilled deeplink), and any other handle is shown verbatim.
**Copy recap** / **Email recap** / **Recap .txt** produce a
plain-text summary of nets and transfers for the group chat.

When the [credit ledger](08-credit-ledger.md) module is enabled,
each saved transfer also offers **Record in credit ledger**:
the payer's debt to the host falls by the amount (a repayment)
and the recipient's deposit with the host falls by the amount (a
withdrawal) — a peer payment settling both host positions at
once. It is never automatic and cannot be recorded twice.

Settle-up follows its source module: cash settle-up exists
exactly while the cash module is enabled, tournament settle-up
(see [Tournaments](05-tournaments.md#settle-up)) while
tournaments are. There is no separate switch.

## Data files

Cash sessions, seats and entries travel in **All data** exports
while the module is enabled, and merge by content on import —
re-importing the same file never doubles the ledger. While the
module is disabled, exports omit cash data and imports skip it with
a note in the report. Settle-up checklists (paid marks included)
travel with their session or tournament whenever the source and
its players are in the file, and merge by content the same way;
payment handles travel with the roster. Both are private,
admin-only data — treat export files accordingly. See
[Data, backups and restore](10-data-and-backups.md).

## Turning it off

Disabling the module never deletes data: sessions and entries stay
in the database and come back when you re-enable it. A fresh
database created while cash is disabled has no cash tables until
the module is first enabled.
