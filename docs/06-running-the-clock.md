# Running the clock

Configure and display the tournament clock on TVs, tablets, and phones. For tournament setup, see [Tournaments](05-tournaments.md).

- [The clock screen](#the-clock-screen)
- [Hero and Broadcast layouts](#hero-and-broadcast-layouts)
- [Themes and custom colours](#themes-and-custom-colours)
- [Club name and logo](#club-name-and-logo)
- [Rotating panels](#rotating-panels)
- [Current time, estimated finish, and countdowns](#current-time-estimated-finish-and-countdowns)
- [Sound: the per-screen gates](#sound-the-per-screen-gates)
- [Tones](#tones)
- [Voice announcements](#voice-announcements)
- [Custom event sounds](#custom-event-sounds)
- [Chip counts on the players panel](#chip-counts-on-the-players-panel)
- [Multiple screens](#multiple-screens)
- [Casting to a Chromecast or Google TV](#casting-to-a-chromecast-or-google-tv)
- [The /tv kiosk picker](#the-tv-kiosk-picker)
- [Other TV screens](#other-tv-screens)
- [Seat-lookup QR code](#seat-lookup-qr-code)
- [Colour semantics](#colour-semantics)

## The clock screen

Open `/clock/<tournament-id>` (or click **Open clock display ↗** in the control room). The display shows the countdown, blinds/ante, next level, players left, entries, prize pool, average stack, payouts, break/registration countdowns, current time, and estimated finish.

![Live tournament clock showing blinds, registration and break countdowns, payouts and player bounties](screenshots/clock.png)

- **Server-authoritative:** The server owns level end times and pushes updates over WebSocket; screens stay in sync and reconnect automatically.
- **Final row behaviour:** A final play level repeats at the same blinds; a final break pauses at zero so you can select a play level or finalize.
- **Quick undo:** The phone undo strip applies only to the knockout it names; **Undo last bust** reverses the latest eligible knockout.
- **Screen wake lock:** Visible clocks request a browser wake lock where supported (typically HTTPS or `localhost`). TV power settings can still trigger sleep.

## Hero and Broadcast layouts

Set the layout on a profile, at setup, or live via **Control room → Clock appearance → Apply to displays** (updates every screen without touching the timer):

- **Hero** (default): Giant countdown, level progress bar, next-level preview, rotating side panel, and five-stat strip.
- **Broadcast**: Sports-TV scorebug, per-minute progress segments, chip/bounty leader rail, scrolling payout ticker, and state banners.

![Broadcast clock layout with scorebug, chip and bounty leader rail, and payout ticker](screenshots/clock-broadcast.png)

## Themes and custom colours

Choose **Midnight** (default), **Green felt**, **Plum**, or **Daylight** for either layout, then optionally customize **Background**, **Countdown**, and **Accent** colours. **Reset colours** restores the theme palette. Alert colours (red, amber, blue) stay fixed so tournament state is always legible.

## Club name and logo

- **Club name:** Set **Club or sponsor name** under **Clock appearance** to display it on both layouts.
- **Club logo:** Upload PNG, JPEG, WebP, or SVG (up to 2 MiB, sniffed by content) via the dashboard's **Club branding** card or **Admin → Club logo**. It displays on clocks, headers, structure sheets, and the favicon, persists in SQLite, and travels in all-data exports. Without one, a spade tile fallback is shown.

## Rotating panels

In Hero layout, the side panel cycles every 10 seconds through **Payouts**, **Players** (with recorded chip counts), **Bounty leaders** (bounty games), **Structure ahead**, and **Tournament info**. Set the interval in setup, or toggle **Rotating panels** live in the control room (off shows static payouts + players).

## Current time, estimated finish, and countdowns

- **Current time:** Shown on clocks and in the control room (even while paused). Configure **Time zone**, **Time region**, and **12h / 24h / hidden** under **Clock appearance** (defaults use each screen's own settings).
- **Estimated finish:** End of the first remaining level where total chips in play are ≤ 20 big blinds (falls back to **Schedule end** if never reached). Toggle **Show estimated finish** live in the control room.
- **Break and registration countdowns** (`h:mm:ss`) always stay visible.

## Sound: the per-screen gates

Audio is controlled per screen by two master buttons (both off by default):

- **Sound off / on** — tones and custom clips.
- **Voice off / on** — spoken announcements.

Casting options or URL query flags (`?sound=1&voice=1`) request enabling them on load, though browsers may still require one click/tap to unlock audio. Per-event modes determine which enabled channels fire.

## Tones

With **Sound** on, built-in tones play on level changes, at 60 seconds, at 10 seconds, and on each of the final five seconds.

## Voice announcements

With **Voice** on, the browser speaks level changes, breaks, registration/re-entry closing, the bubble, in the money, heads-up, hand-for-hand, and the winner using built-in offline speech synthesis.

- Turn on **Voice announcements** in setup or the control room to highlight the **Voice** button as a reminder on connected screens.
- Adjust **Voice rate** (`0.5–2.0×`) in the profile.

## Custom event sounds

Under **Event sounds** in profile/tournament setup, choose a mode per clock event:

| Mode | Plays |
| --- | --- |
| Tone + voice (default) | Built-in tone + speech |
| Tone only | Built-in tone |
| Voice only | Speech |
| Custom sound only | Uploaded audio clip |
| Custom sound + voice | Uploaded clip + speech |
| Off | Silent |

Upload clips under **Admin → Sounds** (MP3, WAV, Ogg, M4A; up to 5 MiB each, 64 files / 24 MiB total, verified by content).

- Clips preload on clock screens; if a file fails to decode, the built-in tone plays instead.
- Switching an event away from a custom mode keeps its assigned clip for later.
- Deleting a sound unassigns it everywhere and falls back to tone / tone+voice.
- Sounds live in SQLite and travel in JSON exports.

## Chip counts on the players panel

Stacks entered under **Chip counts & deal calculator** display on the clock's players panel and feed the [deal calculator](05-tournaments.md#deals-and-the-icm-calculator). A bust clears the hunter's count; rebuys and add-ons add to an existing count.

## Multiple screens

Open `/clock/<id>` on as many TVs, tablets, and phones as you want. All screens stay synchronized over WebSocket, reconnect automatically after Wi-Fi drops, and receive live appearance updates together.

## Casting to a Chromecast or Google TV

With the `casting` module enabled (default), use **Cast to TV** in the control room or Admin home to send a clock, `/tv`, or `/promotions` to a discovered Chromecast or Google TV via DashCast.

- Select **Sound on TV** and/or **Voice on TV** before casting (re-cast to change). If autoplay is blocked, click **Enable sound** / **Enable voice** with the TV remote; **Voice unavailable** means the TV lacks speech synthesis (tones still work).
- **Network:** Server and TV must share the same LAN segment with multicast allowed (`_googlecast._tcp`). Only private/LAN devices on port 8009 are listed, alongside their IP:port. Audio-only speakers cannot be selected.
- **URL preference:** The server sends its plain-HTTP TV port (`--http-port`, default `3001` with `--tls`) because DashCast cannot trust self-signed HTTPS certificates. Loopback-only binds (`127.0.0.1`) cannot cast.
- **Reliability:** Re-casting relaunches DashCast to force a clean reload. If DashCast is stuck or unavailable, stop casting, wait a few seconds, or open `/tv` in the TV's browser instead.
- **Heartbeats & restart:** The server sends 5-second heartbeats to keep the session alive, but TV sleep timers still apply. Cast state is in-memory only; re-cast after a server restart.

## The /tv kiosk picker

Open `/tv` in any TV or tablet browser for a large-print list of live and scheduled tournaments. It refreshes every 15 seconds, includes a QR code linking to itself, works even with casting disabled, and can be cast from Admin home.

## Other TV screens

- **Promotion board (`/promotions`):** Publish funds in Admin → Promotions and cast or open `/promotions`; published funds cycle every 12 seconds. See [TV and data](14-game-night.md#tv-and-data).
- **Mixed-game rotation (`/rotation/<night-id>`):** Use **Open TV** on a saved published night, or link a tournament to display the active game on its clock. See [Mixed games](14-game-night.md#mixed-games).

## Seat-lookup QR code

When automatic seating is enabled on a scheduled or live event, the clock and dashboard show a **Find your seat** QR code linking to `/seat/<id>`. Players scan it, search their name or nickname, and tap to see their table map with their seat highlighted (public, read-only, entered players only, auto-refreshing).

On displays wider than 900 px the QR sits below the side panel; on narrow displays it sits below the clock. Toggle **Seat-lookup QR** in clock options to hide the QR code without disabling the `/seat/<id>` page. If clipped on a TV, see [The clock runs off the TV screen](11-troubleshooting.md#the-clock-runs-off-the-tv-screen).

## Colour semantics

Alert colours are consistent across both layouts and all themes:

- **Red** — final minute of a level, or hand-for-hand.
- **Amber** — on the bubble, or break approaching.
- **Blue** — on break.

---
[← Manual home](README.md) · [Previous: Tournaments](05-tournaments.md) · [Next: Players and seasons](07-players-and-seasons.md)
