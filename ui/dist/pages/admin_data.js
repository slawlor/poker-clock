// Generated from ui/pages/admin_data.ts by npm run build.
const el = document.getElementById.bind(document);
el("nav").innerHTML = nav("Data");
const descriptions = {
    all: "All players and every enabled module's data: seasons, templates and tournaments (entries, payouts, points, knockouts, seats, check-ins, waitlists), event credit accruals and the full event credit adjustment history, the club logo, the custom sound library, cash-game sessions and, when enabled, the host credit ledger and policy. Disabled modules' data is omitted.",
    players: "Roster details and, when enabled, the host credit ledger and policy. No event credit balances travel with a players export. Tournament history travels with tournament records.",
    profiles: "Reusable templates with blind schedules, breaks, buy-ins, payouts, chip colours, display settings and any custom sounds they assign. No event credit balances.",
    seasons: "Season dates, scoring rules and best-result limits. No event credit balances. For standings, export a season with tournament records.",
    season: "The selected season, all its tournaments and their linked templates and players. Standings rebuild from finalized results. Includes event credit accruals plus the full adjustment history of players who accrued in these tournaments, so redeemed credit is never resurrected; it may under-transfer credit funded elsewhere, or be refused if redemptions exceed the credit in the file and on the importing installation. Contains private adjustment history — keep it private.",
    tournaments: "Each tournament includes its full history, schedule, linked season, template, participating or waiting players and any custom sounds it assigns. Includes event credit accruals plus the full adjustment history of players who accrued in the exported tournaments, so redeemed credit is never resurrected; it may under-transfer credit funded elsewhere, or be refused if redemptions exceed the credit in the file and on the importing installation. Contains private adjustment history — keep it private.",
    csv: "A spreadsheet containing the full roster, including inactive players."
};
async function selectScope() {
    const scope = el("scope").value;
    const resource = scope === "season" ? "seasons" : scope;
    const choose = ["seasons", "profiles", "tournaments"].includes(resource);
    el("description").textContent = descriptions[scope];
    el("export-error").textContent = "";
    el("download").textContent = scope === "csv" ? "Download CSV" : "Download JSON";
    el("subset").hidden = !choose;
    const select = el("selection");
    select.replaceChildren();
    el("download").disabled = choose;
    if (!choose)
        return;
    try {
        const data = await api("/api/" + resource);
        if (scope !== el("scope").value)
            return;
        if (scope !== "season")
            select.add(new Option("All", ""));
        for (const item of data[resource]) {
            select.add(new Option([playerLabel(item), item.scheduled_at || item.starts_on, "#" + item.id].filter(Boolean).join(" · "), item.id));
        }
        if (!data[resource].length)
            throw Error("No matching records to export.");
        el("download").disabled = false;
    }
    catch (e) {
        showError(el("export-error"), e);
    }
}
el("scope").onchange = selectScope;
// Export scopes for disabled modules only error (the fetch
// 404s / the server refuses the scope), so drop them once the
// switches are known; all/players/CSV are core and stay.
loadFeatures().then(features => {
    const scopeModules = {
        profiles: "tournaments", tournaments: "tournaments",
        seasons: "seasons", season: "seasons",
    };
    for (const option of [...el("scope").options]) {
        const module = scopeModules[option.value];
        if (module && !features[module])
            option.remove();
    }
    selectScope();
});
function saveCSV(players) {
    const link = document.createElement("a");
    link.href = URL.createObjectURL(new Blob(["\uFEFF", playerCSV(players)], { type: "text/csv;charset=utf-8" }));
    link.download = "poker-clock-players.csv";
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), 10000);
}
el("sample").onclick = () => saveCSV([]);
el("download").onclick = async () => {
    const scope = el("scope").value;
    const query = new URLSearchParams({ scope: scope === "csv" ? "players" : scope });
    if (el("selection").value)
        query.set("id", el("selection").value);
    const path = "/api/data/export?" + query;
    try {
        if (scope === "csv")
            saveCSV((await api(path)).players);
        else
            location.assign(path);
    }
    catch (e) {
        showError(el("export-error"), e);
    }
};
let starter = null;
const starterPath = "/api/data/bootstrap";
el("starter-sample").onclick = async () => {
    try {
        const spec = await api(starterPath + "/openapi.json");
        const examples = spec.paths[starterPath].post.requestBody.content["application/json"].examples;
        const link = document.createElement("a");
        link.href = URL.createObjectURL(new Blob([JSON.stringify(examples.setup.value, null, 2)], { type: "application/json" }));
        link.download = "poker-clock-starter.json";
        link.click();
        setTimeout(() => URL.revokeObjectURL(link.href), 10000);
    }
    catch (e) {
        showError(el("starter-error"), e);
    }
};
el("starter-file").onchange = () => {
    starter = null;
    el("starter-apply").hidden = true;
    el("starter-preview").disabled = !el("starter-file").files.length;
    el("starter-report").textContent = el("starter-error").textContent = "";
};
async function loadStarter(apply) {
    const file = el("starter-file");
    if (apply && !starter)
        return;
    file.disabled = el("starter-preview").disabled = true;
    el("starter-apply").hidden = true;
    el("starter-report").textContent = el("starter-error").textContent = "";
    try {
        if (file.files[0].size > 16 * 1024 * 1024)
            throw new Error("Starter files are limited to 16 MiB.");
        if (!apply)
            starter = await file.files[0].text();
        const d = await api(starterPath + "?apply=" + apply, { method: "POST", body: starter });
        const records = Object.entries(d.records);
        el("starter-report").innerHTML = `<h3>${apply ? "Imported" : "Preview"} · ${esc(d.source)}</h3>` +
            records.map(([name, r]) => `<p>${esc(name)} · ${r.added} new · ${r.matched} already imported</p>`).join("") +
            Object.entries(d.credit_changes_cents).map(([pid, n]) => `<p>Player #${esc(pid)} · ${money(Math.abs(n))} ${n < 0 ? "owed to host" : "held for player"}</p>`).join("");
        el("starter-apply").hidden = apply || !records.some(([, r]) => r.added);
    }
    catch (e) {
        showError(el("starter-error"), e);
    }
    finally {
        file.disabled = el("starter-preview").disabled = false;
    }
}
el("starter-preview").onclick = () => loadStarter(false);
el("starter-apply").onclick = () => loadStarter(true);
let pending = null;
let eventCreditDigest = null;
function resetPreview() {
    pending = null;
    eventCreditDigest = null;
    el("preview").replaceChildren();
    el("import-error").textContent = "";
    el("apply").hidden = true;
    el("changed-copy-field").hidden = true;
    el("changed-copy").checked = false;
    el("credit-choice").hidden = el("legacy-choice").hidden = true;
    el("event-credit-choice").hidden = true;
    el("replace-credit").checked = el("preserve-legacy").checked = false;
    el("confirm-event-credit").checked = false;
    el("inspect").disabled = !el("file").files.length;
}
el("file").onchange = resetPreview;
function showReport(report, { apply, copy, replace }) {
    const categories = { players: "Players", profiles: "Templates", seasons: "Seasons", tournaments: "Tournaments", sounds: "Sounds", credit_transactions: "Credit transactions", cash_sessions: "Cash sessions", cash_seats: "Cash seats", cash_entries: "Cash entries", settlements: "Settle-up transfers", event_credit_adjustments: "Event credit adjustments" };
    const added = Object.keys(categories).reduce((n, key) => n + report[key].added, 0);
    const importable = added || report.branding || report.credit_links || report.payout_updates;
    el("preview").innerHTML = `<h2>${apply ? "Import complete" : "Preview"}</h2>
    <div><table><tr><th>Records</th><th class="num">${apply ? "Added" : "To add"}</th><th class="num">Matched</th><th class="num">Skipped</th></tr>
    ${Object.entries(categories).map(([key, title]) => `<tr><td>${title}</td><td class="num">${report[key].added}</td><td class="num">${report[key].matched}</td><td class="num">${report[key].skipped || 0}</td></tr>`).join("")}</table></div>
    <p>${report.entries} entries · ${report.results} results · ${report.bounties} knockouts · ${report.arrivals} arrivals</p>
    ${report.paused ? `<p>${report.paused} running clock${report.paused === 1 ? "" : "s"} ${apply ? "imported" : "will import"} paused.</p>` : ""}
    ${report.branding ? `<p>Club logo ${apply ? "replaced" : "will be replaced"}.</p>` : ""}
    ${report.credit_links ? `<p>${report.credit_links} credit transactions ${apply ? "linked" : "to link"} to tournaments.</p>` : ""}
    ${report.credit_warnings.map(text => `<p>${esc(text)}</p>`).join("")}
    ${(report.event_credit_warnings || []).map(text => `<p>${esc(text)}</p>`).join("")}
    ${(report.event_credit_changes || []).length ? `<h3>Event credit</h3>
      <div><table><tr><th>Player</th><th class="num">Before</th><th class="num">Accrual added</th><th class="num">Pending</th><th class="num">Positive adjustments</th><th class="num">Negative adjustments</th><th class="num">Excluded</th><th class="num">Held</th><th class="num">Change</th><th class="num">After</th></tr>
      ${report.event_credit_changes.map(c => `<tr><td>${esc(c.player)}</td><td class="num">${money(c.before_cents)}</td><td class="num">${money(c.accrual_added_cents)}</td><td class="num">${money(c.pending_added_cents)}</td><td class="num">${money(c.positive_adjustments_cents)}</td><td class="num">${money(c.negative_adjustments_cents)}</td><td class="num">${money(c.excluded_accrual_cents)}</td><td class="num">${money(c.held_accrual_cents)}</td><td class="num">${money(c.delta_cents)}</td><td class="num">${money(c.after_cents)}</td></tr>`).join("")}</table></div>` : ""}
    ${report.event_credit_held ? `<p><b>Event credit held:</b> adjustments will not merge while tournaments conflict. Import the changed tournaments as copies or resolve the conflict, then preview again.</p>` : ""}
    ${report.credit_changes.length ? `<h3>Credit settings · ${replace ? "replaced" : "keep local by default"}</h3>
      <div><table><tr><th>Setting</th><th>Local</th><th>File</th></tr>
      ${report.credit_changes.map(c => `<tr><td>${esc(c.player || "Host")} · ${esc(c.field.replaceAll("_", " "))}</td><td>${esc(c.before ?? "Default")}</td><td>${esc(c.after ?? "Default")}</td></tr>`).join("")}</table></div>` : ""}
    ${report.legacy_bounties.map(row => `<p>Historical fixed bounties · ${esc(row.name)} · ${money(row.unawarded_cents)} unawarded</p>`).join("")}
    <p class="muted">Identical roster details, templates and seasons are reused. Changed details create separate records.</p>
    ${report.skipped.length ? `<p>Skipped: ${report.skipped.map(esc).join(", ")}</p>` : ""}
    ${(report.notes || []).map(text => `<p>${esc(text)}</p>`).join("")}
    ${report.conflicts.length ? `<p><b>Changed tournaments:</b> ${report.conflicts.map(esc).join(", ")} — a tournament with the same name, date and creation time already exists here, but its contents differ. ${apply ? (copy ? "Imported as separate copies; the existing tournaments were left untouched." : "Not imported; the existing tournaments were left untouched.") : "Tick the box below to import them as separate copies, or leave it unticked to keep only the existing versions."}</p>` : ""}
    ${!apply && !importable && !report.conflicts.length && !report.credit_changes.length ? "<p>Nothing new to import.</p>" : ""}`;
    el("changed-copy-field").hidden = apply || !report.conflicts.length;
    el("credit-choice").hidden = apply || !report.credit_changes.length;
    el("legacy-choice").hidden = apply || !report.legacy_bounties.length;
    el("event-credit-choice").hidden = apply || !report.event_credit_requires_confirmation;
    if (!apply)
        el("confirm-event-credit").checked = false;
    const updateApply = () => {
        const selected = importable ||
            (report.credit_changes.length && el("replace-credit").checked) ||
            (report.conflicts.length && el("changed-copy").checked);
        el("apply").hidden = apply || !selected || report.event_credit_held ||
            (report.legacy_bounties.length > 0 && !el("preserve-legacy").checked) ||
            (report.event_credit_requires_confirmation && !el("confirm-event-credit").checked);
    };
    for (const id of ["replace-credit", "preserve-legacy", "confirm-event-credit"])
        el(id).onchange = updateApply;
    // Toggling the copy choice changes what the event credit
    // merge does, so it re-previews instead of just enabling apply.
    el("changed-copy").onchange = () => { updateApply(); if (pending)
        return transfer(false, true); };
    updateApply();
}
async function transfer(apply, repreview = false) {
    const file = el("file").files[0];
    if (!file || (apply && !pending) || (repreview && !pending))
        return;
    if (!apply && !repreview)
        resetPreview();
    el("file").disabled = el("apply").disabled = el("inspect").disabled = true;
    el("import-error").textContent = "";
    try {
        if (file.size > 64 * 1024 * 1024)
            throw Error("File exceeds 64 MiB. Export smaller groups of records.");
        if (!apply && !repreview) {
            const text = (await file.text()).replace(/^\uFEFF/, "");
            pending = /\.csv$/i.test(file.name) ? JSON.stringify(parseCSV(text)) : text;
        }
        const copy = el("changed-copy").checked;
        const replace = apply && el("replace-credit").checked;
        const params = new URLSearchParams({ apply: String(apply), changed_as_copy: String(copy),
            replace_credit_settings: String(replace), preserve_legacy_bounties: String(apply && el("preserve-legacy").checked) });
        if (apply && eventCreditDigest && el("confirm-event-credit").checked)
            params.set("confirm_event_credit", eventCreditDigest);
        const report = await api("/api/data/import?" + params, { method: "POST", body: pending });
        eventCreditDigest = report.event_credit_digest || null;
        showReport(report, { apply, copy, replace });
        if (apply) {
            pending = null;
            eventCreditDigest = null;
            el("file").value = "";
            await selectScope();
        }
    }
    catch (e) {
        resetPreview();
        showError(el("import-error"), errorMessage(e) === "HTTP 413" ? new Error("Import exceeds 64 MiB. Split the file into smaller exports.") : e);
    }
    finally {
        el("file").disabled = el("apply").disabled = false;
        el("inspect").disabled = !el("file").files.length;
    }
}
el("inspect").onclick = () => transfer(false);
el("apply").onclick = () => transfer(true);
