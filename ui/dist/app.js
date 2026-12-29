// Generated from ui/app.ts by npm run build.
// Shared helpers for poker-clock pages.
"use strict";
// Favicon follows the uploaded club logo (server falls back to a spade
// tile when none is set).
(function () {
    const link = document.createElement("link");
    link.rel = "icon";
    link.href = "/favicon.ico";
    document.head.appendChild(link);
})();
// Logo <img> with designed fallback: hides itself and reveals the
// sibling .logo-fallback tile when no logo is uploaded.
function logoImg(cls) {
    return `<img class="${cls || "brand-logo"}" src="/api/branding/logo" alt=""
    onload="this.nextElementSibling && (this.nextElementSibling.style.display='none')"
    onerror="this.remove()">`;
}
function esc(s) {
    return String(s ?? "").replace(/[&<>"']/g, (c) => ({
        "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;",
    }[c]));
}
function money(cents) {
    const neg = cents < 0;
    const abs = Math.abs(cents);
    const dollars = Math.floor(abs / 100);
    const rem = abs % 100;
    const base = "$" + dollars.toLocaleString("en-CA");
    const out = rem === 0 ? base : base + "." + String(rem).padStart(2, "0");
    return neg ? "-" + out : out;
}
function chips(n) {
    return Number(n || 0).toLocaleString("en-CA");
}
function mmss(totalSeconds) {
    totalSeconds = Math.max(0, Math.floor(totalSeconds));
    const m = Math.floor(totalSeconds / 60);
    const s = totalSeconds % 60;
    return m + ":" + String(s).padStart(2, "0");
}
function hms(seconds) {
    const whole = Math.max(0, Math.ceil(seconds));
    return Math.floor(whole / 3600) + ":" + mmss(whole % 3600).padStart(5, "0");
}
function blindsText(level) {
    if (!level)
        return "—";
    if (level.is_break)
        return "Break";
    let t = chips(level.small_blind) + " / " + chips(level.big_blind);
    if (level.ante > 0)
        t += "  ·  ante " + chips(level.ante);
    return t;
}
async function api(path, options = {}) {
    const res = await fetch(path, {
        headers: { "Content-Type": "application/json" },
        ...options,
    });
    let data = null;
    try {
        data = await res.json();
    }
    catch (_) { /* empty body */ }
    if (!res.ok) {
        const msg = (data && data.error) || ("HTTP " + res.status);
        throw new Error(msg);
    }
    return data;
}
// Keep one operation ID across confirmation and an uncertain network
// outcome. A successful response ends the operation, allowing a repeat.
const pendingMoney = new Set();
const moneyRetries = new Map();
async function submitMoney(path, fields, current, method = "POST", button) {
    if (!current() || pendingMoney.has(path))
        return;
    pendingMoney.add(path);
    if (button)
        button.disabled = true;
    const key = JSON.stringify([method, path, fields]);
    try {
        let operation_id = moneyRetries.get(key);
        if (method === "POST" && !operation_id) {
            operation_id = Array.from(crypto.getRandomValues(new Uint8Array(16)), n => n.toString(16).padStart(2, "0")).join("");
            moneyRetries.set(key, operation_id);
        }
        for (const confirmed of [false, true]) {
            const response = await fetch(path, {
                method, headers: { "Content-Type": "application/json" },
                body: JSON.stringify({ ...fields, operation_id, confirm: confirmed }),
            });
            const result = await response.json();
            if (response.ok) {
                moneyRetries.delete(key);
                return current() ? result : undefined;
            }
            if (response.status < 500)
                moneyRetries.delete(key);
            if (!current())
                return;
            if (!confirmed && response.status === 409 && result.requires_confirmation) {
                if (!confirm(result.warnings.join("\n") + "\n\nRecord anyway?"))
                    return;
                if (operation_id)
                    moneyRetries.set(key, operation_id);
                continue;
            }
            throw new Error(result.error || "HTTP " + response.status);
        }
    }
    finally {
        pendingMoney.delete(path);
        if (button)
            button.disabled = false;
    }
}
function post(path, body) {
    return api(path, { method: "POST", body: JSON.stringify(body || {}) });
}
function put(path, body) {
    return api(path, { method: "PUT", body: JSON.stringify(body || {}) });
}
function del(path) {
    return api(path, { method: "DELETE" });
}
// Dollars (form input) <-> cents (API).
function dollarsToCents(value) {
    const text = String(value).trim();
    if (!text)
        return 0;
    const parts = /^([+-]?)(\d+)(?:\.(\d{1,2}))?$/.exec(text);
    if (!parts)
        throw new Error("Enter a plain amount such as 1000.00, without commas or currency symbols.");
    const cents = Number(parts[2] + (parts[3] || "").padEnd(2, "0"));
    if (!Number.isSafeInteger(cents))
        throw new Error("Amount is too large.");
    return parts[1] === "-" ? -cents : cents;
}
function centsToDollars(c) {
    return (c / 100).toString();
}
function lastDraw(t) {
    const draw = t.mystery?.last;
    if (!draw)
        return "";
    const winner = t.players.find(p => p.player_id === draw.player_id);
    return (winner?.name || "Player") + " drew " + money(draw.amount_cents);
}
// A date input holds a local calendar day. Converting to UTC first can
// shift an evening tournament to tomorrow or a morning one to yesterday.
function localDate(date = new Date()) {
    const two = (n) => String(n).padStart(2, "0");
    return [date.getFullYear(), two(date.getMonth() + 1), two(date.getDate())].join("-");
}
function tournamentDate(t) {
    const scheduled = t.scheduled_at;
    if (t.finished_at == null)
        return scheduled ? "Scheduled " + esc(scheduled) : "—";
    const finished = localDate(new Date(t.finished_at * 1000));
    return "Finished " + finished + (scheduled && scheduled !== finished
        ? '<br><small class="muted">Scheduled ' + esc(scheduled) + '</small>' : "");
}
function pathId() {
    const parts = location.pathname.split("/").filter(Boolean);
    return parts[parts.length - 1];
}
// Feature modules (server switches, like /api/tls): fetched once,
// cached on window. A disabled module's nav links and admin cards
// are hidden; the server also 404s its routes. Defaults are
// everything on except credit, which is what the first render
// assumes until the switch is known — and what a failed fetch
// falls back to, so a transient error never hides every module
// surface on an enabled deployment. A failed fetch is not
// cached: the next caller retries.
const FEATURE_DEFAULTS = {
    tournaments: true, cash: true, credit: false,
    seasons: true, casting: true, mixed: true,
};
function loadFeatures() {
    if (!window.__featuresPromise) {
        window.__featuresPromise = api("/api/features")
            .then(d => { window.__features = d; return d; })
            .catch(() => {
            window.__featuresPromise = null;
            window.__features = { ...FEATURE_DEFAULTS };
            return window.__features;
        });
    }
    return window.__featuresPromise;
}
const NAV_ICONS = {
    dashboard: '<rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="3" width="7" height="7" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/><rect x="14" y="14" width="7" height="7" rx="1.5"/>',
    night: '<rect x="3" y="4" width="18" height="17" rx="2"/><path d="M8 2v4M16 2v4M3 10h18"/>',
    tournaments: '<circle cx="12" cy="13" r="8"/><path d="M12 9v4l2.5 1.5M9 2h6"/>',
    cash: '<rect x="2" y="6" width="20" height="12" rx="2"/><circle cx="12" cy="12" r="3"/><path d="M6 12h.01M18 12h.01"/>',
    promotions: '<polygon points="12 2 15.1 8.3 22 9.3 17 14.1 18.2 21 12 17.7 5.8 21 7 14.1 2 9.3 8.9 8.3 12 2"/>',
    drawer: '<path d="M4 13V6a2 2 0 0 1 2-2h12a2 2 0 0 1 2 2v7"/><path d="M2 13h6l2 3h4l2-3h6v5a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2z"/>',
    players: '<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87M16 3.13a4 4 0 0 1 0 7.75"/>',
    seasons: '<path d="M3 20h18M6 16v-5M12 16V8M18 16V4"/>',
    event_credit: '<path d="M3 9a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v2a2 2 0 0 0 0 4v2a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-2a2 2 0 0 0 0-4z"/><path d="M13 7v10"/>',
    credit: '<path d="M4 19.5A2.5 2.5 0 0 1 6.5 17H20"/><path d="M6.5 2H20v20H6.5A2.5 2.5 0 0 1 4 19.5v-15A2.5 2.5 0 0 1 6.5 2z"/>',
    profiles: '<line x1="4" y1="6" x2="20" y2="6"/><circle cx="9" cy="6" r="2"/><line x1="4" y1="12" x2="20" y2="12"/><circle cx="15" cy="12" r="2"/><line x1="4" y1="18" x2="20" y2="18"/><circle cx="10" cy="18" r="2"/>',
    sounds: '<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><path d="M15.5 8.5a5 5 0 0 1 0 7M19 5a9.5 9.5 0 0 1 0 14"/>',
    data: '<ellipse cx="12" cy="5" rx="8" ry="3"/><path d="M4 5v6c0 1.7 3.6 3 8 3s8-1.3 8-3V5M4 11v6c0 1.7 3.6 3 8 3s8-1.3 8-3v-6"/>',
    admin: '<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9c.26.6.85 1 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/>',
    tv: '<rect x="2" y="4" width="20" height="14" rx="2"/><path d="M8 21h8M12 18v3"/>',
    help: '<circle cx="12" cy="12" r="9"/><path d="M9.1 9a3 3 0 0 1 5.8 1c0 2-3 2.5-3 4M12 17.5h.01"/>',
};
const NAV_SECTIONS = [
    {
        label: "",
        items: [
            { href: "/", label: "Dashboard", icon: "dashboard", module: null },
            { href: "/admin/nights", label: "Game night", icon: "night", module: null },
        ],
    },
    {
        label: "Games",
        items: [
            { href: "/admin/tournaments", label: "Tournaments", icon: "tournaments", module: "tournaments" },
            { href: "/admin/cash", label: "Cash", icon: "cash", module: "cash" },
            { href: "/admin/promotions", label: "Promotions", icon: "promotions", module: null },
            { href: "/admin/cash/drawer", label: "Drawer", icon: "drawer", module: "cash" },
        ],
    },
    {
        label: "Club",
        items: [
            { href: "/admin/players", label: "Players", icon: "players", module: null },
            { href: "/admin/seasons", label: "Seasons", icon: "seasons", module: "seasons" },
            { href: "/admin/event-credit", label: "Event credit", icon: "event_credit", module: "tournaments" },
            { href: "/admin/credit", label: "Credit", icon: "credit", module: "credit" },
        ],
    },
    {
        label: "Setup",
        items: [
            { href: "/admin/profiles", label: "Profiles", icon: "profiles", module: "tournaments" },
            { href: "/admin/sounds", label: "Sounds", icon: "sounds", module: "tournaments" },
            { href: "/admin/data", label: "Data", icon: "data", module: null },
            { href: "/admin", label: "Admin", icon: "admin", module: null },
        ],
    },
];
const NAV_FOOTER = [
    { href: "/tv", label: "TV picker", icon: "tv", module: "tournaments", external: true },
    { href: "/help", label: "Help", icon: "help", module: null },
];
function navIcon(name) {
    return `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${NAV_ICONS[name] || ""}</svg>`;
}
function toggleNav(open) {
    const next = typeof open === "boolean" ? open : !document.body.classList.contains("nav-open");
    document.body.classList.toggle("nav-open", next);
    const btn = document.querySelector(".app-menu-btn");
    if (btn)
        btn.setAttribute("aria-expanded", next ? "true" : "false");
}
function applyNavFeatures(d) {
    const root = document.getElementById("app-sidebar");
    if (!root)
        return;
    for (const el of root.querySelectorAll("[data-module]")) {
        const mod = el.dataset.module;
        el.hidden = !d[mod];
    }
    for (const group of root.querySelectorAll(".sb-group")) {
        group.hidden = !group.querySelector(".sb-link:not([hidden])");
    }
}
window.addEventListener("keydown", e => {
    if (e.key === "Escape" && document.body?.classList?.contains("nav-open")) {
        toggleNav(false);
    }
});
function nav(active) {
    const features = window.__features;
    const visible = (module) => !module || (features ? !!features[module] : module !== "credit");
    if (!features) {
        loadFeatures().then(applyNavFeatures);
    }
    const renderLink = (item) => {
        const isActive = item.label === active;
        const modAttr = item.module ? ` data-module="${item.module}"` : "";
        const hiddenAttr = visible(item.module) ? "" : " hidden";
        const extAttrs = item.external ? ' target="_blank" rel="noopener"' : "";
        const activeAttrs = isActive ? ' aria-current="page"' : "";
        const cls = isActive ? "sb-link active" : "sb-link";
        const ext = item.external ? '<span class="sb-ext" aria-hidden="true">↗</span>' : "";
        return `<a class="${cls}" href="${item.href}"${modAttr}${hiddenAttr}${extAttrs}${activeAttrs} onclick="toggleNav(false)">${navIcon(item.icon)}<span>${item.label}</span>${ext}</a>`;
    };
    const sections = NAV_SECTIONS.map(sec => {
        const hasVisible = sec.items.some(i => visible(i.module));
        const heading = sec.label ? `<div class="sb-label">${sec.label}</div>` : "";
        return `<div class="sb-group"${hasVisible ? "" : " hidden"}>${heading}${sec.items.map(renderLink).join("")}</div>`;
    }).join("");
    const footer = NAV_FOOTER.map(renderLink).join("");
    const pageBadge = active ? `<span class="app-page">${esc(active)}</span>` : "";
    return `<div class="app-topbar">
    <button type="button" class="app-menu-btn" aria-label="Open navigation" aria-controls="app-sidebar" aria-expanded="false" onclick="toggleNav()">
      <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M4 7h16M4 12h16M4 17h16"/></svg>
    </button>
    <a class="sb-brand" href="/">${logoImg()}<span class="logo-fallback" aria-hidden="true">♠</span><span>Poker Clock</span></a>
    ${pageBadge}
  </div>
  <div class="app-backdrop" onclick="toggleNav(false)" aria-hidden="true"></div>
  <aside id="app-sidebar" class="app-sidebar" aria-label="Primary navigation">
    <div class="sb-head">
      <a class="sb-brand" href="/" onclick="toggleNav(false)">
        ${logoImg()}<span class="logo-fallback" aria-hidden="true">♠</span>
        <span class="sb-titles">
          <span class="sb-title">Poker Clock</span>
          <span class="sb-sub">Home game manager</span>
        </span>
      </a>
      <button type="button" class="sb-close" aria-label="Close navigation" onclick="toggleNav(false)">×</button>
    </div>
    <nav class="sb-nav">${sections}</nav>
    <div class="sb-foot">${footer}</div>
  </aside>`;
}
function errorMessage(error) {
    return error instanceof Error ? error.message : String(error);
}
function showError(el, err) {
    if (el)
        el.textContent = errorMessage(err);
}
function registrationText(t) {
    if (!t.registration_open)
        return "Registration closed";
    if (t.registration_until_level === -1)
        return "Registration closes at start";
    if (t.registration_until_level === 0)
        return "Registration open";
    return "Registration open through level " + t.registration_until_level;
}
function durationText(seconds) {
    return seconds % 60 ? mmss(seconds) : (seconds / 60) + " min";
}
// Cash-session durations: h:mm:ss elapsed/seated time, floored
// (a timer counts whole seconds it has actually run), hours
// with one decimal for history stats, and the hourly rate
// (null/undefined = no seated time recorded, shown as a dash
// rather than a made-up rate).
function cashDurationText(seconds) {
    const whole = Math.max(0, Math.floor(seconds || 0));
    return Math.floor(whole / 3600) + ":" + mmss(whole % 3600).padStart(5, "0");
}
function hoursText(seconds) {
    return ((seconds || 0) / 3600).toFixed(1) + " h";
}
function hourlyText(cents) {
    return cents == null ? "—" : money(cents) + "/h";
}
// Per-event clock sound modes. `sound_modes` is the current schema;
// the legacy fallback keeps an older state payload audible the same
// way (assigned custom + optional voice, otherwise tone + voice).
const EVENT_SOUND_MODES = [
    "off", "tone", "voice", "tone_voice", "custom", "custom_voice",
];
function eventSoundMode(options, event) {
    const mode = options?.sound_modes?.[event];
    if (EVENT_SOUND_MODES.includes(mode))
        return mode;
    if (options?.sounds?.[event]) {
        // Warnings never had a spoken announcement to speak alongside.
        if (("sound_voice_mode" in options && options.sound_voice_mode === "sound_only") ||
            event === "warning_60" || event === "warning_10")
            return "custom";
        return "custom_voice";
    }
    return "tone_voice";
}
function soundModeUsesTone(mode) {
    return mode === "tone" || mode === "tone_voice";
}
function soundModeUsesCustom(mode) {
    return mode === "custom" || mode === "custom_voice";
}
function soundModeUsesVoice(mode) {
    return mode === "voice" || mode === "tone_voice" || mode === "custom_voice";
}
// Resolve what one event should do on one screen. The mode chooses
// the channels; the screen's Sound/Voice opt-ins are master gates.
// `hasTone`/`hasSpeech` say what this trigger historically
// produced (tones for level changes/warnings, speech for the
// announcement events): tone_voice preserves that exactly, while
// explicit tone-only still beeps for speech-only events and
// voice/custom+voice speak a default announcement for warnings.
// A custom mode with a missing assignment falls back to tone.
function eventSoundPlan(options, event, gates = {}) {
    const mode = eventSoundMode(options, event);
    const customId = options?.sounds?.[event] ?? null;
    const soundOn = !!gates.soundOn;
    const voiceOn = !!gates.voiceOn;
    const custom = soundOn && soundModeUsesCustom(mode) && !!customId;
    const tone = soundOn && gates.toneAllowed !== false && (mode === "tone" ||
        (mode === "tone_voice" && !!gates.hasTone) ||
        (soundModeUsesCustom(mode) && !customId));
    const voice = voiceOn && soundModeUsesVoice(mode) && !gates.speechSuppressed &&
        (!!gates.hasSpeech || mode === "voice" || mode === "custom_voice");
    return { mode, customId, tone, custom, voice };
}
function seatText(t, player) {
    const size = t.options.seats_per_table;
    if (!player.alive || !player.seat || !size)
        return "";
    return "T" + (Math.floor((player.seat - 1) / size) + 1) + " · S" + ((player.seat - 1) % size + 1);
}
// Seat-lookup page (/seat/{id}): match a typed fragment against an
// entered player's name or nickname, case-insensitively. An empty
// query matches everyone (the page lists the whole field).
function seatMatches(player, query) {
    return searchMatches(playerLabel(player), query || "");
}
// One-line seat answer for the lookup page. `player` is a row from
// GET /api/tournaments/{id}/seats (table/seat already split, null
// when there is no seat to show).
function seatLookupText(player, seatsPerTable) {
    if (!player.alive) {
        return player.finish_position
            ? "Out · finished " + player.finish_position
            : "Out";
    }
    if (player.table && player.seat) {
        return "Table " + player.table + " · Seat " + player.seat;
    }
    return seatsPerTable
        ? "Entered · seat not drawn yet — see the host"
        : "Entered · seating is off for this tournament";
}
// Visual table view for the lookup page: group the seated players
// into tables of `seatsPerTable`, every seat present (player null
// when open). Empty when seating is off or nobody is seated yet.
// Tables run 1..highest occupied table so a broken table in the
// middle still shows, empty, rather than renumbering the rest.
function seatTableRoster(players, seatsPerTable) {
    if (!seatsPerTable)
        return [];
    const seated = players.filter(p => p.alive && p.table && p.seat);
    if (!seated.length)
        return [];
    const last = Math.max(...seated.map(p => p.table));
    const tables = [];
    for (let table = 1; table <= last; table++) {
        const seats = [];
        for (let seat = 1; seat <= seatsPerTable; seat++) {
            seats.push({
                seat,
                player: seated.find(p => p.table === table && p.seat === seat) || null,
            });
        }
        tables.push({
            table,
            seated: seats.filter(s => s.player).length,
            seats,
        });
    }
    return tables;
}
// Where a seat chip sits on the oval, as percentages of the table
// box: seat 1 at the top, then clockwise. The radii leave room
// for the chip itself inside the box at phone widths.
function seatPosition(seat, seatsPerTable) {
    const angle = -Math.PI / 2 + (seat - 1) * 2 * Math.PI / seatsPerTable;
    return {
        x: 50 + 40 * Math.cos(angle),
        y: 50 + 40 * Math.sin(angle),
    };
}
// QR image URL for a local path, on the listener this screen used
// (same scheme rule as the /tv picker QR).
function qrSvgUrl(path, protocol) {
    const scheme = protocol === "https:" ? "https" : "http";
    return "/api/qr.svg?path=" + encodeURIComponent(path) + "&scheme=" + scheme;
}
// Keep the wall clock and estimated finish in the same region. The timer
// sends frequent updates, so reuse the formatters until a setting changes.
let regionalTime;
function clockTime(options, instant, includeSeconds = false) {
    const { locale = "", time_zone = "", time_format = "" } = options;
    const key = [locale, time_zone, time_format].join("|");
    if (regionalTime?.key !== key) {
        const format = { hour: "numeric", minute: "2-digit" };
        if (time_zone)
            format.timeZone = time_zone;
        if (time_format === "12h")
            format.hourCycle = "h12";
        if (time_format === "24h")
            format.hourCycle = "h23";
        try {
            regionalTime = {
                key,
                short: new Intl.DateTimeFormat(locale || undefined, format),
                full: new Intl.DateTimeFormat(locale || undefined, { ...format, second: "2-digit",
                    timeZoneName: time_zone ? "short" : undefined }),
            };
        }
        catch {
            // An older TV may have different time zone data from the host.
            regionalTime = {
                key,
                short: new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit", timeZone: "UTC", timeZoneName: "short" }),
                full: new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit", second: "2-digit", timeZone: "UTC", timeZoneName: "short" }),
            };
        }
    }
    return (includeSeconds ? regionalTime.full : regionalTime.short).format(instant);
}
function showCurrentTime(options, now) {
    const block = document.getElementById("wall-clock");
    block.hidden = options.time_format === "hidden";
    if (!block.hidden) {
        const value = clockTime(options, now, true);
        const time = document.getElementById("current-time");
        if (time.textContent !== value)
            time.textContent = value;
    }
}
function regionalFields() {
    const zones = Intl.supportedValuesOf?.("timeZone") || [
        "America/Toronto", "America/Vancouver", "America/New_York", "America/Chicago",
        "America/Denver", "America/Los_Angeles", "Europe/London", "Europe/Paris", "Asia/Tokyo", "Australia/Sydney"
    ];
    const locales = {
        "en-CA": "English (Canada)", "fr-CA": "Français (Canada)", "en-US": "English (US)",
        "en-GB": "English (UK)", "en-AU": "English (Australia)", "fr-FR": "Français (France)",
        "de-DE": "Deutsch", "es-ES": "Español", "pt-BR": "Português (Brasil)", "it-IT": "Italiano",
        "ja-JP": "日本語", "zh-CN": "中文", "ar-EG": "العربية"
    };
    return `<div class="form-grid">
    <div class="field"><label for="time-zone">Time zone</label>
      <select id="time-zone" data-search="time zones" onchange="previewClock()">
        <option value="">Display’s time zone</option>
        ${[...new Set(["UTC", ...zones])].map(zone => `<option value="${esc(zone)}">${esc(zone.replaceAll("_", " "))}</option>`).join("")}
      </select>
    </div>
    <div class="field"><label for="time-locale">Time region</label>
      <select id="time-locale" data-search="regions" onchange="previewClock()">
        <option value="">Display’s region</option>
        ${Object.entries(locales).map(([key, label]) => `<option value="${key}">${label}</option>`).join("")}
      </select>
    </div>
    <div class="field"><label for="time-format">Current time</label>
      <select id="time-format" onchange="previewClock()">
        <option value="">Regional default</option>
        <option value="12h">12-hour</option><option value="24h">24-hour</option>
        <option value="hidden">Hidden</option>
      </select>
    </div>
  </div>`;
}
// Estimate the finish at the end of the level where the field has 20 BB
// in total. Fall back to the end of the schedule when no level qualifies.
function milestones(t, remaining) {
    if (!t.current_level || ["finished", "cancelled"].includes(t.status))
        return "";
    const row = t.current_level.level_no;
    let seconds = Math.ceil(remaining), nextBreak, closes, finish;
    if (!t.current_level.is_break && t.total_chips && t.current_level.big_blind * 20 >= t.total_chips)
        finish = seconds;
    for (const level of t.levels.slice(row)) {
        if (level.is_break && nextBreak == null)
            nextBreak = seconds;
        if (!level.is_break && t.registration_until_level > 0 && level.play_level_no > t.registration_until_level && closes == null)
            closes = seconds;
        seconds += level.duration_secs;
        if (!level.is_break && t.total_chips && level.big_blind * 20 >= t.total_chips && finish == null)
            finish = seconds;
    }
    const parts = [];
    if (nextBreak != null)
        parts.push("Break in " + hms(nextBreak));
    if (closes != null && t.registration_open)
        parts.push("Reg closes in " + hms(closes));
    if (t.options.hide_finish)
        return parts.join("  ·  ");
    const duration = finish ?? seconds;
    const label = finish == null ? "Schedule end" : "Est. finish";
    if (t.status === "running") {
        const end = new Date((t.level_ends_at + duration - Math.ceil(remaining)) * 1000);
        parts.push(label + " " + clockTime(t.options, end));
    }
    else
        parts.push(label + " in " + hms(duration));
    return parts.join("  ·  ");
}
function chipText(t) {
    const n = t.current_play_level;
    const onBreak = t.current_level?.is_break;
    return t.options.chips.map(c => {
        const label = c.color + " " + chips(c.value);
        if (!c.remove_after)
            return label;
        if (c.remove_after === n)
            return label + (onBreak ? " · colour up now" : " · colour up after this level");
        if (c.remove_after < n)
            return label + " · retired";
        return label + " · out after L" + c.remove_after;
    }).join("   /   ");
}
// Shared by the TV and the preview in both setup and live controls.
const clockThemes = {
    midnight: { name: "Midnight", bg: "#0a0e13", accent: "#2fbf71", timer: "#f2f6fb" },
    felt: { name: "Green felt", bg: "#052d24", accent: "#ffd670", timer: "#f2f6fb" },
    plum: { name: "Plum", bg: "#210f2b", accent: "#efa3ff", timer: "#f2f6fb" },
    light: { name: "Daylight", bg: "#fafafa", accent: "#087447", timer: "#131b2a" }
};
function paintClock(node, options) {
    const theme = clockThemes[options.theme] || clockThemes.midnight;
    node.dataset.theme = options.theme || "midnight";
    node.style.setProperty("--bg", options.background || theme.bg);
    node.style.setProperty("--accent", options.accent || theme.accent);
    node.style.setProperty("--timer", options.countdown || theme.timer);
}
function appearanceFields() {
    return `<div class="form-grid">
    <div class="field"><label for="theme">TV theme</label>
      <select id="theme" onchange="resetColours()">
        ${Object.entries(clockThemes).map(([key, t]) => `<option value="${key}">${t.name}</option>`).join("")}
      </select>
    </div>
    <div class="field"><label for="brand">Club or sponsor name</label>
      <input id="brand" maxlength="48" oninput="previewClock()"></div>
    <div class="field"><label for="layout">Clock layout</label>
      <select id="layout" onchange="previewClock()">
        <option value="hero">Hero — giant timer</option>
        <option value="broadcast">Broadcast — scorebug + ticker</option>
      </select>
    </div>
  </div>
  ${regionalFields()}
  <div class="row palette">
    <label>Background<input type="color" id="background" oninput="previewClock()"></label>
    <label>Countdown<input type="color" id="countdown-color" oninput="previewClock()"></label>
    <label>Accent<input type="color" id="accent" oninput="previewClock()"></label>
    <button type="button" class="small" onclick="resetColours()">Reset colours</button>
  </div>
  <div id="clock-preview"><div id="preview-brand"></div><strong>18:00</strong><div id="preview-current"></div></div>`;
}
function loadAppearance(options) {
    const key = options.theme || "midnight";
    const theme = clockThemes[key] || clockThemes.midnight;
    document.getElementById("theme").value = key;
    document.getElementById("brand").value = options.brand || "";
    document.getElementById("layout").value =
        options.layout === "broadcast" ? "broadcast" : "hero";
    for (const [id, value] of [["time-zone", options.time_zone], ["time-locale", options.locale], ["time-format", options.time_format]]) {
        const select = document.getElementById(String(id));
        if (value && !Array.from(select.options).some(o => o.value === value))
            select.add(new Option(value, value));
        select.value = value || "";
    }
    document.getElementById("background").value = options.background || theme.bg;
    document.getElementById("countdown-color").value = options.countdown || theme.timer;
    document.getElementById("accent").value = options.accent || theme.accent;
    previewClock();
}
function resetColours() {
    loadAppearance({ ...appearanceValues(), background: "", countdown: "", accent: "" });
}
function appearanceValues() {
    const value = (id) => document.getElementById(id).value;
    const theme = value("theme");
    const preset = clockThemes[theme];
    const override = (id, original) => value(id) === original ? "" : value(id);
    return { theme, layout: value("layout"), brand: value("brand").trim(), locale: value("time-locale"),
        time_zone: value("time-zone"), time_format: value("time-format"), background: override("background", preset.bg),
        countdown: override("countdown-color", preset.timer), accent: override("accent", preset.accent) };
}
function previewClock() {
    const options = appearanceValues();
    paintClock(document.getElementById("clock-preview"), options);
    document.getElementById("preview-current").textContent = options.time_format === "hidden"
        ? "" : "Current time · " + clockTime(options, Date.now(), true);
    document.getElementById("preview-brand").textContent = options.brand || clockThemes[options.theme].name;
}
// Player roster CSV export/import. Kept in app.js (not the data page)
// so the parser is unit-tested under node:test; see tests/frontend/.
const PLAYER_CSV_COLUMNS = ["name", "nickname", "email", "notes", "active", "created_at"];
function playerCSV(players) {
    const cell = value => {
        let s = String(value);
        // Prevent a spreadsheet from evaluating user-entered cells as formulas.
        if (/^\s*[=+@'-]/.test(s) || /^[\t\r\n]/.test(s))
            s = "'" + s;
        return '"' + s.replaceAll('"', '""') + '"';
    };
    return [PLAYER_CSV_COLUMNS.join(","), ...players.map(p => PLAYER_CSV_COLUMNS.map(k => cell(p[k])).join(","))].join("\r\n") + "\r\n";
}
function parseCSV(text) {
    const rows = [];
    let row = [], cell = "", quoted = false, closed = false;
    for (let i = 0; i <= text.length; i++) {
        const c = text[i] ?? "\n";
        if (quoted) {
            if (c !== '"')
                cell += c;
            else if (text[i + 1] === '"') {
                cell += '"';
                i++;
            }
            else {
                quoted = false;
                closed = true;
            }
        }
        else if (c === "," || c === "\r" || c === "\n") {
            row.push(cell);
            cell = "";
            closed = false;
            if (c !== ",") {
                if (row.some(v => v.trim()))
                    rows.push(row);
                row = [];
                if (c === "\r" && text[i + 1] === "\n")
                    i++;
            }
        }
        else if (closed || (c === '"' && cell))
            throw Error("Unexpected text near a quoted CSV field.");
        else if (c === '"')
            quoted = true;
        else
            cell += c;
    }
    if (quoted)
        throw Error("Unclosed quote in CSV.");
    const keys = (rows.shift() || []).map(v => v.trim().toLowerCase());
    if (!keys.includes("name") || new Set(keys).size !== keys.length || keys.some(k => !PLAYER_CSV_COLUMNS.includes(k))) {
        throw Error("Check the header against the player CSV format below.");
    }
    const now = Math.floor(Date.now() / 1000);
    const players = rows.map((row, i) => {
        const invalid = () => Error("Check the fields in player row " + (i + 2) + ".");
        if (row.length !== keys.length)
            throw invalid();
        const read = key => (row[keys.indexOf(key)] ?? "").replace(/^'(?=\s*[=+@'-]|[\t\r\n])/, "");
        const active = read("active").trim().toLowerCase() || "true";
        const created_at = Number(read("created_at") || now);
        if (!read("name").trim() || !["true", "false", "1", "0"].includes(active) || !Number.isSafeInteger(created_at) || created_at < 0)
            throw invalid();
        return { id: i + 1, name: read("name"), nickname: read("nickname"), email: read("email"),
            notes: read("notes"), active: active === "true" || active === "1", created_at };
    });
    return { format: "poker-clock", version: 1, exported_at: now, players, seasons: [], profiles: [], tournaments: [] };
}
// ---------------------------------------------------------------------------
// PWA: installable web app. The server still runs on the LAN host; the
// installed app is just a client with its own icon and window. Service
// workers and the install prompt need a secure context (HTTPS or
// localhost) — over plain LAN HTTP this quietly does nothing, and the
// pages work exactly as before.
// ---------------------------------------------------------------------------
if ("serviceWorker" in navigator) {
    window.addEventListener("load", () => {
        navigator.serviceWorker.register("/sw.js").catch(() => {
            /* not a secure context, or an old browser: carry on without it */
        });
    });
}
// Capture the install prompt wherever it fires; the dashboard decides
// whether to offer the button.
window.__installPrompt = null;
window.addEventListener("beforeinstallprompt", (event) => {
    event.preventDefault();
    window.__installPrompt = event;
    window.dispatchEvent(new Event("pwa-installable"));
});
window.addEventListener("appinstalled", () => {
    window.__installPrompt = null;
    window.dispatchEvent(new Event("pwa-installed"));
});
function isStandaloneApp() {
    return (window.matchMedia("(display-mode: standalone)").matches ||
        window.navigator.standalone === true);
}
function isIosDevice() {
    return (/iphone|ipad|ipod/i.test(navigator.userAgent) ||
        (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1));
}
// ---------------------------------------------------------------------------
// Settle-up panel, shared by the cash session page and the
// tournament control room. The server computes nets/transfers and
// persists the paid checklist; this panel renders it and drives
// generate / mark-paid / record-in-credit / recap actions.
// ---------------------------------------------------------------------------
const settlePanels = {};
// Query string for a settle view/recap. Host and absorb only
// travel when they mean something, so plain minimised URLs stay
// clean. Pure; unit-tested in tests/frontend/settle.test.mjs.
function settleParams(mode, hostId, absorb) {
    const params = new URLSearchParams();
    if (mode && mode !== "minimised")
        params.set("mode", mode);
    if (hostId)
        params.set("host_player_id", String(hostId));
    if (absorb)
        params.set("absorb_residual", "1");
    const query = params.toString();
    return query ? "?" + query : "";
}
function cashPayoutHTML({ players, net_started }) {
    if (net_started)
        return "<p>Deferred transfers have already been paid. Review the saved checklist below before paying anyone again.</p>";
    if (!players.length)
        return "<p>No prizes or bounties to pay.</p>";
    const due = players.reduce((sum, p) => sum + p.due_cents, 0);
    return `<p><b>Remaining to pay · ${money(due)}</b></p>` + players.map((p, i) => `<div data-search-key="${esc(p.name)}" style="padding:.6rem 0;border-top:1px solid var(--border)">
      <div class="row" style="justify-content:space-between">
        <b>${esc(p.name)}</b>
        ${p.due_cents ? `<button class="small primary" onclick="payCash(${i},'pay')">Mark ${money(p.due_cents)} paid</button>` : "<b class='pos'>Paid</b>"}
      </div>
      <span class="muted">Prize ${money(p.prize_cents)}${p.prize_paid ? " (paid)" : ""}</span>
      ${p.bounty_cents ? `<button class="small" onclick="payCash(${i},'bounty')">Bounties paid ${money(p.bounty_paid_cents)} of ${money(p.bounty_cents)} · Edit</button>` : ""}
      ${p.prize_paid || p.bounty_paid_cents ? `<button class="small" onclick="payCash(${i},'undo')">Clear marks</button>` : ""}
    </div>`).join("");
}
function settlePanelHTML(prefix) {
    return `
  <p>Only use this if players deferred payment. If you collected buy-ins or redeemed chips in cash, these transfers would count that money again.</p>
  <div class="form-grid">
    <div class="field"><label for="${prefix}-settle-mode">Mode</label>
      <select id="${prefix}-settle-mode" onchange="settleControlsChanged('${prefix}')">
        <option value="minimised">Fewest transfers</option>
        <option value="host_bank">Host is the bank</option>
      </select></div>
    <div class="field"><label for="${prefix}-settle-host">Host</label>
      <select id="${prefix}-settle-host" data-search="players" onchange="settleControlsChanged('${prefix}')"></select></div>
  </div>
  <p id="${prefix}-settle-host-hint" class="muted"></p>
  <div class="check">
    <input type="checkbox" id="${prefix}-settle-absorb"
      onchange="settleControlsChanged('${prefix}')">
    <label for="${prefix}-settle-absorb">Host absorbs the remaining residual
      (promo/house-fee slices, adjustments, chips left on the table;
      withheld event credit goes to the host either way)</label>
  </div>
  <p id="${prefix}-settle-warnings" class="muted"></p>
  <div id="${prefix}-settle-nets" data-search="players" class="muted" style="overflow:auto">Loading…</div>
  <div id="${prefix}-settle-transfers" data-search="transfers" data-search-column="1" class="muted" style="overflow:auto;margin-top:0.6rem"></div>
  <p id="${prefix}-settle-status" role="status" class="muted"></p>
  <div class="row">
    <button id="${prefix}-settle-generate" onclick="settleGenerate('${prefix}')">Save paid checklist</button>
    <button onclick="settleCopyRecap('${prefix}')">Copy recap</button>
    <a class="btn" id="${prefix}-settle-mail">Email recap</a>
    <a class="btn" id="${prefix}-settle-download">Recap .txt</a>
  </div>
  <textarea id="${prefix}-settle-text" aria-label="Settle-up recap to copy"
    readonly hidden rows="10" style="width:100%"></textarea>`;
}
// Combined mixed-night nets table, shared by the control room,
// the cash page and the combined settle panel. Rows carry
// tournament_net_cents / cash_net_cents plus the combined net as
// combined_net_cents (combined endpoint) or net_cents (settle
// view). Pure; unit-tested in tests/frontend/settle.test.mjs.
function combinedNetsHTML(rows) {
    if (!rows || rows.length === 0)
        return "No players yet.";
    const cell = cents => `<td class="num ${cents > 0 ? "pos" : cents < 0 ? "neg" : ""}">${money(cents)}</td>`;
    return `<table><tr><th>Player</th><th class="num">Tournament</th>` +
        `<th class="num">Cash</th><th class="num">Combined</th></tr>` +
        rows.map(n => `<tr><td><b>${esc(n.name)}</b></td>` +
            cell(n.tournament_net_cents || 0) +
            cell(n.cash_net_cents || 0) +
            `<td class="num ${(n.combined_net_cents ?? n.net_cents) > 0 ? "pos"
                : (n.combined_net_cents ?? n.net_cents) < 0 ? "neg" : ""}">` +
            `<b>${money(n.combined_net_cents ?? n.net_cents)}</b></td></tr>`).join("") +
        "</table>";
}
// Mount (or refresh) the panel in #<prefix>-settle. Re-mounting
// for the same source keeps the host/mode choices and just
// reloads, so page refreshes show a stale checklist as stale.
async function initSettlePanel(prefix, base) {
    const root = document.getElementById(prefix + "-settle");
    const optIn = root.closest("details");
    if (optIn) {
        optIn.ontoggle = () => { if (optIn.open)
            initSettlePanel(prefix, base); };
        if (!optIn.open)
            return;
    }
    const existing = settlePanels[prefix];
    if (existing && existing.base === base && root.childElementCount) {
        return settleLoad(prefix);
    }
    settlePanels[prefix] = { base, data: null, recap: "" };
    root.innerHTML = settlePanelHTML(prefix);
    initSearch(root);
    return settleLoad(prefix);
}
function settleEl(prefix, part) {
    return document.getElementById(prefix + "-settle-" + part);
}
function settleSelection(prefix) {
    const host = settleEl(prefix, "host").value;
    return {
        mode: settleEl(prefix, "mode").value,
        hostId: host ? parseInt(host) : null,
        absorb: settleEl(prefix, "absorb").checked,
    };
}
async function settleLoad(prefix) {
    const panel = settlePanels[prefix];
    if (!panel)
        return;
    const { mode, hostId, absorb } = settleSelection(prefix);
    try {
        const data = await api(panel.base + "/settle" + settleParams(mode, hostId, absorb));
        panel.data = data;
        settleRender(prefix, data);
        await settleLoadRecap(prefix);
    }
    catch (e) {
        settleEl(prefix, "status").textContent = errorMessage(e);
    }
}
function settleControlsChanged(prefix) {
    settleLoad(prefix);
}
function settleRender(prefix, d) {
    // Host choices come from the roster; keep the current pick.
    const hostSelect = settleEl(prefix, "host");
    const withheld = d.withheld_event_credit_cents ?? 0;
    const needsHostPick = withheld > 0 && d.mode === "minimised" &&
        !d.absorb_residual && !d.host_player_id;
    const picked = hostSelect.value || (d.host_player_id ? String(d.host_player_id) : "");
    // With withheld event credit and no host picked yet, offer an
    // explicit placeholder instead of silently defaulting to the
    // first roster player: saving must route the credit to a host
    // the operator actually chose.
    hostSelect.innerHTML =
        (needsHostPick ? `<option value="">Pick a host…</option>` : "") +
            d.roster
                .map(p => `<option value="${p.id}">${esc(p.name)}${p.active ? "" : " (inactive)"}</option>`)
                .join("");
    if (needsHostPick) {
        hostSelect.value = "";
    }
    else if (picked && d.roster.some(p => String(p.id) === picked)) {
        hostSelect.value = picked;
    }
    settleEl(prefix, "host-hint").textContent = withheld > 0
        ? needsHostPick
            ? `Pick a host to collect the ${money(withheld)} of withheld event ` +
                `credit (player balances claim it) before saving the checklist.`
            : `The host collects the ${money(withheld)} of withheld event credit ` +
                `in every mode; player event-credit balances are unchanged.`
        : "";
    settleEl(prefix, "warnings").innerHTML =
        (d.warnings || []).map(w => esc(w)).join("<br>");
    // Mixed-night nets carry the tournament/cash split; show it.
    settleEl(prefix, "nets").innerHTML =
        d.nets.some(n => n.tournament_net_cents != null)
            ? combinedNetsHTML(d.nets)
            : d.nets.length === 0
                ? "No players yet."
                : `<table><tr><th>Player</th><th class="num">Net</th></tr>` +
                    d.nets.map(n => `<tr><td><b>${esc(n.name)}</b></td>
            <td class="num ${n.net_cents > 0 ? "pos" : n.net_cents < 0 ? "neg" : ""}">${money(n.net_cents)}</td></tr>`)
                        .join("") + "</table>";
    // Withheld event credit and the residual are stated in every
    // mode, split apart: the credit is collected by the host
    // (player balances claim it), absorbed and host-bank
    // residuals are money the host takes on, and only the
    // remaining promo/house residual is owed to nobody.
    const rawResidual = d.raw_residual_cents ?? d.residual_cents;
    const remainingResidual = rawResidual + withheld;
    const hostName = (d.roster.find(p => p.id === d.host_player_id) || {}).name || "the host";
    const withheldLine = withheld <= 0 ? ""
        : d.absorb_residual
            ? `<p>Withheld event credit ${money(withheld)} is collected by
         ${esc(hostName)} as part of the absorbed residual.</p>`
            : d.mode === "host_bank"
                ? `<p>Withheld event credit ${money(withheld)} stays with
           ${esc(hostName)} as bank.</p>`
                : d.host_player_id
                    ? `<p>Withheld event credit ${money(withheld)} is collected by
             ${esc(hostName)} (host net adjusted by +${money(withheld)}).</p>`
                    : `<p>Withheld event credit ${money(withheld)} is not collected
             yet — pick a host player to collect it.</p>`;
    const residualLine = d.absorb_residual
        ? (rawResidual
            ? `<p>Residual ${money(rawResidual)} is absorbed by ${esc(hostName)}
         (host net adjusted by ${money(-rawResidual)}).</p>`
            : "")
        : d.mode === "host_bank"
            ? (!rawResidual ? ""
                : rawResidual < 0
                    ? `<p>Residual ${money(rawResidual)} stays with ${esc(hostName)} as
             bank (host keeps ${money(-rawResidual)} — money that left the pool).</p>`
                    : `<p>Residual ${money(rawResidual)} is covered by ${esc(hostName)}
             as bank, beyond what the losers pay in.</p>`)
            : withheld > 0
                ? (remainingResidual
                    ? `<p>Residual ${money(remainingResidual)} is not owed between
             players (promo/house-fee slices and other money that left or
             entered the pool, excluding the withheld event credit).</p>`
                    : "")
                : (rawResidual
                    ? `<p>Residual ${money(rawResidual)} is not owed between players
             (money that left or entered the pool).</p>`
                    : "");
    const residual = withheldLine + residualLine;
    // Marking/recording is blocked server-side while this
    // checklist is stale or an overlapping sibling already has
    // marks; mirror that here instead of offering dead controls.
    const siblingMarked = (d.other_checklists || []).some(o => o.paid_count > 0 || o.credit_recorded_count > 0);
    const markBlocked = d.stale || siblingMarked;
    settleEl(prefix, "transfers").innerHTML = (d.transfers.length === 0
        ? "<p>Nobody owes anybody. Square.</p>"
        : `<table><tr><th>Paid</th><th>Transfer</th><th class="num">Amount</th><th>How</th><th></th></tr>` +
            d.transfers.map((t, i) => `<tr>
        <td><input type="checkbox" ${t.paid_at ? "checked" : ""}
          ${markBlocked && !t.paid_at ? "disabled" : ""}
          ${t.credit_recorded_at ? "disabled title=\"Recorded in the credit ledger\"" : ""}
          aria-label="Mark paid"
          onchange="settleTogglePaid('${prefix}', ${i}, this.checked)"></td>
        <td><b>${esc(t.from_name)}</b> pays <b>${esc(t.to_name)}</b></td>
        <td class="num">${money(t.amount_cents)}</td>
        <td>${t.payment.paypal_url
                ? `<a href="${esc(t.payment.paypal_url)}" target="_blank" rel="noopener">PayPal.Me</a>`
                : ""}${t.payment.instruction
                ? `<span class="muted">${esc(t.payment.instruction)}</span>` : ""}</td>
        <td>${d.credit_enabled && t.id
                ? (t.credit_recorded_at
                    ? '<span class="muted">in credit ledger</span>'
                    : `<button class="small" ${markBlocked ? "disabled" : ""}
                 onclick="settleRecordCredit('${prefix}', ${t.id})">Record in credit ledger</button>`)
                : ""}</td>
      </tr>`).join("") + "</table>") + residual;
    settleEl(prefix, "generate").textContent = !d.generated
        ? "Save paid checklist"
        : d.stale ? "Regenerate checklist" : "Checklist saved";
    settleEl(prefix, "status").textContent = d.stale
        ? "The transfers have changed since this checklist was saved; " +
            "paid marks below may no longer match. Regenerate to update it " +
            "before marking transfers paid."
        : siblingMarked
            ? "Another checklist for this night already has paid/recorded " +
                "transfers (see above). Save this checklist to replace it " +
                "before marking transfers here."
            : d.generated
                ? `Checklist saved · ${d.paid_count} of ${d.transfers.length} paid.`
                : "Preview only — save the checklist to tick transfers off as paid.";
}
async function settleLoadRecap(prefix) {
    const panel = settlePanels[prefix];
    const { mode, hostId, absorb } = settleSelection(prefix);
    const path = panel.base + "/settle.txt" + settleParams(mode, hostId, absorb);
    settleEl(prefix, "download").href = path;
    try {
        const res = await fetch(path);
        if (!res.ok)
            return;
        panel.recap = await res.text();
        settleEl(prefix, "text").value = panel.recap;
        const subject = "Settle-up — " + (panel.data ? panel.data.source_name : "");
        settleEl(prefix, "mail").href = "mailto:?subject=" +
            encodeURIComponent(subject) + "&body=" +
            encodeURIComponent(panel.recap.replace(/\r?\n/g, "\r\n"));
    }
    catch (_) { /* recap is a convenience; the panel still works */ }
}
// POST generate, walking the 409 confirmation when paid marks
// would be cleared. Returns true when a checklist is saved.
async function settleGenerate(prefix, confirmWarnings) {
    const panel = settlePanels[prefix];
    const { mode, hostId, absorb } = settleSelection(prefix);
    try {
        const res = await fetch(panel.base + "/settle/generate", {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({
                mode, host_player_id: hostId, absorb_residual: absorb,
                confirm: !!confirmWarnings,
            }),
        });
        const data = await res.json().catch(() => ({}));
        if (res.status === 409 && data.requires_confirmation) {
            if (confirm(data.warnings.join("\n") + "\n\nRegenerate anyway?")) {
                return settleGenerate(prefix, true);
            }
            await settleLoad(prefix);
            return false;
        }
        if (!res.ok)
            throw new Error(data.error || "HTTP " + res.status);
        panel.data = data;
        settleRender(prefix, data);
        await settleLoadRecap(prefix);
        return true;
    }
    catch (e) {
        settleEl(prefix, "status").textContent = errorMessage(e);
        return false;
    }
}
async function settleTogglePaid(prefix, index, paid) {
    const panel = settlePanels[prefix];
    let transfer = panel.data && panel.data.transfers[index];
    if (!transfer)
        return;
    try {
        if (!transfer.id) {
            // First tick saves the checklist, then marks this transfer.
            if (!await settleGenerate(prefix))
                return;
            transfer = panel.data.transfers.find(t => t.from_player_id === transfer.from_player_id &&
                t.to_player_id === transfer.to_player_id &&
                t.amount_cents === transfer.amount_cents);
            if (!transfer || !transfer.id)
                return;
        }
        const data = await post(`${panel.base}/settle/transfers/${transfer.id}/paid`, { paid });
        panel.data = data;
        settleRender(prefix, data);
        await settleLoadRecap(prefix);
    }
    catch (e) {
        settleEl(prefix, "status").textContent = errorMessage(e);
        await settleLoad(prefix);
    }
}
async function settleRecordCredit(prefix, settlementId, confirmWarnings) {
    const panel = settlePanels[prefix];
    if (!confirmWarnings && !confirm("Record this transfer in the host credit ledger? The payer's " +
        "debt to the host falls by the amount (repayment) and the " +
        "recipient's deposit with the host falls by the amount " +
        "(withdrawal). This cannot be recorded twice."))
        return;
    try {
        const res = await fetch(`${panel.base}/settle/transfers/${settlementId}/record-credit`, {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({ confirm: !!confirmWarnings }),
        });
        const data = await res.json().catch(() => ({}));
        if (res.status === 409 && data.requires_confirmation) {
            if (confirm(data.warnings.join("\n") + "\n\nRecord anyway?")) {
                return settleRecordCredit(prefix, settlementId, true);
            }
            return;
        }
        if (!res.ok)
            throw new Error(data.error || "HTTP " + res.status);
        panel.data = data;
        settleRender(prefix, data);
        await settleLoadRecap(prefix);
    }
    catch (e) {
        settleEl(prefix, "status").textContent = errorMessage(e);
    }
}
// Copy with the LAN-HTTP fallback the credit statements use:
// Clipboard API on secure contexts, legacy selection copy
// otherwise, manual copy of the selected text as the last resort.
async function settleCopyRecap(prefix) {
    const panel = settlePanels[prefix];
    const field = settleEl(prefix, "text");
    const status = settleEl(prefix, "status");
    if (!panel.recap)
        await settleLoadRecap(prefix);
    field.value = panel.recap;
    if (navigator.clipboard?.writeText) {
        try {
            await navigator.clipboard.writeText(panel.recap);
            status.textContent = "Recap copied.";
            return;
        }
        catch (_) { /* fall through to the selection copy */ }
    }
    field.hidden = false;
    field.focus();
    field.select();
    let copied = false;
    try {
        copied = document.execCommand("copy");
    }
    catch (_) { /* manual copy */ }
    status.textContent = copied
        ? "Recap copied."
        : "Automatic copy is unavailable. Use Copy on the selected text below.";
}
// ---------------------------------------------------------------------------
// Cast picker (DashCast to a Chromecast / Google TV), shared by the
// tournament control room (fixed tournament) and Admin home (pick a
// tournament, or the /tv kiosk). The server discovers devices and
// does the casting; this only renders the choices and status.
// ---------------------------------------------------------------------------
// Name/model are mDNS TXT — any LAN host can advertise itself as
// "Living Room TV" — so the endpoint is always shown: it is the
// only part of the label a spoof cannot make look like the real
// TV's address.
function castEndpoint(host, port) {
    if (!host)
        return "";
    const shown = host.includes(":") ? `[${host}]` : host;
    return port ? `${shown}:${port}` : shown;
}
function castDeviceLabel(device) {
    let label = device.name;
    if (device.model && device.model !== device.name)
        label += " (" + device.model + ")";
    const endpoint = castEndpoint(device.host, device.port);
    if (endpoint)
        label += " — " + endpoint;
    if (device.video === false)
        label += " — audio only";
    return label;
}
function castCurrentText(current) {
    if (!current)
        return "Not casting.";
    const what = current.tournament_id ? "the clock" : current.url?.includes("/promotions") ? "the promotion board" : "the TV picker";
    const endpoint = castEndpoint(current.host, current.port);
    return `Casting ${what} to ${current.device_name}${endpoint ? ` (${endpoint})` : ""}.`;
}
// Render into `el`. opts.tournamentId fixes the target (control
// room); without it a tournament select is shown (Admin home).
// Caller hides the whole card when the casting module is off.
async function renderCastPicker(el, opts = {}) {
    const uid = "cast-" + Math.random().toString(36).slice(2, 8);
    el.innerHTML = `
    <p class="muted" id="${uid}-current" style="margin-top:0">Looking for Cast devices…</p>
    <div class="row" style="flex-wrap:wrap">
      ${opts.tournamentId ? "" : `<select id="${uid}-tournament" data-search="tournaments" style="flex:2;min-width:180px" aria-label="Tournament to cast"></select>`}
      <select id="${uid}-device" data-search="devices" style="flex:2;min-width:180px" aria-label="Cast device"></select>
      <button class="small" id="${uid}-refresh">Refresh devices</button>
    </div>
    <div class="row" style="margin:0.8rem 0">
      <label class="check"><input type="checkbox" id="${uid}-sound"> Sound on TV</label>
      <label class="check"><input type="checkbox" id="${uid}-voice"> Voice on TV</label>
    </div>
    <p class="muted">Some TVs require a remote click to enable audio or lack voice support.</p>
    <div class="row">
      <button class="primary" id="${uid}-start">Cast to TV</button>
      <button id="${uid}-stop">Stop casting</button>
    </div>
    <p class="muted" id="${uid}-note" style="margin-bottom:0"></p>
    <p class="error" id="${uid}-error"></p>`;
    initSearch(el);
    const $ = (suffix) => document.getElementById(uid + suffix);
    const note = (text) => { $("-note").textContent = text || ""; };
    const fail = (e) => { $("-error").textContent = e.message || String(e); };
    async function loadTournaments() {
        if (opts.tournamentId)
            return;
        const d = await api("/api/tournaments");
        const open = (d.tournaments || []).filter(t => t.status !== "finished" && t.status !== "cancelled");
        $("-tournament").innerHTML =
            open.map(t => `<option value="${t.id}">${esc(t.name)} (${esc(t.status)})</option>`).join("") +
                `<option value="promotions">Promotion board</option><option value="tv">TV picker (/tv) — choose on the TV</option>`;
    }
    async function loadDevices(refresh) {
        $("-current").textContent = "Looking for Cast devices…";
        const d = await api("/api/cast/devices" + (refresh ? "?refresh=1" : ""));
        const devices = d.devices || [];
        $("-device").innerHTML = devices.length
            ? devices.map(dev => `<option value="${esc(dev.id)}"${dev.video === false ? " disabled" : ""}>${esc(castDeviceLabel(dev))}</option>`).join("")
            : `<option value="">No Cast devices found</option>`;
        $("-start").disabled = !devices.some(dev => dev.video !== false);
        $("-current").textContent = castCurrentText(d.current);
        if (!devices.length) {
            note("No Chromecast or Google TV answered on this network. Check the TV " +
                "is on, on the same network (not a guest network), and that multicast " +
                "isn't blocked — then Refresh. You can always open /tv in the TV's own browser.");
        }
        else if (!d.current) {
            note("");
        }
        return d;
    }
    $("-refresh").onclick = () => { $("-error").textContent = ""; loadDevices(true).catch(fail); };
    $("-start").onclick = async () => {
        $("-error").textContent = "";
        const device = $("-device").value;
        if (!device) {
            fail(new Error("Choose a Cast device first."));
            return;
        }
        const body = { device, sound: $("-sound").checked, voice: $("-voice").checked };
        if (opts.tournamentId)
            body.tournament_id = opts.tournamentId;
        else if ($("-tournament").value === "promotions")
            body.promotions = true;
        else if ($("-tournament").value === "tv")
            body.tv = true;
        else
            body.tournament_id = parseInt($("-tournament").value, 10);
        $("-start").disabled = true;
        note("Casting… the TV may take a few seconds to load.");
        try {
            const d = await post("/api/cast/start", body);
            $("-current").textContent = castCurrentText(d.current);
            note("Sent " + d.url + " to the TV. If the screen stays blank, see " +
                "Help → Running the clock → Casting troubleshooting.");
        }
        catch (e) {
            note("");
            fail(e);
        }
        finally {
            $("-start").disabled = false;
        }
    };
    $("-stop").onclick = async () => {
        $("-error").textContent = "";
        try {
            const d = await post("/api/cast/stop", {});
            $("-current").textContent = castCurrentText(d.current);
            note(d.note || "");
        }
        catch (e) {
            fail(e);
        }
    };
    await loadTournaments();
    await loadDevices(false);
}
// Opt in with data-search="players" on a select or list container.
// Tables use the first cell (or data-search-column, zero based).
// Cards and nickname-aware rows supply their own data-search-key.
// Call initSearch(root) after mounting a dynamically created container.
const SEARCH_THRESHOLD = 10;
const searchableLists = new WeakSet();
function searchText(text) {
    return text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase().trim();
}
function searchMatches(text, query) {
    if (!query)
        return true;
    const key = searchText(text);
    return searchText(query).split(/\s+/).every(word => key.includes(word));
}
function playerLabel(p) {
    return p.nickname ? p.name + " (" + p.nickname + ")" : p.name || "";
}
function searchField(label) {
    const bar = document.createElement("div");
    bar.className = "list-search";
    const input = document.createElement("input");
    input.type = "search";
    input.placeholder = "Search " + label;
    input.setAttribute("aria-label", input.placeholder);
    input.autocomplete = "off";
    input.spellcheck = false;
    const count = document.createElement("span");
    count.setAttribute("role", "status");
    bar.append(input, count);
    return { bar, input, count };
}
// Keep native select semantics, IDs and form validation. Only an explicit
// choice changes the value, even when the server refreshes the options.
function findOption(select) {
    const dialog = document.createElement("dialog");
    dialog.className = "search-dialog";
    dialog.setAttribute("aria-label", "Search " + select.dataset.search);
    const { bar, input, count } = searchField(select.dataset.search);
    const results = document.createElement("div");
    results.className = "search-results";
    const cancel = document.createElement("button");
    cancel.textContent = "Cancel";
    cancel.onclick = () => dialog.close();
    dialog.append(bar, results, cancel);
    document.body.append(dialog);
    function renderOptions() {
        if (!select.isConnected || select.disabled)
            return dialog.close();
        const matches = Array.from(select.options).filter(o => (o.value || o.hasAttribute("data-searchable")) && !o.disabled && searchMatches(o.text, input.value));
        count.textContent = matches.length ? String(matches.length) : "No matches";
        // Bound the work on a phone, but search the entire roster.
        results.replaceChildren(...matches.slice(0, 50).map(option => {
            const button = document.createElement("button");
            button.textContent = option.text;
            button.onclick = () => {
                if (!select.isConnected || select.disabled || !select.contains(option) || option.disabled)
                    return;
                select.value = option.value;
                dialog.close();
                select.dispatchEvent(new Event("change", { bubbles: true }));
            };
            return button;
        }));
        if (matches.length > 50)
            results.append("Showing 50. Type more to narrow the list.");
        results.scrollTop = 0;
    }
    const observer = new MutationObserver(renderOptions);
    observer.observe(select, { childList: true, attributes: true, attributeFilter: ["disabled"] });
    dialog.onclose = () => { observer.disconnect(); dialog.remove(); };
    input.oninput = renderOptions;
    input.onkeydown = e => {
        if (e.key === "Enter" && !e.isComposing && results.childElementCount === 1) {
            e.preventDefault();
            results.firstElementChild.click();
        }
    };
    dialog.showModal();
    renderOptions();
    input.focus();
}
function isSelect(target) {
    return target.tagName === "SELECT";
}
function initSearch(root = document) {
    for (const target of root.querySelectorAll("[data-search]")) {
        if (searchableLists.has(target))
            continue;
        searchableLists.add(target);
        if (isSelect(target)) {
            const find = document.createElement("button");
            find.type = "button";
            find.className = "small find-option";
            find.textContent = "Search " + target.dataset.search;
            find.onclick = () => findOption(target);
            target.after(find);
            const update = () => {
                find.hidden = target.disabled || target.hidden ||
                    Array.from(target.options).filter(o => o.value && !o.disabled).length <= SEARCH_THRESHOLD;
            };
            new MutationObserver(update).observe(target, {
                childList: true, attributes: true, attributeFilter: ["disabled", "hidden"]
            });
            update();
            continue;
        }
        const { bar, input, count } = searchField(target.dataset.search);
        target.before(bar);
        let rows = [];
        function filter() {
            let visible = 0;
            for (const [row, text] of rows) {
                row.hidden = !searchMatches(text, input.value);
                if (!row.hidden)
                    visible++;
            }
            count.textContent = visible ? visible + " of " + rows.length : "No matches";
        }
        function refresh() {
            const column = Number(target.dataset.searchColumn || 0);
            rows = [];
            for (const row of target.querySelectorAll("tr,[data-search-key]")) {
                const text = row.dataset.searchKey ?? row.cells?.[column]?.textContent;
                if (text && !row.querySelector("th"))
                    rows.push([row, text]);
            }
            bar.hidden = rows.length <= SEARCH_THRESHOLD;
            if (bar.hidden)
                input.value = "";
            filter();
        }
        input.oninput = () => {
            filter();
            target.scrollTop = 0;
            for (const table of target.querySelectorAll("table"))
                table.parentElement.scrollTop = 0;
        };
        new MutationObserver(refresh).observe(target, { childList: true });
        refresh();
    }
}
window.addEventListener("DOMContentLoaded", () => initSearch());
