// Generated from ui/pages/promotions.ts by npm run build.
let funds = [], base = 0;
const board = document.getElementById("board");
function draw() {
    const now = Math.floor(base + performance.now() / 1000);
    const f = funds[Math.floor(now / 12) % funds.length];
    if (!f) {
        board.textContent = "No published promotions";
        return;
    }
    const suit = { S: "♠", C: "♣", H: "♥", D: "♦" };
    const cards = f.cards.split(/\s+/).filter(Boolean).map(c => `<b style="color:${"HD".includes(c[1]) ? "#bc2032" : "#152223"}">${esc(c[0])}${suit[c[1]]}</b>`).join("");
    const end = f.end ? `<time>${f.end > now ? hms(f.end - now) : "Round closed"}</time>` : "";
    board.innerHTML = `<h1>${esc(f.name)}</h1><strong>${money(f.awarded_cents ?? (f.prize_cents || f.available))}</strong>
    ${f.awarded_cents != null ? "<p>High hand awarded</p>" : f.prize_cents > f.available ? '<p>Funding pending</p>' : ""}
    ${cards ? `<div>${cards}</div><p>Table ${f.tables.join(" / ")}</p>` : ""}${end}`;
}
async function refresh() {
    try {
        const d = await api("/api/promotions/board", { cache: "no-store" });
        funds = d.funds;
        base = d.now - performance.now() / 1000;
        draw();
    }
    catch {
        funds = [];
        board.textContent = "Reconnecting…";
    }
    setTimeout(refresh, 5000);
}
setInterval(() => { if (funds.length)
    draw(); }, 1000);
refresh();
