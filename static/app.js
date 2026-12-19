// Shared helpers for poker-clock pages.
"use strict";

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

function pathId() {
  const parts = location.pathname.split("/").filter(Boolean);
  return parts[parts.length - 1];
}

function nav(active) {
  const links = [
    ["/", "Dashboard"],
    ["/admin/tournaments", "Tournaments"],
    ["/admin/players", "Players"],
    ["/admin/profiles", "Profiles"],
    ["/admin/seasons", "Seasons"],
    ["/admin/data", "Data"],
    ["/admin", "Admin"],
  ];
  return `<header class="top">
    <a class="brand" href="/">♠️ Poker Clock</a>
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

function seatText(t, player) {
  const size = t.options.seats_per_table;
  if (!player.alive || !player.seat || !size) return "";
  return "T" + (Math.floor((player.seat - 1) / size) + 1) + " · S" + ((player.seat - 1) % size + 1);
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
  if (nextBreak != null) parts.push("Break in " + mmss(nextBreak));
  if (closes != null && t.registration_open) parts.push("Reg closes in " + mmss(closes));
  const duration = finish ?? seconds;
  const label = finish == null ? "Schedule end" : "Est. finish";
  if (t.status === "running") {
    const end = new Date((t.level_ends_at + duration - Math.ceil(remaining)) * 1000);
    parts.push(label + " " + end.toLocaleTimeString([], {hour:"numeric", minute:"2-digit"}));
  } else parts.push(label + " in " + mmss(duration));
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
  </div>
  <div class="row palette">
    <label>Background<input type="color" id="background" oninput="previewClock()"></label>
    <label>Countdown<input type="color" id="countdown-color" oninput="previewClock()"></label>
    <label>Accent<input type="color" id="accent" oninput="previewClock()"></label>
    <button type="button" class="small" onclick="resetColours()">Reset colours</button>
  </div>
  <div id="clock-preview"><div id="preview-brand"></div><strong>18:00</strong></div>`;
}

function loadAppearance(options) {
  const key = options.theme || "midnight";
  const theme = clockThemes[key];
  document.getElementById("theme").value = key;
  document.getElementById("brand").value = options.brand || "";
  document.getElementById("background").value = options.background || theme.bg;
  document.getElementById("countdown-color").value = options.countdown || theme.timer;
  document.getElementById("accent").value = options.accent || theme.accent;
  previewClock();
}

function resetColours() {
  loadAppearance({theme:document.getElementById("theme").value,brand:document.getElementById("brand").value});
}

function appearanceValues() {
  const value = id => document.getElementById(id).value;
  const theme = value("theme");
  const preset = clockThemes[theme];
  const override = (id, original) => value(id) === original ? "" : value(id);
  return {theme, brand:value("brand").trim(), background:override("background",preset.bg),
    countdown:override("countdown-color",preset.timer), accent:override("accent",preset.accent)};
}

function previewClock() {
  const options = appearanceValues();
  paintClock(document.getElementById("clock-preview"), options);
  document.getElementById("preview-brand").textContent = options.brand || clockThemes[options.theme].name;
}
