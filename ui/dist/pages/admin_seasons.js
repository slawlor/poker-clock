// Generated from ui/pages/admin_seasons.ts by npm run build.
document.getElementById("nav").innerHTML = nav("Seasons");
let seasons = [];
function formulaSummary(s) {
    if (!s.points_formula)
        return "profile formula";
    const f = s.points_formula;
    return f.type + (f.base ? " base " + f.base : "") +
        (f.participation ? " +" + f.participation + " participation" : "");
}
async function load() {
    const d = await api("/api/seasons");
    seasons = d.seasons;
    document.getElementById("list").innerHTML = seasons.length === 0
        ? "No seasons yet."
        : `<table>
        <tr><th>Season</th><th>Dates</th><th>Points</th><th>Best N</th><th></th><th></th></tr>
        ${seasons.map(s => `<tr>
          <td><a href="/seasons/${s.id}">${esc(s.name)}</a></td>
          <td>${esc(s.starts_on || "—")} → ${esc(s.ends_on || "—")}</td>
          <td>${esc(formulaSummary(s))}</td>
          <td>${s.best_n_results || "all"}</td>
          <td class="num"><button class="small" onclick="editSeason(${s.id})">Edit</button></td>
          <td class="num"><button class="small danger" onclick="removeSeason(${s.id})">Delete</button></td>
        </tr>`).join("")}
      </table>`;
}
function syncPoints() {
    const mode = document.getElementById("f-points-mode").value;
    document.getElementById("points-part-wrap").style.display = mode === "profile" ? "none" : "";
    document.querySelectorAll("[data-points]").forEach(el => {
        el.style.display = el.dataset.points === mode ? "" : "none";
    });
}
document.getElementById("f-points-mode").addEventListener("change", syncPoints);
function editSeason(id) {
    const s = seasons.find(x => x.id === id);
    if (!s)
        return;
    document.getElementById("f-id").value = s.id;
    document.getElementById("f-name").value = s.name;
    document.getElementById("f-starts").value = s.starts_on;
    document.getElementById("f-ends").value = s.ends_on;
    document.getElementById("f-bestn").value = s.best_n_results;
    const f = s.points_formula;
    document.getElementById("f-points-mode").value = f ? (f.type || "sqrt") : "profile";
    if (f) {
        document.getElementById("f-points-part").value = f.participation ?? 1;
        document.getElementById("f-points-base").value = f.base ?? 10;
        document.getElementById("f-points-table").value = (f.points || []).join(", ");
        document.getElementById("f-points-first").value = f.first ?? 50;
        document.getElementById("f-points-decay").value = f.decay ?? 5;
    }
    syncPoints();
    document.getElementById("form-title").textContent = "Edit " + s.name;
    document.getElementById("submit").textContent = "Save changes";
    document.getElementById("cancel").style.display = "";
    window.scrollTo({ top: 0, behavior: "smooth" });
}
function resetForm() {
    document.getElementById("form").reset();
    document.getElementById("f-id").value = "";
    document.getElementById("f-bestn").value = "0";
    syncPoints();
    document.getElementById("form-title").textContent = "New season";
    document.getElementById("submit").textContent = "Create season";
    document.getElementById("cancel").style.display = "none";
}
async function removeSeason(id) {
    const s = seasons.find(x => x.id === id);
    if (!confirm("Delete season \"" + (s ? s.name : "") + "\"? Tournaments in it keep their results but lose the season link."))
        return;
    try {
        await del("/api/seasons/" + id);
        await load();
    }
    catch (e) {
        alert(errorMessage(e));
    }
}
document.getElementById("cancel").addEventListener("click", resetForm);
document.getElementById("form").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const val = (id) => document.getElementById(id).value;
    const mode = val("f-points-mode");
    let points_formula = null;
    if (mode !== "profile") {
        points_formula = { type: mode, participation: parseFloat(val("f-points-part")) || 0 };
        if (mode === "sqrt")
            points_formula.base = parseFloat(val("f-points-base")) || 10;
        if (mode === "table")
            points_formula.points =
                val("f-points-table").split(",").map(x => parseFloat(x.trim())).filter(x => !isNaN(x));
        if (mode === "linear") {
            points_formula.first = parseFloat(val("f-points-first")) || 50;
            points_formula.decay = parseFloat(val("f-points-decay")) || 5;
        }
    }
    const body = {
        name: val("f-name"),
        starts_on: val("f-starts"),
        ends_on: val("f-ends"),
        best_n_results: parseInt(val("f-bestn")) || 0,
        points_formula,
    };
    const id = document.getElementById("f-id").value;
    try {
        if (id)
            await put("/api/seasons/" + id, body);
        else
            await post("/api/seasons", body);
        resetForm();
        await load();
    }
    catch (e) {
        showError(document.getElementById("error"), e);
    }
});
load().catch(e => showError(document.getElementById("list"), e));
