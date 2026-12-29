// Generated from ui/pages/tv.ts by npm run build.
"use strict";
// QR to this very page, on the listener this screen used, so a
// phone or second TV lands on the same origin.
const scheme = location.protocol === "https:" ? "https" : "http";
document.getElementById("qr").src =
    "/api/qr.svg?path=" + encodeURIComponent("/tv") + "&scheme=" + scheme;
document.getElementById("tv-url").textContent = location.host + "/tv";
// Carry only the requested audio options to the selected clock.
const prefs = new URLSearchParams(location.search);
const audioFlags = ["sound", "voice"].filter(key => prefs.get(key) === "1")
    .map(key => key + "=1").join("&amp;");
function tvItem(t, meta) {
    return `<a class="tv-item" data-search-key="${esc(t.name)}" href="/clock/${t.id}${audioFlags ? "?" + audioFlags : ""}">
    <span>
      <span class="tv-name">${esc(t.name)}</span>
      <span class="badge ${esc(t.status)}">${esc(t.status)}</span>
      <div class="tv-meta">${meta}</div>
    </span>
    <span class="tv-go">Open clock →</span>
  </a>`;
}
async function loadTv() {
    const d = await api("/api/dashboard");
    const items = [];
    for (const t of d.live || []) {
        const level = t.current_level
            ? (t.current_level.is_break ? "Break" : "Level " + t.current_level.play_level_no + " · " + blindsText(t.current_level))
            : "Not started";
        items.push(tvItem(t, `${level} · ${t.players_remaining} players left`));
    }
    for (const t of d.upcoming || []) {
        items.push(tvItem(t, "Scheduled — open the clock to watch it start"));
    }
    document.getElementById("list").innerHTML = items.length
        ? items.join("")
        : `<p class="tv-empty">No tournaments are running or scheduled right now.
         Create one in the admin, and it will appear here automatically.</p>`;
    // Remote-friendly: focus the first (live) tournament so Enter
    // alone opens its clock. Never steal focus once the viewer is
    // navigating.
    if (items.length && document.activeElement === document.body) {
        document.querySelector(".tv-item")?.focus();
    }
}
loadTv().catch(e => showError(document.getElementById("error"), e));
// A tournament created after this screen was opened should show
// up without anyone touching the TV.
setInterval(() => loadTv().catch(() => { }), 15000);
