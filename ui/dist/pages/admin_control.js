// Generated from ui/pages/admin_control.ts by npm run build.
document.getElementById("nav").innerHTML = nav("Tournaments");
const id = pathId();
document.getElementById("clock-link").href = "/clock/" + id;
document.getElementById("structure-link").href = "/tournaments/" + id + "/structure";
document.getElementById("results-csv-link").href = "/api/tournaments/" + id + "/results.csv";
let state = null;
let serverSkewMs = 0;
let bustVictim = null;
function err(e) { showError(document.getElementById("error"), e); }
let payoutRows = [], payoutRequest = 0;
async function loadPayouts(change) {
    const request = ++payoutRequest;
    const url = `/api/tournaments/${id}/payouts`;
    try {
        const d = await (change ? put(url, change) : api(url));
        if (request !== payoutRequest)
            return;
        payoutRows = d.players;
        document.getElementById("cash-payouts").innerHTML = cashPayoutHTML(d);
        document.getElementById("deferred-tournament").hidden =
            payoutRows.some(p => p.prize_paid || p.bounty_paid_cents);
    }
    catch (e) {
        err(e);
    }
}
function payCash(index, action) {
    const p = payoutRows[index];
    const change = { player_id: p.player_id, revision: p.revision,
        prize_paid: p.prize_paid, bounty_paid_cents: p.bounty_paid_cents };
    if (action === "bounty") {
        const input = prompt(`Total bounty cash already paid to ${p.name} (up to ${money(p.bounty_cents)})`, centsToDollars(p.bounty_paid_cents || p.bounty_cents));
        if (input === null)
            return;
        if (!/^\d+(\.\d{1,2})?$/.test(input.trim()) || dollarsToCents(input) > p.bounty_cents)
            return err(new Error("Enter a valid amount up to the bounty total."));
        change.bounty_paid_cents = dollarsToCents(input);
    }
    else if (action === "undo") {
        if (!confirm(`Clear all cash payment marks for ${p.name}?`))
            return;
        change.prize_paid = false;
        change.bounty_paid_cents = 0;
    }
    else {
        if (!confirm(`Confirm you paid ${money(p.due_cents)} to ${p.name}?`))
            return;
        change.prize_paid = p.prize_cents > 0;
        change.bounty_paid_cents = p.bounty_cents;
    }
    return loadPayouts(change);
}
function clearErr() { document.getElementById("error").textContent = ""; }
let connectionGeneration = 0;
function acceptState(next, generation) {
    if (generation !== connectionGeneration || !next?.id)
        return;
    if (next.revision != null && next.revision <= (window.__rev ?? -1) && ws?.readyState === WebSocket.OPEN)
        return;
    if (next.revision != null)
        window.__rev = next.revision;
    state = next;
    serverSkewMs = next.server_now * 1000 - Date.now();
    render();
    // Either HTTP or the socket can deliver the first copy of a roster change.
    if (next.unique_players !== rosterSize || next.registration_open !== registrationOpen) {
        rosterSize = next.unique_players;
        registrationOpen = next.registration_open;
        refreshDesk();
    }
}
async function act(fn) {
    const generation = connectionGeneration;
    clearErr();
    try {
        const s = await fn();
        acceptState(s, generation);
        return s;
    }
    catch (e) {
        err(e);
        return false;
    }
}
function clock(action) { return act(() => post(`/api/tournaments/${id}/clock`, { action })); }
async function copyTournament() {
    const name = state?.name || "this tournament";
    if (!confirm("Copy tournament \"" + name + "\"? Settings and structure are copied; entries and results are not. The fresh copy opens in the control room."))
        return;
    clearErr();
    try {
        const d = await post("/api/tournaments/" + id + "/duplicate");
        location.href = "/admin/tournaments/" + d.tournament.id;
    }
    catch (e) {
        err(e);
    }
}
function adjust(seconds) { return act(() => post(`/api/tournaments/${id}/clock`, { action: "adjust_seconds", seconds })); }
function entry(playerId, kind) { return act(() => post(`/api/tournaments/${id}/entries`, { player_id: playerId, kind })); }
function surrender(playerId, name) {
    const disposition = {
        prize_pool: "their current bounty is added to the prize pool",
        winner: "their current bounty stays unclaimed for the winner",
        removed: "their current bounty leaves play",
    }[state.options.surrender_bounty || "prize_pool"];
    if (!confirm(name + " surrenders their current stack and re-enters fresh? " +
        "This counts as a re-entry; the bounty resets to its starting value and " +
        disposition + "."))
        return;
    entry(playerId, "surrender");
}
let chipKey = "";
let chipEdits = 0;
const drafts = new Map();
function invalidateDeal() {
    lastDeal = null;
    document.getElementById("deal").replaceChildren();
}
document.getElementById("chip-counts").addEventListener("input", event => {
    const input = event.target;
    const player = state.players.find(p => "chips-" + p.player_id === input.id);
    if (player)
        drafts.set(player.player_id, { saved: player.chip_count, value: input.value });
    chipEdits++;
    invalidateDeal();
});
function renderChipCounts(t) {
    const alive = t.players.filter(p => p.alive);
    const key = JSON.stringify([t.status === "cancelled", t.status === "finished",
        t.total_chips, t.prize_pool_cents, t.payouts, alive.map(p => [p.player_id, p.name, p.chip_count])]);
    if (key === chipKey)
        return; // don't clobber typing on every tick
    chipKey = key;
    for (const [id, draft] of drafts) {
        const player = alive.find(p => p.player_id === id);
        if (!player || player.chip_count !== draft.saved)
            drafts.delete(id);
    }
    invalidateDeal();
    document.getElementById("deal-card").style.display =
        ["finished", "cancelled"].includes(t.status) ? "none" : "";
    document.getElementById("chip-counts").innerHTML = alive.length === 0
        ? "No players still in."
        : `<div><table><tr><th>Player</th><th class="num">Chip count</th><th class="num">Share</th></tr>` +
            alive.map(p => `<tr>
        <td>${esc(p.name)}</td>
        <td class="num"><input type="number" min="0" step="100" style="width:8rem;text-align:right"
          id="chips-${p.player_id}" value="${esc(drafts.get(p.player_id)?.value ?? (p.chip_count || ""))}" placeholder="—"></td>
        <td class="num">${p.chip_count && t.counted_chips
                ? (100 * p.chip_count / t.counted_chips).toFixed(1) + "%" : "—"}</td>
      </tr>`).join("") + `</table></div>` +
            (t.counted_players ? `<p class="muted">Counted: ${chips(t.counted_chips)} chips across ` +
                `${t.counted_players} of ${alive.length} players still in` +
                (t.total_chips ? ` (chips in play: ${chips(t.total_chips)})` : "") + `.</p>` : "");
}
async function saveChipCounts() {
    const counts = [];
    for (const p of state.players.filter(p => p.alive)) {
        const input = document.getElementById("chips-" + p.player_id);
        const count = Number(input.value);
        if (input.validity.badInput || !Number.isSafeInteger(count) || count < 0) {
            err(new Error("Enter a whole, non-negative chip count for " + p.name));
            return false;
        }
        counts.push({ player_id: p.player_id, chips: count });
    }
    return act(() => post(`/api/tournaments/${id}/chip_counts`, { counts }));
}
async function showDeal() {
    const el = document.getElementById("deal");
    try {
        invalidateDeal();
        const edits = chipEdits;
        if (!await saveChipCounts() || edits !== chipEdits)
            return;
        const d = await api(`/api/tournaments/${id}/deal`);
        if (edits !== chipEdits)
            return;
        lastDeal = d;
        el.innerHTML =
            `<p>Remaining prizes: ${d.remaining_payouts_cents.map(money).join(" / ")} ` +
                `(pool ${money(d.remaining_pool_cents)})` +
                (d.bounties_excluded ? " · bounties are not part of the split" : "") + `</p>` +
                (d.chip_count_mismatch
                    ? `<p class="error">Chip counts add up to ${chips(d.total_chips)} but ` +
                        `${chips(d.chips_in_play)} chips are in play — re-record the counts, ` +
                        `or confirm the mismatch when applying.</p>`
                    : "") +
                `<div><table><tr><th>Player</th><th class="num">Chips</th><th class="num">ICM</th>` +
                `<th class="num">Chip chop</th><th class="num">Even</th></tr>` +
                d.players.map(p => `<tr><td>${esc(p.name)}</td><td class="num">${chips(p.chips)}</td>` +
                    `<td class="num">${money(p.icm_cents)}</td><td class="num">${money(p.chip_chop_cents)}</td>` +
                    `<td class="num">${money(p.even_cents)}</td></tr>`).join("") + `</table></div>` +
                (d.can_apply
                    ? `<div class="row" style="margin-top:0.8rem">
             <button class="small primary" onclick="applyDeal('icm')">Apply ICM &amp; finalize</button>
             <button class="small" onclick="applyDeal('chip_chop')">Apply chip chop &amp; finalize</button>
             <button class="small" onclick="applyDeal('even')">Apply even split &amp; finalize</button>
           </div>`
                    : `<p class="muted">Calculator only: deals can't be applied with progressive or mystery bounties.</p>`);
    }
    catch (e) {
        el.innerHTML = `<p class="error">${esc(errorMessage(e))}</p>`;
    }
}
let lastDeal = null;
function applyDeal(method) {
    if (!lastDeal)
        return;
    const mismatch = lastDeal.chip_count_mismatch;
    const warning = mismatch
        ? " Chip counts (" + chips(lastDeal.total_chips) + ") don't match the chips " +
            "in play (" + chips(lastDeal.chips_in_play) + ")."
        : "";
    if (!confirm("Apply the " + method.replace("_", " ") + " deal and finalize the tournament?" + warning + vestingText()))
        return;
    act(() => post(`/api/tournaments/${id}/deal/apply`, { method, proposal_id: lastDeal.proposal_id, confirm_chip_mismatch: !!mismatch }));
}
function undoBust() { return act(() => post(`/api/tournaments/${id}/undo_bust`)); }
function vestingText() {
    const pool = state?.event_credit_pool_cents || 0;
    return pool > 0
        ? " " + money(pool) + " of pending event credit will vest and become redeemable."
        : "";
}
function finalize() {
    if (!confirm("Finalize? Payouts, bounties and points are calculated and locked." + vestingText()))
        return;
    return act(() => post(`/api/tournaments/${id}/finalize`));
}
function cancelTournament() {
    const pool = state?.event_credit_pool_cents || 0;
    const voided = pool > 0
        ? " " + money(pool) + " of pending event credit will be voided and never vest."
        : "";
    if (!confirm("Cancel this tournament? No points or payouts will be recorded." + voided))
        return;
    return act(() => post(`/api/tournaments/${id}/clock`, { action: "cancel" }));
}
function openBust(playerId) {
    const player = state.players.find(p => p.player_id === playerId);
    if (!player?.alive)
        return;
    bustVictim = playerId;
    const name = player.name;
    if (!state.bounty_cents && !state.mystery && !state.options.progressive) {
        // Finishing order still matters, attribution does not.
        return confirmBust(null);
    }
    const amount = state.options.progressive ? player.head_cents : state.bounty_cents;
    document.getElementById("bust-title").textContent =
        "Who busted " + name + "?" + (state.mystery ? " Draw a mystery prize" : state.bounty_cents > 0 ? " (" + money(amount) + " bounty)" : "");
    const hunters = state.players.filter(p => p.alive && p.player_id !== playerId);
    const list = document.getElementById("hunter-list");
    const search = document.querySelector("#bust-modal input[type=search]");
    if (search)
        search.value = "";
    list.innerHTML =
        hunters.map(p => `<button data-search-key="${esc(playerLabel(p))}" onclick="confirmBust(${p.player_id})">${esc(playerLabel(p))}</button>`).join("") +
            (state.options.progressive || state.mystery ? "" : `<button onclick="confirmBust(null)" style="color:var(--muted)">Nobody / split pot / unknown</button>`);
    document.getElementById("bust-modal").showModal();
    list.scrollTop = 0;
}
function closeBust() {
    document.getElementById("bust-modal").close();
    bustVictim = null;
}
function confirmBust(hunterId) {
    const victim = bustVictim;
    const victimName = state.players.find(p => p.player_id === victim)?.name || "Player";
    const hunterName = hunterId
        ? state.players.find(p => p.player_id === hunterId)?.name : null;
    closeBust();
    return act(() => post(`/api/tournaments/${id}/bust`, { player_id: victim, eliminated_by_player_id: hunterId }))
        .then(result => {
        if (result?.undo_token)
            showUndo(victimName + " busted" + (hunterName ? " by " + hunterName : "") +
                (state.bounty_cents > 0 && hunterName ? " · bounty credited" : ""), () => act(() => post(`/api/tournaments/${id}/undo_bust/${result.undo_token}`)));
    });
}
// 12-second undo strip: faster than confirm dialogs at the table.
let undoFn = null, undoTimer = null;
function showUndo(text, fn) {
    document.getElementById("undo-text").textContent = text;
    undoFn = fn || null;
    document.getElementById("undo-action").style.display = fn ? "" : "none";
    document.getElementById("undo-strip").classList.add("show");
    clearTimeout(undoTimer);
    undoTimer = setTimeout(hideUndo, 12000);
}
function hideUndo() {
    document.getElementById("undo-strip").classList.remove("show");
    undoFn = null;
    clearTimeout(undoTimer);
}
function runUndo() {
    const fn = undoFn;
    hideUndo();
    if (fn)
        fn();
}
// Thumb bar + pinned header (phone).
function thumbAdjust() {
    adjust(60).then(ok => { if (ok)
        showUndo("Added 1 minute", () => adjust(-60)); });
}
function thumbNext() {
    clock("next_level").then(ok => {
        if (ok)
            showUndo("Advanced to next level", () => clock("prev_level"));
    });
}
function thumbH4h() {
    if (!state)
        return;
    if (state.hand_for_hand)
        clock("next_hand");
    else
        clock("hand_for_hand_on");
}
function thumbAdd() {
    const card = document.getElementById("register-card");
    card.scrollIntoView({ behavior: "smooth", block: "center" });
    document.getElementById("reg-new").focus();
}
function pinnedMain() {
    if (!state || state.hand_for_hand)
        return;
    if (state.status === "scheduled")
        clock("start");
    else if (state.status === "running")
        clock("pause");
    else if (state.status === "paused")
        clock("resume");
}
let playerFilter = "alive";
function setFilter(f) {
    playerFilter = f;
    if (state)
        renderCards(state);
}
function renderCards(t) {
    for (const f of ["alive", "busted", "all"]) {
        document.getElementById("filter-" + f).classList.toggle("on", f === playerFilter);
    }
    const finished = t.status === "finished";
    const sorted = [...t.players].sort((a, b) => {
        if (a.alive !== b.alive)
            return a.alive ? -1 : 1;
        if (a.alive)
            return (b.chip_count || 0) - (a.chip_count || 0) || a.name.localeCompare(b.name);
        return (a.finish_position || 999) - (b.finish_position || 999);
    });
    const shown = sorted.filter(p => playerFilter === "all" || (playerFilter === "alive") === p.alive);
    document.getElementById("player-cards").innerHTML = shown.length === 0
        ? `<div class="empty"><span class="glyph">♠</span><p>No ${playerFilter} players.</p></div>`
        : shown.map(p => {
            const stack = p.alive && p.chip_count ? chips(p.chip_count)
                : p.alive ? "" : (p.finish_position ? ordinal(p.finish_position) : "out");
            const sub = [
                seatText(t, p),
                p.entries + (p.entries === 1 ? " entry" : " entries"),
                "spent " + money(p.spent_cents),
                p.bounties_won ? "🎯×" + p.bounties_won + " " + money(p.bounty_cents) : "",
                p.alive && t.options.progressive ? money(p.head_cents) + " bounty" : "",
                finished ? "won " + money(p.payout_cents + p.bounty_cents) + " · " + p.points + " pts" : "",
            ].filter(Boolean).join(" · ");
            let actions = "";
            if (!finished && t.status !== "cancelled") {
                if (p.alive) {
                    const third = t.rebuy_open
                        ? `<button onclick="entry(${p.player_id},'rebuy')">Rebuy</button>`
                        : t.addon_enabled && !p.addons
                            ? `<button onclick="entry(${p.player_id},'addon')">Add-on</button>`
                            : t.reentry_open && !t.mystery
                                ? `<button onclick="surrender(${p.player_id}, ${esc(JSON.stringify(p.name))})">Surrender</button>`
                                : `<button disabled title="No rebuy, add-on or surrender available">Rebuy</button>`;
                    actions = `<div class="pc-actions">
            <button class="danger" onclick="openBust(${p.player_id})">Bust out</button>
            ${third}
            <button disabled title="Still in — bust out first">Re-entry</button>
          </div>`;
                }
                else {
                    actions = `<div class="pc-actions">
            <button disabled title="Already out">Bust out</button>
            <button disabled title="Already out">Rebuy</button>
            ${t.reentry_open
                        ? `<button class="primary" onclick="reenter(${p.player_id}, ${esc(JSON.stringify(p.name))})">Re-entry</button>`
                        : `<button disabled title="Re-entry is closed">Re-entry</button>`}
          </div>`;
                }
            }
            return `<div data-search-key="${esc(playerLabel(p))}" class="player-card${p.alive ? "" : " out"}">
        <div class="pc-top">
          <span class="pc-name"><a href="/players/${p.player_id}">${esc(p.name)}</a></span>
          <span class="pc-stack">${stack}</span>
        </div>
        <div class="pc-sub">${sub}</div>
        ${actions}
      </div>`;
        }).join("");
}
function reenter(playerId, name) {
    entry(playerId, "reentry").then(ok => {
        if (ok)
            showUndo(name + " re-entered", null);
    });
}
function renderChips(t) {
    const toBreak = (() => {
        const lvl = t.current_level;
        if (!lvl)
            return null;
        if (lvl.is_break)
            return "on break";
        let count = 1;
        for (const l of t.levels.slice(lvl.level_no)) {
            if (l.is_break)
                return count === 1 ? "break after level" : "break in " + count + " levels";
            count += 1;
        }
        return null;
    })();
    const bubble = t.places_paid > 0 && t.players_remaining === t.places_paid + 1
        ? `<span class="chip warn">bubble · ${t.players_remaining} left, ${t.places_paid} paid</span>`
        : t.places_paid > 0 && t.players_remaining > t.places_paid
            ? `<span class="chip">${t.players_remaining - t.places_paid} from the money</span>`
            : t.places_paid > 0 && t.players_remaining > 0
                ? `<span class="chip">in the money</span>` : "";
    document.getElementById("summary-chips").innerHTML = [
        `<span class="chip">pool <b>${money(t.prize_pool_cents)}</b></span>`,
        t.bounty_cents > 0 ? `<span class="chip">bounties <b>${money(t.bounty_pool_cents)}</b></span>` : "",
        t.promo_cents > 0 ? `<span class="chip">promo <b>${money(t.promo_pool_cents)}</b></span>` : "",
        t.house_fee_cents > 0 ? `<span class="chip">house fees <b>${money(t.house_fee_pool_cents)}</b></span>` : "",
        t.event_credit_cents > 0 ? `<span class="chip">event credit ${t.status === "finished" ? "vested" : t.status === "cancelled" ? "void" : "pending"} <b>${money(t.event_credit_pool_cents)}</b></span>` : "",
        `<span class="chip">avg <b>${chips(t.average_stack)}</b></span>`,
        `<span class="chip">${t.players_remaining} / ${t.unique_players} left</span>`,
        toBreak ? `<span class="chip">${toBreak}</span>` : "",
        bubble,
        t.hand_for_hand ? `<span class="chip danger">hand for hand · hand ${t.h4h_hands + 1}</span>` : "",
        t.clock_notice ? `<span class="chip warn">${esc(t.clock_notice)} <button onclick="clock('dismiss_clock_notice')">Dismiss</button></span>` : "",
    ].filter(Boolean).join("");
}
function setFinish(playerId, current) {
    const name = state.players.find(p => p.player_id === playerId).name;
    const v = prompt("Finish position for " + name + ":", current || "");
    if (v === null)
        return;
    const pos = parseInt(v);
    if (!pos || pos < 1) {
        alert("Enter a position number (1 = winner).");
        return;
    }
    return act(() => post(`/api/tournaments/${id}/set_finish`, { player_id: playerId, position: pos }));
}
const deskPath = `/api/tournaments/${id}/desk`;
const deskAction = body => post(deskPath, body);
let lastSize, arrivalKey, editing;
function syncAppearance(input, options) {
    const key = input.dataset.option;
    input.checked = key === "hide_finish" ? !options[key] : Boolean(options[key]);
}
async function toggleAppearance(input) {
    const key = input.dataset.option;
    input.disabled = true;
    await act(() => deskAction({ action: "appearance", [key]: key === "hide_finish" ? !input.checked : input.checked }));
    syncAppearance(input, state.options);
    input.disabled = false;
}
function drawSeats() {
    const size = document.getElementById("size").valueAsNumber;
    if (state.options.seats_per_table && !confirm("Redraw all seats at random?"))
        return;
    act(() => deskAction({ action: "draw", size }));
}
async function loadArrivals(key) {
    const { arrivals } = await api(deskPath);
    if (key !== arrivalKey)
        return;
    const groups = [false, true].map(waiting => {
        const players = arrivals.filter(p => p.waiting === waiting);
        if (!players.length)
            return "";
        return `<h2>${waiting ? "Waitlist" : "Checked in"} · ${players.length}</h2>` +
            players.map((p, i) => `<p class="row" data-search-key="${esc(p.name)}">${i + 1}. ${esc(p.name)}
      ${state.registration_open ? `<button class="small primary" onclick="admit(${p.player_id})">Buy in · ${money(state.buyin_cents)}</button>
        <button class="small" onclick="arrival(${p.player_id},'${waiting ? "checkin" : "wait"}')">${waiting ? "Check in" : "Waitlist"}</button>` : ""}
      <button class="small" onclick="arrival(${p.player_id},'remove')">Remove</button></p>`).join("");
    });
    document.getElementById("arrivals").innerHTML = groups.join("");
}
function admit(player_id) {
    return act(() => post(`/api/tournaments/${id}/register`, { player_id }));
}
function arrival(player_id, action) {
    return act(() => deskAction({ action, player_id }));
}
function renderDesk(t, live) {
    document.getElementById("desk").hidden = !live;
    if (!live)
        return;
    const size = t.options.seats_per_table;
    if (lastSize !== size) {
        document.getElementById("size").value = String(size || 9);
        lastSize = size;
    }
    document.getElementById("balance").textContent = size ? "Auto-balancing · " + size + " max per table" : "Draw to enable auto-balancing";
    const tables = [];
    for (const player of t.players.filter(p => p.alive && p.seat).sort((a, b) => a.seat - b.seat)) {
        const table = Math.floor((player.seat - 1) / size);
        (tables[table] ??= []).push(((player.seat - 1) % size + 1) + ". " + esc(player.name));
    }
    document.getElementById("seating").innerHTML = tables.map((names, i) => `<p><b>Table ${i + 1}</b> · ${names.join(" · ")}</p>`).join("");
    document.getElementById("seat-lookup").innerHTML = size
        ? `Players find their own seat at <a href="/seat/${t.id}" target="_blank">/seat/${t.id}</a>` +
            (t.options.seat_qr_enabled !== false
                ? " — the QR code for it is on the clock and dashboard."
                : " — the QR code is switched off in clock options.")
        : "";
    const key = t.arrival_revision + "/" + t.registration_open;
    if (key !== arrivalKey) {
        arrivalKey = key;
        loadArrivals(key).catch(e => { arrivalKey = null; err(e); });
    }
}
function editAppearance() {
    document.getElementById("appearance-fields").innerHTML = appearanceFields();
    initSearch(document.getElementById("appearance-fields"));
    loadAppearance(state.options);
    document.getElementById("appearance-error").textContent = "";
    document.getElementById("appearance-dialog").showModal();
}
document.getElementById("appearance-form").onsubmit = async (ev) => {
    ev.preventDefault();
    try {
        const generation = connectionGeneration;
        const updated = await deskAction({ action: "appearance", ...appearanceValues() });
        document.getElementById("appearance-dialog").close();
        acceptState(updated, generation);
    }
    catch (e) {
        showError(document.getElementById("appearance-error"), e);
    }
};
function editLevel(row) {
    const { play_level_no, ...original } = state.levels[row - 1];
    editing = { action: "edit_level", row, original };
    document.getElementById("edit-title").textContent = original.is_break ? "Edit break" : "Edit level " + play_level_no;
    document.getElementById("edit-minutes").value = String(original.duration_secs / 60);
    document.getElementById("edit-small").value = String(original.small_blind);
    document.getElementById("edit-big").value = String(original.big_blind);
    document.getElementById("edit-ante").value = String(original.ante);
    const fields = document.getElementById("edit-blinds");
    fields.disabled = fields.hidden = original.is_break;
    document.getElementById("edit-error").textContent = "";
    document.getElementById("level-dialog").showModal();
}
document.getElementById("level-form").onsubmit = async (ev) => {
    ev.preventDefault();
    const number = key => document.getElementById("edit-" + key).valueAsNumber;
    try {
        const generation = connectionGeneration;
        const updated = await deskAction({ ...editing, duration_secs: Math.round(60 * number("minutes")),
            small_blind: number("small"), big_blind: number("big"), ante: number("ante") });
        document.getElementById("level-dialog").close();
        acceptState(updated, generation);
    }
    catch (e) {
        showError(document.getElementById("edit-error"), e);
    }
};
function renderRegistration(t) {
    document.getElementById("register-card").style.display = t.registration_open ? "" : "none";
    const count = document.getElementById("registration-count");
    const label = `${t.unique_players} registered · ${t.total_entries} ${t.total_entries === 1 ? "entry" : "entries"}`;
    if (count.textContent !== label)
        count.textContent = label;
}
function render() {
    if (!state)
        return;
    const t = state;
    document.title = t.name + " — Control room";
    document.getElementById("title").textContent = t.name + (t.rotation ? " · " + t.rotation.current + " → " + t.rotation.next : "");
    document.getElementById("subtitle").textContent =
        t.game + " · " + money(t.buyin_cents) + " buy-in · " + chips(t.starting_stack) + " stack" +
            (t.bounty_cents > 0 ? " · " + money(t.bounty_cents) + (t.mystery ? " mystery bounty" : t.options.progressive ? " progressive bounty" : " bounty") : "") +
            (t.promo_cents > 0 ? " · " + money(t.promo_cents) + " promo" : "") +
            (t.house_fee_cents > 0 ? " · " + money(t.house_fee_cents) + " house fee" : "") +
            (t.event_credit_cents > 0 ? " · " + money(t.event_credit_cents) + " event credit per entry" : "") +
            (t.scheduled_at ? " · " + t.scheduled_at : "");
    const lvl = t.current_level;
    document.getElementById("c-level").textContent =
        lvl ? (lvl.is_break ? "Break" : "Level " + lvl.play_level_no) : "—";
    document.getElementById("c-blinds").textContent = blindsText(lvl);
    document.getElementById("c-next").textContent = t.next_level
        ? "Next: " + (t.next_level.is_break ? "Break" : blindsText(t.next_level))
        : "Final level";
    const statusEl = document.getElementById("c-status");
    statusEl.textContent = t.hand_for_hand ? "hand for hand" : t.status;
    statusEl.className = "badge " + (t.hand_for_hand ? "paused" : t.status);
    document.querySelectorAll("#clock-controls button").forEach(b => {
        b.style.display = (b.dataset.show || "").split(" ").includes(t.status) ? "" : "none";
    });
    // Hand-for-hand overrides the normal pause/resume affordances: the
    // timer stays frozen until the mode is turned off.
    const h4hOn = document.getElementById("h4h-on");
    const h4hNext = document.getElementById("h4h-next");
    const h4hOff = document.getElementById("h4h-off");
    const h4hNote = document.getElementById("h4h-note");
    h4hOn.style.display = !t.hand_for_hand && ["running", "paused"].includes(t.status) ? "" : "none";
    h4hNext.style.display = t.hand_for_hand ? "" : "none";
    h4hNext.textContent = "Next hand (" + (t.h4h_hands + 1) + ")";
    h4hOff.style.display = t.hand_for_hand ? "" : "none";
    h4hNote.style.display = t.hand_for_hand ? "" : "none";
    if (t.hand_for_hand) {
        h4hNote.textContent = "🤚 Hand for hand — clock paused, " + t.h4h_hands +
            " hand" + (t.h4h_hands === 1 ? "" : "s") + " completed. " +
            "Press Next hand as each hand finishes; ending the mode resumes the clock if it was running.";
        document.querySelectorAll('#clock-controls button[data-show]').forEach(b => {
            if (b.id !== "h4h-on") {
                const action = b.getAttribute("onclick") || "";
                if (action.includes("'resume'") || action.includes("'pause'") || action.includes("'start'")) {
                    b.style.display = "none";
                }
            }
        });
    }
    const live = t.status !== "finished" && t.status !== "cancelled";
    document.getElementById("appearance-button").hidden = !live;
    for (const input of document.querySelectorAll("input[data-option]")) {
        input.parentElement.style.display = live ? "" : "none";
        if (!input.disabled)
            syncAppearance(input, t.options);
    }
    renderDesk(t, live);
    document.getElementById("chip-info").textContent = chipText(t);
    document.getElementById("finish-help").hidden = t.options.progressive || !!t.mystery;
    const pool = document.getElementById("mystery-info");
    pool.hidden = !t.mystery;
    if (t.mystery) {
        const prizes = Object.entries(t.mystery.remaining).map(([amount, count]) => count + " × " + money(Number(amount)));
        pool.textContent = [lastDraw(t), prizes.length ? "Remaining prizes · " + prizes.join(" · ") : ""].filter(Boolean).join("  /  ");
    }
    renderRegistration(t);
    document.getElementById("undo-btn").style.display = live ? "" : "none";
    document.getElementById("finalize-btn").style.display = live ? "" : "none";
    document.getElementById("settle-card").style.display =
        t.status === "finished" ? "" : "none";
    if (t.status === "finished") {
        loadPayouts();
        initSettlePanel("tournament", `/api/tournaments/${id}`);
    }
    maybeLoadMixed(t);
    document.getElementById("cancel-btn").style.display = live ? "" : "none";
    document.getElementById("s-left").textContent = t.players_remaining + " / " + t.unique_players;
    document.getElementById("s-entries").textContent =
        t.total_entries + (t.reentries ? " (" + t.reentries + " re)" : "") +
            (t.rebuys ? " +" + t.rebuys + " rb" : "") + (t.addons ? " +" + t.addons + " ao" : "");
    document.getElementById("s-pool").textContent = money(t.prize_pool_cents) +
        (t.bounty_cents > 0 ? " + " + money(t.bounty_pool_cents) + " bounties" : "") +
        (t.promo_cents > 0 ? " + " + money(t.promo_pool_cents) + " promo" : "") +
        (t.house_fee_cents > 0 ? " + " + money(t.house_fee_pool_cents) + " house fees" : "") +
        (t.event_credit_cents > 0 ? " + " + money(t.event_credit_pool_cents) + " event credit" : "");
    document.getElementById("s-avg").textContent = chips(t.average_stack);
    document.getElementById("s-paid").textContent = String(t.places_paid);
    const windows = [registrationText(t)];
    if (t.reentry_open)
        windows.push("re-entry open");
    if (t.rebuy_open)
        windows.push("rebuys open");
    document.getElementById("windows").textContent = live
        ? windows.join(" · ") : "";
    // Players table
    const finished = t.status === "finished";
    document.getElementById("players").innerHTML = t.players.length === 0
        ? "No players registered yet."
        : `<table>
        <tr><th>Player</th><th class="num">Finish</th><th class="num">Entries</th>
            <th class="num">Spent</th>${t.bounty_cents ? '<th class="num">Bounties</th>' : ""}
            ${finished ? '<th class="num">Payout</th><th class="num">Points</th>' : "<th></th>"}</tr>
        ${t.players.map(p => `<tr data-search-key="${esc(playerLabel(p))}" class="${p.alive ? "" : "busted"}">
          <td><a href="/players/${p.player_id}">${esc(p.name)}</a>
              ${seatText(t, p)} ${p.alive && t.options.progressive ? " · " + money(p.head_cents) + " bounty" : ""}
              ${p.alive ? "" : '<span class="badge">out</span>'}</td>
          <td class="num">${p.finish_position || "—"}</td>
          <td class="num">${p.entries}${p.reentries ? " (" + p.reentries + " re)" : ""}${p.surrenders ? " (" + p.surrenders + " surr)" : ""}${p.rebuys ? " +" + p.rebuys + " rb" : ""}${p.addons ? " +ao" : ""}</td>
          <td class="num">${money(p.spent_cents)}</td>
          ${t.bounty_cents ? `<td class="num">${p.bounties_won ? "🎯×" + p.bounties_won + " " + money(p.bounty_cents) : "—"}</td>` : ""}
          ${finished
            ? `<td class="num">${money(p.payout_cents + p.bounty_cents)}</td><td class="num">${p.points}</td>`
            : `<td class="num" style="white-space:nowrap">
                ${p.alive && t.rebuy_open ? `<button class="small" onclick="entry(${p.player_id},'rebuy')">Rebuy</button>` : ""}
                ${p.alive && t.addon_enabled && !p.addons ? `<button class="small" onclick="entry(${p.player_id},'addon')">Add-on</button>` : ""}
                ${!p.alive && t.reentry_open ? `<button class="small primary" onclick="entry(${p.player_id},'reentry')">Re-enter</button>` : ""}
                ${p.alive && t.reentry_open && !t.mystery ? `<button class="small" title="Surrender stack and re-enter fresh" onclick="surrender(${p.player_id}, ${esc(JSON.stringify(p.name))})">Surrender + re-enter</button>` : ""}
                ${p.alive ? `<button class="small danger" onclick="openBust(${p.player_id})">Bust</button>` : ""}
                ${t.options.progressive || t.mystery ? "" : `<button class="small" title="Set finish position" onclick="setFinish(${p.player_id}, ${p.finish_position || "null"})">✎</button>`}
              </td>`}
        </tr>`).join("")}
      </table>`;
    renderChipCounts(t);
    renderCards(t);
    renderChips(t);
    const thumbH4h = document.getElementById("thumb-h4h");
    thumbH4h.classList.toggle("h4h-on", t.hand_for_hand);
    thumbH4h.textContent = t.hand_for_hand
        ? "Next hand (" + (t.h4h_hands + 1) + ")" : "Hand-for-hand";
    thumbH4h.disabled = !t.hand_for_hand && !["running", "paused"].includes(t.status);
    const thumbAdd = document.getElementById("thumb-add");
    thumbAdd.disabled = !t.registration_open;
    thumbAdd.title = t.registration_open ? "" : "Registration is closed";
    document.getElementById("p-blinds").textContent =
        (lvl ? (lvl.is_break ? "Break" : "Level " + lvl.play_level_no) : "—") +
            " · " + blindsText(lvl);
    const pMain = document.getElementById("p-main");
    pMain.textContent = t.hand_for_hand ? "🤚"
        : t.status === "scheduled" ? "▶ Start"
            : t.status === "running" ? "⏸ Pause"
                : t.status === "paused" ? "▶ Resume" : "—";
    pMain.disabled = t.hand_for_hand || !["scheduled", "running", "paused"].includes(t.status);
    pMain.title = t.hand_for_hand ? "Hand for hand — clock paused" : "";
    document.getElementById("payouts").innerHTML = t.payouts.length === 0
        ? "No entries yet."
        : `<table>${t.payouts.map(p => `<tr><td>${ordinal(p.place)}</td><td class="num">${money(p.amount_cents)}</td></tr>`).join("")}</table>`;
    document.getElementById("levels").innerHTML =
        `<table>${t.levels.map(l => `<tr${lvl && l.level_no === lvl.level_no ? ' style="color:var(--accent);font-weight:700"' : ""}>
        <td>${l.is_break ? "☕" : "L" + l.play_level_no}</td>
        <td>${l.is_break ? "Break" : blindsText(l)}</td>
        <td class="num">${durationText(l.duration_secs)}</td>
        <td>${live && lvl && l.level_no > lvl.level_no ? `<button class="small" onclick="editLevel(${l.level_no})">Edit</button>` : ""}</td>
      </tr>`).join("")}</table>`;
    tick();
}
function ordinal(n) {
    const s = ["th", "st", "nd", "rd"], v = n % 100;
    return n + (s[(v - 20) % 10] || s[v] || s[0]);
}
function tick() {
    if (!state)
        return;
    showCurrentTime(state.options, Date.now() + serverSkewMs);
    let remaining = state.seconds_remaining;
    if (state.status === "running" && state.level_ends_at) {
        remaining = Math.max(0, state.level_ends_at - (Date.now() + serverSkewMs) / 1000);
    }
    document.getElementById("milestones").textContent = milestones(state, remaining);
    document.getElementById("c-time").textContent = mmss(Math.ceil(remaining));
    document.getElementById("p-time").textContent = mmss(Math.ceil(remaining));
}
setInterval(tick, 250);
async function loadRegisterOptions() {
    const d = await api("/api/players");
    const registered = new Set((state ? state.players : []).map(p => p.player_id));
    const select = document.getElementById("reg-player");
    const old = select.value;
    select.innerHTML =
        `<option value="">— existing player —</option>` +
            d.players.filter((p) => !registered.has(p.id))
                .map(p => `<option value="${p.id}">${esc(playerLabel(p))}</option>`)
                .join("");
    if (old && !registered.has(Number(old)))
        select.value = old;
}
// Picking an existing player and quick-adding a name are mutually exclusive.
document.getElementById("reg-player").onchange = () => {
    document.getElementById("reg-new").value = "";
};
document.getElementById("reg-new").oninput = () => {
    document.getElementById("reg-player").value = "";
};
document.getElementById("register-form").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const pid = document.getElementById("reg-player").value;
    const name = document.getElementById("reg-new").value.trim();
    if (!pid && !name) {
        err(new Error("Pick a player or type a new name."));
        return;
    }
    const action = ev.submitter?.value || "register";
    const player = name ? { name } : { player_id: parseInt(pid) };
    const saved = await act(() => action === "register" ? post(`/api/tournaments/${id}/register`, player) : deskAction({ action, ...player }));
    if (saved)
        ev.target.reset();
});
// Live sync over WebSocket so multiple admins/screens agree.
let rosterSize, registrationOpen;
let ws, reconnectMs = 1000;
function connect() {
    const proto = location.protocol === "https:" ? "wss:" : "ws:";
    ws = new WebSocket(proto + "//" + location.host + "/ws/tournaments/" + id);
    ws.onopen = () => { connectionGeneration++; window.__rev = -1; reconnectMs = 1000; };
    ws.onmessage = (ev) => {
        try {
            const data = JSON.parse(ev.data);
            if (data.error) {
                err(new Error(data.error));
                return;
            }
            acceptState(data, connectionGeneration);
        }
        catch (_) { }
    };
    ws.onclose = () => { connectionGeneration++; setTimeout(connect, reconnectMs); reconnectMs = Math.min(reconnectMs * 2, 10000); };
    ws.onerror = () => { try {
        ws.close();
    }
    catch (_) { } };
}
connect();
// Cast picker: only while the casting module is enabled; the
// server 404s /api/cast/… otherwise.
loadFeatures().then(async (features) => {
    if (!features.casting)
        return;
    document.getElementById("cast-card").hidden = false;
    await renderCastPicker(document.getElementById("cast-picker"), { tournamentId: parseInt(id, 10) });
}).catch(() => { });
// Mixed night: linked cash session(s), one-tap seating for
// busted players, combined nets and combined settle-up. Only
// while both cash and tournaments are enabled (features.mixed);
// the server 404s /api/mixed/… otherwise.
let mixedData = null;
let mixedKey = "";
function maybeLoadMixed(t) {
    const key = t.status + "|" +
        t.players.filter(p => !p.alive).map(p => p.player_id).join(",");
    if (key === mixedKey)
        return;
    mixedKey = key;
    loadMixed().catch(() => { });
}
async function loadMixed() {
    const features = await loadFeatures();
    const card = document.getElementById("mixed-card");
    if (!features.mixed) {
        card.hidden = true;
        return;
    }
    card.hidden = false;
    mixedData = await api(`/api/mixed/tournaments/${id}`);
    renderMixed();
}
function renderMixed() {
    const d = mixedData;
    if (!d || !state)
        return;
    const busted = state.players.filter(p => !p.alive);
    const finished = state.status === "finished";
    document.getElementById("mixed-body").innerHTML =
        d.linked_sessions.length === 0
            ? "<p>No cash session linked yet. Open one below, or link an existing session.</p>"
            : d.linked_sessions.map(session => `
        <div style="margin-bottom:1.2rem">
          <div class="row" style="justify-content:space-between">
            <b>${esc(session.name)}</b>
            <span class="row">
              <span class="muted">${esc(session.status)} · ${session.seated_count}/${session.seats} seated${session.waitlist_count ? ` (+${session.waitlist_count} waiting)` : ""}</span>
              <a class="btn small" href="/admin/cash?session=${session.id}">Open cash page</a>
              <button class="small" onclick="unlinkCash(${session.id}, ${esc(JSON.stringify(session.name))})">Unlink</button>
            </span>
          </div>
          ${session.status === "open" ? `
          <h3>Busted players</h3>
          ${busted.length === 0 ? "<p class=\"muted\">Nobody has busted yet.</p>"
                : `<div data-search="busted players"><table>${busted.map(p => `<tr>
                <td>${esc(p.name)}${p.finish_position ? ` <span class="muted">(${ordinal(p.finish_position)})</span>` : ""}</td>
                <td class="num">${session.player_ids.includes(p.player_id)
                    ? '<span class="muted">in the cash game</span>'
                    : `<button class="small primary" onclick="seatInCash(${session.id}, ${p.player_id}, ${esc(JSON.stringify(p.name))})">${d.linked_sessions.length > 1 ? "Seat in " + esc(session.name) : "Seat in cash"}</button>`}</td>
              </tr>`).join("")}</table></div>`}` : ""}
        </div>`).join("") +
                // One combined view for the whole night: the tournament
                // net counted once plus every linked session's cash nets,
                // and one combined checklist — not one per session.
                `<details><summary>Optional · Deferred payments across both games</summary><h3>Combined nets${d.linked_sessions.length > 1
                    ? " (tournament + all linked cash sessions)" : ""}</h3>
       <div id="mixed-combined" data-search="players" class="muted" style="overflow:auto">Loading…</div>
       ${finished
                    ? `<h3>Combined settle up</h3><div id="mixed-settle"></div>`
                    : `<p class="muted">Combined settle-up unlocks when the tournament is finalized.</p>`}</details>`;
    initSearch(document.getElementById("mixed-body"));
    const linkRow = document.getElementById("mixed-link-row");
    linkRow.hidden = d.available_sessions.length === 0;
    document.getElementById("mixed-link-select").innerHTML =
        d.available_sessions.map(session => `<option value="${session.id}">${esc(session.name)} (${esc(session.status)})</option>`).join("");
    if (d.linked_sessions.length > 0) {
        // Any linked session addresses the same aggregate night.
        const first = d.linked_sessions[0];
        loadCombined(first.id);
        if (finished) {
            initSettlePanel("mixed", `/api/mixed/cash-sessions/${first.id}`);
        }
    }
}
async function loadCombined(sessionId) {
    const box = document.getElementById("mixed-combined");
    if (!box)
        return;
    try {
        const d = await api(`/api/mixed/cash-sessions/${sessionId}/combined`);
        box.innerHTML =
            (d.warnings.length
                ? `<p class="muted">${d.warnings.map(w => esc(w)).join("<br>")}</p>` : "") +
                combinedNetsHTML(d.players);
    }
    catch (e) {
        box.innerHTML = `<span class="error">${esc(errorMessage(e))}</span>`;
    }
}
async function openLinkedCash() {
    clearErr();
    const dollars = elId => {
        const v = document.getElementById(String(elId)).value.trim();
        return v === "" ? 0 : dollarsToCents(v);
    };
    try {
        const session = await post(`/api/mixed/tournaments/${id}/cash-sessions`, {
            name: document.getElementById("mixed-new-name").value.trim(),
            stakes_label: document.getElementById("mixed-new-stakes").value.trim(),
            min_buyin_cents: dollars("mixed-new-min"),
            max_buyin_cents: dollars("mixed-new-max"),
            seats: parseInt(document.getElementById("mixed-new-seats").value) || 9,
        });
        document.getElementById("mixed-new-name").value = "";
        showUndo("Linked cash session \"" + session.name + "\" opened", null);
        await loadMixed();
    }
    catch (e) {
        err(e);
    }
}
async function linkExistingCash() {
    clearErr();
    try {
        await post(`/api/mixed/tournaments/${id}/link`, {
            cash_session_id: parseInt(document.getElementById("mixed-link-select").value),
        });
        await loadMixed();
    }
    catch (e) {
        err(e);
    }
}
async function unlinkCash(sessionId, name) {
    if (!confirm("Unlink \"" + name + "\" from this tournament? The session and its ledger stay, and the combined checklist stays with the tournament; only the link goes."))
        return;
    clearErr();
    try {
        await post(`/api/mixed/tournaments/${id}/unlink`, { cash_session_id: sessionId });
        delete settlePanels.mixed;
        await loadMixed();
    }
    catch (e) {
        err(e);
    }
}
async function seatInCash(sessionId, playerId, name, confirmWarnings, buyinCents) {
    const session = mixedData?.linked_sessions.find(s => s.id === sessionId);
    let buyin = buyinCents;
    if (buyin === undefined) {
        const entered = prompt(`Buy-in for ${name} in ${session ? session.name : "the cash game"} ($, blank = seat only):`, session && session.min_buyin_cents ? centsToDollars(session.min_buyin_cents) : "");
        if (entered === null)
            return;
        try {
            buyin = entered.trim() === "" ? null : dollarsToCents(entered);
        }
        catch (e) {
            err(e);
            return;
        }
        if (buyin !== null && !(buyin > 0)) {
            err(new Error("Enter a positive buy-in, or leave it blank."));
            return;
        }
    }
    clearErr();
    try {
        const res = await fetch(`/api/mixed/tournaments/${id}/cash-sessions/${sessionId}/seat-busted`, {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({
                player_id: playerId, buyin_cents: buyin,
                confirm: !!confirmWarnings,
            }),
        });
        const data = await res.json().catch(() => ({}));
        if (res.status === 409 && data.requires_confirmation) {
            if (confirm(data.warnings.join("\n") + "\n\nRecord anyway?")) {
                return seatInCash(sessionId, playerId, name, true, buyin);
            }
            return;
        }
        if (!res.ok)
            throw new Error(data.error || "HTTP " + res.status);
        showUndo(name + (data.seat_status === "seated"
            ? " seated in cash (seat " + data.seat_no + ")"
            : " on the cash waitlist (#" + data.waitlist_pos + ")") +
            (data.buyin_recorded ? " · buy-in " + money(data.buyin_cents) : "") +
            (data.note ? " · " + data.note : ""), null);
        await loadMixed();
    }
    catch (e) {
        err(e);
    }
}
// Host credit for entered players (admin-only endpoint; balances are
// never part of the public tournament state or clock feed).
let creditRequest = 0;
async function loadCredit() {
    const request = ++creditRequest;
    const features = await loadFeatures();
    if (!features.credit)
        return;
    document.getElementById("credit-card").style.display = "";
    const box = document.getElementById("credit-accounts");
    try {
        const d = await api(`/api/tournaments/${id}/credit`);
        if (request !== creditRequest)
            return;
        box.innerHTML = d.accounts.length === 0
            ? "No entered players yet."
            : `<table><tr><th>Player</th><th class="num">Balance</th><th>Status</th><th></th></tr>` +
                d.accounts.map(a => `<tr>
          <td>${esc(a.name)}</td>
          <td class="num">${money(a.balance_cents)}</td>
          <td>${a.status === "owes_host" ? '<span class="neg">Owes host</span>'
                    : a.status === "on_deposit" ? '<span class="pos">On deposit</span>' : "Square"}
            ${a.overdue ? ' <span class="badge paused">overdue</span>' : ""}</td>
          <td class="row">
            <button class="small" onclick="creditAction(${a.player_id}, 'borrow', ${esc(JSON.stringify(a.name))})">Borrow</button>
            <button class="small" onclick="creditAction(${a.player_id}, 'repayment', ${esc(JSON.stringify(a.name))})">Paid back</button>
            <button class="small" onclick="creditAction(${a.player_id}, 'withdrawal', ${esc(JSON.stringify(a.name))})">Withdraw</button>
          </td></tr>`).join("") + "</table>";
    }
    catch (e) {
        if (request === creditRequest)
            box.innerHTML = `<span class="error">${esc(errorMessage(e))}</span>`;
    }
}
async function creditAction(playerId, kind, name) {
    const labels = { borrow: "Borrow", repayment: "Paid back", deposit: "Deposit", withdrawal: "Withdraw" };
    const entered = prompt(`${labels[kind]} — amount for ${name}:`);
    if (entered == null)
        return;
    clearErr();
    try {
        const cents = dollarsToCents(entered);
        if (cents <= 0)
            throw new Error("Enter a positive amount.");
        const data = await submitMoney(`/api/credit/players/${playerId}/transactions`, { kind, amount_cents: cents, tournament_id: Number(id) }, () => true);
        if (!data)
            return;
        if (data.reminder)
            alert(data.reminder);
        await loadCredit();
    }
    catch (e) {
        err(e);
    }
}
function refreshDesk() {
    if (document.hidden || !state)
        return;
    if (state.registration_open)
        loadRegisterOptions().catch(() => { });
    loadCredit().catch(() => { });
}
window.addEventListener("focus", refreshDesk);
document.addEventListener("visibilitychange", refreshDesk);
setInterval(refreshDesk, 30000);
