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
  if (!level) return "—";
  if (level.is_break) return "Break";
  let t = chips(level.small_blind) + " / " + chips(level.big_blind);
  if (level.ante > 0) t += "  ·  ante " + chips(level.ante);
  return t;
}

async function api(path, options = {}) {
  const res = await fetch(path, {
    headers: { "Content-Type": "application/json" },
    ...options,
  });
  let data = null;
  try { data = await res.json(); } catch (_) { /* empty body */ }
  if (!res.ok) {
    const msg = (data && data.error) || ("HTTP " + res.status);
    throw new Error(msg);
  }
  return data;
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
function dollarsToCents(v) {
  const n = parseFloat(v);
  return isNaN(n) ? 0 : Math.round(n * 100);
}
function centsToDollars(c) {
  return (c / 100).toString();
}

function lastDraw(t) {
  const draw = t.mystery?.last;
  if (!draw) return "";
  const winner = t.players.find(p => p.player_id === draw.player_id);
  return winner.name + " drew " + money(draw.amount_cents);
}

function pathId() {
  const parts = location.pathname.split("/").filter(Boolean);
  return parts[parts.length - 1];
}

// Feature modules (server switches, like /api/tls): fetched once,
// cached on window. A disabled module's nav links and admin cards
// are hidden; the server also 404s its routes. Defaults are
// everything on except credit, which is what the first render
// assumes until the switch is known.
function loadFeatures() {
  if (!window.__featuresPromise) {
    window.__featuresPromise = api("/api/features")
      .then(d => { window.__features = d; return d; })
      .catch(() => { window.__features = {}; return {}; });
  }
  return window.__featuresPromise;
}

// [href, label, module] — module null = core, always shown.
const NAV_LINKS = [
  ["/", "Dashboard", null],
  ["/admin/tournaments", "Tournaments", "tournaments"],
  ["/admin/players", "Players", null],
  ["/admin/profiles", "Profiles", "tournaments"],
  ["/admin/seasons", "Seasons", "seasons"],
  ["/admin/sounds", "Sounds", "tournaments"],
  ["/admin/cash", "Cash", "cash"],
  ["/admin/credit", "Credit", "credit"],
  ["/admin/data", "Data", null],
  ["/admin", "Admin", null],
  ["/help", "Help", null],
];

function nav(active) {
  const features = window.__features;
  // Before the switch is known, render the defaults (everything
  // on except credit) and fix up in place when it arrives: drop
  // links for disabled modules, splice in credit if enabled.
  const visible = ([, , module]) =>
    !module || (features ? !!features[module] : module !== "credit");
  if (!features) {
    loadFeatures().then(d => {
      const navEl = document.querySelector("header.top nav");
      if (!navEl) return;
      for (const [href, label, module] of NAV_LINKS) {
        if (!module) continue;
        const existing = navEl.querySelector(`a[href="${href}"]`);
        if (d[module] && !existing) {
          const a = document.createElement("a");
          a.href = href;
          a.textContent = label;
          if (label === active) a.style.cssText = "color:var(--text);font-weight:700";
          // Insert in NAV_LINKS order: before the next link that
          // is already present.
          const after = NAV_LINKS.slice(NAV_LINKS.findIndex(l => l[0] === href) + 1)
            .map(([h]) => navEl.querySelector(`a[href="${h}"]`))
            .find(Boolean);
          navEl.insertBefore(a, after || null);
        } else if (!d[module] && existing) {
          existing.remove();
        }
      }
    });
  }
  const links = NAV_LINKS.filter(visible);
  return `<header class="top">
    <a class="brand" href="/">${logoImg()}<span class="logo-fallback" aria-hidden="true">♠</span> Poker Clock</a>
    <nav>${links.map(([href, label]) =>
      `<a href="${href}"${label === active ? ' style="color:var(--text);font-weight:700"' : ""}>${label}</a>`
    ).join("")}</nav>
  </header>`;
}

function showError(el, err) {
  if (el) el.textContent = err.message || String(err);
}

function registrationText(t) {
  if (!t.registration_open) return "Registration closed";
  if (t.registration_until_level === -1) return "Registration closes at start";
  if (t.registration_until_level === 0) return "Registration open";
  return "Registration open through level " + t.registration_until_level;
}

function durationText(seconds) {
  return seconds % 60 ? mmss(seconds) : (seconds / 60) + " min";
}

// Per-event clock sound modes. `sound_modes` is the current schema;
// the legacy fallback keeps an older state payload audible the same
// way (assigned custom + optional voice, otherwise tone + voice).
const EVENT_SOUND_MODES = [
  "off", "tone", "voice", "tone_voice", "custom", "custom_voice",
];
function eventSoundMode(options, event) {
  const mode = options?.sound_modes?.[event];
  if (EVENT_SOUND_MODES.includes(mode)) return mode;
  if (options?.sounds?.[event]) {
    // Warnings never had a spoken announcement to speak alongside.
    if (options.sound_voice_mode === "sound_only" ||
        event === "warning_60" || event === "warning_10") return "custom";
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
  const tone = soundOn && gates.toneAllowed !== false && (
    mode === "tone" ||
    (mode === "tone_voice" && !!gates.hasTone) ||
    (soundModeUsesCustom(mode) && !customId)
  );
  const voice = voiceOn && soundModeUsesVoice(mode) && !gates.speechSuppressed &&
    (!!gates.hasSpeech || mode === "voice" || mode === "custom_voice");
  return { mode, customId, tone, custom, voice };
}

function seatText(t, player) {
  const size = t.options.seats_per_table;
  if (!player.alive || !player.seat || !size) return "";
  return "T" + (Math.floor((player.seat - 1) / size) + 1) + " · S" + ((player.seat - 1) % size + 1);
}

// Keep the wall clock and estimated finish in the same region. The timer
// sends frequent updates, so reuse the formatters until a setting changes.
let regionalTime;
function clockTime(options, instant, includeSeconds = false) {
  const {locale = "", time_zone = "", time_format = ""} = options;
  const key = [locale, time_zone, time_format].join("|");
  if (regionalTime?.key !== key) {
    const format = {hour:"numeric", minute:"2-digit"};
    if (time_zone) format.timeZone = time_zone;
    if (time_format === "12h") format.hourCycle = "h12";
    if (time_format === "24h") format.hourCycle = "h23";
    try {
      regionalTime = {
        key,
        short: new Intl.DateTimeFormat(locale || undefined, format),
        full: new Intl.DateTimeFormat(locale || undefined, {...format, second:"2-digit",
          timeZoneName:time_zone ? "short" : undefined}),
      };
    } catch {
      // An older TV may have different time zone data from the host.
      regionalTime = {
        key,
        short: new Intl.DateTimeFormat(undefined, {hour:"numeric", minute:"2-digit", timeZone:"UTC", timeZoneName:"short"}),
        full: new Intl.DateTimeFormat(undefined, {hour:"numeric", minute:"2-digit", second:"2-digit", timeZone:"UTC", timeZoneName:"short"}),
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
    if (time.textContent !== value) time.textContent = value;
  }
}

function regionalFields() {
  const zones = Intl.supportedValuesOf?.("timeZone") || [
    "America/Toronto","America/Vancouver","America/New_York","America/Chicago",
    "America/Denver","America/Los_Angeles","Europe/London","Europe/Paris","Asia/Tokyo","Australia/Sydney"
  ];
  const locales = {
    "en-CA":"English (Canada)", "fr-CA":"Français (Canada)", "en-US":"English (US)",
    "en-GB":"English (UK)", "en-AU":"English (Australia)", "fr-FR":"Français (France)",
    "de-DE":"Deutsch", "es-ES":"Español", "pt-BR":"Português (Brasil)", "it-IT":"Italiano",
    "ja-JP":"日本語", "zh-CN":"中文", "ar-EG":"العربية"
  };
  return `<div class="form-grid">
    <div class="field"><label for="time-zone">Time zone</label>
      <select id="time-zone" onchange="previewClock()">
        <option value="">Display’s time zone</option>
        ${[...new Set(["UTC", ...zones])].map(zone=>`<option value="${esc(zone)}">${esc(zone.replaceAll("_"," "))}</option>`).join("")}
      </select>
    </div>
    <div class="field"><label for="time-locale">Time region</label>
      <select id="time-locale" onchange="previewClock()">
        <option value="">Display’s region</option>
        ${Object.entries(locales).map(([key,label])=>`<option value="${key}">${label}</option>`).join("")}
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
  if (!t.current_level || ["finished", "cancelled"].includes(t.status)) return "";
  const row = t.current_level.level_no;
  let seconds = Math.ceil(remaining), nextBreak, closes, finish;
  if (!t.current_level.is_break && t.total_chips && t.current_level.big_blind * 20 >= t.total_chips) finish = seconds;
  for (const level of t.levels.slice(row)) {
    if (level.is_break && nextBreak == null) nextBreak = seconds;
    if (!level.is_break && t.registration_until_level > 0 && level.play_level_no > t.registration_until_level && closes == null) closes = seconds;
    seconds += level.duration_secs;
    if (!level.is_break && t.total_chips && level.big_blind * 20 >= t.total_chips && finish == null) finish = seconds;
  }
  const parts = [];
  if (nextBreak != null) parts.push("Break in " + hms(nextBreak));
  if (closes != null && t.registration_open) parts.push("Reg closes in " + hms(closes));
  if (t.options.hide_finish) return parts.join("  ·  ");
  const duration = finish ?? seconds;
  const label = finish == null ? "Schedule end" : "Est. finish";
  if (t.status === "running") {
    const end = new Date((t.level_ends_at + duration - Math.ceil(remaining)) * 1000);
    parts.push(label + " " + clockTime(t.options, end));
  } else parts.push(label + " in " + hms(duration));
  return parts.join("  ·  ");
}

function chipText(t) {
  const n = t.current_play_level;
  const onBreak = t.current_level?.is_break;
  return t.options.chips.map(c => {
    const label = c.color + " " + chips(c.value);
    if (!c.remove_after) return label;
    if (c.remove_after === n) return label + (onBreak ? " · colour up now" : " · colour up after this level");
    if (c.remove_after < n) return label + " · retired";
    return label + " · out after L" + c.remove_after;
  }).join("   /   ");
}

// Shared by the TV and the preview in both setup and live controls.
const clockThemes = {
  midnight: {name:"Midnight", bg:"#0a0e13", accent:"#2fbf71", timer:"#f2f6fb"},
  felt: {name:"Green felt", bg:"#052d24", accent:"#ffd670", timer:"#f2f6fb"},
  plum: {name:"Plum", bg:"#210f2b", accent:"#efa3ff", timer:"#f2f6fb"},
  light: {name:"Daylight", bg:"#fafafa", accent:"#087447", timer:"#131b2a"}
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
        ${Object.entries(clockThemes).map(([key,t])=>`<option value="${key}">${t.name}</option>`).join("")}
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
  const theme = clockThemes[key];
  document.getElementById("theme").value = key;
  document.getElementById("brand").value = options.brand || "";
  document.getElementById("layout").value =
    options.layout === "broadcast" ? "broadcast" : "hero";
  for (const [id, value] of [["time-zone",options.time_zone],["time-locale",options.locale],["time-format",options.time_format]]) {
    const select = document.getElementById(id);
    if (value && !Array.from(select.options).some(o=>o.value===value)) select.add(new Option(value, value));
    select.value = value || "";
  }
  document.getElementById("background").value = options.background || theme.bg;
  document.getElementById("countdown-color").value = options.countdown || theme.timer;
  document.getElementById("accent").value = options.accent || theme.accent;
  previewClock();
}

function resetColours() {
  loadAppearance({...appearanceValues(), background:"", countdown:"", accent:""});
}

function appearanceValues() {
  const value = id => document.getElementById(id).value;
  const theme = value("theme");
  const preset = clockThemes[theme];
  const override = (id, original) => value(id) === original ? "" : value(id);
  return {theme, layout:value("layout"), brand:value("brand").trim(), locale:value("time-locale"),
    time_zone:value("time-zone"), time_format:value("time-format"), background:override("background",preset.bg),
    countdown:override("countdown-color",preset.timer), accent:override("accent",preset.accent)};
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
const PLAYER_CSV_COLUMNS = ["name","nickname","email","notes","active","created_at"];
function playerCSV(players) {
  const cell = value => {
    let s = String(value);
    // Prevent a spreadsheet from evaluating user-entered cells as formulas.
    if (/^\s*[=+@'-]/.test(s) || /^[\t\r\n]/.test(s)) s = "'" + s;
    return '"' + s.replaceAll('"','""') + '"';
  };
  return [PLAYER_CSV_COLUMNS.join(","), ...players.map(p=>PLAYER_CSV_COLUMNS.map(k=>cell(p[k])).join(","))].join("\r\n") + "\r\n";
}
function parseCSV(text) {
  const rows = [];
  let row = [], cell = "", quoted = false, closed = false;
  for (let i=0; i<=text.length; i++) {
    const c = text[i] ?? "\n";
    if (quoted) {
      if (c !== '"') cell += c;
      else if (text[i+1] === '"') { cell += '"'; i++; }
      else { quoted = false; closed = true; }
    } else if (c === "," || c === "\r" || c === "\n") {
      row.push(cell);
      cell = ""; closed = false;
      if (c !== ",") {
        if (row.some(v=>v.trim())) rows.push(row);
        row = [];
        if (c === "\r" && text[i+1] === "\n") i++;
      }
    } else if (closed || (c === '"' && cell)) throw Error("Unexpected text near a quoted CSV field.");
    else if (c === '"') quoted = true;
    else cell += c;
  }
  if (quoted) throw Error("Unclosed quote in CSV.");
  const keys = (rows.shift() || []).map(v=>v.trim().toLowerCase());
  if (!keys.includes("name") || new Set(keys).size !== keys.length || keys.some(k=>!PLAYER_CSV_COLUMNS.includes(k))) {
    throw Error("Check the header against the player CSV format below.");
  }
  const now = Math.floor(Date.now()/1000);
  const players = rows.map((row,i)=>{
    const invalid = () => Error("Check the fields in player row " + (i+2) + ".");
    if (row.length !== keys.length) throw invalid();
    const read = key => (row[keys.indexOf(key)] ?? "").replace(/^'(?=\s*[=+@'-]|[\t\r\n])/,"");
    const active = read("active").trim().toLowerCase() || "true";
    const created_at = Number(read("created_at") || now);
    if (!read("name").trim() || !["true","false","1","0"].includes(active) || !Number.isSafeInteger(created_at) || created_at<0) throw invalid();
    return {id:i+1,name:read("name"),nickname:read("nickname"),email:read("email"),
      notes:read("notes"),active:active==="true"||active==="1",created_at};
  });
  return {format:"poker-clock",version:1,exported_at:now,players,seasons:[],profiles:[],tournaments:[]};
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
  return (
    window.matchMedia("(display-mode: standalone)").matches ||
    window.navigator.standalone === true
  );
}

function isIosDevice() {
  return (
    /iphone|ipad|ipod/i.test(navigator.userAgent) ||
    (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1)
  );
}
