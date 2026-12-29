# Changelog

## v0.10.2 — 2026-12-29

- Drop unsigned macOS `.pkg` installer in favor of the Homebrew tap
  (`brew install slawlor/poker-clock/poker-clock`) and `.tar.gz`
  archives; consolidate macOS CI builds and `launchd` smoke tests
  onto a single `macos-15` runner.

## v0.10.1 — 2026-12-29

- Add Homebrew tap distribution (`brew install slawlor/poker-clock/poker-clock`)
  with automated formula publishing on release tags.
- Update macOS installation docs with macOS 15 (Sequoia)+ Gatekeeper
  click-through and Terminal installer commands.

## v0.10.0 — 2026-12-28

- Redesigned navigation shell: replaced the wrapping top link bar
  with a grouped left sidebar on desktop (Dashboard / Game night,
  Games, Club, Setup, plus pinned TV picker and Help footer) and
  a single-row mobile header with a slide-over drawer. Simplified
  the `/help` header, prevented import-preview table headers from
  splitting mid-word, and refreshed all manual screenshots
  (including Find-your-seat table and Event credit views).

- Audit fixes across backend, UI, and documentation: restore
  `/admin/event-credit` script loading (with coverage across all
  app pages), let the control-room blind schedule scroll with the
  page, separate event-credit redemptions from negative manual
  adjustments in the overview, normalize host-bank settle-up recap
  wording, fix live level/break labels across Dashboard, Admin,
  TV, Broadcast break banner, and Cast status, guard duplicate
  seats during table balancing, tighten base64/CSV/import bounds,
  avoid loading sound blobs on list, add player-lookup indexes,
  and simplify all manuals.

- Update Rust toolchain pin to `1.100.1` alongside Cargo, Docker,
  and GitHub Actions dependency updates.

- Event credit now vests at finalize: credit accrued in a
  scheduled or running tournament is *pending* (shown separately
  under **Admin → Event credit**, not redeemable) and only joins
  the player's balance when the tournament is finalized;
  cancelling a tournament voids its pending credit. A positive
  manual adjustment vests immediately. **Upgrade note:** balances
  that included credit from unfinished tournaments will drop by
  the pending amount on upgrade (it returns when those
  tournaments finish), and a redemption recorded before this
  change against an unfinished tournament can leave a negative
  balance until the tournament finishes or a positive adjustment
  cures it — partial positive cures are accepted, deepening a
  negative balance is not. Deleting a finished tournament is now
  refused if erasing its vested credit would take any player's
  balance below zero; record a correcting positive adjustment
  first. The tournament delete confirmation names the vested,
  pending or void credit deletion would erase.

- Event credit: a profile can withhold a slice of every buy-in and
  re-entry (including surrender-and-re-enter) as that player's
  credit toward a future main event, instead of the prize pool.
  Settle-up collects the withheld credit for the host in every
  mode — plain fewest-transfers included, since player balances
  claim it — leaving only the promo/house remainder as residual;
  a minimised checklist over withheld credit needs a host pick
  before it can be saved or marked paid. Host-less checklists
  saved by older versions over withheld credit can no longer be
  marked paid or recorded: regenerate them with a host so the
  credit is actually collected (already-paid legacy checklists
  left the host holding the credit with no record — reconcile
  those by hand). Accruals are recorded on the entries
  themselves; **Admin → Event credit** shows balances with a
  per-entry audit trail and records redemptions/adjustments (a
  balance never goes below zero),
  separate from the optional host credit ledger. New seeded
  rotating profiles — **NLHE $50/$100/$150 Event Credit**, $5
  credit per entry, 15-minute levels, no mini-breaks — are added
  once to existing databases on upgrade; saved profiles are
  untouched. Accruals travel with tournament exports, and
  all-data, tournament and season exports carry the adjustment
  history needed to keep redeemed credit redeemed — a partial
  export imported elsewhere restores the net balance, never the
  gross accrual, and players/templates/season-settings exports
  carry no event credit balances. Import previews show per-player
  event credit amounts and require confirmation when a file grants
  positive adjustments, lowers a balance, or predates completeness
  marking; conflicting tournaments hold their adjustments back,
  copies carry no accrual, and an import that would take a balance
  below zero is refused whole. Older files import with $0
  event credit.

- The public Find-your-seat page now draws the table: tap your name
  (or type it down to one match) to see an oval with every seat
  around it, your own seat highlighted, open seats marked, and tabs
  to look at the other tables. The searchable list stays below it,
  and with seating off the page is unchanged.

## v0.9.0 — 2026-12-23

- Game night tools: schedule recurring game nights, track host-managed
  RSVPs separate from buy-ins, rotate mixed games by hands or
  tournament levels, and share editable result recaps.
- Promotions: shared funds with per-entry splits, timed high hands,
  bad beats and attendance draws, a public TV board, and cash payout
  tracking through to paid.
- Cash drawer reconciliation across games, chip-stack counting, and a
  correction history for cash edits.
- Live player and entry totals on the tournament registration card.

- Keep players with distinct portable IDs separate during import, even if
  their contact details match. Reject conflicting settlement postings,
  one-sided credit reversals and future-dated credit records.
- Preserve paid mixed checklists after unlinking cash sessions and prevent
  settling the same cash game again under another tournament.

- Promotion draws are made by the server and recorded in the journal
  with their entrants, ticket weights and winner, so redraws are
  visible in the history. An award can reference its draw and must
  pay the recorded winner. Journals with draws export as version 3;
  older files with active allocations require at least version 2.
- Timed high hand claims must name their round, a mistyped
  `?preview=`/`?apply=` value is rejected instead of committing, and
  the game night recap shows the same reserve-adjusted promotion
  amount as the TV board.
- Harden casting against spoofed discovery answers: only devices
  at a private/LAN address on the Cast port (8009) are listed or
  dialed, the picker shows each device's address next to its
  name, and duplicate claims to the same TV are all listed
  instead of the first answer winning. Slow cast starts no
  longer report "not casting" while the TV is playing, cast
  operations are serialized, and a device dripping bytes cannot
  stall a cast indefinitely.
- Copying a game night whose rotation follows tournament levels
  now produces a saveable manual-rotation copy and says what
  changed, instead of a copy the server rejects. TV/seat QR
  codes refuse public IP addresses in the request host.
- Search long player lists and pickers when more than ten choices are
  available. Tournament registration and bounty knockouts support name
  and nickname searches.
- Skip the eliminator prompt in games without bounties. Busts still
  update the remaining field and can be undone.
- Write the browser UI in TypeScript and generate shared types from Rust
  with `ts-rs`. The distributed binary still embeds the compiled UI.

## v0.8.0 — 2026-12-22

- Explore the REST API in Swagger UI at `/admin/api/` or download the
  OpenAPI 3.0.3 definition from `/api/openapi.json`. Both use the existing
  admin session.

- Import starter data from another system with a versioned JSON format,
  preview, stable source IDs, local Swagger UI and an OpenAPI definition.
  Players, profiles, seasons and credit history can be loaded separately.
- Cash payouts are the default at tournament close. Track already-paid
  bounties separately and opt into net transfers only for deferred payments.
- Wide clock displays place seat lookup beside the timer. Casting keeps
  the sender connected and tries TV media playback independently of speech.

- Cash imports preserve table identity across renames, recognize waitlist
  admissions and historical chairs, and reject unresolved buy-ins.
  A remote close requires matching seats and ledger activity.
- Settlement corrections survive backup merges. A linked credit void
  reverses both accounts together, with a choice to retain an external
  payment. Over-limit corrections require confirmation. Paid tournament
  and mixed checklists block tournament deletion.
- TV and seating QR codes work on HTTP/2 connections without a Host header.

- **Import/export integrity and cash-list performance (Dec 21
  audit fixes).** Applying an import now merges under the same
  global database lock as every other writer (preview still
  merges into a scratch snapshot and never blocks the clock),
  and cash seats gain partial unique indexes — one active row
  per player, one player per seat — created best-effort so a
  database with pre-existing duplicates still opens and gains
  them once cleaned up. Cash sessions/seats/entries and
  settle-up checklists match by identity as well as content:
  re-importing a stale export no longer resurrects an edited
  or voided entry, a left seat, an open session or an unpaid
  transfer, and never mints a parallel checklist over a
  replaced one; newer edits, voids and paid/recorded marks in
  the file reconcile forward in place, with every kept-local
  row noted in the preview. Seat conflicts are counted
  skipped, not matched. Exports include a non-playing
  settle-up host in the roster so tournament-scope checklists
  travel, and a credit-recorded mark is cleared (in the file
  and on import) when the credit ledger does not travel with
  it, so the transfer can be recorded on the importing
  install. Disabled modules' sections are skipped without
  validation, uniformly — a cash-only install lands players
  and cash from a file whose tournament section is corrupt —
  and crafted cash/settlement rows must satisfy the live
  cross-field invariants (open/closed pairing, waitlist shape
  and positions, entries only for players who held a chair,
  mode/host/absorb normalization, host involvement in
  host-is-bank transfers). Cash session list, player/season
  cash stats and the mixed-night overview group entries and
  seats by session in one pass instead of filtering every row
  per session under the lock.

- **HTTPS admin saves.** HTTP/2 requests now use the destination scheme
  and authority for origin checks. Browsers can save credit policies and
  other settings even when they omit the HTTP/1.1 Host header.
- **Casting.** Support receivers with X.509 v1 certificates while still
  checking TLS handshake signatures. Cast errors show the public URL to
  open directly in the TV browser. Choose sound and voice independently
  at cast time on receivers that support autoplay.

- **Cash edges and extras (Dec 21 audit fixes).** Closing a cash
  session with players still seated or chips counted on the
  table now asks for confirmation specifically — naming who is
  seated and the residual settle-up would carry — even when the
  count balances, because an aggregate count never allocates
  stacks to per-player cash-outs; the balancing card states
  settle-ready (or not, with the residual), and closing marks
  seated/waitlisted players left at the close time. The buy-in
  range confirmation can no longer be walked around: a top-up
  above the maximum, repeated buy-ins that first take a
  player's total in past the maximum, and editing an entry
  past the range all ask the same way, a cash-out larger than
  everything on the table warns, and waitlist-only players can
  neither cash out nor be adjusted. Reopening a closed session
  banks the closed gap so elapsed and seated time (detail,
  history, season, CSV) exclude it, ends any legacy
  still-seated rows at the old close, clears the stale close
  count/discrepancy, and starts with nobody seated. Ledger
  edits keep the first-recorded amount and last edit time
  (shown in the ledger and its CSV; a stale expected amount
  conflicts instead of silently overwriting), hourly rates
  need 15 minutes seated before they show, server CSVs carry
  a UTF-8 BOM and the summary counts voided entries separately,
  a seat number plus the waitlist flag is refused as
  contradictory, inactive players cannot be seated or put new
  money in (cashing out still works), and the small blind
  cannot exceed the big blind. Closed-gap seconds and the
  edit audit trail travel in exports; older files and
  databases upgrade in place.

- **Module gating, HTTP listener and config (Dec 21 audit
  fixes).** With seasons off, the New Tournament form works
  again (the season picker is only fetched/shown when seasons
  are on) and no path can mint a season link: creating a
  tournament or opening a mixed-night session with a
  `season_id` is a plain 404, and duplicating a tournament
  drops the link. With tournaments off, player pages and
  `/api/players/:id/stats` no longer publish retained
  tournament history (points likewise read as zero with
  seasons off), the dashboard shows a cash-games card instead
  of an empty page, and the clock engine does not advance
  running clocks behind the module's 404s — re-enabling
  resumes from the stored state. The plain-HTTP TV listener
  now blocks the admin surface by construction (the admin
  routers refuse TV-port requests) instead of by a path
  denylist that had missed the cash/settle/mixed/credit GETs,
  so no admin data — settle-up payment handles included — is
  served in cleartext in no-PIN mode. Module environment
  variables are read manually: an empty `CASH_ENABLED=` means
  unset, and `--no-cash` (or any module flag) overrides even
  an unparsable env value without parsing it; an unparsable
  value with no flag is still a loud startup error. A failed
  `/api/features` fetch falls back to the module defaults
  instead of hiding every module surface, and the import/
  export page no longer offers scopes for disabled modules.

- **Settle-up money integrity (Dec 21 audit fixes).** One active
  checklist per night: saving a different mode/host/absorb
  setting — or the combined mixed-night checklist instead of
  the cash-only or tournament-only one — replaces the
  overlapping checklist instead of minting a parallel one that
  could be paid or recorded in the credit ledger a second
  time. Replacement confirms whenever paid/recorded marks
  exist, identical transfers keep their marks, panels surface
  overlapping checklists' paid/recorded counts, and marking or
  recording is refused from a stale checklist or while an
  overlapping sibling already has marks. Combined settle-up
  now aggregates the tournament (counted once) plus *all*
  linked cash sessions under one tournament-keyed checklist,
  whichever session's panel you open; the control room shows
  one combined panel. Replacing a checklist reverses the
  credit-ledger pair of any recorded transfer that is no
  longer in the set (offsetting adjustments), so re-recording
  never duplicates it, and record-credit now obeys the
  ledger's amount cap and credit-limit policy. Fewest-transfers
  is exact for up to 18 nonzero nets (30 + 30 → 60 beats greedy
  pairing) with subset shortcuts beyond that. Empty checklists
  are saved as generated and go stale when nets move; deleting
  a session or tournament deletes its checklists; a linked
  session cannot be moved to another tournament via the
  session edit form without unlinking first; absorbed and
  host-bank residuals are stated in the panel and recap.
  Existing mixed checklists are rekeyed to their tournament on
  upgrade, and exports carry checklist headers plus the
  credit-ledger pair ids (older files still import).

- **Rebrand (display only): Poker Clock — home game manager.** The
  product now positions itself as a home game manager — tournament
  clock, cash games, settle-up, seasons and casting, with the host
  credit ledger optional and off by default — in the README and
  manual titles/intros, the UI header, dashboard and admin home,
  the TV picker, help titles, the PWA manifest name/description
  (the home-screen short name stays "Poker Clock"), and installer
  package descriptions. Nothing technical was renamed: the repo,
  binary, crate, config file, data directories, `pokerclock.local`,
  service and package names, URLs and the GHCR image path are all
  unchanged, so existing installs, bookmarks and scripts keep
  working exactly as before.

- **House fee + seat-lookup QR.** Profiles and tournaments gain a
  **house fee portion of buy-in** alongside bounty and promo: every
  buy-in and re-entry funds it, rebuys/add-ons do not, and the
  three carved-out slices must fit inside the buy-in (a re-entry
  must cost at least bounty + promo + house fee). The running
  house-fee total shows on the clock, dashboard, control room and
  structure sheet; finalize discards the slice like promo, so
  payouts plus bounties conserve collected minus promo and house
  fees, and settle-up names both slices in its residual. Existing
  databases and older exports default the fee to $0 and reconcile
  exactly as before. With automatic seating on, the clock and
  dashboard also show a **Find your seat** QR code to the new
  public `/seat/<id>` page: entered players type their name or
  nickname and get their table and seat, no PIN, read-only,
  self-refreshing as tables balance (check-ins who have not bought
  in are not listed; busted players show as out). The code is on
  by default and toggles in clock options (**Seat-lookup QR**);
  turning it off hides the code, not the page.

- **Cash extras.** Cash sessions now carry a live elapsed timer
  (wall clock, freezing at close), per-player seated time summed
  over stints (waitlist time excluded, still-seated players cap at
  close) and an hourly rate (net per seated hour, display-only,
  blank at zero seated time). Player cash history — sessions, net,
  seated hours, hourly, best/worst session — shows on the admin
  roster and, for admin callers only, on each player's stats page;
  it vanishes with the cash module off and never reaches public
  callers. A session can optionally link to a season (picker only
  while seasons are enabled; setting a link while they are off is
  a 404): admin callers then see a cash-net column and cash
  section on the season page, while points, ranks and the
  standings CSV stay tournament-only. Sessions export **Ledger
  CSV** (every entry, voided rows flagged, Unix-second timestamps)
  and **Summary CSV** (per-player in/out/net, seated time, hourly)
  from the session page, admin-only like the rest of cash. The
  season link travels in all-data exports and merges by content on
  import, like the tournament link.

- **Casting + TV kiosk.** The casting module is live: the
  tournament control room and Admin home discover Chromecast /
  Google TV devices on the LAN (mDNS `_googlecast._tcp`) and cast
  the clock — or the new `/tv` kiosk picker — to them via the
  third-party DashCast receiver, with re-casting closing and
  relaunching the receiver for a reliable reload. The TV is given
  the plain-HTTP TV listener address when there is one (HTTPS with
  a self-signed certificate usually fails inside DashCast; the
  manual's casting section explains the mixed-content, reload and
  third-party-receiver caveats). `/tv` is a big-type,
  remote-friendly picker of live/scheduled tournaments with a QR
  code to itself (`GET /api/qr.svg`, local paths only), and works
  with casting switched off. Casting is on by default, needs
  tournaments, and `--no-casting` 404s `/api/cast/…` and hides the
  picker cards. No new dependency: CASTV2 is spoken directly on
  the existing rustls+ring stack (the `rust_cast` crate pulls in
  aws-lc-rs and sets no timeouts). Real-device behaviour needs a
  Chromecast on the LAN to verify end to end.

- **Mixed nights.** A cash session can link to a tournament
  (from the control room's new Mixed night card, or from the
  session itself): busted players take a cash seat — or a
  waitlist spot — in one tap with a buy-in prompt, combined
  tournament + cash nets show on both pages (provisional, and
  labelled as such, until the tournament is finalized), and
  combined settle-up squares the whole night with one minimised
  or host-is-bank checklist. Unlinking keeps the session and
  ledger; the combined checklist stays with the tournament. Mixed nights exist exactly
  while both the cash and tournaments modules are enabled
  (`/api/mixed/…` 404s otherwise, and `GET /api/features` reports
  `mixed`), and the link plus combined checklists travel in
  exports and merge by content on import.
- **Settle-up.** Cash sessions and finished tournaments now end
  with a who-pays-whom panel: fewest-transfers minimisation or
  host-is-bank mode, a persisted paid checklist (one active
  checklist per night; replacing it confirms before replacing
  paid marks), and a
  plain-text recap to copy, email or download. Money that left
  the pool (promo and house-fee slices, removed surrendered
  bounties, cash adjustments, chips still on the table) shows
  as an explicit residual the host can absorb. Roster payment handles
  (admin-only, like email) produce PayPal.Me amount links and
  Interac e-Transfer instructions; with the credit module on, a
  transfer can optionally be recorded in the credit ledger
  (payer repayment + recipient withdrawal, never automatic,
  never twice). Settle-up gates per source module — cash
  settle-up with cash, tournament settle-up with tournaments —
  and checklists plus handles travel in exports and merge by
  content on import.
- **Feature modules.** Major features now switch per deployment:
  `tournaments` (clock, profiles, seating), `cash` (cash-game
  sessions), `credit` (host credit ledger), `seasons` (points,
  standings) and `casting` (clock to a TV), via
  `--<module>`/`--no-<module>` flags, `<MODULE>_ENABLED`
  environment variables or `[modules]` in the config file.
  Everything is enabled by default except credit, so existing
  installs see no change beyond the new switches. A disabled
  module's pages and API routes return 404, its navigation links
  and admin cards are hidden, exports omit its data and imports
  skip its sections with a note in the report; existing data is
  kept, so re-enabling restores it. Seasons and casting need
  tournaments — enabling either without it warns at startup and
  serves it as off. `--no-tournaments` gives a cash-only
  deployment. `GET /api/features` now reports every module.
- **Cash games.** The cash module is live: sessions with stakes,
  blinds and an optional buy-in range (buy-ins outside it ask for
  confirmation rather than failing), seats with a waitlist, and a
  ledger of buy-ins, top-ups, cash-outs by counted chip value and
  signed adjustments. Entries can be edited and voided — never
  deleted — and per-player in/out/net, money on table and the
  balancing check all derive from the ledger. Closing with a chip
  count that disagrees with the ledger requires confirmation and
  records the discrepancy; sessions can be reopened. Cash data
  travels in all-data exports and merges by content on import.
  Admin-only and on by default; `--no-cash` turns it off. See the
  new Cash games manual chapter.

## v0.7.0 — 2026-12-20

- **Mobile controls.** The bust-out dialog stays above the clock controls
  and Undo. The player list scrolls independently to keep Cancel visible.
- **Credit statements.** Copy works over LAN HTTP and offers a manual
  fallback. Email opens a draft for players with an address. Borrowing
  no longer requires tracking cash buy-ins. Older exports still import.
- **LAN discovery and TLS.** Bonjour advertises addresses that match the
  listener. macOS also registers the name for local lookups. Updated
  rcgen to 0.14.12. Existing valid certificates are reused.
- **Tournament accounting.** Quick Undo targets the selected knockout.
  Re-entry preserves earlier bounty awards. Import previews flag credit
  policy changes and historical unawarded bounties for confirmation.

- **Built-in searchable help.** The manual is now embedded in the
  binary and served at `/help` (Help link in the navigation and on
  the Admin home): every chapter with table of contents,
  previous/next navigation and full-text search across all
  chapters (`/` or Ctrl-K), with match highlighting. It works
  offline on the LAN and needs no admin PIN — it contains nothing
  beyond the published manual. The Markdown under `docs/` remains
  the single source of truth; the app renders it server-side and
  escapes any raw HTML rather than passing it through.
- **Instruction manual.** A navigable manual now lives under
  [`docs/`](docs/README.md): installation, quick start,
  configuration, running as a service, tournaments, running the
  clock, players & seasons, the credit ledger, mobile/PWA, data
  & backups, troubleshooting and a full CLI reference,
  cross-linked chapter by chapter. CI checks the manual's
  relative links and heading anchors so renames can't silently
  break it.
- **Core audit fixes (2026-12-20).** Serve flags placed before a
  subcommand (`poker-clock --admin-pin 9999 serve`) are now a clear
  error instead of being silently discarded (environment variables
  are unaffected). The single-instance lock is taken before TLS
  setup, so a second instance can no longer regenerate the running
  server's certificate. Finalize asserts bounty conservation for
  every bounty type, and imports reconcile finished tournaments
  (positions, payouts, bounties, points, entry amounts) against
  their pools instead of accepting invented amounts. Import
  preview merges into a scratch database copy and never blocks
  clock writes; a writer that times out behind an import apply
  gets a retryable 409, and a timed-out import no longer applies
  after the client saw the failure. A tournament whose identity
  matches a local one but whose contents changed is reported as a
  conflict and can be imported as a separate copy instead of
  being silently skipped. WebSocket initial/resync snapshots carry
  the broadcast revision, so a queued older frame cannot regress
  a screen.
- **Service/installer hardening (Dec 20 audit).** Paths with
  control characters are refused at service install (systemd
  unit injection); `--purge` no longer deletes config-controlled
  paths outside the service directories; privileged installs
  refuse system/home-root writable dirs and never recursively
  chown/ACL config-controlled trees; Windows ProgramData dirs
  get a protected ACL, pre-planted configs are refused, the
  LocalSystem fallback is gone, reinstall preserves the existing
  account/config, and firewall rules are program-scoped and only
  deleted when they are ours; the macOS LaunchDaemon refuses to
  run as root (needs `_pokerclock`), system registrations refuse
  user-owned/group-writable binaries and configs, and the pkg
  restarts a loaded service on upgrade, refuses downgrades, and
  installs root-owned payload; the MSI deregisters the service
  when its feature is removed, rolls back service side effects,
  and fixes the install folder; systemd units gain an
  `EnvironmentFile` secrets file (`poker-clock.env`, mode 0600)
  for `ADMIN_PIN`, optional `ReadWritePaths`, and TLS-dir
  writability; log files are owner-only and symlinks are refused;
  the compose example pins the image version, binds localhost
  only by default (LAN use needs `ADMIN_PIN` plus a
  port-binding edit), and runs hardened (read-only rootfs,
  dropped capabilities). Behaviour changes: `service install
  --system` on macOS now requires the `_pokerclock` account,
  on Linux requires a root-owned binary/config, and `--purge`
  keeps (and reports) database/TLS paths outside the service
  directories.

- **Feature/CI audit fixes (2026-12-20).** Credit ledger:
  statement import no longer double-charges interest and parses
  non-ASCII text/currency symbols, archive import preserves
  reversal links regardless of ID order (no double-voids),
  extreme amounts are rejected by range, voided interest is
  chargeable again, backdated debt accrues, future-dated entries
  and block-mode adjustment debt are refused, and ageing is
  linear. Empty `admin_pin` is a config error from every source,
  `--no-*` flags override environment values, `config check`
  validates the full flag/env layer with semantic checks, a
  config discovered in the current directory warns loudly (keys
  named, values never shown), restore/backup never follow
  planted symlinks and restore is atomic w.r.t. WAL/secret/TLS,
  and symlinked database aliases share one instance lock. Cached
  update URLs are re-validated before serving and the update
  fetch is HTTPS-only with no redirects or env proxies. CI: GHCR
  and release publishing are gated on every check job, audit
  tooling is pinned, and a TLS test-server startup race is fixed.
- **Installers + Docker registry.** Releases now ship native
  installers alongside the five platform archives, all unsigned
  (README documents the SmartScreen/Gatekeeper click-through):
  Windows `.msi` (cargo-wix/WiX v3; per-machine, Start Menu
  shortcuts, PATH entry, optional Windows Service feature whose
  custom actions call `service install`/`uninstall`, data
  preserved on uninstall); macOS universal (arm64 + x86_64)
  `.pkg` to `/usr/local/bin` with man page/completions/docs and
  an uninstall script, no auto-registered service; Linux
  `.deb`/`.rpm` for amd64 + arm64 via nfpm (binary, shipped but
  not auto-enabled systemd unit, conffile
  `/etc/poker-clock/config.toml`, man page and bash/zsh/fish
  completions generated from the CLI definition via a hidden
  `generate` subcommand, maintainer scripts that preserve
  config/data on remove and delete them on purge). Docker image
  is published multi-arch to `ghcr.io/slawlor/poker-clock` on
  release tags (per-arch native builds merged into a manifest),
  with a compose example, an image `HEALTHCHECK` running
  `poker-clock healthcheck`, and digest-pinned base images. CI
  builds and install-tests every installer on its native runner
  on each PR (silent MSI install with service + firewall
  verification, .pkg install/run/uninstall, .deb
  install/enable/remove/reinstall/purge, .rpm cycle in a Fedora
  container), and fails a release tag that does not match the
  Cargo version. `SHA256SUMS` now covers archives and installers.
- **Distribution polish (free channels only).** Releases now sign
  `SHA256SUMS` keylessly with Sigstore/cosign in the release
  workflow (OIDC, no keys, no paid certificates; verification
  commands in the README), with a dummy-file sign/verify dry run
  in CI on every PR. Admin shows a dismissible "update available"
  banner: a once-a-day unauthenticated GET to the GitHub Releases
  API (documented exactly in the README), cached in the database,
  silent offline, prereleases only offered to prerelease builds,
  never downloads anything; opt out with `[updates] check = false`,
  `--no-update-check`, or `UPDATE_CHECK=false`. CI generates and validates
  Homebrew, WinGet and Scoop manifests from the archive checksums, with
  the one-time tap/bucket/submission steps in
  `packaging/README.md`. Installers stay unsigned with documented
  SmartScreen/Gatekeeper click-through.

- **Service integration.** `poker-clock service
  install|uninstall|start|stop|status` registers the binary with
  the OS service manager, same UX on every platform: systemd
  per-user unit by default (journald logs) or a hardened
  `--system` unit (`DynamicUser`, `StateDirectory`,
  `ProtectSystem=strict`, `PrivateTmp`, `NoNewPrivileges`,
  restart on failure); launchd LaunchAgent by default (starts at
  login) or `--system` LaunchDaemon (starts at boot, `_pokerclock`
  account used when present), logs in `~/Library/Logs` (or
  `/Library/Logs`); a real Windows Service (delayed auto-start,
  SCM recovery restart on failure, virtual service account
  `NT SERVICE\PokerClock` with a documented LocalSystem fallback,
  named firewall rules for the configured ports plus mDNS,
  rotating log file, SCM stop wired into graceful shutdown).
  Install creates the platform config/data/log locations, never
  overwrites an existing config, and re-running it is the upgrade
  path; uninstall deregisters and preserves config/data/logs
  unless `--purge`. `service status` reports state plus
  config/data/log locations with scriptable exit codes (0
  running, 3 installed-not-running, 4 not installed). The log
  file sink now rotates by size (10 MiB × 4) instead of appending
  forever. CI runs real install/start/healthcheck/stop/uninstall
  cycles per OS (Windows virtual account + firewall rules
  verified, macOS LaunchAgent, Linux systemd user/system units).

- **Config file + subcommands.** Optional TOML config
  (`--config`/`POKER_CLOCK_CONFIG`, `./poker-clock.toml`, per-user and
  system locations; precedence flag > env > config > default;
  tri-state booleans with `--no-tls`/`--no-http-admin`/`--no-credit`
  negations; `[modules] credit`, `[logging] level/file/format/stderr/filter`; unknown keys
  are errors; startup banner names the file used). No config file =
  previous behaviour unchanged. New subcommands: `serve` (default,
  bare flags still work), `run` (game night: per-user persistent DB,
  port fallback, QR code, browser open), `config init|check|path`,
  `backup`/`restore` (WAL-consistent bundle with PIN secret + TLS
  dir; restore refuses while a server holds the DB), `healthcheck`,
  `version`. Example config in `docs/poker-clock.example.toml`.
  Logging is `tracing`-based: timestamped, level-gated lines to
  stderr (colours only on a terminal) plus an optional file sink
  (`[logging] file`, parent directories created, size-rotated);
 `RUST_LOG`-style
  filter directives (`--log-filter`/`RUST_LOG`/`[logging] filter`)
  override the level, and `[logging] format = "json"` emits JSON
  lines. Stdout keeps only contract output: the listening line,
  `run`-mode URLs/QR code, and subcommand results.
- **Structure planner.** **Plan my structure…** in the blind structure
  editor replaces the levels-only generator with a guided flow: players,
  target duration, level length (or derived), stack depth, ante/break
  preferences, and either your own denominations or a suggested set
  (configurable smallest chip and count). It proposes a starting stack
  and blinds, an exact per-player chip breakdown, field-wide chip
  totals including re-entry/add-on buffer stacks, and inventory
  shortfall warnings, then generates blinds snapped to the
  denominations still in play after each colour-up. The preview is
  editable and applies only on explicit **Apply plan**
  (`POST /api/structure/plan`; the existing generate endpoint is
  unchanged).
- **Host credit ledger** (optional module, off by default; enable with
  `--credit` / `CREDIT_ENABLED=1`. When off: credit routes 404, no
  credit UI, exports omit credit data, imports skip it with a note in
  the report, and fresh databases don't create the credit tables —
  existing ledger data is preserved for re-enabling. When on:
  Admin → Credit, admin-only): per-player bank
  accounts with signed balances (positive = held on deposit, negative =
  owed to the host) over an immutable transaction ledger — deposits,
  withdrawals, borrowing, repayments, interest and adjustments, with
  void-by-offsetting-entry corrections and optional backdating /
  tournament links. Configurable policy: host name, currency symbol,
  statement length, same-night
  repayment reminder, grace period (21 days by default) with overdue
  flags and FIFO debt ageing, optional annual interest (off by
  default; previewed, then posted explicitly, never double-charged),
  per-player credit limits with a host-wide default (warn-and-confirm
  or block over-limit borrows), and payment-instructions text.
  Plain-text statements / payment notices in the classic
  `<Player Name>.txt` format (current balance, recent transactions
  newest first with running balances, prior-balance row), single or
  combined download, copy to clipboard, prefilled email when the
  player has an email on file, and validated all-or-nothing import of
  an existing statement to seed an empty account. The control room
  shows entered players' balances with quick borrow / paid-back /
  withdraw actions that never touch tournament pools. Credit data
  travels in all-data and players JSON exports (deduped on re-import);
  older exports import unchanged.

## v0.6.0 — 2026-12-19

- **Custom sounds per clock event, with a per-event sound mode.**
  Upload audio clips under Admin → Sounds (MP3/WAV/Ogg/M4A by content
  sniffing, 5 MiB each, 64 sounds / 24 MiB library cap, stored as
  database blobs like the club logo). In a profile or during
  tournament setup under **Event sounds**, each event (level change,
  break start/end, 60s and 10s/countdown warnings,
  registration/re-entry closing, bubble, in the money, heads-up,
  hand-for-hand, winner) chooses how it sounds:
  `options.sound_modes` is `tone_voice` (default), `tone`, `voice`,
  `custom`, `custom_voice`, or `off`, with the clip assignment in
  `options.sounds` kept when switching away from a custom mode.
  Custom modes require an assigned sound. The per-screen Sound/Voice
  buttons remain master gates (tone/custom need Sound on, voice
  needs Voice on). Custom clips are preloaded for delay-free
  playback and fall back to the tone if they fail to decode. Sounds
  travel in exports — referenced sounds with profile/tournament
  exports, the whole library in all-data exports — with IDs remapped
  on import; older exports (including the interim global
  `sound_voice_mode`) import with modes derived to preserve their
  audible behaviour. Deleting a sound unassigns it everywhere and
  falls its events back to tone / tone+voice.
- **Copy buttons for tournaments and templates.** **Copy tournament**
  in the control room and on the tournaments list duplicates the
  settings/structure/options snapshot (including sound assignments
  and modes) into a fresh scheduled tournament with no entries or
  results, named "… (copy)", and opens its control room.
  **Copy** on the profiles list and in the profile editor duplicates
  a template the same way and opens the copy. Both ask for
  confirmation first and are admin-only mutations
  (`POST /api/tournaments/:id/duplicate`,
  `POST /api/profiles/:id/duplicate`).

## v0.5.0 — 2026-12-19

- **Surrendered bounty disposition** is now configurable per profile /
  tournament (`options.surrender_bounty`): `prize_pool` (default for
  new tournaments — the surrendered head, grown value in progressive
  games, is added to the pot), `winner` (unclaimed; the champion
  collects it), or `removed` (leaves play; the bounty pool shrinks).
  The surrendered amount is recorded on the entry, pool displays
  update live, and finalize conserves money exactly in all three
  modes. Tournaments created before this option are migrated to
  preserve their previous behaviour (fixed → `winner`, progressive →
  `removed`); older export files import with the `prize_pool` default
  and surrendered heads backfilled at the standard bounty value
  (progressive growth was not recorded in those files).

- README screenshots refreshed from the current build, including a
  dashboard shot and a mobile row (dashboard with install card,
  phone control room, bust-out sheet, mobile clock).

## v0.4.0 — 2026-12-19

- mDNS/Bonjour name registration: the server advertises
  `pokerclock.local` on the LAN by default (`--mdns-name` to
  customize, `--no-mdns` to disable), for both the HTTPS phone
  port and the plain-HTTP TV port, and the generated TLS
  certificate covers the name. Best effort: blocked multicast
  logs one warning and the IP URLs keep working. The server now
  also shuts down gracefully on Ctrl-C/SIGTERM, unregistering the
  name so it stops resolving promptly.

- Robustness hardening (audit Area C): a crafted import/logo can no
  longer panic or poison the database lock; the structure generator
  rejects extreme parameters instead of hanging; amounts, stacks,
  blinds, durations, counts and string lengths are capped at every
  API/import boundary (see `src/limits.rs` — amounts up to $100M,
  stacks/blinds up to 1B chips, levels up to 7 days / 200 rows);
  import validation rejects impossible clock/result/entry state.
- Import/export run on a second database connection (file-backed
  installs) so large previews no longer freeze the clock or other
  requests. `busy_timeout` is set on all connections, SQLite
  `synchronous=FULL`, and a second instance on the same database
  file is refused via an advisory lock file (`<db>.lock`).
- Downtime clock snap is surfaced: state carries `clock_notice`
  (admin UI banner, dismissible; any manual clock action also
  clears a pre-existing notice) instead of silently lagging.
  Clock actions no longer reset the timer at the first/final level
  or during hand-for-hand, and entry windows use the projected
  level between engine ticks.
- WebSocket feed: tournament existence is checked before
  subscribing, connections are capped (256 total / 32 per IP /
  64 per tournament), frames are size-limited, dead sockets are
  reaped by ping/idle timeout, broadcasts carry a monotonic
  `revision`, and delete/import/branding/player/profile/season
  edits now reach watching screens. Requests are bounded by a
  concurrency limit (128, excess gets 503) and timeouts
  (60 s; 120 s export; 300 s import).

- Money conservation hardening (audit Area B): paid places are
  capped by unique players (not entries) and renormalized; deal
  apply and finalize are atomic and validate that payouts sum to
  the prize pool, finish positions are exactly 1st..last, and bounty
  payouts do not exceed the bounty pool; a fixed-bounty winner now
  collects their own head plus any unclaimed heads; payout/points
  configs are validated on write (finite, bounded, no unknown
  fields, custom percents summing to at most 100); pool math uses
  i128/saturating arithmetic so hostile or legacy values cannot
  overflow. The deal calculator warns when recorded chip counts do
  not add up to the chips in play.
- Security hardening (audit Area A): the certificate download never
  serves private-key material (even from a combined cert+key PEM)
  and generated certificates are name-constrained CAs; player
  email/notes are admin-only; CSV exports escape spreadsheet
  formulas; cross-origin browser mutations are refused (CSRF
  `Origin`/`Referer` guard); with `--tls` the plain-HTTP listener is
  public/read-only by default; admin sessions carry a random epoch
  keyed by a server secret outside the database, so a PIN change
  signs every device out; database/secret/key files get owner-only
  permissions and `.gitignore` covers keys, databases and exports.
- Dependencies, CI and tests (audit Area D): axum-server 0.9
  (drops unmaintained rustls-pemfile); CI actions pinned to SHAs,
  toolchain pinned, cargo-audit and Dependabot added (see
  `SECURITY.md`); frontend syntax/unit tests
  (`node --test tests/frontend/*.test.mjs`) and WebSocket
  integration tests; remaining non-lock `unwrap()`s in request
  paths replaced with errors or documented invariants.

### Breaking changes

- **Admin over plain HTTP is off by default with `--tls`**: login,
  admin pages and mutations on the HTTP port return 403; pass
  `--http-admin` to opt back in. Without `--tls`, HTTP admin works
  as before.
- **Existing admin sessions are signed out once** (session epoch
  change); log in again after upgrading.
- **Re-entry floor**: a re-entry (or surrender) must cost at least
  the bounty + promo it funds, for every bounty type; cheaper
  re-entries are rejected when saving a profile/tournament.
- **Input caps return 400**: amounts over $100M, stacks/blinds over
  1B chips, over-long strings, oversized structures/tables and
  similar out-of-range values are now rejected instead of stored.
- **Import validation is stricter**: archives with impossible
  clock/result/entry state or invalid payout/points configs are
  refused at preview/apply.
- **Fixed-bounty winner heads**: the winner now collects their own
  bounty head plus unclaimed heads at finalize (previously the
  house silently kept them), so bounty payouts increase.
- **Deal chip-mismatch confirmation**: applying a deal whose
  recorded chip counts do not match the chips in play requires an
  explicit confirmation.
- **WebSocket/concurrency caps**: excess WebSocket connections and
  in-flight requests are refused (503) and slow requests time out
  (408) instead of queueing unboundedly.

## v0.3.0 — 2026-12-19

- Admin auth hardening, on standard axum tooling: sessions via
  tower-sessions with a SQLite-backed store in the same database
  file, replacing the old cookie that stored the PIN itself. The
  `admin_session` cookie carries only an opaque session ID
  (HttpOnly, SameSite=Lax, 30-day inactivity expiry, `Secure` when
  issued over HTTPS). Existing logins are signed out once and must
  log in again. PIN comparison is constant-time, sessions survive
  restarts, changing the PIN invalidates all sessions, and
  Admin → Session adds a Log out button that flushes the session
  server-side. Login rate limiting and multi-tenant accounts are
  deliberately deferred — this remains single-PIN LAN auth.

- Built-in HTTPS (`--tls`): self-signed certificate generated on
  first run and persisted (stable fingerprint, SANs for localhost /
  hostname / LAN IPs), or bring your own with
  `--tls-cert`/`--tls-key`. Dual publish: HTTPS on the main port for
  phones (unlocks the PWA install prompt on a LAN) plus the same app
  over plain HTTP on `--http-port` (default 3001, `0` disables) for
  TV displays that can't handle certificate warnings. Admin → HTTPS
  offers the certificate download and per-device trust instructions.

- Installable web app (PWA): web app manifest with spade icons
  (including maskable and Apple touch icons), service worker with an
  offline fallback page, and a dismissible install offer on the
  dashboard (with iOS Share-sheet guidance). The server still runs on
  the LAN host; API and WebSocket traffic is never cached. Note the
  browser secure-context rule: the install prompt and offline shell
  need HTTPS or localhost, while iOS home-screen adds work over plain
  LAN HTTP.
- Clock display holds a screen wake lock where supported, so tablets
  and TV sticks showing the clock don't sleep mid-level.

## v0.2.0 — 2026-12-19

### Features

- Hand-for-hand bubble mode: freezes the level timer, counts hands,
  banner on every screen.
- Voice announcements on the clock display (levels, breaks,
  registration closing, bubble, in the money, heads-up, winner),
  opt-in per screen.
- Christmas Progressive Bounty profile and surrender-and-re-enter for
  any live player inside the re-entry window.
- CSV export of tournament results and season standings, plus a
  printable structure sheet.
- Rotating clock info panels (payouts, bounty leaders, structure
  ahead, players, info).
- Chip counts and an ICM deal calculator (exact Malmuth–Harville),
  with apply-a-deal finalization.
- Blind structure calculator that generates editable structures and
  saves them as profiles.
- Club logo upload: stored in the database, shown on the clock,
  dashboard and admin header, used as the favicon, carried in
  exports.

### Layouts

- Hero clock layout (default): giant timer, level progress bar,
  next-then preview, rotating side panel, five-stat strip.
- Broadcast clock layout: sports-TV scorebug, segmented progress,
  chip/bounty leader rail, payout ticker, full-width state banners.
  Switchable live per tournament; themes and custom colours apply to
  either layout.
- Phone-first control room: pinned clock header, summary chips,
  player cards with large actions, two-tap bust-out sheet that
  credits the bounty in the same flow, undo strip, thumb bar.
- Dashboard refresh: "Happening now" live hero, one-tap quick-start
  profile cards with buy-in split, season standings with movement,
  branding card with drag-and-drop logo upload.

### Tests

- End-to-end API flow tests driving full tournament lifecycles over
  HTTP (bounty, progressive knockout + surrender, hand-for-hand,
  ICM, logo/export round-trip, structure calculator, admin PIN,
  season best-N). 63 tests total.

## v0.1.0 — 2026-12-19

- Initial release: server-authoritative tournament clock with
  WebSocket-synced screens, profiles with snapshotted settings and
  levels, players, seasons with points standings, bounty / progressive
  knockout / mystery bounty, seat draw with automatic table
  balancing, check-in and waitlist, late-registration cutoff, clock
  themes and sound tones, chip colour configuration with colour-up
  reminders, versioned JSON import/export, player CSV, Docker
  storage modes, and prebuilt binaries for Linux, macOS and Windows
  (x86_64 and arm64).
