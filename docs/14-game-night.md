# Promotions and game night tools

## Promotions

Open **Admin → Promotions**. Nothing is collected or published automatically. Create a fund with your rules. A blank prize allows variable awards. The reserve stays in the fund. Use an opening contribution for money you already hold. Do not count historical promo totals again.

For a tournament with $5 set aside per entry, use **Allocate tournament promo money** and put $3 toward high hand and $2 toward a jackpot. Each eligible entry contributes exactly once. Run this again after late registrations, re-entries or surrenders. The next allocation covers only new entries. Rebuys and add-ons are excluded. The clock shows the event contribution total. The TV board shows published funds.

For cash games, collect promotion money **outside the chips in play** and enter a contribution with its source. Do not remove chips from a pot or use player adjustments to fund a promotion. A splash pot is a manual prize paid separately to the winner.

### Verify a winner

- **High hand.** Leave the deadline empty for a single contest. Otherwise choose a first deadline in your browser's local time and a repeat interval. Server deadlines keep running during breaks. Enter the best five cards with spaces, for example `AS KS QS JS TS`. C, D, H and S represent clubs, diamonds, hearts and spades. The host checks the board, hole cards, eligibility and any special game rules before submitting. The server ranks submitted hands, compares kickers and handles a low ace. Ties split or go to the first claim according to setup. Review completed rounds manually. Money stays in the fund until awarded.
- **Bad beat.** Verify the qualifying hands, game, number dealt in and minimum pot. Select loser, winner and other eligible players. The first two shares round down to cents. The remaining cents go to the other selected players in order, or to the loser when those percentages total 100.
- **Draws.** Add players manually or load seats, participants or full hours from one cash session. Review the list and draw one winner. The numbers next to names are ticket weights. Other prizes use the selected recipients and a host-entered reason. The app does not monitor live hands.

**Review award** shows the exact payouts. Confirming reserves money without paying it. Mark each share paid after handing out cash. The available balance carries forward. These payments never touch player credit, standings or cash game hourly rates. In the journal reverse a mistaken mark only after recovering actual cash or verifying that no payment occurred. Reverse dependent actions first.

Use **Roll balance into another fund** to carry the entire balance, including the reserve, into a different open fund. This moves no physical cash. Pay any outstanding awards from the original fund. Check the journal before archiving because reversals require both funds to remain open.

### TV and data

Choose **Publish on TV** to show the fund name, prize or available amount, leading cards, tables and countdown at `/promotions`. Neither the roster nor the private journal appears there. Choose Promotion board in the admin Cast picker. Leave sensitive details out of fund names.

In Swagger, read `GET /api/promotions` and use the number of events as `revision` on `POST /api/promotions`. Preview an action with `?preview=true`. Refresh after conflicts. The dedicated promotion JSON export is separate from the general data file. Preview and restore only into an empty journal with matching player IDs, names and tournament records. Restoring leaves public displays off. Use a SQLite backup for a complete copy.

## Cash count

**Cash games → Count chips by denomination** multiplies each value by its quantity. Use **Fill cash-out** to copy the amount and chip count to a new cash-out. Verify the player, then press Record. The quick buy-in and top-up buttons also fill amounts without posting. **Change history** lists edits and voids made since this version was installed.

**Cash games → Reconcile cash drawer** uses whole sessions and tournaments. Select only games paid in cash. Cash entries count buy-ins and top-ups less cash-outs. Tournament collections include rebuys, re-entries and add-ons. Only prizes and bounties marked paid are subtracted. Do not add promo allocations twice. Select external promo contributions and paid awards only when they moved money through this drawer. Use Other for signed corrections and explain them.

Save a reviewed count to keep a snapshot. If a source amount changes, review again. Snapshots do not post money or close sessions. The latest 50 are displayed. The SQLite backup includes all snapshots and corrections.
