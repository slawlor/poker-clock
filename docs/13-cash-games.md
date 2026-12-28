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
clock, the TV view or any public page. (With no admin PIN set
there is no admin boundary — see
[Configuration](03-configuration.md) — so treat the whole
interface as trusted.)

## Opening a session

**Admin → Cash games → New session.** Give it a name, an optional
stakes label ("1/2 NLHE"), blinds (the small blind cannot exceed
the big blind), an optional buy-in range and the number of seats
(2–20, default 9). Money in outside the stated range is not
blocked — the page asks you to confirm it, so a deliberate
exception (a short stack, a straddle fund) still records cleanly.
The confirmation covers the obvious walk-arounds too: a top-up
above the maximum, repeated buy-ins that first take a player's
total in past the maximum, and editing an entry past the range
all ask the same way. (Top-ups below the minimum do not ask —
topping a short stack up to the cap is normal.)
While the seasons module is enabled you can also attach the session
to a **season** (see [Seasons](#seasons) below); the link can be
changed later under **Session settings**, including after closing.

## Seats and the waitlist

Add players from the roster (inactive players cannot be seated or
put new money in; reactivate them first — but someone deactivated
mid-session can still cash out). A player takes the next free seat
(or a specific one), and when the table is full — or you tick the
waitlist box — they join the waitlist in arrival order; a seat
number and the waitlist box together are refused as contradictory.
**Admit** seats the player when a chair opens; **Remove** marks
them as having left.
Removing never deletes anything: their seat row and ledger entries
stay as the night's history, and a player who left can be added
again later (as a fresh row) if they come back.

## The ledger

Every money movement is an entry:

- **Buy-in** — first money in. Must be within the session's range,
  or confirmed past the warning.
- **Top-up** — additional money in while seated. A top-up above
  the maximum buy-in, or one that first takes the player's total
  in past the maximum, asks for confirmation like a buy-in does.
- **Cash out** — the counted cash value of the chips a player
  leaves with; the optional chip count is stored alongside for
  reference. Cash-outs are allowed for seated players and for
  players who already left (record the count when you get it) —
  but not for someone who only waitlisted and left. A cash-out
  larger than everything on the table (bought in minus already
  cashed out) asks for confirmation: no stack can be worth more
  than all the chips in play, so it is usually a missing buy-in
  or a typo.
- **Adjustment** — a signed correction to a player's net that does
  not move chips (covering someone's pizza, forgiving a short
  stack). Adjustments count toward net but are excluded from the
  balancing check, because no chips changed hands. Like cash-outs,
  they need a player who actually took part (held a seat or has a
  counting entry), not a waitlist-only name.

Entries can be **edited** (amount, chip count, note) and **voided**.
An amount edit re-checks the warnings above, and the ledger keeps
an audit trail: the first-recorded amount and the last edit time
show next to the entry (and in the ledger CSV).
Voiding stamps the entry and keeps it visible in the ledger, struck
through — it stops counting everywhere, but the audit trail stays.
Entries are never hard-deleted, so a session with any entries cannot
be deleted either; close it instead. (An empty session — opened by
mistake — can be deleted.)

Per player the page shows **in** (buy-ins + top-ups), **out**
(cash-outs) and **net** (`out + adjustments − in`). The session
totals show total in, total out and **money on table** (`in − out`):
the cash value of the chips that should still be in play.

## Timers, seated time and hourly rate

The session list and detail page show a live **elapsed** timer
(opened → now, freezing at the close time once closed). There is
no pause, but time spent closed does not count: reopening a
session closed overnight to fix the ledger excludes the closed
gap from elapsed time, and closing marks seated/waitlisted
players left at the close time so their seated time stops there
too — re-seat players if play resumes after a reopen. Each player
accrues **seated time**: the sum of the stints they actually held
a seat, so leaving and coming back adds both stints and waitlist
time does not count. **Hourly** is net per seated hour, shown live
while the session runs; it is display-only, and a player with
under 15 minutes seated shows a dash rather than a wildly
extrapolated rate.

## Player cash history

Cash history follows the player (admin-only, like the sessions
themselves — a public caller never sees it, and it disappears
entirely with the cash module off):

- **Admin → Players** gains cash sessions / net / hourly columns.
- Each player's stats page gains a **Cash games** card for admin
  callers: sessions played, net, seated hours, hourly rate, best
  and worst session by net, and the per-session history. A session
  counts as played when the player held a seat or has a counting
  ledger entry; waitlisting and leaving does not count.

## CSV export

**Ledger CSV** and **Summary CSV** on a session download
spreadsheet-ready files (admin-only, like the session):

- The ledger file has one row per entry — id, `created_at_unix`
  (Unix seconds), player, kind, amount as a plain decimal, chip
  count, note, voided flag/time, and the edit audit trail
  (`edited_at_unix`, `original_amount`). Buy-in/top-up/cash-out
  amounts are positive magnitudes whose direction is the kind;
  adjustments are signed. Voided rows are included and flagged,
  so the file explains the totals like the ledger page does.
- The summary file has one row per player — seat status, in, out,
  adjustments, net, seated hours (and exact seated seconds),
  hourly rate (blank under 15 minutes seated), counting entry
  count and voided entry count as separate columns.
- Both files start with a UTF-8 BOM so Excel on Windows reads
  accented names correctly (as do the tournament/season CSVs).

## Seasons

A session can optionally count toward a season (pick one when
opening it, or under **Session settings**; the picker appears only
while the seasons module is enabled, and setting a link while it is
off is refused). For admin callers the
[season page](07-players-and-seasons.md#standings) then shows a
**Cash net** column in the standings plus a **Cash games** section
listing the linked sessions and cash net by player — including
players who only played cash. Points, ranks and the standings CSV
stay tournament-only: cash never moves a player's standing.
Deleting a season unlinks its sessions; the sessions and their
history stay.

## Balancing and closing

Before closing, count the chips still on the table and enter their
cash value under **Balancing**. The check compares the count against
the money on table:

- equal — the session balances;
- counted less — chips (or a cash-out record) are missing;
- counted more — someone was under-recorded coming in.

**Close session** with a discrepancy asks for explicit confirmation
and records both the count and the discrepancy on the closed
session, so the difference stays visible afterwards. Closing also
asks — specifically, naming who is still seated and the residual
settle-up would carry — whenever players are still seated or a
positive chip count is entered, even when the count balances
exactly: an aggregate count does not allocate stacks to players,
so the balancing card shows **Cash-outs pending** while stacks
remain. It shows **Cashed out** when everyone has cashed out
individually. Closing marks seated and waitlisted players left at
the close time; a closed session never lists anyone as still
seated. Closing with everyone cashed out and nothing on the table
needs no confirmation. A closed session refuses seat and entry
changes; **Reopen** unlocks it to fix the ledger, clears the
previous close's count/discrepancy (balancing never presents it
as current), excludes the closed gap from elapsed/seated time,
and starts with nobody seated. A closed session's name, notes and
tournament link can still be edited.

## Counting a stack and the drawer

Open **Count chips by denomination**. For example, 12 quarters, 24 ones,
18 fives and four $25 chips make 58 chips worth $217.
Choose **Fill cash-out**, verify the name and record the payment.
For a count of all live stacks instead, choose **Use for table count**.

![Denomination counts totaling 58 chips and $217 above the seated players](screenshots/chip-count.png)

Use [Reconcile cash drawer](14-game-night.md#cash-count) for the physical
cash held by the host. Each saved count stands on its own. Use **Change
history** to check edited or voided entries when a count looks wrong.

For API edits or voids, send the entry's `revision` from the session
detail. A 409 means another screen changed the entry. Reload and check
the amount, chips and note before submitting again.

## Settle up

If players bought chips with cash, use **Cash out** to record the full
value redeemed and pay them from the bank. That completes the exchange.
For example, a player buys $100 in chips and redeems $160.
Hand them $160 and record a $160 cash-out. The $60 net is their
profit. Sending another $60 would pay them twice. Use the credit
ledger separately for money actually borrowed or held on deposit.

For deferred payments only, expand **Optional · Settle deferred payments**.
This calculates transfers from each player's net
(`out + adjustments − in`):

- **Fewest transfers** finds the shortest list that settles
  the night: exact partition into zero-sum groups for up to 18
  players with a nonzero net (so 30 + 30 → 60 beats greedy
  pairing), exact-match/subset shortcuts plus greedy pairing
  for larger fields.
- **Host is the bank** settles every player with the host alone:
  winners are paid by the host, losers pay the host. Pick the
  host from the roster; they need not have played.
- **Save paid checklist** persists the transfers so you can tick
  them off as money moves; the marks survive reloads. There is
  only ever **one active checklist per night**: saving a
  different one — another mode, host or absorb setting, or the
  combined mixed-night checklist instead of the cash-only or
  tournament-only one — replaces the old one, asking for
  confirmation first whenever paid or credit-recorded marks
  would be replaced. Identical transfers keep their marks, and
  a panel whose checklist would be replaced says so, with the
  other checklist's paid/recorded counts, instead of hiding it.
  Cash-only and tournament-only checklists settle disjoint
  pools and may coexist; the combined checklist replaces both.
  If the ledger changes afterwards the panel flags the
  checklist as stale, and transfers cannot be marked paid or
  recorded from a stale checklist until it is regenerated. An
  empty checklist (everyone square) is saved too, and goes
  stale the same way if nets later move.
- If the nets do not sum to zero (chips still on the table, a
  net-changing adjustment), the unmatched remainder shows as the
  **residual** instead of being invented or hidden — in every
  mode. Tick **Host absorbs the remaining residual** to fold it
  into the host's net (the panel and recap state the amount and
  the host's adjusted net), or use host-is-bank, where the
  residual stays with the host as bank and is stated the same
  way. Tournament and combined settle-up split one slice out
  first: withheld **event credit** is collected by the host in
  every mode, plain fewest-transfers included, because player
  balances claim it — so a minimised checklist over withheld
  credit needs a host pick before it can be saved or marked
  paid, and only the promo/house remainder is the residual.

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

Reconcile paid tournament or mixed-night transfers before deleting the
tournament. Deletion is blocked while any of those transfers are marked
paid or recorded in credit. Keep the tournament for a payment that
actually happened.

Settle-up follows its source module: cash settle-up exists
exactly while the cash module is enabled, tournament settle-up
(see [Tournaments](05-tournaments.md#settle-up)) while
tournaments are, and combined settle-up (see
[Mixed nights](#mixed-nights)) while both are. There is no
separate switch.

## Mixed nights

Link a cash session to a tournament to seat busted players in the
cash game. Linking keeps the two games' records separate. On a
cash-paid night, use [Cash payouts](05-tournaments.md#cash-payouts)
for tournament winnings and **Cash out** for chips. Mixed nights need both the
cash and tournaments modules enabled. With either off, the
mixed-night controls disappear and their API routes return 404
(the link itself is kept, and returns when both are back on).

Link from either side:

- In the tournament **control room**, the **Mixed night — cash
  game** card opens a new linked session (name, stakes, buy-in
  range, seats) or links an existing unlinked session.
- On a cash session, the **Mixed night** section links an
  existing tournament, or shows the linked one with a shortcut
  back to its control room.

A session links to at most one tournament: linking one that is
already linked elsewhere is refused until you unlink it there
(including via the session edit form), so a combined checklist
never silently changes which tournament it settles. Several
sessions may link to the same tournament (two cash tables):
combined nets aggregate all of them with the tournament
counted once, and there is one combined checklist for the
night, whichever session you open it from. **Unlink** removes
only the link — the session and its ledger stay, and the
combined checklist stays with the tournament (going stale if
the session contributed nets, until regenerated over the
remaining sessions).

### Seating busted players

While a linked session is open, the control room lists busted
players with a **Seat in cash** button: one tap takes the next
free seat (or joins the waitlist when the table is full) and
prompts for the buy-in, which records in the same step. A
buy-in outside the session range asks for confirmation first,
exactly like recording one on the cash page; leave the prompt
blank to seat without buying in. Waitlisted players buy in when
admitted, so a buy-in entered for a waitlist spot is reported
back unrecorded rather than silently dropped. Once the
tournament is finished the winner can take a cash seat the same
way.

### Combined nets and settle-up

Only when the group deferred payments in **both** games, expand
**Optional · Deferred payments across both games** in the control
room or cash session. Combined nets include the tournament net
(`payout + bounties − paid in`, counted
once) plus cash net (`out + adjustments − in`, summed over
every linked session) per player, over everyone who played
any side. The control room shows one combined panel for the
night, not one per session. Before the tournament is finalized the
tournament side is provisional — bounties won so far minus money
paid in, with no payouts awarded and no value on chips still in
play — and the table says so.

**Combined settle up** appears once the tournament is finalized
(the cash session may still be open; its nets then carry the
usual still-open warning). It is the same panel as
[Settle up](#settle-up) — fewest transfers or host-is-bank, a
saved paid checklist, payment handles, recap, optional credit
recording — fed with the combined nets, so one set of transfers
squares the whole night. The combined checklist overlaps the
cash-only and tournament-only checklists — they settle the
same money — so generating any of them replaces the others
(with confirmation when marks exist), and each panel surfaces
the others' paid/recorded state. Withheld event credit from the
tournament side is collected by the host in every mode — the
full amount, even when a cash-side surplus offsets it in the
combined sum — and the remaining residual (promo/house-fee
slices, cash adjustments, chips still on the table) is shown
and can be host-absorbed exactly as in the single-source
panels.

The link travels in **All data** exports; a combined checklist
belongs to its tournament and travels with it (all-data,
tournament and season exports) while both modules are enabled,
even after every session it aggregated has been unlinked. Both
merge by content and identity on import; with either module
disabled, imports skip mixed checklists with a note in the
report. Unlinking a session a paid combined checklist aggregated
does not make that session drawer cash again.

If a paid mixed session moves to a different tournament, reconcile
the original checklist before generating another one. Confirmation
cannot transfer a payment between tournaments. Import rejects two mixed
checklists that cover the same session under different tournaments.

## Data files

New exports identify a cash table across renames. When an older file
could describe a renamed table, match the names before retrying or
restore it to a separate database. Historical seats can exceed the
current table size after a resize.

If a chair conflict would leave a buy-in without a seat, the import
stops without applying any changes. Resolve the seating conflict before
retrying. If the file closes a session with different local activity,
the preview explains why the table stays open. Recount it locally.
Payment corrections carry a change time. An explicit unmark wins a tie
with a paid mark in the same second.

Cash sessions, seats and entries travel in **All data** exports
while the module is enabled (closed-gap seconds and the entry
edit audit trail included; older files without them import as
never-reopened/unedited), and merge by content and identity on
import — re-importing the same file never doubles the ledger,
and re-importing a stale file taken before an edit, void, leave
or close keeps the current local version (noted in the preview)
instead of resurrecting the old row. Players match by portable
identity too, so editing a player's details (or renaming them)
after exporting does not duplicate them — or their credit
entries — when the stale file comes back. Seated or waitlisted
rows a legacy file carries in a closed session are ended at
the close on import, as a live close leaves them. While the module is
disabled, exports omit cash data and imports skip it with a note
in the report. Settle-up checklists (paid marks and
empty-checklist markers included) travel with their session or
tournament whenever the source is in the file — a host who did
not play is added to the file's roster so the checklist is not
dropped (a combined checklist travels with its tournament,
linked or not; the sessions it aggregated are named in the file
when they travel too, so a restored paid checklist still covers
an unlinked session) — and merge the same way; a checklist
overlapping a different saved checklist for the night is
skipped, and a credit-recorded mark only travels when the
credit ledger does. Payment handles
travel with the roster. Both are private,
admin-only data — treat export files accordingly. See
[Data, backups and restore](10-data-and-backups.md).

## Turning it off

Disabling the module never deletes data: sessions and entries stay
in the database and come back when you re-enable it. A fresh
database created while cash is disabled has no cash tables until
the module is first enabled.
