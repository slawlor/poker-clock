# Tournaments

This chapter covers setting up a tournament end to end: profiles,
the blind structure, buy-in split, bounties, late registration,
seating, payouts, deals, and finalizing. For driving the clock
itself see [Running the clock](06-running-the-clock.md); for the
roster and season points see
[Players and seasons](07-players-and-seasons.md).

- [Profiles (templates)](#profiles-templates)
- [Creating a tournament](#creating-a-tournament)
- [The structure planner](#the-structure-planner)
- [Blinds, antes, breaks, and colour-ups](#blinds-antes-breaks-and-colour-ups)
- [The buy-in split](#the-buy-in-split)
- [Rebuys, re-entries, and add-ons](#rebuys-re-entries-and-add-ons)
- [Surrender and re-enter](#surrender-and-re-enter)
- [Bounties: fixed, mystery, progressive](#bounties-fixed-mystery-progressive)
- [Late registration](#late-registration)
- [Check-in, waitlist, and seats](#check-in-waitlist-and-seats)
- [Hand-for-hand, the bubble, and in the money](#hand-for-hand-the-bubble-and-in-the-money)
- [Payouts](#payouts)
- [Deals and the ICM calculator](#deals-and-the-icm-calculator)
- [Manual finish positions and chops](#manual-finish-positions-and-chops)
- [Finalize](#finalize)
- [Cash payouts](#cash-payouts)
- [Optional deferred payments](#settle-up)
- [Copying a tournament](#copying-a-tournament)
- [Editing the structure live](#editing-the-structure-live)
- [Results CSV and the structure sheet](#results-csv-and-the-structure-sheet)

## Profiles (templates)

A profile is a reusable tournament template: game, buy-in, starting
stack, bounty, promo, house-fee and event-credit portions, rebuy / re-entry / add-on rules,
blind structure with breaks, payout structure, points formula, and
clock appearance. Manage them under **Admin → Profiles**.

To migrate just templates from another app, supply a `profiles` array in
a [starter file](10-data-and-backups.md#import-from-another-system).
Each template needs an `external_id`, `name`, `buyin_cents`,
`starting_stack` and ordered `levels`. The import creates reusable
templates without starting a tournament.

**Snapshot semantics.** Creating a tournament copies the profile's
settings into the tournament. Editing a profile afterwards never
changes a tournament already created from it, and per-event edits
never write back to the profile. For a change you want every week,
edit the profile; for a one-off, edit the tournament at setup.

To make a variant, use **Copy** on the profiles list (or **Copy
profile** in the editor). The copy opens in the editor for tweaking;
the original is untouched.

### Seeded templates

A fresh database is seeded with these profiles. All of them allow
re-entry through level 7 at the full buy-in for a fresh starting
stack, with no rebuys or add-ons, unless noted.

| Profile | Buy-in split (prize / bounty / promo / house fee / event credit) | Stack |
| --- | --- | --- |
| NLHE $100 Re-Entry | $95 / $0 / $5 | 25,000 |
| NLHE $120 Re-Entry | $115 / $0 / $5 | 30,000 |
| NLHE $100 Bounty | $70 / $25 / $5 | 25,000 |
| PLO $100 Re-Entry | $95 / $0 / $5, equal blinds, no ante | 25,000 |
| PLO $120 Bounty | $85 / $30 / $5, equal blinds, no ante | 30,000 |
| PLO5 $100 | $100 / $0 / $0, equal blinds, no ante | 25,000 |
| Main Event $200 | $195 / $0 / $5 | 40,000 |
| Drawmaha $100 | $100 / $0 / $0, equal blinds, no ante | 25,000 |
| Christmas Progressive Bounty | $37 / $24 progressive / $39 promo | 25,000 |
| NLHE $50 Event Credit | $45 / $0 / $0 / $0 / $5 credit, 15-minute levels, no mini-breaks | 25,000 |
| NLHE $100 Event Credit | $95 / $0 / $0 / $0 / $5 credit, 15-minute levels, no mini-breaks | 25,000 |
| NLHE $150 Event Credit | $145 / $0 / $0 / $0 / $5 credit, 15-minute levels, no mini-breaks | 25,000 |

To put the promo portion into named funds, use
[Admin → Promotions](14-game-night.md#promotions). For example, allocate
$24 per entry to a jackpot, $10 to high hands and $5 to a season prize.
Repeat after late entries. The allocated money already came from the buy-in.

The three Event Credit profiles are a rotating-buy-in format: pick
the $50, $100 or $150 template for the night and $5 of every buy-in
— and of every re-entry, including surrender-and-re-enter — is
withheld as that player's credit toward a future main event instead
of reaching the prize pool. They run 15-minute levels with no
mini-breaks (the full breaks after levels 7 and 14 remain). Existing
databases gain these profiles once on upgrade; deleting one sticks,
and saved profiles are never modified. Balances, the per-entry
audit trail, redemptions and manual adjustments live under
**Admin → Event credit**.

Accrued credit **vests only when its tournament is finalized**.
While the tournament is scheduled or running the accrual is
*pending*: shown on the Event credit page (and in each player's
history, marked pending), but not part of the redeemable balance
and not spendable. Finalizing vests it; **cancelling the
tournament voids its pending credit** — it never vests and no
ledger entries are written to reverse it. A positive manual
adjustment is vested immediately. A balance can never go below
zero: a redemption or negative adjustment that would take the
vested balance below zero is refused (the refusal names the
vested and pending amounts), while a positive correction may
partially cure a pre-existing negative balance. Event credit is
separate from the optional host credit ledger: it is restricted
credit, never cash on deposit, and never offsets money owed to
the host.

Deleting a tournament deletes its entries and the credit they
accrued. The delete confirmation names that amount and whether
it is vested, pending or already void. Deleting a *finished*
tournament whose vested credit a player has already redeemed is
refused if it would take that player's balance below zero —
record a correcting positive adjustment for the player first,
then delete. Deleting an unfinished or cancelled tournament is
never blocked by event credit, since pending/void credit is not
part of any balance.

The Christmas profile's $39 promo portion is $24 + $10 + $5 of
side-promo slices riding in the promo portion; it runs 18-minute
levels with no antes. Treat every seeded profile as a starting
point — copy it and edit the copy rather than fighting the defaults.

## Creating a tournament

![Tournament setup with a late registration cutoff, equal pot-limit blinds and a scheduled break](screenshots/tournament-setup.png)

1. Go to **Admin → Tournaments → New tournament**.
2. Pick a **Profile** first. Everything below fills in from it.
3. Optionally pick a **Season**, set the **Scheduled date**, and give the event
   a **Name** (blank uses the profile name).
4. Adjust any per-event overrides: buy-in, stack, bounty, promo, house fee,
   event credit,
   extra-entry rules, late registration, tables, chip colours, and
   clock appearance.
5. Expand **Blind structure** to review or edit the levels (below).
6. Choose **Create tournament**. You land in the control room.

The scheduled date defaults to today in your browser's time zone.
Copying a tournament preserves its scheduled date. The tournament list
also shows when you created each event. Finished events show the local
finish date and the original schedule when the two differ, including
games that ran past midnight.

> **Warning:** choosing a different profile after making edits resets
> those edits to the new profile's values. Pick the profile first,
> then edit.

Creating the event saves a separate snapshot (see
[Profiles](#profiles-templates)), so later profile edits are safe.

### Editing the blind structure at setup

In the **Blind structure** editor you can:

- Edit small blind, big blind, ante, and minutes on each row.
- Move rows up or down, add levels, and add breaks.
- Set one duration for every play level: enter **Minutes per play
  level** and press **Apply to all except breaks**. Break rows keep
  their own durations.

The final level repeats until the tournament ends, so the structure
does not need to be long enough to finish the event.

## The structure planner

If you would rather describe the night than hand-write levels, open
**Plan my structure…** in the blind structure editor (in a profile
or at tournament setup).

1. Enter how many **Players** you expect and the **Target duration
   (hours)**.
2. Pick a **Starting-stack depth**: **Turbo · ~100**,
   **Standard · ~250**, or **Deep · ~400** big blinds.
3. Set **Minutes per level**, or leave it blank to derive the level
   length from the duration. Choose an **Ante style** (none,
   big-blind ante from a level, or big-blind ante from level 1) and
   a break cadence (**Break every N levels**, **Break minutes**).
4. Choose denominations: enter your own chip set, or have one
   suggested — pick the **Smallest chip** and how many denominations
   you want. The default ladder is 25/100/500/1000/5000.
5. Review the preview: starting stack, blinds, the exact per-player
   chip breakdown, and the total chips needed for the field,
   including extra stacks for re-entries/add-ons (set **Extra
   stacks** yourself or leave blank for an estimate).
6. Press **Apply plan** to load it into the editor, then save as
   usual.

Blinds grow geometrically to the level where the field holds about
20 big blinds in total, snapped to the denominations still in play
at each level, with colour-up levels filled in. The preview is
editable and nothing changes until you press **Apply plan**.

> **Warning:** if you enter inventory counts for the chips you own
> and the plan needs more than you have, the planner warns you.
> Check that warning before game night, not during the first
> colour-up.

## Blinds, antes, breaks, and colour-ups

Each play level has a small blind, big blind, ante, and duration.
Breaks are rows with a duration only. Equal blinds with no ante
suit pot-limit games; the **Pot-limit · match small blind to big
blind and clear antes** helper in the editor converts a structure
in one step.

**Chip denominations and colour-ups** are configured during setup
under **Tables, chip colours and clock appearance**: for each chip,
set its value, colour, and the level after which it is removed
(**Remove after level**; keep in play if you never remove it). The
clock and control room then show colour-up reminders as that level
approaches and arrives.

> **Note:** the app only reminds. Exchanging chips and running chip
> races at the table is the host's job.

## The buy-in split

Every buy-in (and every re-entry) is split five ways:

- **Prize pool** — what remains after the other four portions.
- **Bounty portion** — funds the bounty pool (0 = no bounties).
- **Promo portion** — carved out for promotions; it does not go to
  the prize pool.
- **House fee portion** — kept by the house (for example to cover
  food, cards or the room); like the promo slice it leaves the
  pool and is never paid back out to players.
- **Event credit portion** — withheld as that player's credit
  toward a future main event (0 = off). Every funded entry accrues
  it again, so re-entering three times accrues four slices in
  total. The accrual is *pending* until the tournament is
  finalized, then it *vests* and can be redeemed under
  **Admin → Event credit**; cancelling the tournament voids it.
  The accrual is recorded on the entry itself, so undoing an
  entry reverses its credit exactly.

Set the portions under **Buy-in, bounties, starting stack and extra
entries** (**Bounty portion of buy-in**, **Promo portion of
buy-in**, **House fee portion of buy-in**, **Event credit per
buy-in / re-entry**). The four carved-out portions must fit inside
the buy-in. Example: a $100 buy-in with a $25 bounty, $5 promo and
$10 house fee puts $60 in the prize pool per entry. The clock,
dashboard, control room and structure sheet show the running
promo, house-fee and event-credit totals alongside the prize and
bounty pools, so the split is never a surprise at payout time.

> **Warning — money:** rebuys and add-ons count in full toward the
> prize pool and accrue no event credit; only buy-ins and
> re-entries fund bounties, promos, house fees and event credit.
> Because a re-entry funds fresh slices, a re-entry must cost at
> least the bounty + promo + house fee + event credit it funds.
> The app rejects a cheaper re-entry rather than letting the pools
> go negative. At finalize the promo, house-fee and event-credit
> slices are discarded from the payout math exactly as displayed —
> payouts plus bounties conserve the money collected minus those
> slices, and the credit stays on the players' balances.

## Rebuys, re-entries, and add-ons

Each extra-entry type is configured independently in the profile or
at setup, under **Re-entry / rebuy / add-on**:

- **Rebuys** and **Re-entries**: enable the type, then set its cost,
  chips received, **Max per player** (0 = unlimited), and the level
  through which it is allowed.
- **Add-on**: enable it and set cost and chips. An add-on is once
  per player.

In the control room each is one tap on the player's card (**Rebuy**,
**Re-enter**, **Add-on**), available while its window is open and
the player is under the cap. Re-entry and rebuy windows are
independent of late registration (below).

## Surrender and re-enter

While the re-entry window is open, a live player's **Surrender +
re-enter** button in the control room gives up their current stack
and buys a fresh entry — handy at a break when a short stack would
rather start over. It counts as a re-entry for the per-player cap,
the pools, and points, and the player's bounty resets to its
starting head value.

What happens to the surrendered head value (the grown head in
progressive games) follows the **Surrendered bounty goes to**
setting on the profile, snapshotted into each tournament:

- **Prize pool · added to the pot** (default) — the money joins the
  prize pool.
- **Winner · unclaimed, champion collects it** — it stays unclaimed
  and the champion collects it at the end.
- **Removed · leaves play, bounty pool shrinks** — the money leaves
  play entirely.

Pool displays reflect the choice live. Tournaments created before
this option existed keep their old behaviour (fixed bounties to the
winner, progressive heads removed) until edited.

> **Warning — money:** surrender is not available in mystery bounty
> tournaments, because it would strand an envelope. Chips in play
> assume the surrendered stack was a starting stack unless a chip
> count was recorded for the player — record the count first if the
> stack was much bigger or smaller.

## Bounties: fixed, mystery, progressive

Set the bounty contribution and choose the format under **Buy-in,
bounties, starting stack and extra entries** → **Bounty format**.
Use **Fixed** with a zero contribution to disable bounties. When a
player busts, tap **Bust** and answer **Who busted them?** so the
bounty is credited; choose **Nobody / split pot / unknown** when
there is no single hunter.

### Fixed

Each knockout pays the hunter the flat bounty amount. The winner
collects their own bounty plus any unclaimed heads (no-hunter
busts, manual finishes), so the bounty pool always pays out in
full. Surrendered heads follow the
[surrender disposition](#surrender-and-re-enter) instead.

### Mystery

Each knockout draws one random envelope, without replacement.

- Leave **Mystery prizes** blank for the automatic set: a low prize
  (half the bounty) and a high prize (one-and-a-half times) per pair
  of entries.
- Or enter your own list, such as `10, 10, 20, 60` for a $25
  contribution. The prizes must be different positive amounts
  averaging the bounty per entry; each full group of entries funds
  another set.
- Extra entries fund standard envelopes (worth the bounty amount),
  which can combine into new prize sets as players join or
  re-enter. Paid prizes stay paid.
- The control room shows the remaining prizes, and the clock
  announces the last draw. **Undo** reverses an award.
- The champion gets the last envelope.

### Progressive (PKO)

Half of the eliminated player's current bounty is paid to the
hunter in cash; the remainder, including any odd cent, is added to
the hunter's own bounty. Re-entry gives a fresh bounty at the
starting value. The last survivor collects their own bounty.

> **Warning — money:** in progressive games you must identify the
> winner of every knockout, and the tournament must finalize with
> one survivor. Manual chops are unavailable, and undo across a
> re-entry is unavailable. If your group likes to chop, pick fixed
> or mystery instead.

## Late registration

**Finding players.** With more than ten choices, select **Search players**
next to the roster, type part of a name or nickname, then choose the
match. The search ignores case and accents. Tap **Register (buy-in)**,
**Check in** or **Waitlist** to complete the action. Long player lists
also have a search field. Filtering leaves totals and finish order intact.

In a regular tournament, **Bust** records the elimination immediately.
Use **Undo last bust** to correct a mistake. In bounty events, choose who
won the bounty. With more than ten candidates, filter that list too.

**Late registration** controls first buy-ins only; re-entry and
rebuy windows are separate. All scheduled (not yet started) events
accept players. Choose one of:

- **Close at start** — no first buy-ins once the clock starts.
- **No cutoff** (the default) — first buy-ins stay open.
- **Through level N** — open through level N, including the break
  after it, and closed when level N+1 begins. For example, through
  level 7 includes the break after level 7 and closes when level 8
  begins.

Details that matter at the table:

- The current play level decides eligibility, even while paused.
- Rewinding the clock to an earlier level can reopen registration.
- The final level repeats until the event ends, so choosing that
  level keeps registration open until the end.

## Check-in, waitlist, and seats

![Control room with live clock controls, player registration and two balanced tables](screenshots/control-room.png)

**Check in** and **Waitlist** in the control room track arrivals
without taking money or adding chips. Buy a player in from either
list before registration closes. The waitlist shows arrival order;
the host chooses whom to admit — nobody is promoted automatically.

For seating:

1. Choose **Seats per table** (2–12) during setup, or in the
   control room.
2. Press **Draw random seats** to randomize the field across
   tables.
3. After that, buy-ins, eliminations, re-entries, and undos balance
   the tables automatically. Table sizes differ by at most one
   player.

Seats display as **T2 · S3** — table 2, seat 3.

**Seat lookup.** With automatic seating on, players can find their
own seat: the clock and the dashboard show a **Find your seat** QR
code linking to the public `/seat/<tournament-id>` page, where
typing a name (or nickname) shows that player's table and seat —
and tapping the name shows the table itself: an oval with every
seat around it, the player's own seat highlighted, open seats
marked, and tabs to look at the other tables.
The page is read-only, needs no PIN, lists entered players only
(check-ins who have not bought in yet are not listed), and
refreshes itself as tables balance; busted players show as out
with their finish position. Turn the QR code off with **Seat-lookup
QR code** under **Tables, chip colours and clock appearance** in
the profile/tournament setup, or the **Seat-lookup QR** toggle in
the control room — that hides the code, not the page, so a link you
share yourself keeps working. See also
[Running the clock](06-running-the-clock.md#seat-lookup-qr-code).

## Hand-for-hand, the bubble, and in the money

Near the money, press **🤚 Hand for hand** in the control room. The
level timer freezes and every clock screen shows a HAND FOR HAND
banner. Press **Next hand** as each hand finishes; the screens show
the hand count, and the timer does not move during the mode.
**End hand-for-hand** resumes the clock from where it froze if it
was running when the mode started, or leaves it paused if it was
already paused. Start/resume are blocked while the mode is on, so
the timer cannot restart by accident.

The clock marks the bubble (amber, with players left vs. places
paid) and announces **In the money** once the field is inside the
payouts. See
[colour semantics](06-running-the-clock.md#colour-semantics).

## Payouts

Set the **Payout structure** in the profile or at setup:

- **Auto (by field size, ~top 15%)** — the paid places and
  percentages scale with the field. Small fields pay fewer places
  (for example 2 places for 2–6 entries, 3 for 7–9); larger fields
  pay roughly the top 15%.
- **Custom percentages** — enter percentages by place, comma
  separated (for example `50, 30, 20`).

Rules the math enforces:

- Paid places are capped at the number of unique players, so
  re-entries cannot create places nobody can finish in.
- Payouts are rounded to whole dollars, with the rounding remainder
  going to 1st place.
- In fixed-bounty games the winner also collects their own bounty
  plus any unclaimed heads, so the bounty pool pays out in full.

The live payout table is on the clock screen and in the control
room, so the room can always see what each place is worth.

## Deals and the ICM calculator

When the remaining players want to chop, record stacks first:

1. In the control room, open **Chip counts & deal calculator** and
   enter each remaining player's chips. Counts also show on the
   clock's players panel.
2. Press **Save chip counts**, then **Calculate deal**.
3. Compare the three splits of the prizes for the places still in
   play, rounded to whole dollars:
   - **ICM** — Malmuth–Harville independent chip model equity.
   - **Chip chop** — proportional to chip counts.
   - **Even** — equal shares.
4. Press **Apply ICM & finalize** (or chip chop / even) to set
   finish positions by chip count and lock the chosen payouts.
   If the proposal has changed, recalculate and review it again.
   Finished clocks show the locked payouts.

API clients must send the `proposal_id` from `GET /api/tournaments/{id}/deal`
alongside `method` in `POST /api/tournaments/{id}/deal/apply`. A missing
or stale ID returns HTTP 409. Review the new split before retrying.

> **Warning — money:** with progressive or mystery bounties the
> calculator is a guide only — unsettled heads and envelopes cannot
> be split cleanly, so applying a deal is refused. Settle bounties
> by hand or play it out. ICM is exact up to 12 players. If the
> recorded counts do not add up to the chips in play, the
> calculator warns and applying needs an explicit confirmation.
> Counts go stale as chips move: a hunter's count clears on a bust,
> and rebuys/add-ons add to a recorded count — re-count before you
> agree a deal.

## Manual finish positions and chops

Finish positions are recorded automatically as players bust. For a
chop agreed outside the calculator, set positions by hand: use the
✎ edit control on each remaining player in the control room to set
their finish position, then finalize. (Not available in progressive
bounty games — see [Bounties](#bounties-fixed-mystery-progressive).)

## Finalize

When heads-up ends (or positions are set manually), press
**Finalize tournament** in the control room. The winner is assigned
1st, and payouts, bounties, and points are computed and locked;
season standings update immediately.

Finalize is strict, on purpose:

- Finish positions must be exactly 1st through last — no gaps, no
  duplicates.
- Payouts must add up to the prize pool, and bounties to the bounty
  pool. Money is conserved exactly in every mode (except surrendered
  heads set to **Removed**, which leave play by design, and the
  promo/house-fee slices, which leave the pool by design).

If finalize refuses, fix the positions or the missing knockout
attribution it names, then try again. Do not work around it by
editing amounts by hand — the refusal means the ledger does not
reconcile.

## Cash payouts

Use **Cash payouts** in the control room after finalizing a tournament
where you collected buy-ins as players entered. The amounts here are
what the host still needs to hand out.

1. For a player who received bounty money during play, select
   **Bounties paid … · Edit**. Enter the **total paid so far** in
   dollars. Entering a new amount replaces the previous total.
2. Give the player the amount on **Mark … paid**, then select the
   button and confirm. This marks the prize and remaining bounties paid.
3. Check **Remaining to pay**. Use **Refresh** if another host is
   helping. **Clear marks** resets both payment amounts for that
   player. Re-enter any bounties already paid before using the new balance.

For example, Sam bought in for $100, won a $300 prize and earned $50 in
bounties. You handed Sam $20 of those bounties during play.

| What you need to know | Calculation | Amount |
| --- | --- | ---: |
| Total winnings | $300 prize + $50 bounties | $350 |
| Cash still due | $350 winnings − $20 already paid | **$330** |
| Profit in the results | $350 winnings − $100 entry | $250 |

Payment marks are private to admins. They travel with tournament
exports and leave points, winnings and credit balances unchanged.
The app blocks deletion while a tournament has recorded payouts.

## Settle up

Use **Optional · Settle deferred payments** only when the group
agreed to exchange money at the end. Both modes calculate each
player's net (`payout + bounties − total entry costs`).

- **Fewest transfers** calculates payments between players:
  provably the shortest list for up to 18 players with a
  nonzero net, and a shortest-found list (exact-match/subset
  shortcuts plus greedy pairing) for larger fields.
- **Host is the bank** routes each net payment through the host.
  With the figures above it would show $250 in profit, so it would
  give the wrong amount for a cash buy-in.
- **Save paid checklist** saves the transfers for marking as paid.
  Changing the mode, host or residual handling can replace the saved
  checklist. The app asks before replacing paid or credit-recorded
  transfers. Identical transfers keep their marks.

Once you record a cash payout, the app blocks tournament and combined
net payments. Conversely, if a tournament or mixed transfer is marked
paid or recorded in credit, review that checklist before entering cash
payouts. Correct mistaken marks only after checking what changed hands.
See [reversing a ledger payment](08-credit-ledger.md#the-ledger-is-immutable--void-dont-delete).

The promo, house-fee and event-credit slices (and surrendered
bounties set to **Removed**) leave the pool by design, so
tournament nets usually sum below zero. The slices are not
treated alike at settle-up, though. Withheld **event credit** is
money the host holds against player balances, so the host
collects exactly that slice in every mode: even plain **Fewest
transfers** routes it to the host (pick a host player — the
checklist cannot be saved or marked paid without one, and the
host's adjusted net shows the amount), while **Host absorbs the
remaining residual** and host-is-bank include it in what the
host takes on. Collecting it does not change anyone's
event-credit balance. What remains after the credit — promo and
house-fee slices, removed surrendered bounties — is shown as the
**residual**, money that is not owed between players, unless you
tick **Host absorbs the remaining residual** or use
host-is-bank, where the host absorbs it by construction. A
host-less checklist saved before this rule cannot be marked
paid; regenerate it with a host so the credit is collected.

Payment handles from the roster (Admin → Players, admin-only)
appear beside each transfer: PayPal.Me amount links, Interac
e-Transfer instructions, or free text. **Copy recap**, **Email
recap** and **Recap .txt** produce a plain-text summary for the
group chat. With the [credit ledger](08-credit-ledger.md)
enabled, a saved transfer can also be recorded there (payer
repayment + recipient withdrawal); it is never automatic. The
same panel serves cash sessions — see
[Cash games](13-cash-games.md#settle-up).

Running a cash game alongside? The control room's **Mixed
night — cash game** card (while the cash module is enabled)
lets you link a cash session and seat busted players in one tap.
Pay tournament prizes here and redeem cash-game chips at the table.
Only combine nets if both games used deferred payments. See
[Mixed nights](13-cash-games.md#mixed-nights).

## Copying a tournament

**Copy tournament** (in the control room and on the tournaments
list) duplicates the settings and structure snapshot into a fresh
scheduled tournament — no entries, no results — and opens its
control room. Use it to rerun last week's exact setup, including
any per-event overrides you made.

## Editing the structure live

Mid-tournament, open **Blind structure** in the control room and use
**Edit** on a future row to change its duration, blinds, or ante.
Breaks have duration only. The current and elapsed rows are
protected, so you cannot rewrite history or shorten the level in
progress; skip or adjust the clock instead (see
[Running the clock](06-running-the-clock.md)).

## Results CSV and the structure sheet

- **Results CSV** in the control room downloads one row per player:
  finish, entries, spent, prize, bounties, points, and net, with
  money as plain decimals for spreadsheets.
- **Structure sheet** (in the control room, or next to each profile)
  opens a print-friendly page with the buy-in breakdown, entry
  rules, points formula, full blind structure, and current payouts.
  Print it for the table or save it as a PDF.

For full import/export of tournaments and seasons, see
[Data and backups](10-data-and-backups.md).

---
[← Manual home](README.md) · [Previous: Running as a service](04-running-as-a-service.md) · [Next: Running the clock](06-running-the-clock.md)
