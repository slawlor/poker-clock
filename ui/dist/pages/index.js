// Generated from ui/pages/index.ts by npm run build.
document.getElementById("nav").innerHTML = nav("Dashboard");
// Module-gated cards: a cash-only deployment gets no tournament
// furniture (the dashboard API already returns empty sections).
loadFeatures().then(async (d) => {
    if (!d.tournaments) {
        for (const id of ["live", "quick-card", "upcoming-card", "recent-card"]) {
            document.getElementById(id).style.display = "none";
        }
        // Cash-only deployment: the dashboard is the cash card, not
        // an empty page. Session detail is admin-only, so a public
        // caller (PIN set, not signed in) gets the link and a note;
        // an admin caller gets the open sessions at a glance.
        if (d.cash) {
            document.getElementById("cash-card").hidden = false;
            const summary = document.getElementById("cash-summary");
            try {
                const sessions = (await api("/api/cash/sessions")).sessions;
                const open = sessions.filter(x => x.status === "open");
                summary.innerHTML = open.length === 0
                    ? (sessions.length === 0
                        ? "No cash sessions yet. Open one to seat players and track buy-ins."
                        : "No session is open right now.")
                    : `<table>
              <tr><th>Open session</th><th class="num">Seated</th>
                  <th class="num">Waitlist</th><th class="num">On table</th></tr>
              ${open.map(x => `<tr>
                <td><a href="/admin/cash?session=${x.id}">${esc(x.name)}</a>
                    <span class="muted">${esc(x.stakes_label || "")}</span></td>
                <td class="num">${x.seated_count}</td>
                <td class="num">${x.waitlist_count}</td>
                <td class="num">${money(x.totals.money_on_table_cents)}</td>
              </tr>`).join("")}
            </table>`;
            }
            catch (_) {
                summary.textContent =
                    "Cash sessions are admin-only; sign in to see and run them.";
            }
        }
    }
    if (!d.seasons)
        document.getElementById("standings-card").style.display = "none";
});
let dashboardSeasonId = null;
let dashboardDate = "";
// Install suggestion: only when the browser offers a prompt (Android /
// desktop Chrome) or on iOS, where it's a manual Share-sheet step.
// Dismissal is remembered; never shown inside the installed app.
(function installCard() {
    const card = document.getElementById("install-card");
    const button = document.getElementById("install-button");
    const dismissed = () => {
        try {
            return localStorage.getItem("pwa-install-dismissed") === "1";
        }
        catch (_) {
            return false;
        }
    };
    function refresh() {
        if (isStandaloneApp() || dismissed()) {
            card.style.display = "none";
            return;
        }
        if (window.__installPrompt) {
            button.style.display = "";
            card.style.display = "";
        }
        else if (isIosDevice()) {
            button.style.display = "none";
            document.getElementById("install-text").textContent =
                "Add Poker Clock — home game manager to this device's home screen: " +
                    "tap Share, then " +
                    "“Add to Home Screen”. The server still runs on your network — " +
                    "this is just a nicer way in.";
            card.style.display = "";
        }
        else {
            card.style.display = "none";
        }
    }
    button.addEventListener("click", async () => {
        const prompt = window.__installPrompt;
        if (!prompt)
            return;
        prompt.prompt();
        const choice = await prompt.userChoice.catch(() => null);
        if (choice && choice.outcome === "accepted") {
            window.__installPrompt = null;
        }
        refresh();
    });
    document.getElementById("install-dismiss").addEventListener("click", () => {
        try {
            localStorage.setItem("pwa-install-dismissed", "1");
        }
        catch (_) { }
        refresh();
    });
    window.addEventListener("pwa-installable", refresh);
    window.addEventListener("pwa-installed", refresh);
    refresh();
})();
function emptyState(glyph, text, href, label) {
    return `<div class="empty"><span class="glyph">${glyph}</span><p>${text}</p>
    ${href ? `<a class="btn" href="${href}">${label}</a>` : ""}</div>`;
}
async function load() {
    const date = localDate();
    const d = await api("/api/dashboard?today=" + date);
    dashboardDate = date;
    dashboardSeasonId = d.season ? d.season.id : null;
    const live = document.getElementById("live");
    if (d.live.length === 0) {
        live.innerHTML = `<section class="card">${emptyState("♠", "No tournament running right now. Pick a profile below to start one.", "/admin/tournaments", "All tournaments")}</section>`;
        window._live = [];
    }
    else {
        live.innerHTML = `<h2 style="margin:0.2rem 0 0.6rem">Happening now</h2>` +
            d.live.map(t => `
      <section class="card hero-card">
        <div class="hero-top">
          <div>
            <span class="big">${esc(t.name)}</span>
            <span class="badge ${esc(t.status)}">${t.hand_for_hand ? "hand for hand" : esc(t.status)}</span>
            <div class="muted">${esc(t.game)} · Level ${t.current_level ? t.current_level.play_level_no : "—"}
              · ${blindsText(t.current_level)}
              ${t.current_level && t.current_level.ante > 0 ? "· ante " + chips(t.current_level.ante) : ""}</div>
          </div>
          <div class="hero-clock" data-countdown="${t.id}">${mmss(t.seconds_remaining)}</div>
        </div>
        <div class="stat-row" style="margin-top:0.8rem">
          <div class="stat"><div class="v">${t.players_remaining} / ${t.unique_players}</div><div class="k">Players left</div></div>
          <div class="stat"><div class="v">${money(t.prize_pool_cents)}</div><div class="k">Prize pool</div></div>
          ${t.bounty_cents > 0 ? `<div class="stat"><div class="v">${money(t.bounty_pool_cents)}</div><div class="k">Bounty pool</div></div>` : ""}
          ${t.house_fee_cents > 0 ? `<div class="stat"><div class="v">${money(t.house_fee_pool_cents)}</div><div class="k">House fees</div></div>` : ""}
          ${t.event_credit_cents > 0 ? `<div class="stat"><div class="v">${money(t.event_credit_pool_cents)}</div><div class="k">Event credit ${t.status === "finished" ? "vested" : t.status === "cancelled" ? "void" : "pending"}</div></div>` : ""}
          <div class="stat"><div class="v">${chips(t.average_stack)}</div><div class="k">Average stack</div></div>
        </div>
        <div class="hero-actions">
          <a class="btn primary" href="/admin/tournaments/${t.id}">Control room</a>
          <a class="btn" href="/clock/${t.id}" target="_blank">TV clock ↗</a>
          <a class="btn" href="/admin/tournaments/${t.id}">Phone remote</a>
          ${t.options.seats_per_table ? `<a class="btn" href="/seat/${t.id}">Find your seat</a>` : ""}
        </div>
        ${t.options.seats_per_table && t.options.seat_qr_enabled !== false ? `
        <div class="seat-qr">
          <img src="${qrSvgUrl("/seat/" + t.id, location.protocol)}" alt="QR code linking to seat lookup">
          <p><b>Find your seat.</b> Players scan this code, type their
            name, and get their table and seat — no login needed.</p>
        </div>` : ""}
      </section>`).join("");
        window._live = d.live.map(t => ({
            id: t.id, remaining: t.seconds_remaining,
            status: t.status, fetchedAt: Date.now(),
        }));
    }
    document.getElementById("quick").innerHTML = d.profiles.length === 0
        ? emptyState("🂡", "No tournament profiles yet.", "/admin/profiles/new", "Create a profile")
        : `<div class="quick-grid">${d.profiles.map(p => {
            const prize = p.buyin_cents - p.bounty_cents - p.promo_cents - (p.house_fee_cents || 0) - (p.event_credit_cents || 0);
            const split = [`<b>${money(p.buyin_cents)}</b>`, money(prize) + " prize",
                p.bounty_cents > 0 ? money(p.bounty_cents) + (p.mystery ? " mystery" : p.progressive ? " progressive bounty" : " bounty") : "",
                p.promo_cents > 0 ? money(p.promo_cents) + " promo" : "",
                p.house_fee_cents > 0 ? money(p.house_fee_cents) + " house fee" : "",
                p.event_credit_cents > 0 ? money(p.event_credit_cents) + " event credit per entry" : "",
            ].filter(Boolean).join(" · ");
            return `<div class="quick-card" data-search-key="${esc(p.name)} ${esc(p.game)}">
          <div><span class="q-name">${esc(p.name)}</span> <span class="tag">${esc(p.game)}</span></div>
          <div class="q-split">${split}</div>
          <div class="q-meta">${chips(p.starting_stack)} stack · ${p.level_mins}-min levels ·
            ${p.reentry_enabled ? "re-entry" : "freezeout"}</div>
          <button class="primary" onclick="quickStart(${p.id}, this)">Start tournament</button>
        </div>`;
        }).join("")}</div>`;
    document.getElementById("upcoming").innerHTML = d.upcoming.length === 0
        ? emptyState("🗓", "No tournaments scheduled.", "/admin/tournaments", "Schedule a tournament")
        : `<table>${d.upcoming.map(t => `<tr>
        <td><a href="/admin/tournaments/${t.id}">${esc(t.name)}</a></td>
        <td>${esc(t.game)}</td>
        <td>${esc(t.scheduled_at || "—")}</td>
        <td class="num">${money(t.buyin_cents)}</td>
        <td class="num"><a href="/clock/${t.id}">clock</a></td>
      </tr>`).join("")}</table>`;
    if (d.season) {
        document.getElementById("standings-title").innerHTML =
            `<a href="/seasons/${d.season.id}">${esc(d.season.name)}</a> standings`;
    }
    const move = m => m === null || m === undefined
        ? '<span class="move-flat" title="First result">new</span>'
        : m > 0 ? `<span class="move-up">▲${m}</span>`
            : m < 0 ? `<span class="move-down">▼${-m}</span>`
                : '<span class="move-flat">—</span>';
    document.getElementById("standings").innerHTML = d.standings_top.length === 0
        ? emptyState("🏆", "No finished tournaments in the current season yet.", "/admin/seasons", "Seasons")
        : `<table>
        <tr><th>#</th><th></th><th>Player</th><th class="num">Points</th><th class="num">Wins</th><th class="num">Net</th></tr>
        ${d.standings_top.map(s => `<tr>
          <td>${s.rank}</td>
          <td>${move(s.movement)}</td>
          <td><a href="/players/${s.player_id}">${esc(s.name)}</a></td>
          <td class="num">${s.points}</td>
          <td class="num">${s.wins}</td>
          <td class="num ${s.net_cents >= 0 ? "pos" : "neg"}">${money(s.net_cents)}</td>
        </tr>`).join("")}
      </table>`;
    document.getElementById("recent").innerHTML = d.recent.length === 0
        ? emptyState("♣", "No finished tournaments yet. Results will land here.", null, "")
        : `<table>
        <tr><th>Tournament</th><th>Date</th><th>Winner</th><th class="num">Entries</th><th class="num">Prize pool</th></tr>
        ${d.recent.map(t => `<tr>
          <td><a href="/admin/tournaments/${t.id}">${esc(t.name)}</a> <span class="muted">${esc(t.game)}</span></td>
          <td>${tournamentDate(t)}</td>
          <td>${esc(t.winner || "—")}</td>
          <td class="num">${t.entries}</td>
          <td class="num">${money(t.prize_pool_cents)}</td>
        </tr>`).join("")}
      </table>`;
}
async function quickStart(profileId, button) {
    button.disabled = true;
    button.textContent = "Creating…";
    try {
        const today = localDate();
        const seasonId = dashboardDate === today ? dashboardSeasonId
            : (await api("/api/dashboard?today=" + today)).season?.id ?? null;
        const d = await post("/api/tournaments", {
            profile_id: profileId,
            season_id: seasonId,
            scheduled_at: today,
        });
        location.href = "/admin/tournaments/" + d.tournament.id;
    }
    catch (e) {
        button.disabled = false;
        button.textContent = "Start tournament";
        showError(document.getElementById("error"), e);
    }
}
// Club branding: drag-and-drop upload with per-surface previews.
async function loadLogo() {
    const d = await api("/api/branding");
    const status = document.getElementById("logo-status");
    const remove = document.getElementById("logo-remove");
    const src = d.has_logo ? "/api/branding/logo?v=" + d.updated_at : null;
    const mark = (cls) => src
        ? `<img src="${src}" alt="">`
        : `<span class="logo-fallback" aria-hidden="true">♠</span>`;
    document.getElementById("logo-previews").innerHTML = [
        ["TV clock", ""], ["Admin nav", ""], ["Print sheet", "print"], ["Favicon", ""],
    ].map(([label, cls]) => `<span class="preview-chip ${cls}">${mark()} ${label}</span>`).join("");
    status.textContent = d.has_logo
        ? d.content_type + " · " + Math.round(d.bytes / 1024) + " KiB"
        : "No logo set — the spade tile is used everywhere.";
    remove.style.display = d.has_logo ? "" : "none";
}
async function uploadLogoFile(file) {
    const error = document.getElementById("logo-error");
    error.textContent = "";
    if (!file)
        return;
    try {
        const response = await fetch("/api/branding/logo", {
            method: "POST",
            headers: { "Content-Type": file.type || "application/octet-stream" },
            body: file,
        });
        const data = await response.json().catch(() => ({}));
        if (!response.ok)
            throw new Error(data.error || "Upload failed");
        await loadLogo();
    }
    catch (e) {
        error.textContent = errorMessage(e);
    }
}
async function removeLogo() {
    if (!confirm("Remove the club logo?"))
        return;
    await del("/api/branding/logo");
    await loadLogo();
}
const drop = document.getElementById("logo-drop");
const fileInput = document.getElementById("logo-file");
drop.addEventListener("click", () => fileInput.click());
drop.addEventListener("keydown", ev => {
    if (ev.key === "Enter" || ev.key === " ") {
        ev.preventDefault();
        fileInput.click();
    }
});
fileInput.addEventListener("change", () => uploadLogoFile(fileInput.files[0]));
for (const ev of ["dragenter", "dragover"]) {
    drop.addEventListener(ev, e => { e.preventDefault(); drop.classList.add("over"); });
}
for (const ev of ["dragleave", "drop"]) {
    drop.addEventListener(ev, e => { e.preventDefault(); drop.classList.remove("over"); });
}
drop.addEventListener("drop", e => uploadLogoFile(e.dataTransfer.files[0]));
setInterval(() => {
    (window._live || []).forEach(t => {
        const el = document.querySelector(`[data-countdown="${t.id}"]`);
        if (!el)
            return;
        let remaining = t.remaining;
        if (t.status === "running") {
            remaining = Math.max(0, t.remaining - (Date.now() - t.fetchedAt) / 1000);
        }
        el.textContent = mmss(Math.ceil(remaining));
    });
}, 500);
load().catch(e => showError(document.getElementById("error"), e));
loadLogo().catch(e => showError(document.getElementById("logo-status"), e));
setInterval(() => load().catch(() => { }), 15000);
