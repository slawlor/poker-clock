# Quick start

Run your first tournament in about ten minutes using `poker-clock run`.

Running a cash game instead? See [Cash games](13-cash-games.md). Planning invites or promotions ahead of time? See [Schedule a game](14-game-night.md#schedule-a-game) and [Promotions](14-game-night.md#promotions).

## 1. Start the server

Start Poker Clock on your host laptop or computer, setting an admin PIN so LAN devices cannot open the control room:

```sh
# Linux / macOS
ADMIN_PIN=123456 poker-clock run

# Windows PowerShell
$env:ADMIN_PIN = "123456"; poker-clock run
```

`run` mode:

- Uses a persistent per-user database so your history is saved (see [Where your data lives](#where-your-data-lives)).
- Picks the next free port (up to 20 tries) if port `3000` is busy, unless you pin `--port`.
- Prints LAN URLs (plus `pokerclock.local` when mDNS succeeds) and a terminal QR code for `/admin`, and opens `/admin` in your browser.

Useful flags: `--no-qr`, `--no-open`, `--port 8080`. Leave the terminal open during the game and press **Ctrl-C** when done. Clock state is persisted, so restarting resumes an in-progress tournament.

### Set an admin PIN first

The dashboard, clock, and standings are public on your LAN; the PIN protects admin pages and edits. Use a 6+ digit PIN or passphrase via `ADMIN_PIN` (rather than `--admin-pin`, which appears in process lists). Logins stay active for 30 days of inactivity.

> **Warning:** An empty PIN (`ADMIN_PIN=`) fails startup rather than running unprotected. Leave it unset if you deliberately want no PIN. See [The admin PIN](03-configuration.md#the-admin-pin).

Only share the startup QR code (`/admin`) with people helping run the room. Share `/` with players.

## 2. Create the tournament

A fresh database includes ready-made profiles: **NLHE $100 / $120 Re-Entry**, **NLHE $100 Bounty**, **PLO $100 Re-Entry**, **PLO $120 Bounty**, **PLO5 $100**, **Main Event $200**, **Drawmaha $100**, **Christmas Progressive Bounty**, and rotating **NLHE $50 / $100 / $150 Event Credit** templates.

**Fastest way:** Open the dashboard (`/`), pick a **Quick start** profile card, and click **Start tournament**.

![Dashboard with the Happening now hero for the live tournament and quick-start profile cards](screenshots/dashboard.png)

**With custom settings:** Open **Admin → Tournaments → New tournament**, pick a **Profile** first (switching profiles resets edits), adjust the name, season, date, or blind structure, and click **Create tournament**.

![Tournament setup with a late registration cutoff, equal pot-limit blinds and a scheduled break](screenshots/tournament-setup.png)

Settings are snapshotted at creation — editing a profile later never affects existing tournaments.

## 3. Register the players

In the control room (`/admin/tournaments/<id>`), use **Register player**:

- Pick a returning player from the dropdown (or click **Search players** when more than 10 players exist), or type a name into **…or quick-add new player name**.
- Click **Register (buy-in)**. Use **Check in** or **Waitlist** to track arrivals before taking money.

The card header shows live counts (for example, `14 registered · 16 entries`). Each player counts once even after re-entering.

> **Warning:** Registration records a buy-in. Check the prize pool against the cash collected before starting.

## 4. Put the clock on the TV

Click **Open clock display ↗** (`/clock/<id>`) and put the window full-screen on the TV, or open `http://<host>:3000/clock/<id>` in the TV browser.

![Live tournament clock showing blinds, registration and break countdowns, payouts and player bounties](screenshots/clock.png)

Every open screen stays in sync over WebSocket. Click **Sound off** or **Voice off** once on the TV to allow tones or spoken announcements (browsers require a user click before playing audio).

## 5. Drive it from your phone

Scan the startup QR code (or open `/admin` on your phone), sign in, and open the tournament control room. On phones it switches to a compact remote with a pinned clock header, player cards, bust sheet, and bottom thumb bar.

![Control room with live clock controls, player registration and two balanced tables](screenshots/control-room.png)

Devices must be on the same Wi-Fi network as the host.

## 6. Start the clock

Click **▶ Start clock**. Main controls:

- **⏸ Pause** / **▶ Resume**
- **Next level ⏭** / **⏮ Prev level**
- **+1 min** / **−1 min** / **+10s** / **−10s**
- **🤚 Hand for hand** — freezes the timer on the bubble; tap **Next hand** after each hand and **End hand-for-hand** when done.

## 7. Busts, re-entries and add-ons

1. Tap **Bust** on the eliminated player. In bounty events, pick the hunter (fixed bounties also offer **Nobody / split pot / unknown**).
2. Tap **↩ Undo last bust** (or the 12-second undo strip on phones) to reverse a mistake.
3. While their windows are open, use **Re-enter**, **Rebuy**, or **Add-on** on a player's row or card.

> **Warning:** Every re-entry, rebuy, and add-on records money immediately. Collect cash as you tap.

## 8. Finalize

When one player remains, click **Finalize tournament** and confirm. Finish positions must be contiguous (`1` through last) and payouts must reconcile with the pool. Finalize locks payouts, bounties, points, event credit, and season standings.

- **Early chop:** Use the chip-count deal calculator (see [Tournaments](05-tournaments.md)) or set finish positions manually with `✎`, then finalize.
- **Cash payouts:** Open **Cash payouts**, enter any bounties already paid during play, pay the remaining balance, and click **Mark … paid** until **Remaining to pay** reaches zero. See [Cash payouts](05-tournaments.md#cash-payouts).
- **Spreadsheet export:** Click **Results CSV** in the control room.

## Where your data lives

Unless overridden by `--database-path`, `DATABASE_PATH`, or config, `run` mode stores `poker-clock.db` at:

| OS | Directory |
| --- | --- |
| Linux | `$XDG_STATE_HOME/poker-clock/` or `~/.local/state/poker-clock/` |
| macOS | `~/Library/Application Support/Poker Clock/` |
| Windows | `%LOCALAPPDATA%\Poker Clock\` (fallback: `%APPDATA%\Poker Clock\`) |

## The other way to start: serve mode

`poker-clock` (or `poker-clock serve`) is the persistent server mode used by services and scripts:

```sh
poker-clock --port 8080 --database-path /var/lib/poker-clock/game.db
poker-clock --bind 127.0.0.1 --ephemeral
```

Unlike `run` mode, `serve` defaults to `./poker-clock.db`, fails immediately if the port is busy, and does not open a browser or print a QR code.

> **Warning:** `--ephemeral` uses an in-memory database and discards all data on exit. Use it only for demos or testing.

---
[← Manual home](README.md) · [Previous: Installation](01-installation.md) · [Next: Configuration](03-configuration.md)
