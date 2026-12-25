// Generated from ui/pages/seat.ts by npm run build.
document.getElementById("nav").innerHTML = nav("");
const id = pathId();
document.getElementById("clock-link").href = "/clock/" + id;
let data = null;
// The player who tapped their name (name + nickname — the public
// payload carries no ids) and the table on show. Both survive the
// 15-second refresh; a table that breaks clamps to the last one.
let mineKey = null;
let viewTable = 1;
const playerKey = p => p.name + "\u0000" + (p.nickname || "");
const mine = () => data?.players.find(p => playerKey(p) === mineKey) || null;
function select(p, scroll) {
    mineKey = playerKey(p);
    if (p.table)
        viewTable = p.table;
    render();
    if (scroll) {
        document.getElementById("table-card")
            .scrollIntoView({ behavior: "smooth", block: "start" });
    }
}
function renderTable(t) {
    const card = document.getElementById("table-card");
    const tables = seatTableRoster(data.players, t.seats_per_table);
    // Seating off, or nobody seated yet: the list below is the page,
    // exactly as before the visual table existed.
    card.hidden = tables.length === 0;
    if (!tables.length)
        return;
    viewTable = Math.min(Math.max(viewTable, 1), tables.length);
    const me = mine();
    const banner = document.getElementById("you-banner");
    banner.hidden = !me;
    if (me) {
        banner.innerHTML = me.table && me.seat
            ? `You're at Table ${me.table} · Seat ${me.seat}` +
                (viewTable !== me.table
                    ? ` <span class="muted">(viewing Table ${viewTable})</span>` : "")
            : `${esc(me.name)} <span class="muted">— ${esc(seatLookupText(me, t.seats_per_table))}</span>`;
    }
    document.getElementById("table-tabs").innerHTML = tables.map(tb => `
    <button type="button" role="tab" data-table="${tb.table}"
      aria-selected="${tb.table === viewTable}"
      aria-label="Table ${tb.table}, ${tb.seated} of ${t.seats_per_table} seats filled">
      Table ${tb.table} · ${tb.seated}/${t.seats_per_table}</button>`).join("");
    const tb = tables[viewTable - 1];
    const chips = tb.seats.map(({ seat, player }) => {
        const pos = seatPosition(seat, t.seats_per_table);
        const style = `left:${pos.x.toFixed(2)}%;top:${pos.y.toFixed(2)}%`;
        if (!player) {
            return `<li class="seat-chip open" style="${style}"
        aria-label="Table ${tb.table}, seat ${seat}, open">
        <span class="sno" aria-hidden="true">${seat}</span>
        <div class="nm">Open</div></li>`;
        }
        const isMine = playerKey(player) === mineKey;
        const label = `Table ${tb.table}, seat ${seat}, ${player.name}` +
            (player.nickname ? `, “${player.nickname}”` : "") +
            (isMine ? ", your seat" : "");
        return `<li class="seat-chip${isMine ? " mine" : ""}" style="${style}"
      aria-label="${esc(label)}" title="${esc(player.name)}">
      <span class="sno" aria-hidden="true">${seat}</span>
      <div class="nm">${esc(player.name)}</div>
      ${player.nickname ? `<div class="nick">“${esc(player.nickname)}”</div>` : ""}
      ${isMine ? `<span class="you">YOU</span>` : ""}
    </li>`;
    }).join("");
    document.getElementById("table-view").innerHTML = `
    <div class="feltwrap${t.seats_per_table > 9 ? " dense" : ""}">
      <div class="felt" aria-hidden="true"></div>
      <div class="felt-centre" aria-hidden="true">
        <div class="tno">TABLE</div>
        <div class="tbig">${tb.table}</div>
        <div class="tsub">${tb.seated} of ${t.seats_per_table} seats filled</div>
      </div>
      <ul style="margin:0;padding:0" aria-label="Table ${tb.table} seats">${chips}</ul>
    </div>`;
}
function render() {
    if (!data)
        return;
    const t = data.tournament;
    document.title = "Find your seat — " + t.name;
    document.getElementById("title").textContent = t.name;
    document.getElementById("subtitle").textContent =
        t.game + " · " + t.status +
            (t.seats_per_table ? " · " + t.seats_per_table + " seats per table" : " · seating off");
    renderTable(t);
    const query = document.getElementById("q").value;
    const rows = data.players.filter(p => seatMatches(p, query));
    const el = document.getElementById("results");
    if (data.players.length === 0) {
        el.innerHTML = `<p class="muted" style="margin:0">No players have entered yet.
      Buy in with the host, then check back here for your seat.</p>`;
        return;
    }
    if (rows.length === 0) {
        el.innerHTML = `<p class="muted" style="margin:0">No entered player matches
      “${esc(query.trim())}”. Check the spelling, or ask the host —
      check-ins who have not bought in yet are not listed.</p>`;
        return;
    }
    el.innerHTML = rows.map(p => `
    <button type="button" class="seat-row${p.alive ? "" : " out"}${playerKey(p) === mineKey ? " mine" : ""}"
      data-key="${esc(playerKey(p))}" aria-pressed="${playerKey(p) === mineKey}"
      aria-label="Show ${esc(p.name)}'s table">
      <span class="seat-name">${esc(p.name)}${p.nickname ? ` <span class="muted">“${esc(p.nickname)}”</span>` : ""}</span>
      <span class="seat-where">${esc(seatLookupText(p, t.seats_per_table))}</span>
    </button>`).join("");
}
async function load() {
    data = await api("/api/tournaments/" + id + "/seats");
    render();
}
document.getElementById("q").addEventListener("input", () => {
    // Typed down to exactly one entered player: that's you — show
    // your table without making you tap. Only on typing, so the
    // refresh never yanks the view away from another table.
    const query = document.getElementById("q").value;
    const rows = data?.players.filter(p => seatMatches(p, query)) || [];
    if (query.trim() && rows.length === 1) {
        mineKey = playerKey(rows[0]);
        if (rows[0].table)
            viewTable = rows[0].table;
    }
    render();
});
document.getElementById("results").addEventListener("click", e => {
    const row = e.target.closest("[data-key]");
    const p = row && data?.players.find(x => playerKey(x) === row.dataset.key);
    if (p)
        select(p, true);
});
document.getElementById("table-tabs").addEventListener("click", e => {
    const tab = e.target.closest("[data-table]");
    if (!tab)
        return;
    viewTable = Number(tab.dataset.table);
    render();
});
load().catch(e => {
    document.getElementById("results").innerHTML =
        `<p class="error" style="margin:0">${esc(e.message)}</p>`;
    document.getElementById("subtitle").textContent = "";
});
// Tables balance as players bust and re-enter; keep answers fresh
// without stealing the search box focus.
setInterval(() => load().catch(() => { }), 15000);
