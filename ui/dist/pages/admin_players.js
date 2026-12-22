// Generated from ui/pages/admin_players.ts by npm run build.
document.getElementById("nav").innerHTML = nav("Players");
let players = [];
let cashStats = null;
async function load() {
    const all = document.getElementById("show-inactive").checked;
    const [d, features] = await Promise.all([
        api("/api/players" + (all ? "?all=1" : "")), loadFeatures(),
    ]);
    players = d.players;
    // Cash history columns while the cash module is on (the
    // endpoint 404s with it off, which simply hides the columns).
    cashStats = null;
    if (features.cash) {
        const stats = await api("/api/cash/players/stats").catch(() => null);
        if (stats) {
            cashStats = new Map(stats.players.map(p => [p.player_id, p]));
        }
    }
    document.getElementById("list").innerHTML = players.length === 0
        ? "No players yet."
        : `<table>
        <tr><th>Name</th><th>Nickname</th><th>Email</th><th>Payment</th>
        ${cashStats ? '<th class="num">Cash sessions</th><th class="num">Cash net</th><th class="num">Cash hourly</th>' : ""}
        <th></th><th></th></tr>
        ${players.map(p => {
            const c = cashStats && cashStats.get(p.id);
            return `<tr data-search-key="${esc(playerLabel(p))}" class="${p.active ? "" : "busted"}">
          <td><a href="/players/${p.id}">${esc(p.name)}</a>${p.active ? "" : ` <span class="badge">inactive</span>
            <button class="small primary" onclick="setActive(${p.id}, true, this)">Reactivate</button>`}</td>
          <td>${esc(p.nickname)}</td>
          <td>${esc(p.email)}</td>
          <td>${p.payment_handle ? esc((p.payment_method ? p.payment_method + ": " : "") + p.payment_handle) : ""}</td>
          ${cashStats ? `<td class="num">${c ? c.sessions : "—"}</td>
          <td class="num ${c && c.net_cents >= 0 ? "pos" : "neg"}">${c ? money(c.net_cents) : "—"}</td>
          <td class="num">${c ? hourlyText(c.hourly_cents) : "—"}</td>` : ""}
          <td class="num"><button class="small" onclick="editPlayer(${p.id})">Edit</button></td>
          <td class="num">${p.active ? `<button class="small danger" onclick="setActive(${p.id}, false, this)">Deactivate</button>` : ""}</td>
        </tr>`;
        }).join("")}
      </table>`;
}
function editPlayer(id) {
    const p = players.find(x => x.id === id);
    if (!p)
        return;
    document.getElementById("f-id").value = String(p.id);
    document.getElementById("f-name").value = p.name;
    document.getElementById("f-nickname").value = p.nickname;
    document.getElementById("f-email").value = p.email;
    document.getElementById("f-notes").value = p.notes;
    document.getElementById("f-payment-method").value = p.payment_method || "";
    document.getElementById("f-payment-handle").value = p.payment_handle || "";
    document.getElementById("f-active").checked = p.active;
    document.getElementById("form-title").textContent = "Edit " + p.name;
    document.getElementById("submit").textContent = "Save changes";
    document.getElementById("cancel").style.display = "";
    window.scrollTo({ top: 0, behavior: "smooth" });
}
function resetForm() {
    document.getElementById("form").reset();
    document.getElementById("f-id").value = "";
    document.getElementById("f-active").checked = true;
    document.getElementById("form-title").textContent = "Add player";
    document.getElementById("submit").textContent = "Add player";
    document.getElementById("cancel").style.display = "none";
    document.getElementById("error").textContent = "";
}
async function setActive(id, active, button) {
    const p = players.find(x => x.id === id);
    if (!p || button.disabled)
        return;
    if (!active && !confirm("Deactivate " + p.name + "? Their history is kept."))
        return;
    button.disabled = true;
    try {
        if (active)
            await post(`/api/players/${id}/reactivate`);
        else
            await del(`/api/players/${id}`);
        if (document.getElementById("f-id").value === String(id)) {
            document.getElementById("f-active").checked = active;
        }
        await load();
    }
    catch (e) {
        alert(errorMessage(e));
    }
    finally {
        button.disabled = false;
    }
}
document.getElementById("cancel").addEventListener("click", resetForm);
document.getElementById("show-inactive").addEventListener("change", load);
document.getElementById("form").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const body = {
        name: document.getElementById("f-name").value,
        nickname: document.getElementById("f-nickname").value,
        email: document.getElementById("f-email").value,
        notes: document.getElementById("f-notes").value,
        payment_method: document.getElementById("f-payment-method").value,
        payment_handle: document.getElementById("f-payment-handle").value,
        active: document.getElementById("f-active").checked,
    };
    const id = document.getElementById("f-id").value;
    try {
        if (id)
            await put("/api/players/" + id, body);
        else
            await post("/api/players", body);
        resetForm();
        await load();
    }
    catch (e) {
        showError(document.getElementById("error"), e);
    }
});
load().catch(e => showError(document.getElementById("list"), e));
