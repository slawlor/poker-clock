// Generated from ui/pages/player.ts by npm run build.
document.getElementById("nav").innerHTML = nav("Players");
const id = pathId();
Promise.all([api("/api/players/" + id + "/stats"), loadFeatures()]).then(([d, features]) => {
    // Tournament summary/history belong to the tournaments module
    // (the API empties them when it is off); points belong to
    // seasons. Cards start hidden so a cash-only deployment never
    // flashes tournament furniture.
    if (features.tournaments) {
        document.getElementById("summary-card").hidden = false;
        document.getElementById("history-card").hidden = false;
    }
    const p = d.player, s = d.summary;
    document.title = p.name + " — Poker Clock";
    document.getElementById("title").textContent =
        p.name + (p.nickname ? ' "' + p.nickname + '"' : "");
    const stat = (v, k, cls) => `<div class="stat"><div class="v ${cls || ""}">${v}</div><div class="k">${k}</div></div>`;
    document.getElementById("summary").innerHTML =
        stat(s.events, "Events") +
            stat(s.wins, "Wins") +
            stat(s.cashes, "Cashes") +
            (features.seasons ? stat(s.points, "Points") : "") +
            stat(s.bounties_won, "Bounties won") +
            stat(money(s.spent_cents), "Buy-ins") +
            stat(money(s.won_cents), "Won") +
            stat(money(s.net_cents), "Net", s.net_cents >= 0 ? "pos" : "neg");
    document.getElementById("history").innerHTML = d.history.length === 0
        ? "No tournaments yet."
        : `<table>
        <tr><th>Tournament</th><th>Date</th><th class="num">Finish</th>
            ${features.seasons ? '<th class="num">Points</th>' : ""}<th class="num">Spent</th>
            <th class="num">Won</th><th class="num">Net</th></tr>
        ${d.history.map(h => {
            const won = h.payout_cents + h.bounty_cents;
            const net = won - h.spent_cents;
            return `<tr>
            <td><a href="/admin/tournaments/${h.tournament_id}">${esc(h.name)}</a>
                <span class="muted">${esc(h.game)}</span>
                ${h.status !== "finished" ? `<span class="badge ${esc(h.status)}">${esc(h.status)}</span>` : ""}</td>
            <td>${esc(h.scheduled_at || "—")}</td>
            <td class="num">${h.finish_position || "—"}</td>
            ${features.seasons ? `<td class="num">${h.status === "finished" ? h.points : "—"}</td>` : ""}
            <td class="num">${money(h.spent_cents)}</td>
            <td class="num">${money(won)}</td>
            <td class="num ${net >= 0 ? "pos" : "neg"}">${money(net)}</td>
          </tr>`;
        }).join("")}
      </table>`;
    // Cash history rides along only for admin callers with the
    // cash module on (the API omits it otherwise); the card stays
    // hidden for everyone else.
    const cash = d.cash;
    // In a cash-only deployment the cash card is the page, so
    // show it (empty) rather than leaving just a title.
    if (cash && (cash.sessions > 0 || !features.tournaments)) {
        document.getElementById("cash-card").hidden = false;
        const extreme = (label, s) => s
            ? `<p class="muted">${label}: <a href="/admin/cash?session=${s.session_id}">${esc(s.name)}</a>
           <b class="${s.net_cents >= 0 ? "pos" : "neg"}">${money(s.net_cents)}</b>
           over ${hoursText(s.seated_secs)}</p>` : "";
        document.getElementById("cash-summary").innerHTML =
            stat(cash.sessions, "Sessions") +
                stat(money(cash.net_cents), "Cash net", cash.net_cents >= 0 ? "pos" : "neg") +
                stat(hoursText(cash.seated_secs), "Seated") +
                stat(hourlyText(cash.hourly_cents), "Hourly", (cash.hourly_cents || 0) >= 0 ? "pos" : "neg");
        document.getElementById("cash-history").innerHTML = cash.sessions === 0
            ? "No cash sessions yet."
            : extreme("Best session", cash.best_session) +
                extreme("Worst session", cash.worst_session) +
                `<table>
        <tr><th>Session</th><th>Opened</th><th class="num">Seated</th>
            <th class="num">In</th><th class="num">Out</th>
            <th class="num">Net</th><th class="num">Hourly</th></tr>
        ${cash.history.map(h => `<tr>
          <td><a href="/admin/cash?session=${h.session_id}">${esc(h.name)}</a>
              ${h.status !== "closed" ? `<span class="badge">${esc(h.status)}</span>` : ""}</td>
          <td>${new Date(h.opened_at * 1000).toLocaleDateString()}</td>
          <td class="num">${cashDurationText(h.seated_secs)}</td>
          <td class="num">${money(h.in_cents)}</td>
          <td class="num">${money(h.out_cents)}</td>
          <td class="num ${h.net_cents >= 0 ? "pos" : "neg"}">${money(h.net_cents)}</td>
          <td class="num">${hourlyText(h.hourly_cents)}</td>
        </tr>`).join("")}
      </table>`;
    }
}).catch(e => {
    document.querySelector("main").innerHTML = `<p class="error">${esc(e.message)}</p>`;
});
