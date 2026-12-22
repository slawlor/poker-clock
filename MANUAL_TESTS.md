# Manual tests before releasing

Run through this on a build of current `main` (head data is fine) before
tagging a release. Automated tests cover the math; this list covers what
only a person with a browser, a phone and a TV can check. Tick each box;
note anything odd next to it rather than fixing on the spot.

Setup: fresh database, plus one run against a copy of a real database if
available. Have a second device (phone) and a Chromecast / Google TV on
the same LAN.

## Modules

- [ ] Default start: tournaments, cash, seasons, casting on; credit off
      (no Credit nav/admin card). Startup banner and `config check` agree.
- [ ] `--credit` (or `CREDIT_ENABLED=true`, or `[modules] credit = true`)
      turns credit on; `--no-cash` hides cash UI and `/api/cash/...` 404s.
- [ ] Precedence: flag beats env beats config file beats default, for one
      module each way.
- [ ] `--no-tournaments`: cash-only deployment works; seasons and casting
      warn at startup and serve as off; mixed-night UI hidden. Dashboard
      shows the cash-games card; player pages show no tournament history;
      a clock that was running is not advanced while the module is off.
- [ ] `--no-seasons`: New Tournament form still creates (no season
      picker); player points are hidden/zero.
- [ ] Empty/typo'd module env (`CASH_ENABLED=`, `CASH_ENABLED=banana`)
      with `--no-cash` starts fine; typo'd env with no flag fails loudly.
- [ ] Disable then re-enable a module: existing data is still there.

## Cash games

- [ ] Open a session with stakes and a buy-in range; seat players, add one
      to the waitlist, admit them when a seat frees.
- [ ] Buy-in, top-up and cash-out by chip count; an out-of-range buy-in
      asks for confirmation before recording — as do a top-up above
      the max, a repeat buy-in taking total-in past the max, an edit
      past the range, and a cash-out larger than the money on table.
- [ ] Edit a ledger entry; totals and nets follow, and the ledger
      shows the original amount it was first recorded with.
- [ ] Close with chips unaccounted for: balancing warning shows the
      mismatch and closing requires acknowledging it. Close with
      players still seated / a balancing chip count: the warning
      names them and the settle-up residual, the balancing card
      said "not settle-ready", and after closing nobody lists as
      seated. Everyone cashed out individually: settle-ready, no
      confirmation needed.
- [ ] Reopen a closed session: previous chip count gone from
      balancing, nobody seated, elapsed/seated time does not jump
      by the time spent closed.
- [ ] Session timer ticks while open and freezes at close; seated time
      excludes waitlist time; hourly rate looks sane (blank under
      15 minutes seated).
- [ ] Player page (admin) shows cash history; public view does not.
- [ ] Link the session to a season; season page shows cash nets to admin
      only. CSV exports open cleanly in a spreadsheet (accented
      names intact); summary voided-entry count is its own column.

## Settle-up

- [ ] Known example (e.g. nets +50 / −30 / −20) produces the minimised
      transfers you expect, in both minimised and host-is-bank modes.
      Debtors 30/30/40 vs creditors 60/40 takes 3 transfers, not 4.
- [ ] Non-zero residual (promo/house slice, chips on table) is shown, not
      hidden, in every mode; host-absorb and host-bank state what the
      host takes on, in the panel and the recap.
- [ ] Generate checklist, mark transfers paid, regenerate unchanged: paid
      marks survive. Change a net and regenerate: confirmation before any
      paid mark is dropped, and marking from the stale checklist is refused.
- [ ] Switch mode/host/absorb after marking paid: the panel surfaces the
      saved checklist's marks, saving asks to replace it, and identical
      transfers keep their marks. The same debt cannot be paid twice.
- [ ] Everyone square: saving an empty checklist shows as saved, and it
      goes stale when a later entry creates a transfer.
- [ ] Payment handles (Admin → Players): PayPal.Me link carries the amount;
      Interac shows instruction text. Handles never appear on public pages.
- [ ] Text recap copies (including over plain HTTP), email draft and
      download all carry the same transfers.
- [ ] With credit on: "Record in credit ledger" posts once, never twice,
      cannot be unmarked as paid, and obeys the credit limit (warn
      confirms, block refuses). Regenerating over a recorded transfer
      that changed reverses its ledger entries instead of duplicating.

## Mixed night

- [ ] Link a cash session to a tournament from the control room; combined
      nets table matches tournament net + cash net per player. Link a
      second session: combined nets aggregate both sessions with the
      tournament counted once, one combined panel/checklist for the night.
- [ ] Bust a player and seat them in cash in one tap (buy-in prompt;
      waitlist if full). Winner can take a seat after finalize.
- [ ] Combined settle-up unlocks only after finalize. Generating the
      combined checklist replaces cash-only/tournament-only ones (and
      vice versa) with confirmation when marks exist; each panel
      surfaces the others' paid/recorded state.
- [ ] Unlink and relink: session and ledger survive; the combined
      checklist stays with the tournament (stale until regenerated).
      Editing a linked session cannot move it straight to another
      tournament — unlink first.

## Casting

- [ ] Admin cast picker discovers the Chromecast/Google TV by name;
      audio-only devices are listed but not selectable.
- [ ] Cast a live tournament clock: DashCast launches and the clock renders
      full-screen and stays live (timer, level changes).
- [ ] Re-cast to the same device (e.g. after a level break): page refreshes
      rather than showing the stale clock. Stop casting returns TV to idle.
- [ ] Cast the `/tv` kiosk; scan its QR with a phone and land on the `/tv`
      picker itself, then pick a tournament and land on its clock.
- [ ] Clock sounds/announcements audible on the TV if expected; if not,
      note it as a known limitation.

## House fee and seat lookup

- [ ] Set a house fee in a profile: split line, pool totals and finalize
      payouts reconcile (payouts + bounties = collected − promo − house).
      Fee larger than buy-in minus bounty/promo is rejected.
- [ ] Seat-lookup QR on the clock scans to `/seat/...`; searching a name
      shows table/seat, busted players show finish, no PIN needed, and no
      money/email data is exposed. Toggling the QR off hides the code only.

## Rebrand sanity

- [ ] Header, dashboard, admin home, `/help` titles and PWA install name
      read "Poker Clock — home game manager"; phone header stays compact.
- [ ] Note for later: dashboard/admin screenshots still show the old header.

## Regression spot-checks

- [ ] Tournament end to end: create from profile, seat, run clock through a
      break, bust players, finalize, payouts and standings look right.
- [ ] Credit module on: deposit/borrow/repay and a statement still work.
- [ ] Backup, then restore into a fresh directory; data intact.
- [ ] Export all data, import into a fresh database: tournaments, cash,
      settlements (paid marks included) and links round-trip; importing
      with a module off skips that section with a note, not an error.
- [ ] Stale re-import: export, then edit/void a cash entry, mark a
      transfer paid and close the session; re-importing the old file
      adds nothing and notes the kept-local rows — no duplicate
      entries, seats, sessions or checklist transfers.
- [ ] Tournament-scope export of a finished tournament whose
      host-is-bank host did not play: the checklist and the host
      travel; with credit on but a scope that omits the ledger, the
      imported transfers arrive unrecorded and can be recorded.
- [ ] Cash-only (`--no-tournaments`) import of an all-data file:
      players and cash land, tournament sections are named as
      skipped.

## Release gate

- [ ] Every box above checked (or the exception written down and accepted).
- [ ] Maintainer manual audit sign-off: __________  Date: __________

Only then tag the release.
