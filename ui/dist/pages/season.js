// Generated from ui/pages/season.ts by npm run build.
document.getElementById("nav").innerHTML = nav("Seasons");
const id = pathId();
document.getElementById("standings-csv").href = "/api/seasons/" + id + "/standings.csv";
api("/api/seasons/" + id + "/standings").then(d => {
    const s = d.season;
    document.title = s.name + " standings — Poker Clock";
    document.getElementById("title").textContent = s.name;
    document.getElementById("subtitle").textContent =
        (s.starts_on || "") + (s.ends_on ? " → " + s.ends_on : "") +
            (s.best_n_results ? " · best " + s.best_n_results + " results count" : " · all results count");
    // The cash net column exists only when the API served cash
    // data (admin caller, cash module on); points/rank are
    // tournament-only either way.
    const showCash = d.standings.some(r => r.cash_net_cents != null);
    document.getElementById("standings").innerHTML = d.standings.length === 0
        ? "No finished tournaments in this season yet."
        : `<table>
        <tr><th>#</th><th>Player</th><th class="num">Points</th><th class="num">Events</th>
            <th class="num">Wins</th><th class="num">Top 3</th><th class="num">Cashes</th>
            <th class="num">Buy-ins</th><th class="num">Won</th><th class="num">Net</th>
            ${showCash ? '<th class="num">Cash net</th>' : ""}</tr>
        ${d.standings.map(r => `<tr>
          <td>${r.rank}</td>
          <td><a href="/players/${r.player_id}">${esc(r.name)}</a></td>
          <td class="num"><b>${r.points}</b></td>
          <td class="num">${r.events}</td>
          <td class="num">${r.wins}</td>
          <td class="num">${r.top3}</td>
          <td class="num">${r.cashes}</td>
          <td class="num">${money(r.spent_cents)}</td>
          <td class="num">${money(r.won_cents)}</td>
          <td class="num ${r.net_cents >= 0 ? "pos" : "neg"}">${money(r.net_cents)}</td>
          ${showCash ? `<td class="num ${(r.cash_net_cents || 0) >= 0 ? "pos" : "neg"}">${money(r.cash_net_cents || 0)}</td>` : ""}
        </tr>`).join("")}
      </table>`;
    document.getElementById("tournaments").innerHTML = d.tournaments.length === 0
        ? "No tournaments in this season yet."
        : `<table>
        <tr><th>Tournament</th><th>Date</th><th>Status</th><th></th></tr>
        ${d.tournaments.map(t => `<tr>
          <td><a href="/admin/tournaments/${t.id}">${esc(t.name)}</a> <span class="muted">${esc(t.game)}</span></td>
          <td>${tournamentDate(t)}</td>
          <td><span class="badge ${esc(t.status)}">${esc(t.status)}</span></td>
          <td class="num"><a href="/clock/${t.id}">clock</a></td>
        </tr>`).join("")}
      </table>`;
    if (d.cash && d.cash.sessions.length > 0) {
        document.getElementById("cash-card").hidden = false;
        document.getElementById("cash").innerHTML =
            `<div data-search="sessions"><table>
        <tr><th>Session</th><th>Status</th><th class="num">Duration</th>
            <th class="num">Players</th><th class="num">In</th>
            <th class="num">Out</th><th class="num">On table</th></tr>
        ${d.cash.sessions.map(s => `<tr>
          <td><a href="/admin/cash?session=${s.id}">${esc(s.name)}</a>
              ${s.stakes_label ? `<span class="muted">${esc(s.stakes_label)}</span>` : ""}</td>
          <td>${esc(s.status)}</td>
          <td class="num">${cashDurationText(s.elapsed_secs)}</td>
          <td class="num">${s.player_count}</td>
          <td class="num">${money(s.totals.in_cents)}</td>
          <td class="num">${money(s.totals.out_cents)}</td>
          <td class="num">${money(s.totals.money_on_table_cents)}</td>
        </tr>`).join("")}
      </table></div>` +
                (d.cash.players.length === 0 ? "" :
                    `<h3>Cash net by player</h3><div data-search="players">
       <table>
        <tr><th>Player</th><th class="num">Sessions</th><th class="num">Seated</th>
            <th class="num">Cash net</th><th class="num">Hourly</th></tr>
        ${d.cash.players.map(p => `<tr>
          <td><a href="/players/${p.player_id}">${esc(p.name)}</a></td>
          <td class="num">${p.sessions}</td>
          <td class="num">${hoursText(p.seated_secs)}</td>
          <td class="num ${p.net_cents >= 0 ? "pos" : "neg"}">${money(p.net_cents)}</td>
          <td class="num">${hourlyText(p.hourly_cents)}</td>
        </tr>`).join("")}
      </table></div>`);
        initSearch(document.getElementById("cash"));
    }
}).catch(e => {
    document.querySelector("main").innerHTML = `<p class="error">${esc(e.message)}</p>`;
});
