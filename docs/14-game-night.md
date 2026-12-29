# Promotions and game night tools

Run shared promotion funds, reconcile the physical cash drawer, manage game-night invites and mixed-game rotations, calculate pots, and share recaps.

## Promotions

Open **Admin → Promotions**. Nothing is collected or published automatically. Create a fund with rules, optional fixed prize (blank = variable awards), and optional reserve (held back from awards). Use **Contribute** for money already on hand.

- **Tournaments:** Use **Allocate tournament promo money** to split each tournament's per-entry promo slice across funds (e.g. $3 high hand + $2 jackpot). Re-run after late entries, re-entries, or surrenders — each eligible entry allocates once (rebuys and add-ons excluded).
- **Cash games:** Collect promotion money **outside chips in play** and record a manual contribution. Do not pull chips from pots or use player adjustments to fund promotions.

### Example for a Friday high hand

Create **Friday best hand** ($25 prize, $0 reserve, 30-minute interval, first deadline 30 minutes out) and add a $100 opening contribution. At table 1, Maya shows aces full of kings — choose Maya, enter `AS AH AD KS KH`, and click **Post verified hand**.

![Host view with the $100 fund and Maya’s full house at table 1](screenshots/promotions.png)

After the deadline, review and confirm the $25 award ($75 available, $25 due). Hand over $25 and mark it paid ($75 available, $0 due). A two-way tie splits $12.50 each.

### Verify a winner

- **High hand:** Leave the deadline blank for a single contest, or set a first deadline and repeat interval (server timers keep running during breaks). Enter the best five cards separated by spaces (`AS KS QS JS TS`; suits `C/D/H/S`). The host verifies table/game eligibility; the server ranks hands, kickers, and low-ace straights. Late claims after a round rollover are rejected (clear cards before starting a new claim; API callers must send zero-based `round` on timed funds).
- **Bad beat:** Verify eligibility at the table, then select loser, winner, and remaining table-share players. Loser and winner shares round down to cents; remaining cents go to the table share (or loser when loser + winner = 100%).
- **Draws:** Add players manually or load seated/visited/hourly weights from a cash session, then draw. The server chooses the winner and records entrants, ticket weights, and winner in the journal (including redraws). Awarding links to that draw and must pay its winner.

**Review award** previews exact shares; confirming reserves funds without marking them paid. Mark each share paid after handing over cash. Payments never affect credit, standings, or cash hourly rates. Reverse mistaken entries in the journal only after verifying cash (reverse dependent events first).

Use **Roll balance into another fund** to move a fund's full balance (including reserve) into another open fund (moves no physical cash; keep both funds open while reversals may be needed).

### TV and data

Click **Publish on TV** to display the fund name, prize/available balance, leading cards, table, and countdown at `/promotions` (cycles published funds every 12 seconds; also selectable in the Admin Cast picker). Roster details and the private journal never appear on `/promotions`.

![Public board showing the hand, table, countdown and $25 prize](screenshots/promotion-board.png)

- **API:** Read `GET /api/promotions` and send `book.events.length` as `revision` on `POST /api/promotions`. Preview non-draw actions with `?preview=true` (`preview` and restore `apply` accept only `true`/`false`).
- **Export / Restore:** Promotions have their own JSON export/restore (separate from **Admin → Import & export**). Restore requires an empty journal and matching players and linked tournaments (v3 includes recorded draws; v2/v3 verify tournament metadata; re-export v1 files with active allocations after upgrading). Restoring resets public TV visibility to off. Use `poker-clock backup` to preserve everything together.

## Cash count

- **Count chips by denomination** (Cash games): Multiply denominations by quantities, then click **Fill cash-out** (verify player, then click Record) or **Use for table count**. Quick buy-in/top-up buttons prefill amounts without posting. **Change history** tracks edits and voids.
- **Reconcile cash drawer** (**Cash games → Reconcile cash drawer**): Select only cash-paid sessions, cash-paid tournaments (includes rebuys/re-entries/add-ons minus marked cash payouts), and external promo contributions/payments that moved cash through this drawer (never double-count tournament promo allocations). Use **Other** with a note for signed corrections.

Review and save to keep a standalone snapshot (latest 50 shown; included in SQLite backups). If any source changes before saving, preview again.

Example: Start with a $100 float. Three $100 buy-ins bring the expected drawer to $400. After paying a $217 cash-out from the drawer, the next count with the same float expects $183.

![Friday drawer review with $100 opening cash, $300 collected and a balanced $400 count](screenshots/drawer.png)

## Schedule a game

Open **Admin → Game night**. Set a start time, invitation notes, and guests. Use **Weekly games including first** (up to 52 dates) to schedule recurring nights (preserving local clock time across DST changes), or **Copy lineup for next week** from an existing night.

Click **Prepare invitation** to generate text for your group chat, and track replies in the guest list. Nothing is sent automatically, and RSVPs never create registrations, seats, or buy-ins.

![Two guests confirmed, one tentative and one invited for an eight-hand mixed rotation](screenshots/game-night.png)

### Mixed games

List one game per line, check **Publish games**, and save to expose `/rotation/<night-id>` (public, shows current game, next game, and timer only). Linking a tournament also shows the rotation on its clock and control room without changing blinds.

- **Manual / Orbit:** Click **Next game** or **Orbit complete**.
- **Hands:** Tap **Hand dealt** / **Undo hand**.
- **Minutes:** Runs from scheduled start time (wall clock, including pauses).
- **Level:** Follows tournament play levels, skipping breaks (requires a linked tournament; schedule repeats in another mode first).

Previous/next arrows shift the active game without resetting counters or timers.

### Pot calculators

Client-side helpers (never modify game records; use dollars or chips consistently):

- **Pot-limit raise:** Include all bets currently on the table in the pot. Example: 150 pot, 50 to call, 20 already in this street → max add 250 (raise to 270), capped by optional stack behind.
- **Side pots:** Enter each player's total contribution for the hand (including blinds and folded bets) and tick **Folded**. Example: 100, 75, 50, folded 25 → Main pot 175, Side pot 50, Return uncalled 25.

![Pot-limit calculation and side pots with a folded player and a $25 uncalled return](screenshots/pot-tools.png)

### Share results

Save the night and finalize any linked tournament, select any published promotion balances or awards (and optionally the next scheduled date), then click **Prepare recap**. Edit freely and copy or share.

- **API:** `GET /api/nights` and `POST /api/nights` (create with `id: null, revision: 0`, optional `repeats` in Unix seconds; edit with saved `id`, current `revision`, empty `repeats`). Public display reads `GET /api/nights/{id}/rotation`.

## Try the API on a disposable server

Start a local throwaway server (`poker-clock run --no-config --ephemeral --bind 127.0.0.1 --port 3100 --no-mdns`; see [REST API and Swagger UI](10-data-and-backups.md#rest-api-and-swagger-ui)), then run:

```sh
BASE=http://127.0.0.1:3100
# Preview the Swagger high-hand example without writing (expects prize_cents=2500, events=0):
curl -fsS "$BASE/api/openapi.json" |
  jq '.components.schemas.PromoRequest.example' |
  curl -fsS --json @- "$BASE/api/promotions?preview=true" |
  jq '.book.funds[0].rules | {name, prize_cents}'
curl -fsS "$BASE/api/promotions" | jq '.book.events | length'

# Create a private game night starting in one hour:
jq -n '{revision:0, repeats:[], night:{
  label:"Friday mix", starts_at:((now|floor)+3600),
  invitation:"Bring chips and a snack", guests:[], published:false,
  games:["PLO","PLO5","Drawmaha"], mode:"hands", interval:8,
  hands:0, offset:0
}}' | curl -fsS --json @- "$BASE/api/nights"
curl -fsS "$BASE/api/nights" | jq '.nights[0] | {id,revision,night}'
```

Stop the server to discard the test data.

---
[← Manual home](README.md) · [Previous: Cash games](13-cash-games.md)
