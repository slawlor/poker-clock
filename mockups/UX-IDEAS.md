# Poker Clock — UX ideas & mock-ups

Mock-ups (open in any browser, no server needed):

| File | Direction |
|---|---|
| `clock-hero.html` | TV clock A — "Hero": giant timer, progress bar, rotating side panel |
| `clock-broadcast.html` | TV clock B — "Broadcast": sports-TV scorebug, side rail, payout ticker, state banners |
| `admin-control.html` | Phone-first control room: pinned clock, one-thumb actions, undo strip, bust-out sheet |
| `dashboard.html` | Home: live card, one-tap quick start, standings, branding/logo upload, empty states |

All use the same sample state: Level 8, 600/1,200 ante 1,200, 12:34 left, next 800/1,600,
14 of 20 players, avg stack 53,571, prize pool $1,330, bounty pool $500,
payouts $532/$319/$213/$133/$80, break in 2 levels, re-entry closed.

## What to keep from the current UI

- **Themes + live colour changes** (slate / felt / plum / light, custom colours applied live) —
  genuinely good; both clock directions are designed as theme skins, not replacements.
- **Giant tabular timer** as the dominant element; current size hierarchy is right.
- **Right rail** (payouts + players with seats/bounties) and **bottom stat strip** — right
  information, just needs calmer hierarchy (see #3, #4).
- **Admin information density on desktop** — fine for setup; the gap is phone ergonomics (#7).
- Server-authoritative clock + WebSocket sync; every idea below is presentation-layer only.

## Prioritized ideas

### Clock display (TV)

1. **Level progress bar under the timer** — elapsed fraction of the level as a thick bar
   (hero) or segmented bar, one segment per minute (broadcast). Players read "how far into
   the level" peripherally without doing math on 12:34. Turns amber→red in the final minute.
   *Shown: both clocks. Effort: S.*
2. **Urgency colour semantics, used sparingly** — reserve red for exactly three things:
   final minute, hand-for-hand, re-entry closed. Amber = break soon / bubble. Blue = break.
   Everything else stays neutral so colour always means something. Timer digits tint, pill
   flips to "FINAL MINUTE", progress bar reddens — no flashing whole-screen.
   *Shown: hero (Last minute button), broadcast (state buttons). Effort: S.*
3. **Rotating side panel instead of a static rail** — cycle Payouts → Bounty leaders →
   Structure ahead every ~8s with dot indicators; pause rotation on hover/tap, hold longer
   after manual selection. Same screen real estate, 3× the information, and the motion
   draws eyes back to the clock. *Shown: hero. Effort: S–M (needs bounty-leader + structure data in state).*
4. **Demote secondary stats** — current strip has 7 equal cards (incl. chips-in-play and
   promo, which rarely matter mid-level). Five max on TV: players left, avg stack, prize
   pool, bounty pool, chips in play. Promo/entries move to the rotating panel or admin.
   One stat (prize pool) gets the accent colour. *Shown: hero. Effort: S.*
5. **"Next, then" preview** — show next blinds *and* the level after ("Next 800/1,600 ·
   then 1,000/2,000"), plus break countdown in levels not just minutes ("Break in 2
   levels" beats "Break in 0:48:58" for planning). *Shown: hero. Effort: S.*
6. **State banners for bubble / hand-for-hand / break** — full-width banner under the
   header with the one fact that matters ("ON THE BUBBLE — 6 LEFT · 5 PAID",
   "HAND FOR HAND — CLOCK PAUSED", "BREAK — BACK AT 10:05 PM"). Back-at wall-clock time
   beats a countdown for breaks. *Shown: broadcast (try the state buttons). Effort: S.*
7. **Broadcast scorebug + payout ticker** (direction B as an alternate theme) — persistent
   top bar with prize pool / players / avg stack, chip-leader + bounty-leader rail, and a
   scrolling payout ticker along the bottom. Feels like televised poker; great for a second
   screen or stream overlay. Ticker must pause on hover and respect reduced-motion.
   *Shown: broadcast. Effort: M (chip leaders need chip counts).*
8. **Typography scale for distance** — timer ≥ 15% of screen height, blinds ≥ 5%, nothing
   essential below ~1.4% (≈20px on a 1080p TV). Tabular numerals everywhere so digits
   don't jitter. Letter-spaced uppercase eyebrows for labels, sentence case for values.
   Test by shrinking the mock-up to 25% — if you can't read blinds, it's too small.
   *Shown: both clocks. Effort: S (CSS audit).*

### Branding / logo

9. **Logo upload, stored in the DB** — drag-and-drop or click in a "Club branding" card on
   the dashboard; PNG/SVG, square, transparent preferred. Stored as a blob in SQLite so
   JSON export/backup carries it; served from one endpoint with cache headers.
   *Shown: dashboard. Effort: M (upload endpoint + storage + validation/size cap).*
10. **Logo placement map** — one upload, five surfaces: TV clock header (left of club name,
    ~1.5× cap height), broadcast scorebug brand block, admin nav + phone header, printable
    structure sheet header, favicon. Fallback is the current ♠ mark in an accent-coloured
    rounded square, so unbranded installs still look designed. Club name + accent colour
    editable next to the upload, with live preview chips per surface.
    *Shown: all four mock-ups (♠ placeholder). Effort: S per surface once #9 exists.*
11. **Logo-safe themes** — when a logo is present, sample/derive nothing automatically;
    instead offer "logo backdrop" toggle (plain vs. accent tile) so dark logos survive dark
    themes and light logos survive the light theme. *Effort: S.*

### Admin / phone remote

12. **Phone-first control room** — the person running the game is standing, one hand free,
    possibly dealing. Pinned clock header (time, blinds, big Pause), player cards sorted
    by stack with three 52px+ actions each: Bust out / +Bounty / Re-entry (disabled with
    reason when closed). No typing mid-tournament; registration collapses once reg closes.
    *Shown: admin-control. Effort: M (responsive rework of control room).*
13. **Bust-out as a two-tap sheet, not a form** — tap Bust → bottom sheet "Who got them?"
    with eliminator chips → confirm. Credits the bounty in the same action; "Nobody/chop"
    is a first-class option. Finish position computed automatically.
    *Shown: admin-control (tap Bust out). Effort: S–M.*
14. **Prominent undo strip** — every destructive action (bust, bounty, +1 min, next level)
    shows a 12-second undo bar naming exactly what happened. Undo beats confirm dialogs:
    faster in the happy path, recoverable in the sad path. Keep confirm only for
    finalize/delete. *Shown: admin-control. Effort: S–M (needs inverse ops per action).*
15. **Bottom thumb bar for clock ops** — +1 min / Next level / Hand-for-hand / Add player
    pinned in thumb reach; H4H toggles to a filled red state so its status is visible at
    a glance. *Shown: admin-control. Effort: S.*
16. **Summary chips row** — prize pool, bounties, avg stack, break-in, bubble distance as
    horizontally scrollable chips under the header; replaces scanning a stats grid.
    *Shown: admin-control. Effort: S.*

### Dashboard / setup flow

17. **"Happening now" hero card** — if a tournament is live, the dashboard leads with it:
    mini clock ticking, key stats, and the three destinations (control room / TV / phone
    remote) as big buttons. No hunting through a tournaments table mid-game.
    *Shown: dashboard. Effort: S.*
18. **One-tap quick start from profiles** — profile cards with format tag, stack/levels/
    re-entry summary, and price breakdown ($70 + $25 + $5 promo) so the split is visible
    before you commit. Start → straight into registration with sensible defaults
    (season = current, name = profile + date), editable after. *Shown: dashboard. Effort: S–M.*
19. **Standings + recent results on home** — top-5 season table with movement arrows and
    last three winners. Makes the dashboard worth opening between game nights, and gives
    the season points feature visibility. *Shown: dashboard. Effort: S (data exists).*
20. **Designed empty states** — every list gets an icon, one sentence, and the action that
    fills it ("No tournaments scheduled → Schedule a tournament"). Especially first-run:
    empty DB should land on quick-start profiles + branding, not blank tables.
    *Shown: dashboard (Upcoming). Effort: S.*

### Cross-cutting

21. **Motion with restraint** — 200–450ms fades/slides for panel rotation, sheet entry,
    row removal; number tick transitions off (tabular digits already prevent jitter).
    Honour `prefers-reduced-motion`: kill ticker scroll, pulses, and rotation.
    *Shown: all. Effort: S.*
22. **Sound + voice UX** — one master sound toggle on the clock (current "Sound off" pill
    is good), distinct tones per event class (level change = two notes, break = chime,
    final minute = soft tick optional), voice announcements only for level/break/bubble
    with blinds spoken ("Level 9, blinds 800, 1,600"). Volume + voice pickers in clock
    appearance; never autoplay before a user gesture. *Effort: S–M.*
23. **Contrast & accessibility pass** — muted text on felt green is the weakest current
    pairing; target WCAG AA (4.5:1) for anything below headline size, AAA for blinds/timer.
    Colour never the only signal (banners carry text, urgency pill changes wording).
    Focus-visible outlines on admin controls; 44px minimum tap targets.
    *Shown: mock-ups use ≥ #a9c6b8 on dark green. Effort: S.*
24. **Kiosk niceties for the TV** — hide cursor after 3s idle, prevent screen sleep via
    Wake Lock API, `F` key / double-click for fullscreen, and a discreet "connection lost —
    reconnecting" toast instead of a frozen clock when the WebSocket drops.
    *Effort: S.*

## Suggested order

Quick wins first: #1 progress bar, #2 urgency semantics, #4 stat demotion, #5 next-then,
#17 live hero card, #20 empty states (all S, mostly CSS/template).
Then the differentiators: #3 rotating panel, #12–14 phone control room + undo,
#9–10 logo upload + placement, #18 quick start.
Broadcast theme (#6, #7) as a third clock theme once chip counts exist for the rail.
