// Generated from ui/pages/admin_tournaments.ts by npm run build.
document.getElementById("nav").innerHTML = nav("Tournaments");
// Set the default before fetching profiles so a slow response cannot
// overwrite a date the host has already chosen.
document.getElementById("f-date").value = localDate();
async function loadForm() {
    // Seasons are a module: with them off /api/seasons 404s, so
    // only fetch (and show) the season picker when enabled —
    // otherwise the whole form failed to populate.
    const features = await loadFeatures();
    const [profiles, seasons] = await Promise.all([
        api("/api/profiles"),
        features.seasons ? api("/api/seasons?today=" + localDate()) : Promise.resolve({ seasons: [] }),
    ]);
    document.getElementById("f-profile").innerHTML = profiles.profiles.map(p => `<option value="${p.id}">${esc(p.name)} — ${money(p.buyin_cents)} ${esc(p.game)}</option>`).join("");
    const selector = document.getElementById("f-profile");
    selector.onchange = () => loadStructure(profiles.profiles[selector.selectedIndex]);
    if (selector.selectedIndex >= 0)
        selector.dispatchEvent(new Event("change"));
    if (features.seasons) {
        document.getElementById("season-field").hidden = false;
        const picker = document.getElementById("f-season");
        picker.innerHTML =
            `<option value="" data-searchable>None</option>` + seasons.seasons.map(s => `<option value="${s.id}">${esc(s.name)}</option>`).join("");
        picker.value = String(seasons.active_season_id ?? "");
    }
}
let tournaments = [];
async function load() {
    const d = await api("/api/tournaments");
    tournaments = d.tournaments;
    document.getElementById("list").innerHTML = d.tournaments.length === 0
        ? "No tournaments yet."
        : `<table>
        <tr><th>Tournament</th><th>Date</th><th>Status</th><th class="num">Entries</th><th class="num">Left</th><th></th><th></th><th></th></tr>
        ${d.tournaments.map((t) => `<tr>
          <td><a href="/admin/tournaments/${t.id}">${esc(t.name)}</a>
              <span class="muted">${esc(t.game)} · ${money(t.buyin_cents)}${t.bounty_cents ? " · " + money(t.bounty_cents) + " bounty" : ""}${t.promo_cents ? " · " + money(t.promo_cents) + " promo" : ""}${t.house_fee_cents ? " · " + money(t.house_fee_cents) + " house fee" : ""}${t.event_credit_cents ? " · " + money(t.event_credit_cents) + " event credit" : ""}</span></td>
          <td>${tournamentDate(t)}
            ${t.created_at == null ? "" : `<br><small class="muted">Created ${esc(new Date(t.created_at * 1000).toLocaleString())}</small>`}</td>
          <td><span class="badge ${esc(t.status)}">${esc(t.status)}</span></td>
          <td class="num">${t.entries}</td>
          <td class="num">${t.players_remaining}</td>
          <td class="num"><a class="btn small" href="/clock/${t.id}">Clock</a></td>
          <td class="num"><button class="small" onclick="duplicate(${t.id}, ${esc(JSON.stringify(t.name))})">Copy</button></td>
          <td class="num">${t.status !== "running" && t.status !== "paused"
            ? `<button class="small danger" onclick="remove(${t.id})">Delete</button>` : ""}</td>
        </tr>`).join("")}
      </table>`;
}
async function duplicate(id, name) {
    if (!confirm("Copy tournament \"" + name + "\"? Settings and structure are copied; entries and results are not. The fresh copy opens in the control room."))
        return;
    try {
        const d = await post("/api/tournaments/" + id + "/duplicate");
        location.href = "/admin/tournaments/" + d.tournament.id;
    }
    catch (e) {
        alert(errorMessage(e));
    }
}
async function remove(id) {
    const t = tournaments.find(t => t.id === id);
    const pool = t?.event_credit_pool_cents || 0;
    let credit = "";
    if (pool > 0 && t.status === "finished") {
        credit = " This erases " + money(pool) + " of vested event credit accrued in it;" +
            " deletion is refused if that would take any player's balance below zero" +
            " (record a correcting positive adjustment first).";
    }
    else if (pool > 0 && t.status === "cancelled") {
        credit = " Its " + money(pool) + " of event credit was already voided by" +
            " cancellation and is not part of any balance.";
    }
    else if (pool > 0) {
        credit = " This erases " + money(pool) + " of pending event credit accrued in it" +
            " (not yet vested).";
    }
    if (!confirm("Delete this tournament and all its entries/results?" + credit))
        return;
    try {
        await del("/api/tournaments/" + id);
        await load();
    }
    catch (e) {
        alert(errorMessage(e));
    }
}
document.getElementById("form").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const seasonVal = document.getElementById("f-season").value;
    try {
        const body = {
            ...structureValues(),
            profile_id: parseInt(document.getElementById("f-profile").value),
            season_id: seasonVal ? parseInt(seasonVal) : null,
            name: document.getElementById("f-name").value,
            scheduled_at: document.getElementById("f-date").value,
        };
        const d = await post("/api/tournaments", body);
        location.href = "/admin/tournaments/" + d.tournament.id;
    }
    catch (e) {
        showError(document.getElementById("error"), e);
    }
});
// Separate catches: a form failure must not overwrite the
// tournament list (or vice versa) depending on race order.
loadForm().catch(e => showError(document.getElementById("error"), e));
load().catch(e => showError(document.getElementById("list"), e));
