// Generated from ui/pages/admin_profile_edit.ts by npm run build.
document.getElementById("nav").innerHTML = nav("Profiles");
const id = pathId();
const isNew = id === "new";
async function copyProfile() {
    const name = document.getElementById("f-name").value || "this profile";
    if (!confirm("Copy profile \"" + name + "\"? Unsaved changes are not included; the copy opens for editing."))
        return;
    try {
        const d = await post("/api/profiles/" + id + "/duplicate");
        location.href = "/admin/profiles/" + d.profile.id;
    }
    catch (e) {
        showError(document.getElementById("error"), e);
    }
}
document.getElementById("copy-profile").hidden = isNew;
document.getElementById("f-game").addEventListener("change", ev => {
    if (/^(PLO|Drawmaha|pot[ -]?limit)/i.test(ev.target.value.trim()))
        equalBlinds();
});
function fillForm(p) {
    const set = (id, v) => document.getElementById(id).value = v;
    set("f-name", p.name);
    set("f-game", p.game);
    set("f-notes", p.notes || "");
    loadStructure(p);
    const payout = p.payout_structure || { mode: "auto" };
    set("f-payout-mode", payout.mode || "auto");
    if (payout.percents)
        set("f-payout-percents", payout.percents.join(", "));
    const points = p.points_formula || {};
    set("f-points-type", points.type || "sqrt");
    set("f-points-part", points.participation ?? 1);
    set("f-points-base", points.base ?? 10);
    if (points.points)
        set("f-points-table", points.points.join(", "));
    set("f-points-first", points.first ?? 50);
    set("f-points-decay", points.decay ?? 5);
    syncConditional();
}
function syncConditional() {
    const mode = document.getElementById("f-payout-mode").value;
    document.getElementById("payout-custom-wrap").style.display = mode === "custom" ? "" : "none";
    const type = document.getElementById("f-points-type").value;
    document.querySelectorAll("[data-points]").forEach(el => {
        el.style.display = el.dataset.points === type ? "" : "none";
    });
}
document.getElementById("f-payout-mode").addEventListener("change", syncConditional);
document.getElementById("f-points-type").addEventListener("change", syncConditional);
function parseList(v) {
    return v.split(",").map(x => parseFloat(x.trim())).filter(x => !isNaN(x));
}
document.getElementById("form").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const val = (id) => document.getElementById(id).value;
    const payoutMode = val("f-payout-mode");
    const payout_structure = payoutMode === "custom"
        ? { mode: "custom", percents: parseList(val("f-payout-percents")) }
        : { mode: "auto" };
    const pointsType = val("f-points-type");
    const points_formula = { type: pointsType, participation: parseFloat(val("f-points-part")) || 0 };
    if (pointsType === "sqrt")
        points_formula.base = parseFloat(val("f-points-base")) || 10;
    if (pointsType === "table")
        points_formula.points = parseList(val("f-points-table"));
    if (pointsType === "linear") {
        points_formula.first = parseFloat(val("f-points-first")) || 50;
        points_formula.decay = parseFloat(val("f-points-decay")) || 5;
    }
    try {
        const body = {
            name: val("f-name"), game: val("f-game") || "NLHE", notes: val("f-notes"),
            ...structureValues(),
            payout_structure, points_formula,
        };
        if (isNew)
            await post("/api/profiles", body);
        else
            await put("/api/profiles/" + id, body);
        location.href = "/admin/profiles";
    }
    catch (e) {
        showError(document.getElementById("error"), e);
    }
});
(async () => {
    if (isNew) {
        document.getElementById("title").textContent = "New profile";
        fillForm({
            name: "", game: "NLHE", notes: "", buyin_cents: 10000, starting_stack: 25000,
            bounty_cents: 0, promo_cents: 500, house_fee_cents: 0, reentry_enabled: true, reentry_cost_cents: 10000,
            reentry_chips: 25000, reentry_max: 0, reentry_until_level: 7,
            rebuy_enabled: false, rebuy_cost_cents: 10000, rebuy_chips: 25000,
            rebuy_max: 0, rebuy_until_level: 7,
            addon_enabled: false, addon_cost_cents: 5000, addon_chips: 10000,
            payout_structure: { mode: "auto" },
            points_formula: { type: "sqrt", base: 10, participation: 1 },
            levels: [
                { small_blind: 50, big_blind: 100, ante: 0, duration_secs: 1080, is_break: false },
                { small_blind: 100, big_blind: 200, ante: 0, duration_secs: 1080, is_break: false },
                { small_blind: 150, big_blind: 300, ante: 0, duration_secs: 1080, is_break: false },
            ],
        });
    }
    else {
        const d = await api("/api/profiles/" + id);
        document.getElementById("title").textContent = "Edit profile";
        fillForm(d.profile);
    }
})().catch(e => showError(document.getElementById("error"), e));
