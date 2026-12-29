// Generated from ui/pages/clock.ts by npm run build.
const id = pathId();
let state = null;
let receivedAt = 0; // local ms when state arrived
let serverSkewMs = 0; // server_now - local now, in ms
const reducedMotion = matchMedia("(prefers-reduced-motion: reduce)").matches;
function ordinal(n) {
    const s = ["th", "st", "nd", "rd"], v = n % 100;
    return n + (s[(v - 20) % 10] || s[v] || s[0]);
}
function isBroadcast(t) { return t.options.layout === "broadcast"; }
function onBubble(t) {
    return t.places_paid > 0 && t.players_remaining === t.places_paid + 1 &&
        ["running", "paused"].includes(t.status);
}
// Play levels from now until the next break starts (0 = on break / none).
function levelsToBreak(t) {
    const lvl = t.current_level;
    if (!lvl)
        return null;
    if (lvl.is_break)
        return 0;
    let count = 1;
    for (const l of t.levels.slice(lvl.level_no)) {
        if (l.is_break)
            return count;
        count += 1;
    }
    return null;
}
function remainingNow(t) {
    if (t.status === "running" && t.level_ends_at) {
        return Math.max(0, t.level_ends_at - (Date.now() + serverSkewMs) / 1000);
    }
    return t.seconds_remaining;
}
function render() {
    if (!state)
        return;
    const t = state;
    paintClock(document.body, t.options);
    document.body.dataset.layout = isBroadcast(t) ? "broadcast" : "hero";
    document.getElementById("brand").textContent = t.options.brand;
    const game = t.rotation ? t.rotation.current + " → " + t.rotation.next : t.game;
    document.getElementById("bug-brand").textContent = t.rotation ? game : t.options.brand || t.game;
    document.getElementById("bug-name").textContent = t.name;
    document.getElementById("chip-info").textContent = chipText(t);
    document.title = t.name + " — Clock";
    document.getElementById("tname").innerHTML =
        esc(t.name) + ' <span class="game">' + esc(game) + "</span>";
    const lvl = t.current_level;
    document.getElementById("level").textContent =
        lvl ? (lvl.is_break ? "Break" : "Level " + lvl.play_level_no) : "—";
    const breakNote = document.getElementById("break-note");
    const blindsEl = document.getElementById("blinds");
    const anteEl = document.getElementById("ante");
    if (lvl && lvl.is_break) {
        breakNote.style.display = "";
        const backAt = t.status === "running"
            ? " · back at " + clockTime(t.options, (Date.now() + serverSkewMs) + remainingNow(t) * 1000)
            : "";
        breakNote.textContent = "☕ On break" + backAt;
        blindsEl.innerHTML = t.next_play_level
            ? chips(t.next_play_level.small_blind) + ' <span class="slash">/</span> ' + chips(t.next_play_level.big_blind)
            : "";
        anteEl.style.display = t.next_play_level && t.next_play_level.ante > 0 ? "" : "none";
        anteEl.textContent = t.next_play_level && t.next_play_level.ante > 0
            ? "ANTE " + chips(t.next_play_level.ante) : "";
    }
    else {
        breakNote.style.display = "none";
        blindsEl.innerHTML = lvl
            ? chips(lvl.small_blind) + ' <span class="slash">/</span> ' + chips(lvl.big_blind)
            : "—";
        anteEl.style.display = lvl && lvl.ante > 0 ? "" : "none";
        anteEl.textContent = lvl && lvl.ante > 0 ? "ANTE " + chips(lvl.ante) : "";
    }
    // Next, then the one after.
    const upcoming = lvl ? t.levels.slice(lvl.level_no, lvl.level_no + 2) : [];
    const describe = l => l.is_break
        ? "Break (" + durationText(l.duration_secs) + ")"
        : blindsText(l);
    document.getElementById("next").innerHTML = upcoming.length
        ? "Next <b>" + describe(upcoming[0]) + "</b>" +
            (upcoming[1] ? " &nbsp;·&nbsp; then <b>" + describe(upcoming[1]) + "</b>" : "")
        : "Final level";
    // Status line: registration / re-entry / bubble / break proximity.
    // Colour semantics: red = closed, amber = bubble or break soon.
    const bits = [];
    if (!["finished", "cancelled"].includes(t.status)) {
        bits.push(t.registration_open
            ? `<span class="open">${registrationText(t)}</span>`
            : `<span class="closed">Registration closed</span>`);
        if (t.reentry_open)
            bits.push(`<span class="open">re-entry open</span>`);
        else if (t.reentry_enabled && t.status !== "scheduled") {
            bits.push(`<span class="closed">re-entry closed</span>`);
        }
        if (t.rebuy_open)
            bits.push(`<span class="open">rebuys open</span>`);
        if (onBubble(t)) {
            bits.push(`<span class="bubble">On the bubble — ${t.players_remaining} left · ${t.places_paid} paid</span>`);
        }
        else if (t.places_paid > 0 && t.players_remaining <= t.places_paid &&
            t.players_remaining > 0 && ["running", "paused"].includes(t.status)) {
            bits.push(`<span class="open">In the money</span>`);
        }
        const toBreak = levelsToBreak(t);
        if (toBreak === 1)
            bits.push(`<span class="break-soon">Break after this level</span>`);
        else if (toBreak === 2)
            bits.push(`<span class="break-soon">Break in 2 levels</span>`);
    }
    document.getElementById("statusline").innerHTML = bits.join(" &nbsp;·&nbsp; ");
    // Bottom strip (hero): five stats, prize pool accented.
    document.getElementById("s-players").textContent =
        t.players_remaining + " / " + t.unique_players;
    document.getElementById("s-avg").textContent = chips(t.average_stack);
    document.getElementById("s-pool").textContent = money(t.prize_pool_cents);
    const bw = document.getElementById("s-bounty-wrap");
    if (t.bounty_cents > 0) {
        bw.style.display = "";
        document.getElementById("bounty-label").textContent = lastDraw(t) || "Bounty pool";
        document.getElementById("s-bounty").textContent =
            money(t.bounty_pool_cents) + (t.mystery ? " · Mystery" : t.options.progressive ? " · PKO" : "");
    }
    else {
        bw.style.display = "none";
    }
    const toBreak = levelsToBreak(t);
    document.getElementById("s-break").textContent =
        toBreak === null ? "—" : toBreak === 0 ? "Now" :
            toBreak === 1 ? "After level" : toBreak + " levels";
    // Scorebug (broadcast).
    document.getElementById("bug-pool").textContent = money(t.prize_pool_cents);
    document.getElementById("bug-players").textContent =
        t.players_remaining + " / " + t.unique_players;
    document.getElementById("bug-avg").textContent = chips(t.average_stack);
    document.getElementById("bug-blinds").textContent = lvl && !lvl.is_break
        ? chips(lvl.small_blind) + "/" + chips(lvl.big_blind) : "Break";
    const liveDot = document.getElementById("live-dot");
    const isLive = t.status === "running" && !t.hand_for_hand;
    liveDot.className = "live-dot" + (isLive ? "" : " off");
    document.getElementById("live-label").textContent =
        t.hand_for_hand ? "H4H" : t.status.toUpperCase();
    // Ticker (broadcast): payouts and headline numbers, duplicated for loop.
    const tickerBits = [
        `Prize pool <b>${money(t.prize_pool_cents)}</b>`,
        ...t.payouts.map(p => `${ordinal(p.place)} <b>${money(p.amount_cents)}</b>`),
        `${t.players_remaining} of ${t.unique_players} players left`,
        `Average stack <b>${chips(t.average_stack)}</b>`,
        ...(t.bounty_cents > 0 ? [`Bounty pool <b>${money(t.bounty_pool_cents)}</b>`] : []),
        ...(t.promo_cents > 0 ? [`Event promo <b>${money(t.promo_pool_cents)}</b>`] : []),
        ...(t.house_fee_cents > 0 ? [`House fees <b>${money(t.house_fee_pool_cents)}</b>`] : []),
        ...(t.event_credit_cents > 0 ? [`Event credit ${t.status === "finished" ? "vested" : t.status === "cancelled" ? "void" : "pending"} <b>${money(t.event_credit_pool_cents)}</b>`] : []),
    ];
    const tickerHtml = tickerBits.join('<span class="sep">♠</span>') + '<span class="sep">♠</span>';
    const track = document.getElementById("ticker-track");
    if (track.dataset.html !== tickerHtml) {
        track.dataset.html = tickerHtml;
        track.innerHTML = tickerHtml + tickerHtml;
    }
    // Side panels.
    document.querySelector("#payouts tbody").innerHTML = t.payouts.length
        ? t.payouts.map((p, i) => `<tr class="${i === 0 ? "first" : ""}"><td>${ordinal(p.place)}</td><td class="amt">${money(p.amount_cents)}</td></tr>`).join("")
        : `<tr><td colspan="2" style="color:var(--muted)">No entries yet</td></tr>`;
    const counted = t.players.filter(p => p.alive && p.chip_count > 0)
        .sort((a, b) => b.chip_count - a.chip_count).slice(0, 6);
    document.querySelector("#chip-leaders tbody").innerHTML = counted.length
        ? counted.map((p, i) => `<tr class="${i === 0 ? "first" : ""}"><td>${esc(p.name)}</td><td class="amt">${chips(p.chip_count)}</td></tr>`).join("")
        : `<tr><td style="color:var(--muted)">No chip counts recorded yet</td></tr>`;
    const leaders = [...t.players]
        .filter(p => p.bounties_won > 0 || (t.options.progressive && p.alive && p.head_cents > t.bounty_cents))
        .sort((a, b) => b.bounty_cents - a.bounty_cents || b.head_cents - a.head_cents)
        .slice(0, 8);
    document.querySelector("#bounty-leaders tbody").innerHTML = leaders.length
        ? leaders.map(p => `<tr class="${p.alive ? "" : "busted"}">
        <td>${esc(p.name)}${p.bounties_won ? " 🎯×" + p.bounties_won : ""}</td>
        <td class="amt">${t.options.progressive && p.alive ? money(p.head_cents) + " head" : money(p.bounty_cents)}</td>
      </tr>`).join("")
        : `<tr><td style="color:var(--muted)">No bounties yet</td></tr>`;
    const ahead = lvl ? t.levels.slice(lvl.level_no - 1, lvl.level_no + 6) : [];
    document.querySelector("#structure-ahead tbody").innerHTML = ahead.length
        ? ahead.map(l => `<tr class="${lvl && l.level_no === lvl.level_no ? "current" : ""}">
        <td>${l.is_break ? "☕ Break" : "L" + l.play_level_no + " · " + blindsText(l)}</td>
        <td class="amt">${durationText(l.duration_secs)}</td>
      </tr>`).join("")
        : `<tr><td style="color:var(--muted)">—</td></tr>`;
    document.querySelector("#players tbody").innerHTML = t.players.length
        ? t.players.map(p => `<tr class="${p.alive ? "" : "busted"}">
        <td>${p.finish_position ? ordinal(p.finish_position) + " · " : ""}${esc(p.name)} <small>${seatText(t, p)}</small>${p.bounties_won ? " 🎯×" + p.bounties_won : ""}</td>
        <td class="amt">${p.alive && p.chip_count ? chips(p.chip_count) : p.alive ? (t.options.progressive ? money(p.head_cents) : "") : (p.payout_cents ? money(p.payout_cents) : "")}</td>
      </tr>`).join("")
        : `<tr><td style="color:var(--muted)">No players yet</td></tr>`;
    const bubble = t.places_paid > 0 && t.players_remaining > t.places_paid
        ? (t.players_remaining - t.places_paid) + " from the money"
        : t.places_paid > 0 && t.players_remaining > 0 ? "In the money" : "—";
    const infoRows = [
        ["Players left", t.players_remaining + " of " + t.unique_players],
        ["Entries", t.total_entries + ((t.reentries + (t.surrenders || 0)) ? " (" + (t.reentries + (t.surrenders || 0)) + " re)" : "")],
        ["Places paid", t.places_paid || "—"],
        ["Bubble", bubble],
        ["Average stack", chips(t.average_stack)],
        ["Chips in play", chips(t.total_chips)],
        ["Prize pool", money(t.prize_pool_cents)],
        ...(t.bounty_cents > 0 ? [["Bounty pool", money(t.bounty_pool_cents)]] : []),
        ...(t.promo_cents > 0 ? [["Event promo", money(t.promo_pool_cents)]] : []),
        ...(t.house_fee_cents > 0 ? [["House fees", money(t.house_fee_pool_cents)]] : []),
        ...(t.event_credit_cents > 0 ? [[`Event credit ${t.status === "finished" ? "vested" : t.status === "cancelled" ? "void" : "pending"}`, money(t.event_credit_pool_cents)]] : []),
    ];
    document.getElementById("info-rows").innerHTML = infoRows.map(([k, v]) => `<div class="info-row"><span>${k}</span><b>${v}</b></div>`).join("");
    // Seat-lookup QR: only while seating is on, the clock option
    // allows it, and the event is still live/scheduled.
    const seatQr = document.getElementById("seat-qr");
    const showSeatQr = !!t.options.seats_per_table &&
        t.options.seat_qr_enabled !== false &&
        !["finished", "cancelled"].includes(t.status);
    seatQr.style.display = showSeatQr ? "" : "none";
    if (showSeatQr) {
        const img = document.getElementById("seat-qr-img");
        const src = qrSvgUrl("/seat/" + t.id, location.protocol);
        if (img.dataset.src !== src) {
            img.dataset.src = src;
            img.src = src;
        }
    }
    updatePanels(t);
    tickCountdown();
    announce(t);
}
// Hero: rotating side panel (payouts → bounty leaders → structure ahead
// → players → info) with clickable dots; manual pick holds longer.
// Broadcast: fixed rail — chip leaders over bounty leaders (or payouts
// when there are no bounties). Panels disabled = static payouts+players.
let panelIndex = 0, panelTimer = null, panelKey = "", panelHoldUntil = 0;
function panelList(t) {
    if (isBroadcast(t)) {
        return t.bounty_cents > 0 ? ["leaders", "bounties"] : ["leaders", "payouts"];
    }
    const list = ["payouts"];
    if (t.bounty_cents > 0)
        list.push("bounties");
    list.push("structure", "players", "info");
    return list;
}
function showPanel(t) {
    const rotating = !isBroadcast(t) && t.options.panels_enabled !== false && !reducedMotion;
    const list = panelList(t);
    const visible = isBroadcast(t) ? list
        : rotating ? [list[panelIndex % list.length]]
            : ["payouts", "players"];
    document.querySelectorAll("#side [data-panel]").forEach(section => {
        const show = visible.includes(section.dataset.panel);
        if (show && section.style.display === "none" && rotating) {
            section.classList.remove("fade");
            void section.offsetWidth;
            section.classList.add("fade");
        }
        section.style.display = show ? "" : "none";
    });
    const dots = document.getElementById("panel-dots");
    dots.style.display = rotating ? "" : "none";
    if (rotating) {
        dots.innerHTML = list.map((name, i) => `<button aria-label="Show ${name} panel" class="${i === panelIndex % list.length ? "on" : ""}"
        onclick="pickPanel(${i})"></button>`).join("");
    }
}
function pickPanel(i) {
    panelIndex = i;
    panelHoldUntil = Date.now() + 30000; // hold manual pick for 30s
    if (state)
        showPanel(state);
}
function updatePanels(t) {
    const rotating = !isBroadcast(t) && t.options.panels_enabled !== false && !reducedMotion;
    const interval = Math.min(120, Math.max(3, t.options.panel_interval_secs || 10));
    const key = rotating + ":" + interval + ":" + panelList(t).join(",");
    if (key !== panelKey) {
        panelKey = key;
        panelIndex = 0;
        if (panelTimer)
            clearInterval(panelTimer);
        panelTimer = rotating ? setInterval(() => {
            if (Date.now() < panelHoldUntil)
                return;
            panelIndex += 1;
            if (state)
                showPanel(state);
        }, interval * 1000) : null;
    }
    showPanel(t);
}
// Keep the display awake: a TV/tablet clock that sleeps mid-level is
// worse than useless. Wake Lock needs a secure context (HTTPS or
// localhost) and a visible page; where unsupported this is a no-op.
// The lock is released by the OS whenever the page is hidden, so
// re-acquire on return. On by default — there is no per-tournament
// setting for it, since a sleeping clock is never what the host wants.
let wakeLock = null, wakePending = false, wakeRetry;
async function keepAwake() {
    if (!navigator.wakeLock || document.visibilityState !== "visible" || wakePending || wakeLock)
        return;
    wakePending = true;
    try {
        wakeLock = await navigator.wakeLock.request("screen");
        wakeLock.addEventListener("release", () => {
            wakeLock = null;
            retryWakeLock();
        }, { once: true });
    }
    catch (_) {
        retryWakeLock();
    }
    finally {
        wakePending = false;
    }
}
function retryWakeLock() {
    if (document.visibilityState !== "visible")
        return;
    clearTimeout(wakeRetry);
    wakeRetry = setTimeout(keepAwake, 30000);
}
document.addEventListener("visibilitychange", keepAwake);
addEventListener("pageshow", keepAwake);
keepAwake();
// Per-display audio. A receiver may require a gesture before playback.
let audio, sound = false, previousSeconds;
let mediaTone = null;
// Some TV receivers support HTML media playback but leave the Web Audio
// context suspended. Use one reusable player with short mono PCM clips.
const toneClips = new Map();
function toneClip(hz, length) {
    const key = hz + "/" + length;
    if (toneClips.has(key))
        return toneClips.get(key);
    const rate = 16000, samples = Math.round(rate * length);
    const bytes = new Uint8Array(44 + samples), view = new DataView(bytes.buffer);
    function tag(offset, text) {
        for (let i = 0; i < text.length; i++)
            bytes[offset + i] = text.charCodeAt(i);
    }
    tag(0, "RIFF");
    tag(8, "WAVEfmt ");
    tag(36, "data");
    view.setUint32(4, samples + 36, true);
    view.setUint32(16, 16, true);
    view.setUint16(20, 1, true); // PCM
    view.setUint16(22, 1, true); // mono
    view.setUint32(24, rate, true);
    view.setUint32(28, rate, true);
    view.setUint16(32, 1, true);
    view.setUint16(34, 8, true);
    view.setUint32(40, samples, true);
    for (let i = 0; i < samples; i++) {
        bytes[44 + i] = Math.round(128 + 36 * Math.exp(-5 * i / samples) * Math.sin(2 * Math.PI * hz * i / rate));
    }
    const url = URL.createObjectURL(new Blob([bytes], { type: "audio/wav" }));
    toneClips.set(key, url);
    return url;
}
function tone(hz, length) {
    if (!sound)
        return;
    if (mediaTone) {
        const player = mediaTone;
        player.src = toneClip(hz, length);
        player.play().catch(e => {
            if (mediaTone !== player || e.name === "AbortError")
                return;
            sound = false;
            mediaTone = null;
            soundButtons().forEach(b => b.textContent = "Enable sound");
        });
        return;
    }
    if (!audio)
        return;
    const oscillator = audio.createOscillator(), gain = audio.createGain();
    oscillator.frequency.value = hz;
    oscillator.connect(gain).connect(audio.destination);
    gain.gain.setValueAtTime(0.18, audio.currentTime);
    gain.gain.exponentialRampToValueAtTime(0.001, audio.currentTime + length);
    oscillator.start();
    oscillator.stop(audio.currentTime + length);
}
// Per-event sound modes (Admin → Sounds for custom clips, assigned
// per profile / tournament). Files used by custom modes are
// preloaded when the clock state arrives so playback has no network
// delay at the trigger moment. If a custom file fails to
// load/decode, the tone plays instead.
const customAudio = new Map(); // sound id -> preloaded element
const playingCustom = new Map(); // event -> element now playing
function preloadCustomSounds() {
    for (const [event, id] of Object.entries(state?.options?.sounds || {})) {
        if (id && soundModeUsesCustom(eventSoundMode(state?.options, event)) &&
            !customAudio.has(id)) {
            const el = new Audio("/api/sounds/" + id);
            el.preload = "auto";
            el.load();
            customAudio.set(id, el);
        }
    }
}
function playCustom(event, id, fallbackTone) {
    const prev = playingCustom.get(event);
    if (prev) {
        prev.pause();
        prev.currentTime = 0;
    }
    let base = customAudio.get(id);
    if (!base) {
        base = new Audio("/api/sounds/" + id);
        customAudio.set(id, base);
    }
    // Clone so two events sharing one sound don't cut each other off;
    // the same event restarting (final countdown) stops its previous.
    const player = base.cloneNode();
    playingCustom.set(event, player);
    let fellBack = false;
    const fallback = () => {
        if (!fellBack) {
            fellBack = true;
            if (fallbackTone)
                tone(fallbackTone[0], fallbackTone[1]);
        }
    };
    player.addEventListener("error", fallback);
    player.play().catch(fallback);
}
const DEFAULT_EVENT_SPEECH = {
    level_change: "Level change.",
    break_start: "Break.",
    break_end: "Play resumes.",
    warning_60: "One minute left in this level.",
    warning_10: "Ten seconds left in this level.",
    registration_closing: "Registration is now closed.",
    bubble: "On the bubble.",
    in_the_money: "In the money.",
    heads_up: "Heads up.",
    hand_for_hand: "Hand for hand. The clock is paused.",
    winner: "Tournament complete.",
};
// One trigger point for tones, custom sounds and speech. The
// tournament's per-event mode chooses the channels; Sound and Voice
// remain separate per-screen master gates (tone/custom need Sound
// on, speech needs Voice on). Passing speech: "" suppresses the
// default announcement (used by the Sound-button preview).
function fireEvent(event, { toneSpec = null, speech = null, defaultSpeech = null, toneAllowed = true } = {}) {
    const text = speech ?? defaultSpeech ?? DEFAULT_EVENT_SPEECH[event] ?? "";
    const plan = eventSoundPlan(state?.options, event, {
        soundOn: sound,
        voiceOn: voice,
        hasTone: !!toneSpec,
        hasSpeech: !!speech,
        speechSuppressed: speech === "",
        toneAllowed,
    });
    const fallbackTone = toneSpec || [660, .3];
    if (plan.custom)
        playCustom(event, plan.customId, fallbackTone);
    else if (plan.tone)
        tone(fallbackTone[0], fallbackTone[1]);
    if (plan.voice)
        speak(text);
}
function soundButtons() {
    return [document.getElementById("sound"), document.getElementById("bug-sound")];
}
function voiceButtons() {
    return [document.getElementById("voice"), document.getElementById("bug-voice")];
}
function toggleSound() {
    if (!sound)
        return enableSound(true);
    ++soundAttempt;
    sound = false;
    mediaTone?.pause();
    mediaTone = null;
    soundButtons().forEach(b => b.textContent = "Sound off");
    for (const player of playingCustom.values())
        player.pause();
    playingCustom.clear();
}
let soundAttempt = 0;
async function enableSound(preview) {
    const attempt = ++soundAttempt;
    soundButtons().forEach(b => b.textContent = "Enable sound");
    // A short confirmation chime also checks that a receiver actually
    // accepts media playback. Fall back to Web Audio on unsupported TVs.
    if (!preview && typeof Audio === "function") {
        const player = new Audio();
        try {
            player.src = toneClip(660, .3);
            await player.play();
            if (attempt !== soundAttempt) {
                player.pause();
                return;
            }
            mediaTone = player;
        }
        catch (_) {
            if (attempt !== soundAttempt)
                return;
        }
    }
    if (!mediaTone) {
        try {
            const Context = window.AudioContext || window.webkitAudioContext;
            audio ??= new Context();
            // resume() can stay pending indefinitely until a user gesture.
            await audio.resume();
            if (attempt !== soundAttempt || audio.state !== "running")
                return;
        }
        catch (e) {
            if (attempt === soundAttempt)
                soundButtons().forEach(b => {
                    b.textContent = e instanceof Error && e.name === "NotAllowedError" ? "Enable sound" : "Audio unavailable";
                });
            return;
        }
    }
    sound = true;
    soundButtons().forEach(b => b.textContent = "Sound on");
    preloadCustomSounds();
    if (preview)
        fireEvent("level_change", { toneSpec: [660, .3], speech: "" });
    else if (!mediaTone)
        tone(660, .3);
}
// Speech synthesis is independent of tones and custom clips.
let voice = false, voiceError = false, eventPrev = null;
function voiceFailed(error) {
    if (!voice || ["canceled", "interrupted"].includes(error))
        return;
    voice = false;
    voiceError = true;
    voiceButtons().forEach(b => {
        b.textContent = error === "not-allowed" || error === "NotAllowedError"
            ? "Enable voice" : "Voice unavailable";
    });
}
function speak(text) {
    if (!voice)
        return;
    try {
        const utterance = new SpeechSynthesisUtterance(text);
        utterance.rate = state?.options?.voice_rate || 1;
        const voices = speechSynthesis.getVoices();
        const preferred = voices.find(v => v.lang && v.lang.startsWith("en") && v.default)
            || voices.find(v => v.lang && v.lang.startsWith("en"));
        if (preferred)
            utterance.voice = preferred;
        utterance.onerror = e => voiceFailed(e.error);
        speechSynthesis.speak(utterance);
    }
    catch (e) {
        voiceFailed(e instanceof Error ? e.name : "Error");
    }
}
function levelSpeech(lvl) {
    if (!lvl)
        return "";
    if (lvl.is_break) {
        return "Break. " + Math.round(lvl.duration_secs / 60) + " minutes.";
    }
    let text = "Level " + lvl.play_level_no + ". Blinds " +
        lvl.small_blind + ", " + lvl.big_blind + ".";
    if (lvl.ante > 0)
        text += " Ante " + lvl.ante + ".";
    return text;
}
function toggleVoice() {
    if (!window.speechSynthesis || typeof SpeechSynthesisUtterance !== "function") {
        voiceError = true;
        voiceButtons().forEach(b => b.textContent = "Voice unavailable");
        return;
    }
    voiceError = false;
    voice = !voice;
    voiceButtons().forEach(b => {
        b.textContent = voice ? "Voice on" : "Voice off";
        b.classList.remove("wanted");
    });
    if (voice) {
        speak("Voice announcements on. " + (state ? levelSpeech(state.current_level) : ""));
    }
    else {
        speechSynthesis.cancel();
    }
}
// Transition detection for tones, custom sounds and speech. Runs
// regardless of the per-screen Sound/Voice opt-ins (fireEvent and
// speak gate playback), with the first state as a silent baseline
// so loading a clock mid-tournament replays nothing.
function announce(t) {
    if (!voice && !voiceError && t.options.voice_announcements) {
        voiceButtons().forEach(b => {
            b.textContent = "Voice off — tap to enable";
            b.classList.add("wanted");
        });
    }
    preloadCustomSounds();
    const snap = {
        status: t.status,
        level_no: t.current_level?.level_no,
        is_break: !!t.current_level?.is_break,
        hand_for_hand: t.hand_for_hand,
        reentry_open: t.reentry_open,
        registration_open: t.registration_open,
        players: t.players_remaining,
        places_paid: t.places_paid,
    };
    const prev = eventPrev;
    eventPrev = snap;
    if (!prev)
        return;
    const live = ["running", "paused"].includes(t.status);
    // The old row-change tone only sounded while running; a level
    // advanced while paused speaks (if Voice is on) but stays silent.
    const levelTone = t.status === "running" ? [880, 1.2] : null;
    if (prev.status === "scheduled" && t.status === "running") {
        fireEvent(snap.is_break ? "break_start" : "level_change", {
            toneSpec: levelTone,
            toneAllowed: t.status === "running",
            speech: "Shuffle up and deal. " + levelSpeech(t.current_level),
        });
    }
    else if (live && snap.level_no !== prev.level_no) {
        fireEvent(snap.is_break ? "break_start" : prev.is_break ? "break_end" : "level_change", { toneSpec: levelTone, toneAllowed: t.status === "running",
            speech: levelSpeech(t.current_level) });
    }
    if (!prev.hand_for_hand && t.hand_for_hand) {
        fireEvent("hand_for_hand", { speech: "Hand for hand. The clock is paused." });
    }
    else if (prev.hand_for_hand && !t.hand_for_hand && live) {
        // The end of hand-for-hand is a voice-only follow-up to the
        // start event: it speaks only when that event's mode includes
        // voice (and this screen has Voice on, via speak()).
        if (soundModeUsesVoice(eventSoundMode(t.options, "hand_for_hand"))) {
            speak("Hand for hand is over. " + levelSpeech(t.current_level));
        }
    }
    if (live && ((prev.reentry_open && !t.reentry_open) ||
        (prev.registration_open && !t.registration_open))) {
        const closed = [];
        if (prev.registration_open && !t.registration_open)
            closed.push("Registration is now closed.");
        if (prev.reentry_open && !t.reentry_open)
            closed.push("Re-entries are now closed.");
        fireEvent("registration_closing", { speech: closed.join(" ") });
    }
    if (live && snap.players < prev.players && snap.places_paid > 0) {
        if (snap.players === 2) {
            fireEvent("heads_up", {
                speech: "Heads up." + (snap.places_paid >= 2 ? " In the money." : ""),
            });
        }
        else if (snap.players === snap.places_paid + 1) {
            fireEvent("bubble", {
                speech: "On the bubble. " + snap.players + " players remain, " +
                    snap.places_paid + " places paid.",
            });
        }
        else if (snap.players === snap.places_paid) {
            fireEvent("in_the_money", {
                speech: "In the money. " + snap.players + " players remain.",
            });
        }
    }
    if (prev.status !== "finished" && t.status === "finished") {
        const winner = t.players.find(p => p.finish_position === 1);
        fireEvent("winner", {
            speech: "Tournament complete." + (winner ? " Winner: " + winner.name + "." : ""),
        });
    }
}
function clockCues(seconds) {
    if (state.status === "running" && previousSeconds !== undefined &&
        seconds < previousSeconds) {
        if (seconds === 60) {
            fireEvent("warning_60", { toneSpec: [440, .25] });
        }
        else if ([10, 5, 4, 3, 2, 1].includes(seconds)) {
            fireEvent("warning_10", {
                toneSpec: [440, .25],
                defaultSpeech: seconds === 10 ? "Ten seconds left in this level." : String(seconds),
            });
        }
    }
    previousSeconds = seconds;
}
// Urgency semantics, shared by pill/banner/timer/progress:
// red = final minute or hand-for-hand, amber = bubble, blue = break.
function urgency(t, remaining) {
    if (t.hand_for_hand)
        return "handforhand";
    if (t.current_level?.is_break && ["running", "paused"].includes(t.status))
        return "break";
    if (t.status === "running" && remaining <= 60 && remaining > 0)
        return "final-minute";
    if (onBubble(t))
        return "bubble";
    return t.status;
}
function tickCountdown() {
    if (!state)
        return;
    const t = state;
    const serverNowMs = Date.now() + serverSkewMs;
    showCurrentTime(t.options, serverNowMs);
    const remaining = remainingNow(t);
    clockCues(Math.ceil(remaining));
    document.getElementById("milestones").textContent = milestones(t, remaining);
    const mood = urgency(t, remaining);
    const el = document.getElementById("countdown");
    el.textContent = mmss(Math.ceil(remaining));
    el.className = "countdown" +
        (mood === "final-minute" || mood === "handforhand" ? " critical"
            : mood === "break" ? " on-break"
                : t.status === "running" && remaining <= 120 ? " low" : "");
    // Level progress: bar in hero, one segment per minute in broadcast.
    const duration = t.current_level?.duration_secs || 0;
    const elapsed = duration > 0 ? Math.min(1, Math.max(0, 1 - remaining / duration)) : 0;
    const moodClass = mood === "final-minute" || mood === "handforhand" ? " critical"
        : mood === "break" ? " on-break"
            : mood === "bubble" || (t.status === "running" && remaining <= 120) ? " warn" : "";
    document.getElementById("progress").className = "progress" + moodClass;
    document.getElementById("progress-fill").style.width = (elapsed * 100).toFixed(1) + "%";
    const segments = document.getElementById("segments");
    const segCount = Math.max(1, Math.ceil(duration / 60));
    if (segments.childElementCount !== segCount) {
        segments.innerHTML = "<i></i>".repeat(segCount);
    }
    segments.className = "segments" + moodClass;
    const doneSegs = Math.floor(elapsed * segCount);
    [...segments.children].forEach((seg, i) => seg.classList.toggle("done", i < doneSegs));
    // Status pill (hero).
    const statusEl = document.getElementById("status");
    statusEl.textContent =
        mood === "handforhand" ? "Hand for hand · hand " + (t.h4h_hands + 1)
            : mood === "final-minute" ? "Final minute"
                : mood === "break" ? "On break"
                    : mood === "bubble" ? "On the bubble"
                        : t.status;
    statusEl.className = "status " + mood;
    // Full-width banner (broadcast; hero keeps the pill only).
    const banner = document.getElementById("banner");
    let bannerText = "", bannerClass = "";
    if (isBroadcast(t)) {
        if (mood === "handforhand") {
            bannerText = "🤚 Hand for hand — clock paused · hand " + (t.h4h_hands + 1);
            bannerClass = "danger";
        }
        else if (mood === "break") {
            bannerText = t.status === "running" ? "☕ Break — back at " + clockTime(t.options, serverNowMs + remaining * 1000) : "☕ Break (paused)";
            bannerClass = "info";
        }
        else if (mood === "bubble") {
            bannerText = `On the bubble — ${t.players_remaining} left · ${t.places_paid} paid`;
            bannerClass = "warn";
        }
        else if (mood === "final-minute") {
            bannerText = "Final minute of level " + (t.current_level?.play_level_no ?? "");
            bannerClass = "danger";
        }
    }
    banner.textContent = bannerText;
    banner.className = "banner" + (bannerText ? " show " + bannerClass : "");
}
setInterval(tickCountdown, 200);
// Kiosk niceties: hide the cursor when idle, F for fullscreen, and ask
// the display not to sleep while the clock is up.
let idleTimer = null;
addEventListener("mousemove", () => {
    document.body.classList.remove("idle");
    clearTimeout(idleTimer);
    idleTimer = setTimeout(() => document.body.classList.add("idle"), 3000);
});
addEventListener("keydown", (ev) => {
    if (ev.key === "f" || ev.key === "F") {
        if (document.fullscreenElement)
            document.exitFullscreen();
        else
            document.documentElement.requestFullscreen?.();
    }
});
let ws = null;
let reconnectMs = 1000;
function connect() {
    const proto = location.protocol === "https:" ? "wss:" : "ws:";
    ws = new WebSocket(proto + "//" + location.host + "/ws/tournaments/" + id);
    const conn = document.getElementById("conn");
    ws.onopen = () => { window.__rev = -1; conn.textContent = ""; conn.className = "conn"; reconnectMs = 1000; };
    ws.onmessage = (ev) => {
        try {
            const data = JSON.parse(ev.data);
            if (data.error) {
                document.getElementById("tname").textContent = data.error;
                return;
            }
            // Drop frames at or below the last revision seen: the
            // initial snapshot is stamped with the current revision,
            // so a broadcast queued before it must not regress us.
            if (data.revision != null && data.revision <= (window.__rev ?? -1))
                return;
            if (data.revision != null)
                window.__rev = data.revision;
            if (data.branding_updated_at !== undefined &&
                window.__branding !== undefined &&
                data.branding_updated_at !== window.__branding) {
                for (const img of document.querySelectorAll("#logo, .bug-brand img")) {
                    img.src = "/api/branding/logo?v=" + data.branding_updated_at;
                    img.style.display = "";
                }
            }
            window.__branding = data.branding_updated_at;
            state = data;
            receivedAt = Date.now();
            serverSkewMs = data.server_now * 1000 - receivedAt;
            render();
        }
        catch (_) { /* ignore */ }
    };
    ws.onclose = () => {
        conn.textContent = "reconnecting…";
        conn.className = "conn bad";
        setTimeout(connect, reconnectMs);
        reconnectMs = Math.min(reconnectMs * 2, 10000);
    };
    ws.onerror = () => { try {
        ws.close();
    }
    catch (_) { } };
}
connect();
// Run once per navigation, never on a WebSocket reconnect or redraw.
const requestedAudio = new URLSearchParams(location.search);
if (requestedAudio.get("sound") === "1")
    enableSound(false);
if (requestedAudio.get("voice") === "1")
    toggleVoice();
