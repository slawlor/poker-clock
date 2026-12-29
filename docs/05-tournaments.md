# Tournaments

Set up and run tournaments from profiles to final payouts. For clock screens and audio, see [Running the clock](06-running-the-clock.md); for players and season points, see [Players and seasons](07-players-and-seasons.md).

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
- [Settle up](#settle-up)
- [Copying a tournament](#copying-a-tournament)
- [Editing the structure live](#editing-the-structure-live)
- [Results CSV and the structure sheet](#results-csv-and-the-structure-sheet)

## Profiles (templates)

Manage reusable templates under **Admin → Profiles** (or import them via [starter JSON](10-data-and-backups.md#import-from-another-system)). Creating a tournament copies the profile's settings as a snapshot — later profile edits never change existing tournaments. Use **Copy** to duplicate a template before modifying it.

### Seeded templates

All seeded profiles allow re-entry through level 7 at full buy-in for a fresh starting stack, with no rebuys or add-ons:

| Profile | Buy-in split (prize / bounty / promo / house / credit) | Stack |
| --- | --- | --- |
| NLHE $100 Re-Entry | $95 / $0 / $5 / $0 / $0 | 25,000 |
| NLHE $120 Re-Entry | $115 / $0 / $5 / $0 / $0 | 30,000 |
| NLHE $100 Bounty | $70 / $25 / $5 / $0 / $0 | 25,000 |
| PLO $100 Re-Entry | $95 / $0 / $5 / $0 / $0 (equal blinds, no ante) | 25,000 |
| PLO $120 Bounty | $85 / $30 / $5 / $0 / $0 (equal blinds, no ante) | 30,000 |
| PLO5 $100 | $100 / $0 / $0 / $0 / $0 (equal blinds, no ante) | 25,000 |
| Main Event $200 | $195 / $0 / $5 / $0 / $0 | 40,000 |
| Drawmaha $100 | $100 / $0 / $0 / $0 / $0 (equal blinds, no ante) | 25,000 |
| Christmas Progressive Bounty | $37 / $24 PKO / $39 promo / $0 / $0 (no antes) | 25,000 |
| NLHE $50 Event Credit | $45 / $0 / $0 / $0 / $5 credit (15-min levels, no mini-breaks) | 25,000 |
| NLHE $100 Event Credit | $95 / $0 / $0 / $0 / $5 credit (15-min levels, no mini-breaks) | 25,000 |
| NLHE $150 Event Credit | $145 / $0 / $0 / $0 / $5 credit (15-min levels, no mini-breaks) | 25,000 |

- To split promo slices into named funds (e.g. jackpot + high hand), use [Admin → Promotions](14-game-night.md#promotions).
- **Event credit** accrues per buy-in and re-entry (including surrender-and-re-enter) under **Admin → Event credit**. Credit is **pending** while the tournament is scheduled or live, **vests** into the redeemable balance when finalized, and is **voided** if the tournament is cancelled. Positive manual adjustments vest immediately. Balances cannot go below zero; deleting a finished tournament is blocked if erasing its vested credit would push a player negative (record a correcting positive adjustment first). Event credit is separate from the optional host credit ledger.

![Event credit overview showing vested balances, funded entries, redemptions and manual adjustments](screenshots/event-credit.png)

## Creating a tournament

![Tournament setup with a late registration cutoff, equal pot-limit blinds and a scheduled break](screenshots/tournament-setup.png)

1. Open **Admin → Tournaments → New tournament**.
2. Pick a **Profile** first (changing the profile later resets unsaved edits).
3. Optionally set **Season**, **Scheduled date** (defaults to local today), and **Name** (blank uses the profile name).
4. Adjust any one-off overrides and expand **Blind structure** to edit levels, add breaks, or apply one play duration via **Apply to all except breaks**.
5. Click **Create tournament** to open the control room.

The final play level repeats until the event ends.

## The structure planner

Open **Plan my structure…** inside the blind structure editor to generate a schedule automatically:

1. Enter expected **Players**, **Target duration (hours)**, and **Starting-stack depth** (Turbo ~100 BB, Standard ~250 BB, Deep ~400 BB).
2. Set **Minutes per level** (or leave blank to calculate from target duration), **Ante style**, and break cadence.
3. Enter your chip denominations (or let the planner suggest a set from your smallest chip; default ladder `25/100/500/1000/5000`).
4. Review the preview — blinds grow geometrically to ~20 BB total in play, snapped to live denominations with colour-up levels and exact per-player chip counts. If you enter chip inventory counts, the planner warns on any shortfall.
5. Click **Apply plan** to load it into the editor.

## Blinds, antes, breaks, and colour-ups

Play rows set small blind, big blind, ante, and minutes; break rows set minutes only. Use **Pot-limit · match small blind to big blind and clear antes** to convert a schedule for pot-limit games.

Under **Tables, chip colours and clock appearance**, list each chip denomination's value, colour, and **Remove after level** (0 = keep in play). The clock and control room display colour-up reminders automatically; the host handles chip exchanges and races at the table.

## The buy-in split

Every buy-in and re-entry splits into five slices (the four carve-outs must fit inside the buy-in):

- **Prize pool** — remainder paid out by finish place.
- **Bounty** — funds the bounty pool (`0` = off).
- **Promo** — carved out for promotions; leaves the prize pool.
- **House fee** — retained by the house; leaves the prize pool.
- **Event credit** — per-player credit toward a future event (`0` = off); pending until finalize, reversed if an entry is undone.

> **Warning — money:** Rebuys and add-ons go 100% to the prize pool and accrue no event credit. Because each re-entry funds fresh slices, a re-entry must cost at least `bounty + promo + house fee + event credit`. Finalize discards promo, house-fee, and event-credit slices from payout math exactly as displayed.

## Rebuys, re-entries, and add-ons

Configure each independently under **Re-entry / rebuy / add-on**:

- **Rebuys & Re-entries:** cost, chips, max per player (`0` = unlimited), and last eligible play level.
- **Add-on:** cost and chips (at most one per player).

In the control room, each available option is a one-tap button on the player's row or card.

## Surrender and re-enter

While re-entry is open, an alive player can tap **Surrender + re-enter** to forfeit their stack and buy a fresh entry. It counts as a re-entry for caps, pools, and points, and resets their bounty head.

The surrendered bounty head follows **Surrendered bounty goes to** (set on the profile and snapshotted):

- **Prize pool** (default) — moves to the prize pool.
- **Winner** — stays unclaimed for 1st place at finalize.
- **Removed** — leaves play, reducing the bounty pool.

> **Warning — money:** Not available in mystery bounty games (would strand an envelope). Chips in play assume the surrendered stack equalled a starting stack unless you recorded that player's chip count first.

## Bounties: fixed, mystery, progressive

Set a positive bounty contribution and pick a format under **Bounty format** (use Fixed with `$0` for no bounties). When busting a player, select who won the bounty.

- **Fixed:** Each knockout pays the flat bounty. Fixed bounties allow **Nobody / split pot / unknown**; the winner collects their own head plus any unclaimed heads so the bounty pool pays out in full.
- **Mystery:** Each knockout draws a random envelope without replacement. Leave **Mystery prizes** blank for automatic low/high pairs (0.5× and 1.5× the bounty), or list distinct positive prizes averaging the bounty (e.g. `10, 10, 20, 60` for `$25`). Partial sets start as standard envelopes and convert as entries grow; already-drawn prizes stay paid. Undo returns the envelope; the winner gets the last envelope.
- **Progressive (PKO):** Half of the victim's current head pays cash to the hunter; the other half (including any odd cent) adds to the hunter's head. Re-entry resets the head. The last survivor keeps their own head.

> **Warning — money:** In PKO games, every knockout must name a hunter and the event must finish with one survivor. Manual chops and undoing across a re-entry are disabled.

## Late registration

Use **Search players** whenever more than 10 players exist (case- and accent-insensitive).

**Late registration** gates first buy-ins only (separate from rebuy/re-entry windows). Scheduled events always accept players. Once started:

- **Close at start** — closes when the clock starts.
- **No cutoff** (default) — stays open.
- **Through level N** — open through play level N and the break immediately after it; closes when level N+1 starts.

Eligibility follows the current play level (even while paused); rewinding the clock can reopen registration.

## Check-in, waitlist, and seats

![Control room with live clock controls, player registration and two balanced tables](screenshots/control-room.png)

**Check in** and **Waitlist** track arrivals without recording money; buy players in from either list before registration closes (waitlist promotion is manual).

To enable auto-balanced seating:

1. Set **Seats per table** (`2`–`12`) at setup or in the control room.
2. Click **Draw random seats**. Buy-ins, busts, re-entries, and undos then keep tables balanced within one player (`T2 · S3` = Table 2, Seat 3).

With seating on, the clock and dashboard show a **Find your seat** QR code linking to `/seat/<id>`. Players type their name or nickname and tap it to view an oval table map with their seat highlighted and tabs for all tables (public, read-only, entered players only, auto-refreshing). Hide the QR code via **Seat-lookup QR** in clock options (the link still works). See [Seat-lookup QR code](06-running-the-clock.md#seat-lookup-qr-code).

![Find-your-seat oval table showing Blake highlighted at Table 2 Seat 8 with open seats and table tabs](screenshots/seat-table.png)

## Hand-for-hand, the bubble, and in the money

Tap **🤚 Hand for hand** near the money to freeze the clock and show a banner on every display. Tap **Next hand** after each hand and **End hand-for-hand** to resume (if it was running before) or stay paused. Start/resume buttons lock while hand-for-hand is active.

The clock highlights the bubble in amber and announces **In the money** once inside paid places (see [Colour semantics](06-running-the-clock.md#colour-semantics)).

## Payouts

Configure **Payout structure** as **Auto (~top 15%)** or **Custom percentages** (comma-separated, e.g. `50, 30, 20`).

- Paid places are capped at unique players (re-entries cannot create empty paid places).
- Payouts round to whole dollars with any remainder going to 1st place.

## Deals and the ICM calculator

1. Enter stacks for every alive player under **Chip counts & deal calculator** and click **Save chip counts** → **Calculate deal**.
2. Compare **ICM** (Malmuth–Harville, exact up to 12 players), **Chip chop**, and **Even** splits of the remaining prizes.
3. Click **Apply … & finalize** to assign finish positions by chip count and lock the split.

API callers must pass `proposal_id` from `GET /api/tournaments/{id}/deal` into `POST /api/tournaments/{id}/deal/apply` (stale proposals return HTTP 409).

> **Warning — money:** Deals cannot be applied in progressive or mystery bounty games (calculator is guide-only). If counted chips do not match chips in play, the calculator warns and requires explicit confirmation. Re-count before applying a deal — a bust clears the hunter's count, while rebuys/add-ons add to it.

## Manual finish positions and chops

Busts set finish positions automatically. For a custom chop, click `✎` next to each player to set finish positions manually, then finalize (unavailable in PKO).

## Finalize

Click **Finalize tournament** when one player remains (or all positions are assigned). Finalize assigns 1st to the last survivor, locks payouts, bounties, and points, vests event credit, and updates season standings.

Finalize refuses unless positions are contiguous `1..N` with no duplicates and payouts + bounties reconcile exactly with the pools. Fix any reported issue before retrying.

## Cash payouts

When buy-ins were collected in cash at entry, use **Cash payouts** in the control room after finalizing:

1. If you already paid bounty cash during play, click **Bounties paid … · Edit** and enter the **total paid so far** (replaces the prior value).
2. Hand the player the remaining amount shown on **Mark … paid**, then click and confirm.
3. Confirm **Remaining to pay** reaches `$0`. Use **Refresh** if another host is helping, or **Clear marks** to reset a player's marks.

Example: Sam bought in for $100, won a $300 prize and $50 in bounties, and already received $20 in bounty cash during play.

| Metric | Calculation | Amount |
| --- | --- | ---: |
| Total winnings | $300 prize + $50 bounties | $350 |
| Cash still due | $350 − $20 already paid | **$330** |
| Net profit in results | $350 − $100 entry | $250 |

Cash payout marks are admin-only, travel in tournament exports, and block tournament deletion while recorded.

## Settle up

Expand **Optional · Settle deferred payments** **only** when players settled nothing in cash during play and are settling net results (`payout + bounties − spent`) at the end.

- **Fewest transfers:** Shortest peer-to-peer transfer list (exact up to 18 nonzero players; subset + greedy heuristic for larger fields).
- **Host is the bank:** Every player settles directly with the chosen host.
- **Save paid checklist:** Persists marks across reloads. Only one active checklist exists per night; switching mode/host/absorb asks before replacing paid or credit-recorded marks (identical transfers keep their marks).

Cash payouts and deferred net transfers are mutually exclusive for a tournament — recording either blocks the other. To undo a credit-ledger transfer, see [voiding a transaction](08-credit-ledger.md#the-ledger-is-immutable--void-dont-delete).

**Residuals and withheld event credit:** Promo, house-fee, event-credit, and removed surrendered bounty slices leave the pool, so nets typically sum below zero. Because player balances claim withheld **event credit**, the host collects that slice in every mode (plain **Fewest transfers** requires choosing a host before saving or marking paid; player balances are unchanged). Any remaining promo/house slice stays as **residual** unless you check **Host absorbs the remaining residual** or use host-is-bank.

Player payment handles (PayPal.Me links, Interac e-Transfer, or free text) appear alongside transfers, with **Copy recap**, **Email recap**, and **Recap .txt**. When host credit is enabled, saved transfers can be recorded in the ledger one by one. See [Cash games → Settle up](13-cash-games.md#settle-up) and [Mixed nights](13-cash-games.md#mixed-nights) for linking a cash game.

## Copying a tournament

Click **Copy tournament** (in the control room or tournaments list) to duplicate settings, structure, and scheduled date into a fresh scheduled event with no entries or results.

## Editing the structure live

Under **Blind structure** in the control room, click **Edit** on any future row to change its blinds, ante, or duration (breaks have duration only). Current and elapsed rows are locked; adjust the live timer instead.

## Results CSV and the structure sheet

- **Results CSV:** One row per player (`finish,player,entries,spent,prize,bounties_won,bounty_amount,points,net`) in plain decimals.
- **Structure sheet:** Print-friendly summary of buy-in split, rules, points formula, blind schedule, and current payouts.

---
[← Manual home](README.md) · [Previous: Running as a service](04-running-as-a-service.md) · [Next: Running the clock](06-running-the-clock.md)
