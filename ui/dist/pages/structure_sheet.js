// Generated from ui/pages/structure_sheet.ts by npm run build.
document.getElementById("nav").innerHTML = nav("");
function entryRules(s) {
    const bits = [];
    if (s.registration_until_level === -1)
        bits.push("Registration closes at start");
    else if (s.registration_until_level > 0)
        bits.push("Registration through level " + s.registration_until_level);
    else
        bits.push("Registration open while the clock runs");
    if (s.reentry_enabled)
        bits.push("Re-entry " + money(s.reentry_cost_cents) + " for " +
            chips(s.reentry_chips) + (s.reentry_max ? ", max " + s.reentry_max : "") +
            (s.reentry_until_level ? ", through level " + s.reentry_until_level : "") +
            "; surrender-and-re-enter allowed while the window is open" +
            (s.bounty_cents > 0 && !s.options?.mystery
                ? " (surrendered bounty: " + ({
                    prize_pool: "added to the prize pool",
                    winner: "unclaimed, collected by the winner",
                    removed: "removed from play",
                }[s.options?.surrender_bounty || "prize_pool"]) + ")"
                : ""));
    if (s.rebuy_enabled)
        bits.push("Rebuy " + money(s.rebuy_cost_cents) + " for " +
            chips(s.rebuy_chips) + (s.rebuy_max ? ", max " + s.rebuy_max : "") +
            (s.rebuy_until_level ? ", through level " + s.rebuy_until_level : ""));
    if (s.addon_enabled)
        bits.push("Add-on " + money(s.addon_cost_cents) + " for " + chips(s.addon_chips));
    if (!s.reentry_enabled && !s.rebuy_enabled && !s.addon_enabled)
        bits.push("Freezeout");
    return bits;
}
function pointsText(f) {
    if (!f || !f.type)
        return "";
    const part = f.participation ? " + " + f.participation + " participation" : "";
    switch (f.type) {
        case "sqrt": return "Points: " + (f.base ?? 10) + " × √(entries ÷ place)" + part;
        case "inverse": return "Points: entries − place + 1" + part;
        case "table": return "Points by place: " + (f.points || []).join(", ") + part;
        case "linear": return "Points: " + (f.first ?? 50) + " for 1st, −" + (f.decay ?? 5) + " per place" + part;
        default: return "";
    }
}
function renderSheet(title, s, levels, payouts, notes) {
    const prize = s.buyin_cents - s.bounty_cents - s.promo_cents - (s.house_fee_cents || 0) - (s.event_credit_cents || 0);
    const bountyMode = s.options?.mystery ? "mystery" : s.options?.progressive ? "progressive" : "fixed";
    const stats = [
        [money(s.buyin_cents), "Buy-in"],
        [money(prize), "To prize pool"],
        ...(s.bounty_cents > 0 ? [[money(s.bounty_cents), bountyMode + " bounty"]] : []),
        ...(s.promo_cents > 0 ? [[money(s.promo_cents), "Promotions"]] : []),
        ...(s.house_fee_cents > 0 ? [[money(s.house_fee_cents), "House fee"]] : []),
        ...(s.event_credit_cents > 0 ? [[money(s.event_credit_cents), "Event credit (per entry)"]] : []),
        [chips(s.starting_stack), "Starting stack"],
    ];
    let playNo = 0;
    const rows = levels.map(l => {
        if (l.is_break) {
            return `<tr class="break-row"><td>☕ Break</td><td colspan="3"></td><td>${durationText(l.duration_secs)}</td></tr>`;
        }
        playNo += 1;
        return `<tr><td>Level ${l.play_level_no || playNo}</td><td>${chips(l.small_blind)}</td>` +
            `<td>${chips(l.big_blind)}</td><td>${l.ante ? chips(l.ante) : "—"}</td>` +
            `<td>${durationText(l.duration_secs)}</td></tr>`;
    }).join("");
    const payoutHtml = payouts && payouts.length
        ? `<h2>Payouts</h2><table><tr><th>Place</th><th>Prize</th></tr>` +
            payouts.map(p => `<tr><td>${ordinal(p.place)}</td><td>${money(p.amount_cents)}</td></tr>`).join("") +
            `</table>`
        : `<p class="muted">Payouts: ${s.payout_structure?.mode === "custom"
            ? "custom — " + esc((s.payout_structure.percents || []).join("%, ")) + "%"
            : "auto table (~top 15% paid), finalized from the entry count"}.</p>`;
    document.title = title + " — Structure sheet";
    document.getElementById("content").innerHTML = `
    <div class="row" style="align-items:center">
      <img src="/api/branding/logo" alt="" style="height:3.2rem;width:auto;max-width:12rem;object-fit:contain"
        onerror="this.remove()">
      <h1 style="margin:0">${esc(title)}</h1>
    </div>
    <p class="muted" style="margin-top:0">${esc(s.game)}${notes ? " · " + esc(notes) : ""}</p>
    <div class="breakdown">${stats.map(([v, k]) => `<div class="stat card"><div class="v">${v}</div><div class="k">${k}</div></div>`).join("")}</div>
    <ul>${entryRules(s).map(r => `<li>${esc(r)}</li>`).join("")}</ul>
    ${pointsText(s.points_formula) ? `<p>${esc(pointsText(s.points_formula))}</p>` : ""}
    <h2>Blind structure</h2>
    <table>
      <tr><th>Level</th><th>Small blind</th><th>Big blind</th><th>Ante</th><th>Duration</th></tr>
      ${rows}
    </table>
    ${payoutHtml}`;
}
function ordinal(n) {
    const s = ["th", "st", "nd", "rd"], v = n % 100;
    return n + (s[(v - 20) % 10] || s[v] || s[0]);
}
(async () => {
    const parts = location.pathname.split("/").filter(Boolean);
    const id = parts[1];
    if (parts[0] === "profiles") {
        const d = await api("/api/profiles/" + id);
        renderSheet(d.profile.name, d.profile, d.profile.levels, null, d.profile.notes);
    }
    else {
        const d = await api("/api/tournaments/" + id);
        renderSheet(d.tournament.name, d.tournament, d.state.levels, d.state.payouts, "");
    }
})().catch(e => showError(document.getElementById("content"), e));
