// Generated from ui/pages/admin_cash.ts by npm run build.
document.getElementById("nav").innerHTML = nav("Cash");
const el = document.getElementById.bind(document);
let selected = null;
let detail = null;
let sessionGeneration = 0;
let editingEntry = null;
let editingRevision = null;
let roster = [];
function fail(e) { showError(el("error"), e); }
function netClass(cents) { return cents > 0 ? "pos" : cents < 0 ? "neg" : ""; }
function kindLabel(kind) {
    return { buyin: "Buy-in", topup: "Top-up", cashout: "Cash out",
        adjustment: "Adjustment" }[kind] || kind;
}
function whenText(secs) {
    return secs ? new Date(secs * 1000).toLocaleString() : "—";
}
let mixedEnabled = false;
let seasonsEnabled = false;
let seasonOptions = [];
async function load() {
    const [sessions, players, features] = await Promise.all([
        api("/api/cash/sessions"), api("/api/players"), loadFeatures(),
    ]);
    mixedEnabled = !!features.mixed;
    seasonsEnabled = !!features.seasons;
    if (seasonsEnabled) {
        const seasons = await api("/api/seasons").catch(() => ({ seasons: [] }));
        seasonOptions = seasons.seasons;
    }
    const fetchedAt = performance.now() / 1000;
    fillSeasonSelect("new-season", el("new-season").value);
    roster = players.players;
    el("sessions").innerHTML = sessions.sessions.length === 0
        ? "No cash sessions yet. Open one below."
        : `<table><tr><th>Session</th><th>Status</th><th class="num">Duration</th><th class="num">Seated</th>
       <th class="num">In</th><th class="num">Out</th>
       <th class="num">On table</th><th>Opened</th><th></th></tr>` +
            sessions.sessions.map(s => `<tr>
        <td><b>${esc(s.name)}</b>${s.stakes_label ? ` <span class="muted">${esc(s.stakes_label)}</span>` : ""}${mixedEnabled && s.tournament_id ? ' <span class="badge">mixed night</span>' : ""}</td>
        <td>${esc(s.status)}</td>
        <td class="num"><span data-elapsed-base="${s.elapsed_secs}" data-elapsed-live="${s.status === "open" ? 1 : 0}" data-fetched-at="${fetchedAt}">${cashDurationText(s.elapsed_secs)}</span></td>
        <td class="num">${s.seated_count}/${s.seats}${s.waitlist_count ? ` (+${s.waitlist_count} waiting)` : ""}</td>
        <td class="num">${money(s.totals.in_cents)}</td>
        <td class="num">${money(s.totals.out_cents)}</td>
        <td class="num">${money(s.totals.money_on_table_cents)}</td>
        <td>${whenText(s.opened_at)}</td>
        <td><button class="small" onclick="selectSession(${s.id})">Open</button></td>
      </tr>`).join("") + "</table>";
    if (selected)
        await selectSession(selected, true);
}
function fillSeasonSelect(id, value) {
    const select = el(id);
    select.innerHTML = `<option value="">No season</option>` +
        seasonOptions.map(s => `<option value="${s.id}">${esc(s.name)}</option>`).join("");
    select.value = value == null ? "" : String(value);
    el(id + "-field").hidden = !seasonsEnabled;
}
function seasonName(id) {
    const season = seasonOptions.find(s => s.id === id);
    return season ? season.name : null;
}
// Live timers: session elapsed (opened -> closed/now), seated
// time for players still in a chair (server base + time since
// the fetch), and the hourly rate that follows from it.
function tickTimers() {
    const now = performance.now() / 1000;
    document.querySelectorAll("[data-elapsed-live='1']").forEach(elm => {
        elm.textContent = cashDurationText(Number(elm.dataset.elapsedBase) +
            Math.max(0, now - Number(elm.dataset.fetchedAt)));
    });
    document.querySelectorAll("[data-seated-base]:not([data-hourly-net])").forEach(elm => {
        const secs = Number(elm.dataset.seatedBase) +
            (elm.dataset.seatedLive === "1"
                ? Math.max(0, now - Number(elm.dataset.fetchedAt)) : 0);
        elm.textContent = cashDurationText(secs);
    });
    document.querySelectorAll("[data-hourly-net]").forEach(elm => {
        const secs = Number(elm.dataset.seatedBase) +
            (elm.dataset.seatedLive === "1"
                ? Math.max(0, now - Number(elm.dataset.fetchedAt)) : 0);
        // Same 15-minute floor as the server: no extrapolated
        // rate for a brief stint.
        const net = Number(elm.dataset.hourlyNet);
        elm.textContent = hourlyText(secs >= 900
            ? Math.sign(net) * Math.round(Math.abs(net) * 3600 / Math.floor(secs)) : null);
    });
}
setInterval(tickTimers, 1000);
function sessionBody(prefix) {
    const dollars = (id) => {
        const v = el(prefix + id).value.trim();
        return v === "" ? 0 : dollarsToCents(v);
    };
    const body = {
        name: el(prefix + "name").value.trim(),
        stakes_label: el(prefix + "stakes").value.trim(),
        small_blind_cents: dollars("sb"),
        big_blind_cents: dollars("bb"),
        min_buyin_cents: dollars("min"),
        max_buyin_cents: dollars("max"),
        seats: parseInt(el(prefix + "seats").value) || 9,
        notes: el(prefix + "notes").value.trim(),
    };
    // Only send the season link while seasons are served: with the
    // module off the field is hidden, and omitting it keeps any
    // existing link instead of clearing it by accident.
    if (seasonsEnabled) {
        const season = el(prefix + "season").value;
        body.season_id = season === "" ? null : parseInt(season);
    }
    return body;
}
async function createSession() {
    el("error").textContent = "";
    try {
        const d = await post("/api/cash/sessions", sessionBody("new-"));
        selected = d.id;
        el("new-name").value = "";
        el("new-season").value = "";
        await load();
        el("detail-card").scrollIntoView({ behavior: "smooth" });
    }
    catch (e) {
        fail(e);
    }
}
async function selectSession(id, keepScroll) {
    const generation = ++sessionGeneration;
    if (detail?.id !== id) {
        el("detail-card").hidden = true;
        detail = null;
        ++mixedRequest;
        if (el("chip-rows")?.children)
            clearChipCount();
        cancelEdit();
        for (const field of ["entry-amount", "entry-chips", "entry-note", "counted", "add-seat"]) {
            el(field).value = "";
        }
        el("entry-kind").selectedIndex = 0;
        el("add-waitlist").checked = false;
        el("add-seat").disabled = false;
    }
    selected = id;
    const d = await api(`/api/cash/sessions/${id}`).catch(e => { if (generation === sessionGeneration)
        fail(e); });
    if (!d || generation !== sessionGeneration || selected !== id)
        return;
    renderDetail(d);
    if (!keepScroll)
        el("detail-card").scrollIntoView({ behavior: "smooth" });
}
function renderDetail(d) {
    detail = d;
    el("detail-card").hidden = false;
    el("detail-title").textContent = d.name;
    const blinds = d.small_blind_cents || d.big_blind_cents
        ? `Blinds ${money(d.small_blind_cents)}/${money(d.big_blind_cents)} · ` : "";
    const range = d.min_buyin_cents || d.max_buyin_cents
        ? `Buy-in ${d.min_buyin_cents ? money(d.min_buyin_cents) : "—"}–${d.max_buyin_cents ? money(d.max_buyin_cents) : "—"} · ` : "";
    const linkedSeason = seasonName(d.season_id);
    el("detail-meta").textContent =
        `${d.stakes_label ? d.stakes_label + " · " : ""}${blinds}${range}` +
            `${d.seats} seats · ${d.status} · opened ${whenText(d.opened_at)}` +
            (d.closed_at ? ` · closed ${whenText(d.closed_at)}` : "") +
            (linkedSeason ? ` · season: ${linkedSeason}` : "") +
            (d.notes ? ` · ${d.notes}` : "");
    el("entries-csv").href = `/api/cash/sessions/${d.id}/entries.csv`;
    el("summary-csv").href = `/api/cash/sessions/${d.id}/summary.csv`;
    const fetchedAt = performance.now() / 1000;
    el("detail-totals").innerHTML =
        `<span class="chip">${d.status === "open" ? "Elapsed" : "Duration"} <b><span data-elapsed-base="${d.elapsed_secs}" data-elapsed-live="${d.status === "open" ? 1 : 0}" data-fetched-at="${fetchedAt}">${cashDurationText(d.elapsed_secs)}</span></b></span>` +
            `<span class="chip">Bought in <b>${money(d.totals.in_cents)}</b></span>` +
            `<span class="chip">Cashed out <b>${money(d.totals.out_cents)}</b></span>` +
            `<span class="chip">Money on table <b>${money(d.totals.money_on_table_cents)}</b></span>` +
            (d.totals.adjustment_cents
                ? `<span class="chip">Adjustments <b>${money(d.totals.adjustment_cents)}</b></span>` : "");
    renderBalancing(d.balancing);
    const open = d.status === "open";
    el("open-tools").hidden = !open;
    el("chip-cashout").hidden = !open;
    el("quick-amounts").innerHTML = "Buy-in or top-up " + [...new Set([d.min_buyin_cents, 5000, 10000, d.max_buyin_cents].filter(v => v > 0))].sort((a, b) => a - b)
        .map(v => `<button class="small" onclick="fillBuyin(${v})">${money(v)}</button>`).join("");
    el("corrections").innerHTML = d.corrections.length ? `<table><tr><th>Entry</th><th>Time</th><th>Before</th><th>After</th></tr>` +
        d.corrections.map(c => `<tr><td>#${c.entry_id}</td><td>${whenText(c.at)}</td>
      <td>${money(c.before)} · ${c.before_chips ?? "—"} chips · ${esc(c.before_note)}</td>
      <td>${c.voided ? "Voided" : money(c.after)} · ${c.after_chips ?? "—"} chips · ${esc(c.after_note)}</td></tr>`).join("") + "</table>" : "No changes recorded.";
    el("close-btn").hidden = !open;
    el("reopen-btn").hidden = open;
    el("delete-btn").hidden = d.entries.length > 0;
    const rollup = new Map(d.players.map(p => [p.player_id, p]));
    el("seats").innerHTML = d.seats_list.length === 0
        ? "Nobody seated yet."
        : `<table><tr><th>Seat</th><th>Player</th><th class="num">Seated</th><th class="num">In</th>
       <th class="num">Out</th><th class="num">Net</th><th class="num">Hourly</th><th></th></tr>` +
            d.seats_list.map(s => {
                const p = rollup.get(s.player_id) || {};
                return `<tr><td>${s.seat_no}</td><td><b>${esc(s.name)}</b></td>
          <td class="num"><span data-seated-base="${p.seated_secs || 0}" data-seated-live="${d.status === "open" ? 1 : 0}" data-fetched-at="${fetchedAt}">${cashDurationText(p.seated_secs || 0)}</span></td>
          <td class="num">${money(p.in_cents || 0)}</td>
          <td class="num">${money(p.out_cents || 0)}</td>
          <td class="num ${netClass(p.net_cents || 0)}">${money(p.net_cents || 0)}</td>
          <td class="num ${netClass(p.hourly_cents || 0)}"><span data-hourly-net="${p.net_cents || 0}" data-seated-base="${p.seated_secs || 0}" data-seated-live="${d.status === "open" ? 1 : 0}" data-fetched-at="${fetchedAt}">${hourlyText(p.hourly_cents)}</span></td>
          <td>
            <button class="small" onclick="quickEntry(${s.player_id},'topup')">Top-up</button>
            <button class="small" onclick="quickEntry(${s.player_id},'cashout')">Cash out</button>
            <button class="small" onclick="removeSeat(${s.id})">Remove</button>
          </td></tr>`;
            }).join("") + "</table>";
    el("waitlist").innerHTML = d.waitlist.length === 0
        ? "Waitlist is empty."
        : `<table><tr><th>#</th><th>Player</th><th>Waiting since</th><th></th></tr>` +
            d.waitlist.map(s => `<tr><td>${s.waitlist_pos}</td>
        <td><b>${esc(s.name)}</b></td><td>${whenText(s.joined_at)}</td>
        <td><button class="small" onclick="admitSeat(${s.id})">Admit</button>
            <button class="small" onclick="removeSeat(${s.id})">Remove</button></td>
        </tr>`).join("") + "</table>";
    const inSession = new Set(d.players
        .filter(p => p.seat_status === "seated" || p.seat_status === "waitlist")
        .map(p => p.player_id));
    el("add-player").innerHTML = roster
        .filter(p => !inSession.has(p.id))
        .map(p => `<option value="${p.id}">${esc(playerLabel(p))}</option>`).join("");
    const previousPlayer = el("entry-player").value;
    el("entry-player").innerHTML = d.players
        .map(p => `<option value="${p.player_id}">${esc(playerLabel(p))}</option>`).join("");
    if (d.players.some(p => String(p.player_id) === previousPlayer))
        el("entry-player").value = previousPlayer;
    el("players").innerHTML = d.players.length === 0
        ? "No players yet."
        : `<table><tr><th>Player</th><th>Where</th><th class="num">Seated</th><th class="num">In</th>
       <th class="num">Out</th><th class="num">Adj.</th>
       <th class="num">Net</th><th class="num">Hourly</th></tr>` +
            d.players.map(p => `<tr data-search-key="${esc(playerLabel(p))}">
        <td><b>${esc(p.name)}</b>${p.active ? "" : ' <span class="muted">(inactive)</span>'}</td>
        <td>${p.seat_status === "seated" ? "Seat " + p.seat_no
                : p.seat_status === "waitlist" ? "Waitlist #" + p.waitlist_pos
                    : p.seat_status === "left" ? "Left" : "—"}</td>
        <td class="num"><span data-seated-base="${p.seated_secs}" data-seated-live="${d.status === "open" && p.seat_status === "seated" ? 1 : 0}" data-fetched-at="${fetchedAt}">${cashDurationText(p.seated_secs)}</span></td>
        <td class="num">${money(p.in_cents)}</td>
        <td class="num">${money(p.out_cents)}</td>
        <td class="num">${money(p.adjustment_cents)}</td>
        <td class="num ${netClass(p.net_cents)}"><b>${money(p.net_cents)}</b></td>
        <td class="num ${netClass(p.hourly_cents || 0)}"><span data-hourly-net="${p.net_cents}" data-seated-base="${p.seated_secs}" data-seated-live="${d.status === "open" && p.seat_status === "seated" ? 1 : 0}" data-fetched-at="${fetchedAt}">${hourlyText(p.hourly_cents)}</span></td>
      </tr>`).join("") + "</table>";
    el("entries").innerHTML = d.entries.length === 0
        ? "No entries yet."
        : `<table><tr><th>When</th><th>Player</th><th>Kind</th>
       <th class="num">Amount</th><th class="num">Chips</th><th>Note</th><th></th></tr>` +
            [...d.entries].reverse().map(e => `<tr class="${e.voided_at ? "voided" : ""}">
        <td>#${e.id} · ${whenText(e.created_at)}</td>
        <td>${esc(e.name)}</td>
        <td>${kindLabel(e.kind)}${e.voided_at ? " (voided)" : ""}</td>
        <td class="num">${money(e.amount_cents)}</td>
        <td class="num">${e.chips == null ? "—" : chips(e.chips)}</td>
        <td>${esc(e.note)}${e.edited_at ? ` <span class="muted">(edited ${whenText(e.edited_at)}, was ${money(e.original_amount_cents)})</span>` : ""}</td>
        <td>${open && !e.voided_at
                ? `<button class="small" onclick="editEntry(${e.id})">Edit</button>
             <button class="small" onclick="voidEntry(${e.id})">Void</button>` : ""}</td>
      </tr>`).join("") + "</table>";
    initSettlePanel("cash", `/api/cash/sessions/${d.id}`);
    renderMixed(d);
    el("edit-name").value = d.name;
    el("edit-stakes").value = d.stakes_label;
    el("edit-sb").value = centsToDollars(d.small_blind_cents);
    el("edit-bb").value = centsToDollars(d.big_blind_cents);
    el("edit-min").value = centsToDollars(d.min_buyin_cents);
    el("edit-max").value = centsToDollars(d.max_buyin_cents);
    el("edit-seats").value = d.seats;
    el("edit-notes").value = d.notes;
    fillSeasonSelect("edit-season", d.season_id);
}
function renderBalancing(b) {
    const expected = `Chips on the table should be worth ${money(b.expected_chips_cents)}.`;
    let text;
    if (b.discrepancy_cents == null) {
        text = expected + " Count the chips and check, or close once everyone has cashed out.";
    }
    else if (b.balanced) {
        text = `${expected} Counted ${money(b.counted_chips_cents ?? 0)} — <b class="pos">balances</b>.`;
    }
    else {
        text = `${expected} Counted ${money(b.counted_chips_cents ?? 0)} — ` +
            `<b class="neg">${money(Math.abs(b.discrepancy_cents))} ${b.discrepancy_cents < 0 ? "short" : "over"}</b>.`;
    }
    // Balancing the aggregate count is not settle-ready: stacks
    // still on the table are not allocated to per-player
    // cash-outs, so settle-up carries them as the residual.
    if (b.settle_ready) {
        text += ` <b class="pos">Cashed out</b> — everyone has cashed out individually.`;
    }
    else if (b.seated_count > 0 || b.expected_chips_cents !== 0) {
        text += ` <b class="neg">Cash-outs pending</b> — ` +
            `${b.seated_count} still seated, ${money(b.expected_chips_cents)} on the table ` +
            `not allocated to per-player cash-outs. ` +
            `Record each player's cash-out before closing, or confirm the residual at close.`;
    }
    el("balancing-text").innerHTML = text;
}
async function refresh() {
    await load();
}
async function addSeat() {
    el("error").textContent = "";
    try {
        const waitlist = el("add-waitlist").checked;
        const seat = el("add-seat").value.trim();
        await post(`/api/cash/sessions/${selected}/seats`, {
            player_id: parseInt(el("add-player").value),
            // Seat number and forced waitlist contradict each other;
            // the ticked waitlist box wins and the seat box is cleared.
            seat_no: waitlist || seat === "" ? null : parseInt(seat),
            waitlist,
        });
        el("add-seat").value = "";
        el("add-seat").disabled = false;
        el("add-waitlist").checked = false;
        await refresh();
    }
    catch (e) {
        fail(e);
    }
}
async function admitSeat(seatId) {
    el("error").textContent = "";
    try {
        await post(`/api/cash/sessions/${selected}/seats/${seatId}/admit`, {});
        await refresh();
    }
    catch (e) {
        fail(e);
    }
}
async function removeSeat(seatId) {
    if (!confirm("Remove this player from the session? Their ledger entries stay."))
        return;
    el("error").textContent = "";
    try {
        await del(`/api/cash/sessions/${selected}/seats/${seatId}`);
        await refresh();
    }
    catch (e) {
        fail(e);
    }
}
function quickEntry(playerId, kind) {
    cancelEdit();
    el("entry-amount").value = "";
    el("entry-chips").value = "";
    el("entry-note").value = "";
    el("entry-player").value = playerId;
    el("entry-kind").value = kind;
    el("entry-amount").focus();
}
function editEntry(entryId) {
    const entry = detail.entries.find(e => e.id === entryId);
    if (!entry)
        return;
    editingEntry = entryId;
    editingRevision = entry.revision;
    el("entry-title").textContent = `Edit ${kindLabel(entry.kind).toLowerCase()} — ${entry.name}`;
    el("entry-player").value = entry.player_id;
    el("entry-player").disabled = true;
    el("entry-kind").value = entry.kind;
    el("entry-kind").disabled = true;
    el("entry-amount").value = centsToDollars(entry.amount_cents);
    el("entry-chips").value = entry.chips ?? "";
    el("entry-note").value = entry.note;
    el("entry-save").textContent = "Save edit";
    el("entry-cancel").hidden = false;
    el("entry-amount").focus();
}
function cancelEdit() {
    editingEntry = null;
    editingRevision = null;
    el("entry-title").textContent = "Record entry";
    el("entry-player").disabled = false;
    el("entry-kind").disabled = false;
    el("entry-save").textContent = "Record";
    el("entry-cancel").hidden = true;
}
async function saveEntry() {
    el("error").textContent = "";
    if (!detail || detail.id !== selected)
        return;
    const generation = sessionGeneration;
    const path = `/api/cash/sessions/${selected}/entries`;
    const edit = editingEntry;
    try {
        const chipsValue = el("entry-chips").value.trim();
        const body = {
            player_id: Number(el("entry-player").value),
            kind: el("entry-kind").value,
            amount_cents: dollarsToCents(el("entry-amount").value),
            chips: chipsValue === "" ? null : Number(chipsValue),
            note: el("entry-note").value.trim(),
            confirm: false,
        };
        if (edit)
            body.revision = editingRevision;
        const data = await submitMoney(edit ? path + "/" + edit : path, body, () => generation === sessionGeneration && edit === editingEntry, edit ? "PATCH" : "POST", el("entry-save"));
        if (!data)
            return;
        if (editingEntry)
            cancelEdit();
        if (body.kind === "cashout")
            clearChipCount();
        el("entry-amount").value = "";
        el("entry-chips").value = "";
        el("entry-note").value = "";
        await refresh();
    }
    catch (e) {
        fail(e);
    }
}
async function voidEntry(entryId) {
    const entry = detail?.entries.find(e => e.id === entryId);
    if (!entry || !confirm("Void this entry? It stops counting everywhere; the row stays in the ledger."))
        return;
    el("error").textContent = "";
    try {
        await post(`/api/cash/sessions/${selected}/entries/${entryId}/void`, { revision: entry.revision });
        await refresh();
    }
    catch (e) {
        fail(e);
    }
}
async function checkBalancing() {
    el("error").textContent = "";
    try {
        const generation = sessionGeneration;
        const counted = dollarsToCents(el("counted").value);
        const d = await api(`/api/cash/sessions/${selected}?counted_chips_cents=${counted}`);
        if (generation === sessionGeneration)
            renderBalancing(d.balancing);
    }
    catch (e) {
        fail(e);
    }
}
async function closeSession() {
    el("error").textContent = "";
    if (!detail || detail.id !== selected)
        return;
    const generation = sessionGeneration;
    const path = `/api/cash/sessions/${selected}/close`;
    try {
        const counted = el("counted").value.trim();
        const counted_chips_cents = counted === "" ? null : dollarsToCents(counted);
        for (const confirmed of [false, true]) {
            const res = await fetch(path, {
                method: "POST", headers: { "Content-Type": "application/json" },
                body: JSON.stringify({ counted_chips_cents, confirm: confirmed }),
            });
            const data = await res.json();
            if (generation !== sessionGeneration)
                return;
            if (res.ok) {
                await refresh();
                return;
            }
            if (!confirmed && res.status === 409 && data.requires_confirmation) {
                if (!confirm(data.warnings.join("\n") + "\n\nClose anyway?"))
                    return;
                continue;
            }
            throw new Error(data.error || "HTTP " + res.status);
        }
    }
    catch (e) {
        fail(e);
    }
}
async function reopenSession() {
    if (!confirm("Reopen this session to fix the ledger? Nobody will be seated " +
        "(re-seat players if play resumes), the time spent closed will not " +
        "count toward elapsed or seated time, and the previous chip count " +
        "is cleared."))
        return;
    el("error").textContent = "";
    try {
        await post(`/api/cash/sessions/${selected}/reopen`, {});
        await refresh();
    }
    catch (e) {
        fail(e);
    }
}
async function deleteSession() {
    if (!confirm("Delete this session? Only possible before any money is recorded."))
        return;
    el("error").textContent = "";
    try {
        const generation = sessionGeneration;
        await del(`/api/cash/sessions/${selected}`);
        if (generation !== sessionGeneration)
            return;
        selected = null;
        detail = null;
        el("detail-card").hidden = true;
        delete settlePanels.cash;
        delete settlePanels.mixed;
        await load();
    }
    catch (e) {
        fail(e);
    }
}
async function saveSession() {
    el("error").textContent = "";
    try {
        await api(`/api/cash/sessions/${selected}`, {
            method: "PATCH", body: JSON.stringify(sessionBody("edit-")),
        });
        await refresh();
    }
    catch (e) {
        fail(e);
    }
}
// Mixed night: linked tournament, combined nets and combined
// settle-up for this session — or a link control when unlinked.
// Only while both cash and tournaments are enabled.
let mixedRequest = 0;
async function renderMixed(d) {
    const box = el("mixed-box");
    const request = ++mixedRequest;
    if (!mixedEnabled) {
        box.hidden = true;
        return;
    }
    box.hidden = false;
    const body = el("mixed-body");
    if (!d.tournament_id) {
        delete settlePanels.mixed;
        body.innerHTML = `
      <p>Link a tournament to seat busted players here. Tournament prizes remain separate.</p>
      <div class="row">
        <select id="mixed-link-tournament" data-search="tournaments" style="flex:2;min-width:180px"></select>
        <button onclick="linkTournament()">Link tournament</button>
      </div>`;
        initSearch(body);
        try {
            const tournaments = await api("/api/tournaments");
            if (request !== mixedRequest)
                return;
            el("mixed-link-tournament").innerHTML = tournaments.tournaments
                .map(t => `<option value="${t.id}">${esc(t.name)} (${esc(t.status)})</option>`)
                .join("");
        }
        catch (e) {
            if (request === mixedRequest)
                fail(e);
        }
        return;
    }
    body.innerHTML = "Loading…";
    try {
        const combined = await api(`/api/mixed/cash-sessions/${d.id}/combined`);
        if (request !== mixedRequest)
            return;
        body.innerHTML = `
      <div class="row" style="justify-content:space-between">
        <span>Linked tournament: <b>${esc(combined.tournament_name)}</b>
          <span class="muted">(${esc(combined.tournament_status)})</span></span>
        <span class="row">
          <a class="btn small" href="/admin/tournaments/${combined.tournament_id}">Open control room</a>
          <button class="small" onclick="unlinkTournament(${combined.tournament_id})">Unlink</button>
        </span>
      </div>
      <details><summary>Optional · Deferred payments across both games</summary>\n      ${combined.warnings.length
            ? `<p class="muted">${combined.warnings.map(w => esc(w)).join("<br>")}</p>` : ""}
      <div data-search="players" style="overflow:auto">${combinedNetsHTML(combined.players)}</div>
      ${combined.tournament_final
            ? `<h3>Combined settle up</h3><div id="mixed-settle"></div>`
            : `<p class="muted">Combined settle-up unlocks when the tournament is finalized; the nets above are provisional until then.</p>`}</details>`;
        initSearch(body);
        if (combined.tournament_final) {
            initSettlePanel("mixed", `/api/mixed/cash-sessions/${d.id}`);
        }
        else {
            delete settlePanels.mixed;
        }
    }
    catch (e) {
        if (request === mixedRequest) {
            body.innerHTML = `<span class="error">${esc(errorMessage(e))}</span>`;
        }
    }
}
async function linkTournament() {
    el("error").textContent = "";
    try {
        const tournamentId = parseInt(el("mixed-link-tournament").value);
        if (!tournamentId) {
            fail(new Error("No tournament to link yet."));
            return;
        }
        await post(`/api/mixed/tournaments/${tournamentId}/link`, { cash_session_id: selected });
        await refresh();
    }
    catch (e) {
        fail(e);
    }
}
async function unlinkTournament(tournamentId) {
    if (!confirm("Unlink this session from its tournament? The session and its ledger stay, and the combined checklist stays with the tournament; only the link goes."))
        return;
    el("error").textContent = "";
    try {
        await post(`/api/mixed/tournaments/${tournamentId}/unlink`, { cash_session_id: selected });
        delete settlePanels.mixed;
        await refresh();
    }
    catch (e) {
        fail(e);
    }
}
const wantedSession = parseInt(new URLSearchParams(location.search).get("session"));
if (wantedSession)
    selected = wantedSession;
load().catch(fail);
function fillBuyin(amount) {
    if (editingEntry || !["buyin", "topup"].includes(el("entry-kind").value)) {
        fail(Error("Choose a new buy-in or top-up first."));
        return;
    }
    el("entry-amount").value = centsToDollars(amount);
    el("entry-chips").value = "";
}
function addChipRow(value = "") {
    const row = document.createElement("div");
    row.className = "row";
    row.innerHTML = `<input inputmode="decimal" placeholder="Value ($)" aria-label="Value per chip" value="${esc(value)}" style="width:8rem">
    × <input type="number" min="0" step="1" data-quantity aria-label="Chip quantity" placeholder="Count" style="width:7rem"><span></span>`;
    el("chip-rows").append(row);
}
function totalChips() {
    let count = 0, cents = 0;
    for (const row of el("chip-rows").children) {
        const [value, qty] = row.querySelectorAll("input");
        const amount = dollarsToCents(value.value);
        const n = Number(qty.value);
        if (!qty.validity.valid || !Number.isSafeInteger(n) || n < 0 || amount < 0 || (n && !amount))
            throw Error("Use positive values and whole chip counts.");
        count += n;
        cents += amount * n;
        if (count > 1000000000 || cents > 10000000000)
            throw Error("Check the chip count and values.");
        row.querySelector("span").textContent = money(amount * n);
    }
    return { count, cents };
}
function chipPreview() {
    try {
        const { count, cents } = totalChips();
        el("chip-sum").textContent = chips(count) + " chips · " + money(cents);
    }
    catch (e) {
        el("chip-sum").textContent = errorMessage(e);
    }
}
function clearChipCount() {
    for (const q of el("chip-rows").querySelectorAll("[data-quantity]"))
        q.value = "";
    chipPreview();
}
function useChipCount(cashout) {
    try {
        const { count, cents } = totalChips();
        if (!cashout) {
            el("counted").value = centsToDollars(cents);
            return;
        }
        if (editingEntry || !count)
            throw Error("Finish any edits and enter a nonzero count first.");
        el("entry-kind").value = "cashout";
        el("entry-amount").value = centsToDollars(cents);
        el("entry-chips").value = String(count);
        el("entry-player").focus();
    }
    catch (e) {
        fail(e);
    }
}
el("chip-tool").ontoggle = () => {
    if (!el("chip-rows").children.length) {
        ["0.25", "1", "5", "25", "100"].forEach(addChipRow);
        chipPreview();
    }
};
el("chip-rows").oninput = chipPreview;
