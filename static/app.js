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
