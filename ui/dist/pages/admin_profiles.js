// Generated from ui/pages/admin_profiles.ts by npm run build.
document.getElementById("nav").innerHTML = nav("Profiles");
function rulesSummary(p) {
    const bits = [];
    if (p.registration_until_level === -1)
        bits.push("Registration closes at start");
    if (p.registration_until_level > 0)
        bits.push("Registration through L" + p.registration_until_level);
    if (p.options.seats_per_table)
        bits.push(p.options.seats_per_table + " seats per table");
    if (p.options.mystery)
        bits.push("Mystery knockout");
    if (p.options.progressive)
        bits.push("Progressive knockout");
    if (p.bounty_cents > 0)
        bits.push(money(p.bounty_cents) + " bounty");
    if (p.promo_cents > 0)
        bits.push(money(p.promo_cents) + " promo");
    if (p.house_fee_cents > 0)
        bits.push(money(p.house_fee_cents) + " house fee");
    if (p.event_credit_cents > 0)
        bits.push(money(p.event_credit_cents) + " event credit per entry");
    if (p.reentry_enabled)
        bits.push("re-entry " + money(p.reentry_cost_cents) +
            (p.reentry_max ? " ×" + p.reentry_max : "") +
            (p.reentry_until_level ? " thru L" + p.reentry_until_level : ""));
    if (p.rebuy_enabled)
        bits.push("rebuy " + money(p.rebuy_cost_cents) +
            (p.rebuy_max ? " ×" + p.rebuy_max : "") +
            (p.rebuy_until_level ? " thru L" + p.rebuy_until_level : ""));
    if (p.addon_enabled)
        bits.push("add-on " + money(p.addon_cost_cents));
    return bits.join(" · ") || "freezeout";
}
function scheduleSummary(p) {
    const play = p.levels.filter(l => !l.is_break);
    const durations = new Set(play.map(l => l.duration_secs));
    const timing = durations.size === 1 ? durationText(play[0].duration_secs) + " each" : "variable timing";
    const equal = play.every(l => l.small_blind === l.big_blind && !l.ante);
    return play.length + " levels · " + timing + (equal ? " · equal blinds, no ante" : "");
}
async function load() {
    const d = await api("/api/profiles");
    document.getElementById("list").innerHTML = d.profiles.length === 0
        ? `<section class="card">No profiles yet.</section>`
        : d.profiles.map((p) => `
      <section class="card" data-search-key="${esc(p.name)} ${esc(p.game)}">
        <div class="row" style="justify-content:space-between">
          <div>
            <span class="big">${esc(p.name)}</span>
            <span class="badge">${esc(p.game)}</span>
          </div>
          <div class="row">
            <a class="btn small" href="/profiles/${p.id}/structure" target="_blank">Structure sheet</a>
            <a class="btn small" href="/admin/profiles/${p.id}">Edit</a>
            <button class="small" onclick="duplicate(${p.id}, ${esc(JSON.stringify(p.name))})">Copy</button>
            <button class="small danger" onclick="remove(${p.id}, ${esc(JSON.stringify(p.name))})">Delete</button>
          </div>
        </div>
        <p style="margin:0.5rem 0 0">
          ${money(p.buyin_cents)} buy-in · ${chips(p.starting_stack)} stack · ${esc(rulesSummary(p))}
          <span class="muted">· ${scheduleSummary(p)}</span>
        </p>
        ${p.notes ? `<p class="muted" style="margin:0.3rem 0 0">${esc(p.notes)}</p>` : ""}
      </section>`).join("");
}
async function duplicate(id, name) {
    if (!confirm("Copy profile \"" + name + "\"? The copy opens for editing."))
        return;
    try {
        const d = await post("/api/profiles/" + id + "/duplicate");
        location.href = "/admin/profiles/" + d.profile.id;
    }
    catch (e) {
        alert(errorMessage(e));
    }
}
async function remove(id, name) {
    if (!confirm("Delete profile \"" + name + "\"? Existing tournaments keep their settings."))
        return;
    try {
        await del("/api/profiles/" + id);
        await load();
    }
    catch (e) {
        alert(errorMessage(e));
    }
}
load().catch(e => showError(document.getElementById("list"), e));
