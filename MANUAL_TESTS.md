# Manual tests before releasing

Run through this checklist on a build of current `main` before tagging a release. Automated tests cover the math; this list covers browser, phone, and TV behaviour. Use a fresh database (plus a copy of a real one if available), a phone, and a Chromecast / Google TV on the same LAN.

## Modules

- [ ] Default start: tournaments, cash, seasons, casting on; credit off (no Credit nav or card). Startup banner and `config check` agree.
- [ ] `--credit` / `CREDIT_ENABLED=true` / `[modules] credit = true` enables credit; `--no-cash` hides cash UI and 404s `/api/cash/...`.
- [ ] Precedence: flag > env > config > default.
- [ ] `--no-tournaments`: cash-only mode works; seasons and casting warn and serve as off; dashboard shows cash card; player pages hide tournament history; running clocks do not advance.
- [ ] `--no-seasons`: New Tournament form omits season picker; points read zero.
- [ ] Empty/invalid module env (`CASH_ENABLED=`, `CASH_ENABLED=banana`) with `--no-cash` starts; invalid env with no flag fails loudly.
- [ ] Disable then re-enable a module: existing data returns intact.

## Cash games

- [ ] Open a session with stakes and buy-in range; seat players, waitlist one, and admit when a chair opens.
- [ ] Record buy-in, top-up, and cash-out (with chip count). Confirm warnings trigger for out-of-range buy-in, top-up over max, cumulative buy-ins over max, edit past range, and cash-out exceeding money on table.
- [ ] Edit an entry: totals update and the ledger shows the original amount and change history.
- [ ] Close with unaccounted chips or seated players: warning names discrepancy / seated players / residual; balancing shows **Cash-outs pending** until everyone cashes out (**Cashed out** closes without confirmation), and nobody stays seated after close.
- [ ] Reopen closed session: prior close count cleared, nobody seated, elapsed and seated timers exclude the closed gap.
- [ ] Session timer ticks live and freezes at close; seated time skips waitlist; hourly rate is blank under 15 minutes seated.
- [ ] Player page and linked season page show cash figures to admins only. Ledger/Summary CSVs open cleanly in Excel (UTF-8 BOM, separate voided count column).

## Event credit

- [ ] Create a tournament from a rotating `$50/$100/$150 Event Credit` profile, register players, and record a re-entry. Verify credit appears as **pending** under **Admin → Event credit** and cannot be redeemed yet.
- [ ] Finalize the tournament: pending credit vests into redeemable balances. Record a redemption and a negative manual adjustment; verify **Redeemed** and **Adjustments** columns separate them accurately and balances cannot go below zero.
- [ ] Cancelling an unfinished tournament voids its pending credit. Deleting a finished tournament whose vested credit was redeemed is refused until cured with a positive adjustment.
- [ ] On deferred settle-up over withheld event credit, plain **Fewest transfers** requires picking a host and routes the withheld credit to them.

## Settle-up

- [ ] Known example (+50 / −30 / −20) and counterexample (debtors 30/30/40 vs creditors 60/40 → 3 transfers, not 4) produce expected transfers in minimised and host-is-bank modes.
- [ ] Nonzero residuals display clearly in every mode; host-absorb and host-bank state the host's adjustment in panel and recap.
- [ ] Generate checklist, mark paid, regenerate unchanged: marks survive. Change a net: stale checklist blocks marking until regenerated (with confirmation before dropping marks).
- [ ] Switching mode/host/absorb surfaces overlapping marks and asks before replacing; identical transfers keep their marks.
- [ ] Empty (all-square) checklist saves and goes stale if nets later move.
- [ ] Roster payment handles render PayPal.Me amount links and Interac instructions (never shown publicly). Recap copy (including plain HTTP), email draft, and `.txt` download match.
- [ ] With credit on: **Record in credit ledger** posts once, cannot be unmarked as paid, obeys credit limit, and reverses cleanly if replaced.

## Mixed night

- [ ] Link one then two cash sessions to a tournament: combined nets count the tournament once across all linked sessions.
- [ ] Bust a player and tap **Seat in cash** (buy-in prompt; waitlist when full). Winner can take a cash seat after finalize.
- [ ] Combined settle-up unlocks at finalize and replaces overlapping single-game checklists with confirmation.
- [ ] Unlink/relink preserves session, ledger, and tournament-keyed checklist. Direct relink to a second tournament is blocked until unlinked.

## Casting & TV

- [ ] Cast picker discovers Chromecast / Google TV with IP:port; audio-only devices cannot be selected.
- [ ] Cast a live clock, re-cast to reload, stop casting, and cast `/tv` and `/promotions`.
- [ ] Verify Sound on TV and Voice on TV options behave as expected (note receiver hardware limitations if any).

## House fee & seat lookup

- [ ] Set a house fee on a profile: buy-in split, pools, and finalize reconcile (`payouts + bounties = collected − promo − house − credit`); excessive fees are rejected.
- [ ] Scan the clock's **Find your seat** QR to `/seat/<id>`: search by name/nickname, tap to see the oval table map with your seat highlighted, verify no PIN is needed and no private data appears. Toggling QR off hides only the code.

## Regression spot-checks

- [ ] Full tournament flow: create from profile, seat, run through a break, verify blind schedule scrolls naturally on the control room page, bust, finalize, mark cash payouts, check standings.
- [ ] Credit module on: deposit/borrow/repay, statement download/copy, void.
- [ ] `poker-clock backup` then `restore` into a fresh directory.
- [ ] Export All data → import into fresh DB (round-trips tournaments, cash, checklists, event credit); stale re-import creates no duplicates; disabled modules skip cleanly.
- [ ] Cash-only (`--no-tournaments`) import of an all-data file imports players and cash while skipping tournament sections.

## Release gate

- [ ] Every box above checked (or exception noted and accepted).
- [ ] Maintainer sign-off: __________  Date: __________

Tag the release only after sign-off.
