// Generated from ui/pages/seat.ts by npm run build.
document.getElementById("nav").innerHTML = nav("");
const id = pathId();
document.getElementById("clock-link").href = "/clock/" + id;
let data = null;
function render() {
    if (!data)
        return;
    const t = data.tournament;
    document.title = "Find your seat — " + t.name;
    document.getElementById("title").textContent = t.name;
    document.getElementById("subtitle").textContent =
        t.game + " · " + t.status +
            (t.seats_per_table ? " · " + t.seats_per_table + " seats per table" : " · seating off");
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
    <div class="seat-row${p.alive ? "" : " out"}">
      <span class="seat-name">${esc(p.name)}${p.nickname ? ` <span class="muted">“${esc(p.nickname)}”</span>` : ""}</span>
      <span class="seat-where">${esc(seatLookupText(p, t.seats_per_table))}</span>
    </div>`).join("");
}
async function load() {
    data = await api("/api/tournaments/" + id + "/seats");
    render();
}
document.getElementById("q").addEventListener("input", render);
load().catch(e => {
    document.getElementById("results").innerHTML =
        `<p class="error" style="margin:0">${esc(e.message)}</p>`;
    document.getElementById("subtitle").textContent = "";
});
// Tables balance as players bust and re-enter; keep answers fresh
// without stealing the search box focus.
setInterval(() => load().catch(() => { }), 15000);
