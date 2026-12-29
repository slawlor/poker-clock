// Generated from ui/pages/drawer.ts by npm run build.
const el = document.getElementById.bind(document);
el("nav").innerHTML = nav("Drawer");
el("drawer-name").value = localDate();
const path = "/api/cash/drawer";
let reviewed, generation = 0;
const fail = e => showError(el("drawer-error"), e);
function report(snapshot) {
    const i = snapshot.input;
    return `<div><table><tr><th>Movement</th><th class="num">Cash change</th></tr>
    <tr><td>Opening</td><td class="num">${money(i.opening_cents)}</td></tr>
    ${snapshot.movements.map((m) => `<tr><td>${esc(m.label)}</td><td class="num">${money(m.incoming - m.outgoing)}</td></tr>`).join("")}
    <tr><td>Other · ${esc(i.note)}</td><td class="num">${money(i.other_cents)}</td></tr></table></div>
    <p>Expected <b>${money(snapshot.expected_cents)}</b> · Counted <b>${money(i.counted_cents)}</b> ·
    ${snapshot.difference_cents === 0 ? "Balanced" : `<strong class="error">${money(Math.abs(snapshot.difference_cents))} ${snapshot.difference_cents < 0 ? "short" : "over"}</strong>`}</p>`;
}
async function load() {
    const features = await loadFeatures();
    const [drawer, cash, tournaments] = await Promise.all([api(path), api("/api/cash/sessions"), features.tournaments ? api("/api/tournaments") : { tournaments: [] }]);
    const choices = (label, group, items) => !items.length ? "" : `<h2>${label}</h2><div data-search="${label}"><table>${items.map(x => `<tr><td><label class="check"><input type="checkbox" name="${group}" value="${x.id}">#${x.id} · ${esc(x.name)}</label></td></tr>`).join("")}</table></div>`;
    el("drawer-options").innerHTML = choices("Cash sessions", "sessions", cash.sessions) +
        choices("Tournaments", "tournaments", tournaments.tournaments.filter(t => t.status !== "cancelled")) +
        choices("Promotion movements", "promotions", Object.entries(drawer.promotions).reverse().map(([id, m]) => ({ id, name: m.label + " · " + money(m.incoming - m.outgoing) })));
    initSearch(el("drawer-options"));
    el("drawer-history").innerHTML = drawer.history.map(s => `<details class="card"><summary>${esc(s.input.label)} · ${esc(new Date(s.recorded_at * 1000).toLocaleString())} · ${money(s.difference_cents)} difference</summary>${report(s)}</details>`).join("") || "No counts saved.";
}
function invalidate() {
    generation++;
    el("review-count").hidden = true;
    reviewed = null;
}
el("drawer-form").oninput = invalidate;
el("drawer-form").onsubmit = async (e) => {
    e.preventDefault();
    invalidate();
    const current = generation;
    el("drawer-error").textContent = "";
    try {
        const data = new FormData(el("drawer-form"));
        const input = { label: el("drawer-name").value, opening_cents: dollarsToCents(el("opening").value),
            counted_cents: dollarsToCents(el("drawer-total").value), other_cents: dollarsToCents(el("other").value),
            note: el("drawer-note").value, sessions: data.getAll("sessions").map(Number), tournaments: data.getAll("tournaments").map(Number),
            promotions: data.getAll("promotions").map(Number) };
        const d = await post(path, input);
        if (current !== generation)
            return;
        reviewed = { ...input, review: d.review };
        el("drawer-review").innerHTML = report(d.snapshot);
        el("review-count").hidden = false;
        el("review-count").scrollIntoView({ block: "nearest" });
    }
    catch (e) {
        fail(e);
    }
};
el("record-count").onclick = async () => {
    if (!reviewed)
        return;
    const count = reviewed;
    invalidate();
    try {
        await post(path, count);
        location.reload();
    }
    catch (e) {
        fail(e);
    }
};
load().catch(fail);
