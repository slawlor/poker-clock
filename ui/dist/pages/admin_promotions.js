// Generated from ui/pages/admin_promotions.ts by npm run build.
const el = document.getElementById.bind(document);
el("nav").innerHTML = nav("Promotions");
let book, players = [], events = [];
let offset = 0, busy = false;
let chosen = [];
let weights = new Map();
let pendingDraw = null;
const fund = () => book.funds.find(f => f.id === Number(el("fund").value));
const playerName = (id) => players.find(p => p.id === id)?.name || "Player #" + id;
const now = () => Math.floor(Date.now() / 1000 + offset);
function fail(e) {
    showError(el("promo-error"), e);
    el("promo-error").scrollIntoView({ block: "center" });
}
function period(r) {
    return !r.first_end || now() < r.first_end ? 0 : 1 + Math.floor((now() - r.first_end) / (r.interval_minutes * 60));
}
function leaders(f, round) {
    let best = [], score = "";
    for (const c of f.claims.filter(c => c.round === round)) {
        const rank = c.score.map(n => n.toString(16)).join("");
        if (rank > score) {
            best = [];
            score = rank;
        }
        if (rank === score && (!best.length || f.rules.split_ties && !best.some(p => p.player === c.player)))
            best.push(c);
    }
    return best;
}
function loadBook(data, selected) {
    book = data.book;
    offset = data.now - Date.now() / 1000;
    const open = book.funds.filter(f => !f.archived);
    el("fund").innerHTML = open.map(f => `<option value="${f.id}">${esc(f.rules.name)} · #${f.id}</option>`).join("");
    if (open.some(f => f.id === selected))
        el("fund").value = String(selected);
    el("new-fund").hidden = false;
    el("new-fund").open = !open.length;
    el("promo-work").hidden = !open.length;
    el("promo-history").innerHTML = book.events.length ? `<table><tr><th>Ref</th><th>When</th><th>Action</th><th>Details</th><th></th></tr>` +
        book.events.map(({ change: c, at }, i) => {
            const reversed = book.reversed.includes(i + 1);
            const undo = ["contribute", "rollover", "claim", "allocate", "award", "draw", "pay"].includes(c.action);
            return `<tr><td>#${i + 1}</td><td>${esc(new Date(at * 1000).toLocaleString())}</td><td>${c.action}</td><td style="overflow-wrap:anywhere">${esc(describe(c))}</td><td>${reversed ? "Reversed" : undo ? `<button onclick="reversePromo(${i + 1})">Reverse</button>` : ""}</td></tr>`;
        }).reverse().join("") + "</table>" : "No activity yet.";
    if (open.length)
        renderFund();
}
function describe(c) {
    const label = (id) => book.funds.find(f => f.id === id)?.rules.name + " #" + id;
    switch (c.action) {
        case "create": return c.rules.name + " · " + c.rules.kind;
        case "contribute": return label(c.fund) + " · " + money(c.cents) + " · " + c.note;
        case "rollover": return label(c.fund) + " → " + label(c.destination) + " · " + money(c.cents);
        case "allocate": return "Event #" + c.tournament_id + " through entry " + c.entries + " · " + c.slices.map(s => label(s.fund) + " " + money(s.cents) + "/entry").join(", ");
        case "claim": return label(c.fund) + " · " + playerName(c.player) + " · " + c.cards + " · T" + c.table;
        case "award": return label(c.fund) + " · " + money(c.cents) + " · " + c.players.map(playerName).join(", ") + " · " + c.note;
        case "draw": return label(c.fund) + " · " + c.entrants.map(e => playerName(e.player) + " (" + e.tickets + ")").join(", ") + " → " + (c.winner ? playerName(c.winner) : "?");
        case "pay": return "Award #" + c.award + " · " + playerName(c.player);
        case "reverse": return "#" + c.event + " · " + c.reason;
        case "publish": return label(c.fund) + (c.visible ? " shown" : " hidden");
        case "archive": return label(c.fund);
    }
}
async function send(change) {
    if (busy || !book)
        return;
    busy = true;
    el("promo-error").textContent = "";
    const request = { revision: book.events.length, change };
    try {
        if (change.action === "award") {
            const { shares } = await post("/api/promotions?preview=true", request);
            if (!confirm(shares.map(s => playerName(s.player) + " · " + money(s.cents)).join("\n") + "\n\nConfirm eligibility and reserve these payouts?"))
                return;
        }
        const result = await post("/api/promotions", request);
        if (change.action === "create")
            el("promo-create").reset();
        loadBook(result, change.action === "create" ? request.revision + 1 : Number(el("fund").value));
        settings();
    }
    catch (e) {
        fail(e);
    }
    finally {
        busy = false;
    }
}
function reversePromo(event) {
    const entry = book.events[event - 1].change;
    const reason = prompt((entry.action === "pay" ? "Only reverse after recovering the cash or correcting a mistaken mark.\n" : "") + describe(entry) + "\nReason for reversal");
    if (reason)
        send({ action: "reverse", event, reason });
}
function settings() {
    const kind = el("fund-kind").value;
    el("high-settings").hidden = kind !== "high_hand";
    el("bad-settings").hidden = kind !== "bad_beat";
}
function renderChosen() {
    el("chosen").innerHTML = chosen.map(p => `<button type="button" class="small" onclick="removeRecipient(${p})">${esc(playerName(p))} (${weights.get(p) || 1}) ×</button>`).join("");
}
function removeRecipient(id) { chosen = chosen.filter(p => p !== id); pendingDraw = null; renderChosen(); }
el("add-recipient").onclick = () => {
    const id = Number(el("recipient").value);
    if (id && !chosen.includes(id))
        chosen.push(id);
    pendingDraw = null;
    renderChosen();
};
el("draw-player").onclick = async () => {
    if (busy || !book)
        return;
    if (!chosen.length)
        return fail(Error("Add eligible players before drawing."));
    const entrants = chosen.map(id => ({ player: id, tickets: weights.get(id) || 1 }));
    const amount = el("award-amount").value;
    const tickets = entrants.reduce((sum, e) => sum + e.tickets, 0);
    busy = true;
    el("promo-error").textContent = "";
    try {
        // The server draws and journals entrants, tickets and winner, so
        // every draw (including a redraw) stays in the history.
        const result = await post("/api/promotions", { revision: book.events.length, change: { action: "draw", fund: fund().id, entrants } });
        const drawn = result.book.events[result.book.events.length - 1].change;
        loadBook(result, fund().id);
        pendingDraw = result.book.events.length;
        weights = new Map(entrants.map(e => [e.player, e.tickets]));
        chosen = [drawn.winner];
        renderChosen();
        if (amount)
            el("award-amount").value = amount;
        el("award-note").value = "Draw #" + pendingDraw + " from " + tickets + " tickets";
    }
    catch (e) {
        fail(e);
    }
    finally {
        busy = false;
    }
};
let shownPeriod = -1;
let claimRound = null;
el("hand-cards").oninput = () => {
    if (!el("hand-cards").value.trim())
        claimRound = null;
    else
        claimRound ??= shownPeriod;
};
function rounds() {
    const f = fund();
    if (!f || f.rules.kind !== "high_hand")
        return;
    const round = period(f.rules);
    if (shownPeriod !== round) {
        shownPeriod = round;
        const unique = Array.from(new Set(f.claims.map(c => c.round))).sort((a, b) => b - a);
        if (!unique.includes(round))
            unique.unshift(round);
        const review = unique.filter(n => (!f.rules.first_end || n < round) && !f.awards.some(a => a.round === n) && leaders(f, n).length);
        el("award-round").innerHTML = review.map(n => `<option value="${n}">Round ${n + 1} · ${esc(leaders(f, n).map(c => playerName(c.player)).join(", "))}</option>`).join("");
        el("award").hidden = !review.length;
        el("leaders").innerHTML = `<strong id="countdown"></strong>` + unique.map(n => {
            const winners = leaders(f, n);
            return `<p>Round ${n + 1} · ${f.awards.some(a => a.round === n) ? "Awarded · " : ""}${winners.map(c => esc(playerName(c.player)) + " · " + esc(c.cards) + " · T" + c.table).join(" / ") || "No hand yet"}</p>`;
        }).join("");
    }
    if (f.rules.first_end)
        el("countdown").textContent = "Next review in " + hms(f.rules.first_end + round * f.rules.interval_minutes * 60 - now());
}
function allocation() {
    const t = events.find(t => String(t.id) === el("promo-event").value);
    el("allocation-panel").hidden = !t;
    if (!t)
        return;
    const last = book.events.map((e, i) => e.change.action === "allocate" && e.change.tournament_id === t.id && !book.reversed.includes(i + 1) ? e.change : null).filter(Boolean).pop();
    el("allocation-note").textContent = money(t.promo_cents) + " per entry × " + (t.entries - (last?.entries || 0)) + " new entries. Split the per-entry amount below. Repeat after late entries.";
    el("slices").innerHTML = book.funds.filter(f => !f.archived).map(f => {
        const amount = last?.slices.find(s => s.fund === f.id)?.cents || (!last && f.id === fund().id ? t.promo_cents : 0);
        return `<label>${esc(f.rules.name)} #${f.id} ($)<input data-slice="${f.id}" inputmode="decimal" value="${amount ? centsToDollars(amount) : ""}"></label>`;
    }).join("");
}
el("load-pool").onclick = async () => {
    const source = el("draw-session").value, mode = el("ticket-mode").value, selected = fund();
    try {
        const data = await api("/api/cash/sessions/" + source);
        if (fund() !== selected || source !== el("draw-session").value || mode !== el("ticket-mode").value)
            return;
        const tickets = new Map();
        for (const p of data.players) {
            const count = mode === "hour" ? Math.floor(p.seated_secs / 3600) : mode === "visit" ? Number(p.seated_secs > 0 || p.seat_status === "seated") : Number(p.seat_status === "seated");
            if (count)
                tickets.set(p.player_id, count);
        }
        weights = tickets;
        chosen = [...tickets.keys()];
        pendingDraw = null;
        renderChosen();
    }
    catch (e) {
        fail(e);
    }
};
function renderFund() {
    const f = fund(), r = f.rules;
    for (const id of ["award", "claim", "contribute"])
        el(id).reset();
    weights.clear();
    chosen = [];
    pendingDraw = null;
    renderChosen();
    const shares = f.awards.flatMap(a => a.shares);
    const total = (paid) => shares.filter(s => !!s.payment === paid).reduce((sum, s) => sum + s.cents, 0);
    el("promo-summary").innerHTML = `<p>${esc(r.kind.replaceAll("_", " "))} · ${esc(r.rules)}</p>
    <div class="row"><b>Fund ${money(f.available)}</b><span>Reserve ${money(r.reserve_cents)}</span><span>Can award ${money(Math.max(0, f.available - r.reserve_cents))}</span>
    <span>Due ${money(total(false))}</span><span>Paid ${money(total(true))}</span></div>`;
    const targets = book.funds.filter(d => d.id !== f.id && !d.archived);
    el("rollover-panel").hidden = !targets.length || !f.available;
    el("rollover-target").innerHTML = targets.map(d => `<option value="${d.id}">${esc(d.rules.name)} · #${d.id}</option>`).join("");
    el("rollover").onclick = () => {
        const target = el("rollover-target");
        if (confirm("Move " + money(f.available) + " including the reserve to " + target.selectedOptions[0].text + "?")) {
            send({ action: "rollover", fund: f.id, destination: Number(target.value), cents: f.available });
        }
    };
    el("publish").textContent = f.visible ? "Remove from TV" : "Publish on TV";
    el("claim").hidden = el("round-choice").hidden = r.kind !== "high_hand";
    el("recipients").hidden = r.kind === "high_hand";
    el("beat-pair").hidden = r.kind !== "bad_beat";
    el("draw-player").hidden = r.kind === "bad_beat";
    el("pool-source").hidden = !el("draw-session").options.length || r.kind === "bad_beat";
    el("recipient-label").textContent = r.kind === "bad_beat" ? `Loser ${r.loser_percent}%, winner ${r.winner_percent}%. Add the other eligible players for the remaining ${100 - r.loser_percent - r.winner_percent}%.` : "Add recipients for an equal split, or draw one from the list.";
    el("award-amount").value = r.prize_cents ? centsToDollars(r.prize_cents) : "";
    el("award-amount").readOnly = !!r.prize_cents;
    el("award").hidden = false;
    claimRound = null;
    shownPeriod = -1;
    rounds();
    allocation();
    el("promo-payouts").innerHTML = !shares.length ? "No payouts yet." : `<table><tr><th>Player</th><th>Award</th><th>Amount</th><th>Status</th></tr>` +
        f.awards.slice().reverse().map(a => a.shares.map(s => `<tr><td>${esc(playerName(s.player))}</td><td>#${a.event} · ${esc(a.note)}</td><td>${money(s.cents)}</td><td>${s.payment ? "Paid" : `<button onclick="payPromo(${a.event},${s.player},${s.cents})">Mark paid</button>`}</td></tr>`).join("")).join("") + "</table>";
}
function payPromo(award, player, cents) {
    if (confirm("Confirm you paid " + playerName(player) + " " + money(cents) + " in cash?"))
        send({ action: "pay", award, player });
}
function submit(id, action) {
    el(id).onsubmit = e => { e.preventDefault(); try {
        send(action());
    }
    catch (e) {
        fail(e);
    } };
}
submit("promo-create", () => ({ action: "create", rules: {
        name: el("fund-name").value.trim(), kind: el("fund-kind").value, rules: el("promo-rules").value,
        prize_cents: dollarsToCents(el("prize").value), reserve_cents: dollarsToCents(el("reserve").value),
        first_end: el("fund-kind").value === "high_hand" && el("deadline").value ? Math.floor(new Date(el("deadline").value).getTime() / 1000) : 0,
        interval_minutes: Number(el("round-min").value), split_ties: el("ties").checked, minimum_rank: el("min-rank").selectedIndex,
        loser_percent: Number(el("lose-pct").value), winner_percent: Number(el("win-pct").value)
    } }));
submit("contribute", () => ({ action: "contribute", fund: fund().id, cents: dollarsToCents(el("contribution").value), note: el("contribution-source").value }));
submit("allocate", () => ({ action: "allocate", tournament_id: Number(el("promo-event").value), entries: events.find(e => e.id === Number(el("promo-event").value)).entries,
    slices: Array.from(document.querySelectorAll("[data-slice]")).map(input => ({ fund: Number(input.dataset.slice), cents: dollarsToCents(input.value) })).filter(s => s.cents !== 0) }));
submit("claim", () => ({ action: "claim", round: claimRound ?? shownPeriod, fund: fund().id, player: Number(el("hand-player").value), table: Number(el("hand-table").value), cards: el("hand-cards").value.toUpperCase().trim().replaceAll("10", "T") }));
submit("award", () => {
    const f = fund(), round = Number(el("award-round").value);
    const ids = f.rules.kind === "high_hand" ? leaders(f, round).map(c => c.player) : f.rules.kind === "bad_beat" ? [Number(el("beat-loser").value), Number(el("beat-winner").value), ...chosen] : chosen;
    return { action: "award", fund: f.id, round: f.rules.kind === "high_hand" ? round : 0, cents: dollarsToCents(el("award-amount").value), players: ids, note: el("award-note").value, ...(pendingDraw ? { draw: pendingDraw } : {}) };
});
el("publish").onclick = () => send({ action: "publish", fund: fund().id, visible: !fund().visible });
el("archive-fund").onclick = () => { if (confirm("Archive this empty fund?"))
    send({ action: "archive", fund: fund().id }); };
el("fund-kind").onchange = settings;
el("fund").onchange = renderFund;
el("promo-event").onchange = allocation;
el("restore-promos").onclick = async () => {
    try {
        const file = el("promo-file").files[0];
        if (!file)
            throw Error("Choose a promotion file.");
        const data = JSON.parse(await file.text());
        const result = await post("/api/promotions/restore", data);
        if (!confirm(`Restore ${result.funds} funds and ${result.events} journal entries?`))
            return;
        await post("/api/promotions/restore?apply=true", data);
        location.reload();
    }
    catch (e) {
        fail(e);
    }
};
async function init() {
    const features = await loadFeatures();
    const [data, roster, tournaments] = await Promise.all([api("/api/promotions"), api("/api/players?all=1"), features.tournaments ? api("/api/tournaments") : { tournaments: [] }]);
    players = roster.players;
    events = tournaments.tournaments.filter(t => t.promo_cents > 0 && t.entries && t.status !== "cancelled");
    el("promo-event").innerHTML = events.map(t => `<option value="${t.id}">#${t.id} ${esc(t.name)}</option>`).join("");
    for (const id of ["recipient", "beat-loser", "beat-winner", "hand-player"])
        el(id).innerHTML = '<option value="">Choose player</option>' + players.map(p => `<option value="${p.id}">${esc(playerLabel(p))}</option>`).join("");
    if (features.cash) {
        const sessions = await api("/api/cash/sessions").catch(() => ({ sessions: [] }));
        el("draw-session").innerHTML = sessions.sessions.map(s => `<option value="${s.id}">${esc(s.name)}</option>`).join("");
    }
    loadBook(data, 0);
    setInterval(rounds, 1000);
}
init().catch(fail);
