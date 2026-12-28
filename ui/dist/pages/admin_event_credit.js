// Generated from ui/pages/admin_event_credit.ts by npm run build.
document.getElementById("nav").innerHTML = nav("Event credit");
let selectedPlayer = null;
function whenText(secs) {
    return secs ? new Date(secs * 1000).toLocaleString() : "";
}
function accrualStatus(a) {
    if (a.vested || a.tournament_status === "finished")
        return "Vested";
    if (a.tournament_status === "cancelled")
        return "Void (cancelled)";
    return "Pending (" + (a.tournament_status || "unfinished") + ")";
}
function adjustmentRows(rows, showPlayer) {
    if (!rows.length)
        return "Nothing recorded yet.";
    return `<table><thead><tr><th>When</th>${showPlayer ? "<th>Player</th>" : ""}
    <th>Kind</th><th>Amount</th><th>Note</th></tr></thead><tbody>` +
        rows.map(a => `<tr>
      <td>${esc(whenText(a.created_at))}</td>
      ${showPlayer ? `<td>${esc(a.player_name)}</td>` : ""}
      <td>${a.kind === "redeem" ? "Redeemed" : "Adjustment"}</td>
      <td>${money(a.amount_cents)}</td>
      <td>${esc(a.note || "")}</td>
    </tr>`).join("") + "</tbody></table>";
}
async function load() {
    const d = await api("/api/event-credit");
    document.getElementById("totals").innerHTML =
        `<span class="chip">Total outstanding (vested) <b>${money(d.total_balance_cents)}</b></span>` +
            `<span class="chip">Total pending <b>${money(d.total_pending_cents || 0)}</b></span>` +
            `<span class="chip">${d.players.length} player${d.players.length === 1 ? "" : "s"} with credit activity</span>`;
    document.getElementById("balances").innerHTML = d.players.length === 0
        ? "No event credit yet. Set an event-credit slice on a profile (for example $5 of every buy-in) and each buy-in and re-entry will accrue credit here automatically. Credit is pending until its tournament finishes, then it vests and becomes redeemable."
        : `<table><thead><tr><th>Player</th><th>Balance</th><th>Vested</th><th>Pending</th>
       <th>Funded entries</th><th>Redeemed</th><th>Adjustments</th><th></th></tr></thead><tbody>` +
            d.players.map(p => `<tr data-search-key="${esc(p.name)} ${esc(p.nickname || "")}">
        <td>${esc(p.name)}${p.nickname ? ` <span class="muted">(${esc(p.nickname)})</span>` : ""}</td>
        <td><b>${money(p.balance_cents)}</b></td>
        <td>${money(p.accrued_cents)}</td>
        <td>${money(p.pending_cents || 0)}${p.pending_entries ? ` <span class="muted">(${p.pending_entries} ${p.pending_entries === 1 ? "entry" : "entries"})</span>` : ""}</td>
        <td>${p.funded_entries}</td>
        <td>${money(p.redeemed_cents)}</td>
        <td>${money(p.adjusted_cents + p.redeemed_cents)}</td>
        <td><button class="small" onclick="selectPlayer(${p.player_id})">History / redeem</button></td>
      </tr>`).join("") + "</tbody></table>";
    document.getElementById("recent").innerHTML = adjustmentRows(d.adjustments, true);
}
async function selectPlayer(id) {
    selectedPlayer = id;
    const d = await api("/api/event-credit/players/" + id);
    document.getElementById("detail-card").hidden = false;
    document.getElementById("detail-title").textContent = d.name;
    document.getElementById("detail-summary").textContent =
        "Balance " + money(d.balance_cents) + " (vested, redeemable) · vested accruals " +
            money(d.accrued_cents) + " · pending " + money(d.pending_cents || 0) +
            " (vests when its tournament finishes)" +
            (d.cancelled_cents ? " · voided by cancellation " + money(d.cancelled_cents) : "") +
            " · redemptions/adjustments " + money(d.adjusted_cents);
    document.getElementById("accruals").innerHTML = d.accruals.length === 0
        ? "No accruals yet."
        : `<table><thead><tr><th>When</th><th>Tournament</th><th>Entry</th><th>Credit</th><th>Status</th></tr></thead><tbody>` +
            d.accruals.map(a => `<tr>
        <td>${esc(whenText(a.created_at))}</td>
        <td>${esc(a.tournament_name)}</td>
        <td>${esc(a.kind)}</td>
        <td>${money(a.amount_cents)}</td>
        <td>${esc(accrualStatus(a))}</td>
      </tr>`).join("") + "</tbody></table>";
    document.getElementById("adjustments").innerHTML = adjustmentRows(d.adjustments, false);
    document.getElementById("detail-card").scrollIntoView({ behavior: "smooth" });
}
async function recordAdjustment() {
    const err = document.getElementById("error");
    err.textContent = "";
    try {
        if (!selectedPlayer)
            throw new Error("Pick a player first.");
        const kind = document.getElementById("adj-kind").value;
        let amount = dollarsToCents(document.getElementById("adj-amount").value);
        if (kind === "redeem") {
            if (amount <= 0)
                throw new Error("Enter the amount being redeemed.");
            amount = -amount;
        }
        else if (amount === 0) {
            throw new Error("Enter a non-zero adjustment (negative to reduce a balance).");
        }
        await post("/api/event-credit/adjustments", {
            player_id: selectedPlayer,
            kind,
            amount_cents: amount,
            note: document.getElementById("adj-note").value.trim(),
        });
        document.getElementById("adj-amount").value = "";
        document.getElementById("adj-note").value = "";
        await load();
        await selectPlayer(selectedPlayer);
    }
    catch (e) {
        err.textContent = errorMessage(e);
    }
}
load().catch(e => {
    document.getElementById("error").textContent = errorMessage(e);
});
