# Running the clock

The clock display is the screen the room watches. This chapter
covers its layouts, themes and branding, the information it rotates,
time and finish estimates, and sound — tones, voice announcements,
and your own custom clips. Setting the tournament up is covered in
[Tournaments](05-tournaments.md).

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
- [Seat-lookup QR code](#seat-lookup-qr-code)
- [Colour semantics](#colour-semantics)

## The clock screen

A final play level repeats at the same blinds. If the structure ends
on a break, the clock pauses at zero when the break ends. Select a
play level to continue or finalize the tournament. A quick Undo applies
only to the knockout it names. Use **Undo last bust** to reverse the
most recent eligible knockout.

Open `/clock/<tournament-id>` on the TV or any screen (the control
room's **Open clock display ↗** link gets you there). The display
shows:

- The level countdown, blinds and ante, and the next level.
- Players left, entries, prize pool, and average stack.
- The payout table, break state, and countdowns to the next break
  and the registration cutoff.
- Current time and the estimated finish (below).

![Live tournament clock showing blinds, registration and break countdowns, payouts and player bounties](screenshots/clock.png)

The clock is server-authoritative: the server owns the level end
times, and each screen renders the countdown from them. Screens
stay in sync over WebSocket and reconnect automatically (see
[Multiple screens](#multiple-screens)). Where supported, the visible
clock requests a screen wake lock. A TV's own power settings can still
put it to sleep. Putting the clock on phones and
tablets as an installed app is covered in
[Mobile and PWA](09-mobile-and-pwa.md).

## Hero and Broadcast layouts

Two layouts are available, set on the profile or per tournament,
and switchable live:

- **Hero — giant timer** (the default): a huge countdown with a
  level progress bar, a next-level preview, a rotating side panel
  (payouts, bounty leaders, structure ahead, players, info), and a
  five-stat strip.
- **Broadcast — scorebug + ticker**: a sports-TV scorebug,
  segmented per-minute progress, a chip/bounty leader rail, a
  scrolling payout ticker, and full-width state banners.

![Broadcast clock layout with scorebug, chip and bounty leader rail, and payout ticker](screenshots/clock-broadcast.png)

To switch live:

1. In the control room, open **Clock appearance**.
2. Choose the **Clock layout**.
3. Press **Apply to displays**. Every connected clock updates at
   once — scheduled, running, or paused — without touching the
   timer, seating, or template.

## Themes and custom colours

Pick a **TV theme** in the profile, at setup, or live under
**Clock appearance**: **Midnight** (the default), **Green felt**,
**Plum**, or **Daylight**. Themes apply to either layout.

On top of a theme you can set custom **Background**, **Countdown**,
and **Accent** colours with the colour pickers; the preview updates
as you go. **Apply to displays** pushes the result to every screen.
**Reset colours** restores the selected theme's palette, and
switching theme also resets the custom colours.

> **Note:** warning colours are not customizable. Red, amber, and
> blue keep their meanings (see [Colour semantics](#colour-semantics))
> whatever palette you choose, so the room can always read the
> screen at a glance.

## Club name and logo

**Club name.** Set **Club or sponsor name** in the profile, at
setup, or live under **Clock appearance**. It shows on the clock
display in both layouts.

**Logo.** Drag and drop an image onto the **Club branding** card on
the dashboard (or use **Admin → Club logo**):

- Formats: PNG, JPEG, WebP, or SVG, up to 2 MiB. Files are checked
  by content, not by extension.
- The logo shows on the clock display (both layouts), the dashboard
  and admin header, the printable structure sheet, and as the
  browser favicon.
- It is stored in the database, so it survives restarts, and it
  travels in all-data JSON exports (see
  [Data and backups](10-data-and-backups.md)).
- Replace or remove it from the same card. With no logo, a designed
  spade tile is shown as the fallback.

## Rotating panels

In the Hero layout the side panel cycles every 10 seconds by
default through:

- **Payouts** — the payout table.
- **Players** — who is left, with chip counts when recorded.
- **Bounty leaders** — in bounty tournaments.
- **Structure ahead** — upcoming levels.
- **Tournament info** — players left, bubble distance, average
  stack, and pools.

Dot indicators show which panel is up. Set the **Rotating panel
interval (seconds)** in the profile or setup appearance section, or
toggle **Rotating panels** live in the control room. Turning
rotation off restores the static payouts + players stack.

## Current time, estimated finish, and countdowns

**Current time** appears on the clock and in the control room even
while the tournament is paused. Under **Clock appearance** (profile,
setup, or live) you can set:

- **Time zone** — defaults to each display's own zone.
- **Time region** — defaults to each display's own regional
  formatting.
- **Current time** format — 12-hour, 24-hour, or hidden.

Leaving the defaults uses each screen's own settings; choosing a
specific zone and region keeps every screen consistent. The
estimated finish uses the same zone and formatting.

**Estimated finish** is the end of the first remaining level where
all chips in play total 20 big blinds or less. It recalculates when
chips or timing change. When there are no chips in play yet, or the
structure never reaches that threshold, the display shows
**Schedule end** instead. Toggle **Show estimated finish** in the
control room to show or hide the estimate (and the schedule-end
fallback) on every display.

**Break and registration countdowns** — time to the next break and
to the registration cutoff, shown as `h:mm:ss` on the clock and in
the control room — stay visible whether or not the estimated
finish is shown.

## Sound: the per-screen gates

Sound is local to each screen. Two buttons on the clock display are
the master gates:

- **Sound off / on** — tones and custom clips.
- **Voice off / on** — spoken announcements.

Both start off by default. A Cast request or a clock link with
`?sound=1&voice=1` asks the screen to enable both on load. Omit either
option to leave it off. The browser may require a tap to allow playback.
The per-event modes below decide what plays on each enabled channel. A voice-only
event is silent on a screen with Sound on but Voice off.

## Tones

With **Sound** on, a screen plays tones for:

- Level changes.
- Warnings at 60 seconds and 10 seconds remaining in a level.
- Each of the final five seconds (the countdown beeps).

## Voice announcements

With **Voice** on, the browser speaks announcements using the
device's built-in speech synthesis — no audio files, and it works
offline. Events include level changes ("Level 8. Blinds 600, 1200.
Ante 1200."), breaks, registration and re-entry closing, the
bubble, in the money, heads-up, hand-for-hand, and the winner.

- Enable **Voice announcements** in the profile, at setup, or live
  in the control room to highlight the **Voice** button on every
  screen as a reminder. This setting alone does not enable playback.
- **Voice rate** (0.5–2.0×) is set with the profile.

## Custom event sounds

Each clock event — level change, break start/end, the 60-second and
10-second/countdown warnings, registration/re-entry closing, the
bubble, in the money, heads-up, hand-for-hand, and the winner —
has its own sound mode, set per profile or tournament under
**Event sounds** in setup:

| Mode | What plays |
| --- | --- |
| Tone + voice (default) | The built-in tone, then the spoken announcement |
| Tone only | The built-in tone |
| Voice only | The spoken announcement |
| Custom sound only | Your uploaded clip |
| Custom sound + voice | Your clip, then the announcement |
| Off | Nothing for this event |

To use your own clips:

1. Upload them under **Admin → Sounds**: MP3, WAV, Ogg, or M4A, up
   to 5 MiB each, 64 sounds / 24 MiB total in the library. Files are
   identified by content, not extension.
2. In **Event sounds**, set the event's mode to a custom mode and
   choose the clip. **Preview** plays it so you can check levels
   before the room hears it.

Behaviour to know:

- The per-screen Sound/Voice gates still apply: tone and custom
  clips need **Sound** on for that screen; voice needs **Voice** on.
- Clips are preloaded on each screen so they play without network
  delay. If a clip fails to decode, the built-in tone plays instead
  — an event is never silently lost to a bad file.
- Switching an event away from a custom mode keeps its clip
  assigned, so switching back restores it.
- Sounds are stored in the database and travel in exports: the
  referenced sounds with profile/tournament exports, the whole
  library in all-data exports (see
  [Data and backups](10-data-and-backups.md)).
- Deleting a sound under **Admin → Sounds** unassigns it
  everywhere; its events fall back to tone / tone+voice.

## Chip counts on the players panel

Record stacks for the players still in under **Chip counts & deal
calculator** in the control room, and the counts show on the clock's
players panel (and feed the deal calculator — see
[Deals and the ICM calculator](05-tournaments.md#deals-and-the-icm-calculator)).
Counts go stale as chips move: a hunter's count clears on a bust,
and rebuys/add-ons add to a recorded count. Re-count before relying
on the panel late in the night.

## Multiple screens

Open the clock URL on as many screens as you like — TV, tablet,
laptop, phones. Every screen receives the same state over WebSocket
the moment anything changes, so they never drift apart. If a screen
loses its connection (Wi-Fi hiccup, device sleep), it reconnects
automatically and catches up; because the server owns the clock,
the countdown is correct as soon as it is back. Appearance changes
applied from the control room reach all connected screens at once.

## Casting to a Chromecast or Google TV

With the `casting` module enabled (the default; `--no-casting`
turns it off), the tournament control room and the Admin home
page have a **Cast to TV** card. Pick a Chromecast or Google TV
discovered on the network and press **Cast to TV**: the server
launches the DashCast receiver app on the device and points it
at the tournament's clock page. **Stop casting** ends the
receiver session. Casting again — same or different tournament —
closes and relaunches the receiver, which is the reliable way to
make the TV load the new page.

Select **Sound on TV** for tones and custom clips and **Voice on TV**
for speech before pressing **Cast to TV**. The choices apply only to
that display, including when you choose a tournament through the TV picker.
With sound selected, the clock plays a short chime on load. It tries the
TV media player first and falls back to Web Audio. **Voice unavailable**
means the TV cannot speak announcements. Tones are independent.
Cast again to change the options. If the receiver blocks autoplay, use
the remote to select **Enable sound** or **Enable voice**. Some receivers
lack speech synthesis or remote input. In that case open the clock in
the TV browser or enable audio on a second screen.

Things to know:

- **Same network.** Discovery uses mDNS (`_googlecast._tcp`), so
  the server and the TV must be on the same LAN segment. Guest
  Wi-Fi, client isolation, and multicast filtering all hide
  devices; the picker then reports that no devices answered.
  Audio-only devices (speakers) are listed but cannot be picked.
  Only devices at a private/LAN address on the Cast port (8009)
  are listed — a discovery answer pointing anywhere else is
  ignored — and the picker shows each device's address next to
  its name, since any LAN host can advertise a familiar name.
  If two addresses claim to be the same TV, both are listed;
  pick the address you recognize.
- **A third-party receiver.** DashCast is not Google's or this
  project's app; it is a small public receiver that displays a
  web page full-screen. The server sends it only the clock URL
  (a public page — never your PIN or session). If DashCast is
  ever withdrawn or breaks, casting stops working and the
  [/tv picker](#the-tv-kiosk-picker) in the TV's own browser is
  the fallback.
- **Which address the TV loads.** The server gives the TV its
  LAN address, preferring the plain-HTTP TV listener
  (`--http-port`, default 3001 with `--tls`). That is deliberate:
  the DashCast receiver page itself is served over HTTPS, and
  pointing it at an HTTPS page with a self-signed certificate
  usually fails silently (mixed-content and certificate rules),
  while plain HTTP on the LAN loads. The clock page is read-only
  and public either way; admin stays on HTTPS. If you disabled
  the HTTP listener (`http_port = 0`), casting falls back to the
  HTTPS address and may not load — re-enable the TV port if the
  screen stays blank. A server bound to loopback only
  (`--bind 127.0.0.1`) cannot cast at all; the picker says so.
- **Reload quirks.** DashCast does not always reload when sent a
  new URL, which is why re-casting relaunches it. The URL also
  carries a cache-buster. If the TV still shows an old page,
  stop casting, wait a few seconds, and cast again; power-cycling
  the Chromecast clears a stuck receiver.
- **TV sleep.** The server keeps the current Cast connection alive with
  heartbeats. On supported secure connections the clock also requests a
  screen wake lock. LAN HTTP typically lacks wake locks. Check the TV's
  sleep timer and automatic power-off settings if the TV still sleeps.
- **State is best-effort.** The server remembers what it last
  cast in memory only. Restarting the server forgets it (the TV
  keeps showing the clock); casting again or stopping from
  another sender (phone, Chrome) still works. A device that
  sleeps or drops off Wi-Fi ends the session on its own.

## The /tv kiosk picker

Open `/tv` in any TV or tablet browser for a big-type picker of
the running and scheduled tournaments; choosing one opens its
clock. It refreshes itself every 15 seconds, so a tournament
created after the screen was opened appears without touching the
TV, and it shows a QR code linking to itself so a phone or a
second screen can open the same picker by scanning. The picker
works whether or not casting is enabled (it only needs the
tournaments module), and it is also a cast target: Admin home can
cast the picker itself and let whoever holds the remote choose.

## Other TV screens

- Choose **Promotion board** in the Cast picker or open `/promotions`.
  Publish each fund separately. The screen cycles through published funds
  every 12 seconds. [Set up a high hand](14-game-night.md#tv-and-data).
- For a [mixed game](14-game-night.md#mixed-games), use **Open TV** on
  the saved night. Link a tournament to show the games on its clock as
  well. Rotation changes the game label while the existing blind schedule
  continues.

## Seat-lookup QR code

While automatic seating is on and the event is scheduled or live,
the clock shows a **Find your seat** QR code (the dashboard's live
card shows one too). It links to the public
`/seat/<tournament-id>` page on this host: a player scans it,
types their name or nickname, and sees their table and seat — tap
the name and the table is drawn as an oval with everyone seated
around it, their own seat highlighted and tabs for the other
tables. No PIN, nothing to install, and the page refreshes itself as
tables balance after busts and re-entries. Only entered players are
listed; check-ins who have not bought in yet do not appear, and
busted players show as out with their finish position.

On screens wider than 900 CSS pixels the QR code sits below the side
panel, leaving the countdown its own space. Narrow screens show the
code below the clock. See [TV sizing](11-troubleshooting.md#the-clock-runs-off-the-tv-screen)
if the picture is clipped.

The code is on by default. Switch it off per profile/tournament
with **Seat-lookup QR code** under **Tables, chip colours and
clock appearance**, or live with the **Seat-lookup QR** toggle in
the control room. Switching it off hides the code on the clock and
dashboard; the `/seat/<tournament-id>` page itself stays reachable
for anyone you share the link with. With seating off there is no
code, since there are no seats to look up. The QR image itself is
`GET /api/qr.svg?path=/seat/<tournament-id>` — the same local-path
QR endpoint the [/tv picker](#the-tv-kiosk-picker) uses — and the
page reads `GET /api/tournaments/<tournament-id>/seats`, which
serves names, nicknames and table/seat only. The seats page
and API gate with the tournaments module; the QR endpoint
itself is core (it encodes a local path on the host the screen
used to reach this server, and refuses public IP addresses in
that host) and stays up with every module off.

## Colour semantics

Colour always means something, in both layouts:

- **Red** — the final minute of a level, or hand-for-hand.
- **Amber** — the bubble, or a break coming.
- **Blue** — on a break.

These alert colours survive custom themes and palettes, so a glance
from across the room is enough to read the state of the tournament.

---
[← Manual home](README.md) · [Previous: Tournaments](05-tournaments.md) · [Next: Players and seasons](07-players-and-seasons.md)
