# Quick start

Your first game night in about ten minutes: start the server with
`poker-clock run`, create a tournament from a ready-made profile,
register your players, put the clock on the TV, drive it from your
phone, and finalize at the end of the night.

Running a cash game instead of (or alongside) a tournament? The
same server does both: see [Cash games](13-cash-games.md) for seats,
buy-ins, chip redemptions and closing the table.

Planning ahead? [Create a game night](14-game-night.md#schedule-a-game)
to invite the group. Record each buy-in when the player arrives.
For a prize across games, [set up a promotion](14-game-night.md#promotions).

This chapter assumes you have already installed Poker Clock — see
[Installation](01-installation.md). It uses `run` mode, the
one-time foreground mode built for exactly this. If you would
rather have the clock always on, see
[Running as a service](04-running-as-a-service.md) afterwards;
nothing you do here is thrown away.

## 1. Start the server

On the machine that will host the game (a laptop is fine), run:

```sh
poker-clock run
```

On Windows, if the binary is not on your `PATH`, use
`.\poker-clock.exe run` in PowerShell from the extracted directory.
The MSI installer adds it to the `PATH` and also provides a
**Poker Clock** Start Menu shortcut that starts `run` mode.

`run` mode is tuned for game night:

- It uses a **persistent per-user database**, so tonight's results
  are still there next time. See
  [Where your data lives](#where-your-data-lives).
- If port 3000 is busy, it **falls back to the next free port**
  (trying up to 20 ports) and tells you which one it picked. A
  port you pin yourself with `--port` or the `PORT` environment
  variable is not second-guessed — if that port is busy, startup
  fails instead.
- It prints the **LAN URLs** and a **terminal QR code** for the
  admin page, and **opens the admin page in your default
  browser**. Scan the QR code with your phone to open the same
  admin page there.
- TLS is off unless you configured or flagged it. That is fine for
  a first night on your home LAN; see
  [Mobile & PWA](09-mobile-and-pwa.md) when you want HTTPS and the
  installable app.

The startup output looks roughly like this (addresses and port
will differ):

```text
  dashboard:      http://192.168.1.20:3000/
  admin:          http://192.168.1.20:3000/admin
  <QR code>
press Ctrl-C to stop
```

It also prints the friendly `pokerclock.local` URLs when mDNS
registration succeeds, so nobody has to remember a LAN IP. If
multicast is blocked on your network it logs one warning and
everything still works via the IP URLs.

Useful variations:

```sh
poker-clock run --no-qr     # don't print the QR code
poker-clock run --no-open   # don't open the browser
poker-clock run --port 8080 # pin a port (no fallback if busy)
```

Leave this terminal running for the whole night. Press **Ctrl-C**
to stop the server when you are done. A tournament in progress is
persisted in the database, so if the machine sleeps or the process
dies mid-night, starting `poker-clock run` again resumes from the
database.

### Set an admin PIN first

Anyone on your LAN who can reach the admin pages can register
players, change payouts and finalize the tournament. The clock,
dashboard and standings are public by design — that is what you
want on the TV — but the admin side should be yours. Set a PIN
before the players arrive:

```sh
# Linux / macOS
ADMIN_PIN=123456 poker-clock run

# Windows PowerShell
$env:ADMIN_PIN = "123456"; poker-clock run
```

Use a longer PIN (6+ digits, or a passphrase) — this is LAN-grade
auth for a single shared PIN, with no login rate limiting and no
user accounts, by design. Prefer the `ADMIN_PIN` environment
variable over `--admin-pin` on the command line, which would show
up in process listings. The full guidance is in
[Configuration](03-configuration.md#the-admin-pin).

With a PIN set, opening `/admin` asks you to log in once per
device; the session then lasts 30 days of inactivity. Players
scanning the QR code get the login page, not the controls — so
only share the QR code (which points at `/admin`) with people you
trust to run the room. For everyone else, share the dashboard URL
(`/`) instead.

> ⚠️ An empty PIN is a startup error, never "no PIN":
> `ADMIN_PIN=` (or `--admin-pin ""`) refuses to start rather than
> silently leaving admin open. To run without a PIN, leave it
> unset entirely.

## 2. Create the tournament

Your browser should already be open on the admin page. A fresh
database comes seeded with ready-made profiles (tournament
templates), including **NLHE $100 Re-Entry**, **NLHE $120
Re-Entry**, **NLHE $100 Bounty**, **PLO $100 Re-Entry**,
**PLO $120 Bounty**, **Main Event $200**, **Drawmaha $100**,
**PLO5 $100** and **Christmas Progressive Bounty**. You do not
need to build a blind structure before your first game.

The fastest route is the dashboard's **Quick start** cards — one
per profile, with the buy-in split shown up front:

1. Open the dashboard: `http://<host>:3000/` (or
   `http://pokerclock.local:3000/`).
2. Find the profile that matches your game — say
   **NLHE $100 Re-Entry** ($95 to the prize pool and $5 to
   promotions per entry, 25,000 starting stack, re-entry through
   level 7).
3. Click **Start tournament**. The tournament is created and its
   control room opens.

![Dashboard with the Happening now hero for the live tournament and quick-start profile cards](screenshots/dashboard.png)

If you want to tweak anything first — a different name or date, a
season to attach it to, blind levels, late registration — use the
full form instead:

1. Go to **Admin → Tournaments**.
2. Under **New tournament**, pick a **Profile**. The settings and
   blind structure below fill in from the profile.
3. Optionally set **Season**, **Name** (blank means the profile
   name) and **Date**.
4. Adjust anything you like; changes apply to this tournament
   only. Note that choosing another profile resets your edits.
5. Click **Create tournament**. The control room opens.

![Tournament setup with a late registration cutoff, equal pot-limit blinds and a scheduled break](screenshots/tournament-setup.png)

Editing a profile later never changes a tournament already created
from it — settings are snapshotted at creation. Profiles,
structures and every tournament option are covered in
[Tournaments](05-tournaments.md).

## 3. Register the players

You are now in the **control room** for the tournament
(`/admin/tournaments/<id>`). Register each player as they buy in,
under **Register player**:

- **Returning player** — pick them from the dropdown. With more than
  ten eligible players, **Search players** lets you find a name or
  nickname and select the right person. Selecting a name leaves the
  buy-in, check-in or waitlist decision to you.
- **New player:** type their name in the
  **…or quick-add new player name** field. They are added to the
  roster and registered in one step — no separate roster setup
  needed on night one.
- Click **Register (buy-in)**.

The **Register player** card shows live totals such as **14 registered · 16 entries**.
Each player counts once, even after busting. A re-entry adds one entry.

Repeat for everyone. The prize pool, entries and average stack in
the control room (and on every clock screen) update as you go.
**Check in** and **Waitlist** buttons next to **Register (buy-in)**
track arrivals without taking money or adding chips, if you want
them; buy in from either list before registration closes.

> ⚠️ Registration records a buy-in. Check the prize pool figure
> against the cash you have actually collected before you start —
> it is much easier to fix a missed or double registration now
> than after payouts are computed.

## 4. Put the clock on the TV

In the control room, click **Open clock display ↗** to open the
clock for this tournament (`/clock/<id>`), and put that browser
window full-screen on the TV or big screen. Or type the URL
directly into the TV's browser:

```text
http://<host>:3000/clock/<tournament-id>
```

For example `http://192.168.1.20:3000/clock/1`, or
`http://pokerclock.local:3000/clock/1` if the `.local` name
resolves on that TV (Fire TV and Chromecast are spotty here; the
IP URL is the reliable path — see
[Mobile & PWA](09-mobile-and-pwa.md)).

![Live tournament clock showing blinds, registration and break countdowns, payouts and player bounties](screenshots/clock.png)

Open the clock on as many screens as you like — every screen stays
in sync over WebSocket and reconnects automatically. Two things
worth one tap each on the TV, since browsers require a tap before
making noise:

- **Sound off** → enables tones for level changes and warnings.
- **Voice off** → enables spoken announcements ("Level 8. Blinds
  600, 1200. Ante 1200.").

Layouts, themes, rotating panels and sounds are covered in
[Running the clock](06-running-the-clock.md).

## 5. Drive it from your phone

On your phone, open the admin URL from the startup output (or scan
the QR code), log in with your PIN if you set one, and open the
tournament's control room. On a phone it becomes a one-thumb
remote: pinned clock header, summary chips, stack-sorted player
cards with big actions, and a bottom thumb bar.

![Control room with live clock controls, player registration and two balanced tables](screenshots/control-room.png)

Everyone must be on the same Wi-Fi as the host machine. If a phone
cannot reach the server, see
[Troubleshooting](11-troubleshooting.md).

## 6. Start the clock

When everyone is registered and seated, click **▶ Start clock**
in the control room. Level 1 begins on every screen at once.

From here, the controls you will actually touch:

- **⏸ Pause** / **▶ Resume** — for a ruling, a spill, or a break
  that runs long.
- **Next level ⏭** / **⏮ Prev level** — skip or rewind a level.
- **+1 min** / **−1 min** / **+10s** / **−10s** — nudge the
  remaining time.
- **🤚 Hand for hand** — freeze the timer at the bubble; press
  **Next hand** as each hand finishes, then **End hand-for-hand**
  to resume.

The full control-room tour is in
[Running the clock](06-running-the-clock.md) and
[Tournaments](05-tournaments.md).

## 7. Busts, re-entries and add-ons

As players bust, record it in the control room right away —
finish positions are recorded automatically as players bust, and
the payout table depends on getting them right.

1. Tap **Bust** (or **Bust out**) on the player's card.
2. For a regular tournament, that records the elimination immediately.
   For a bounty, pick the player who earned it. Search by name or
   nickname when more than ten players are eligible. Fixed bounties
   also allow **Nobody / split pot / unknown**.
3. Made a mistake? **↩ Undo last bust** reverses the most recent
   bust.

While the re-entry window is open (through level 7 in the seeded
re-entry profiles), a busted player gets a **Re-enter** button:
one tap records the fresh entry and its money. **Rebuy** and
**Add-on** buttons appear the same way when the profile enables
them and their windows are open. Late registration for first
buy-ins is separate from the re-entry window — see
[Tournaments](05-tournaments.md).

> ⚠️ Every **Re-enter**, **Rebuy** and **Add-on** tap records
> money. Collect the cash as you tap, and glance at the prize
> pool after each one. If you tap the wrong player, fix it
> immediately rather than trying to remember at payout time.

## 8. Finalize

When heads-up ends, the winner is the last player alive. Click
**Finalize tournament** in the control room and confirm.

Finalize assigns the winner 1st place, computes and locks
payouts, bounties and points, and updates season standings. It
refuses to run unless finish positions are exactly 1st through
last and the payouts add up to the pool — so if it complains, a
bust was missed or recorded twice, and it is telling you before
money moves.

Chopping early instead of playing it out? Set finish positions
manually with the ✎ button first, then finalize. The chip-count
deal calculator (ICM / chip chop / even split) is covered in
[Tournaments](05-tournaments.md).

If you took cash at entry, open **Cash payouts**. For each winner,
enter the total of any bounties you already paid, hand over the
remaining balance, and select **Mark … paid**. Check that **Remaining
to pay** is zero. Leave deferred payments closed. See the
[worked example](05-tournaments.md#cash-payouts).

After finalizing, **Results CSV** in the control room downloads
one row per player (finish, entries, spent, prize, bounties,
points, net) if you want a spreadsheet record. Then press
**Ctrl-C** in the terminal to stop the server. Your results are
in the database for next time — player stats pages, season
standings and recent results all build on them (see
[Players & seasons](07-players-and-seasons.md)).

## Where your data lives

In `run` mode, unless you explicitly set a database path (flag,
environment variable or config file), the database is the
persistent per-user file `poker-clock.db` in:

| OS | Directory |
| --- | --- |
| Linux | `$XDG_STATE_HOME/poker-clock/`, or `~/.local/state/poker-clock/` |
| macOS | `~/Library/Application Support/Poker Clock/` |
| Windows | `%LOCALAPPDATA%\Poker Clock\` (falling back to `%APPDATA%\Poker Clock\`) |

That is deliberate: `run` mode never defaults to an in-memory or
working-directory database that could silently eat your results.
The same database is reused every time you run it, which is how
your roster, profiles and history accumulate. To back it up or
move it to another machine, see
[Data & backups](10-data-and-backups.md). To choose the location
yourself, see [Configuration](03-configuration.md).

## The other way to start: serve mode

Bare `poker-clock` (with or without flags) is serve mode, and
`poker-clock serve` is the same thing spelled out:

```sh
poker-clock
# then open http://localhost:3000
```

Differences from `run` mode:

- The database defaults to `./poker-clock.db` in the working
  directory (use a writable directory), unless a config file,
  flag or environment variable says otherwise.
- No QR code, no browser auto-open, and no port fallback: if
  port 3000 is busy, startup fails and says so.
- This is the mode the OS service runs, and the mode to use with
  an explicit `--database-path`, `--bind` or `--port`:

```sh
poker-clock --port 8080 --database-path /var/lib/poker-clock/game.db
poker-clock --bind 127.0.0.1 --ephemeral
```

`--ephemeral` uses an in-memory database for a demo or a throwaway
game.

> ⚠️ With `--ephemeral`, all records disappear when the process
> exits. Never use it for a real game whose results you want to
> keep.

Either way, on game night the URLs are the same shape:

- Dashboard: `http://<host>:3000/`
- TV / big screen: `http://<host>:3000/clock/<tournament-id>`
- Your phone: `http://<host>:3000/admin` → tournament → control room

Every flag and environment variable is listed in
[Configuration](03-configuration.md) and the
[CLI reference](12-cli-reference.md).

---
[← Manual home](README.md) · [Previous: Installation](01-installation.md) · [Next: Configuration](03-configuration.md)
