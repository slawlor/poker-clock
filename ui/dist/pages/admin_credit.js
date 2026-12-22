// Generated from ui/pages/admin_credit.ts by npm run build.
document.getElementById("nav").innerHTML = nav("Credit");
const el = document.getElementById.bind(document);
const tz = () => -new Date().getTimezoneOffset();
const zone = () => Intl.DateTimeFormat().resolvedOptions().timeZone;
const zoneQuery = () => new URLSearchParams({ tz_offset_minutes: String(tz()), time_zone: zone() || "" }).toString();
let settings = null;
let selected = null;
let playerGeneration = 0;
function fmt(cents) {
    const sym = esc(settings?.currency_symbol || "$");
    const neg = cents < 0;
    const abs = Math.abs(cents);
    const text = sym + Math.floor(abs / 100).toLocaleString("en-CA") +
        "." + String(abs % 100).padStart(2, "0");
    return neg ? "-" + text : text;
}
function statusText(a) {
    if (a.status === "owes_host")
        return `<span class="neg">Owes host</span>`;
    if (a.status === "on_deposit")
        return `<span class="pos">On deposit</span>`;
    return "Square";
}
function fail(e) { showError(el("error"), e); }
async function load() {
    const d = await api("/api/credit");
    settings = d.settings;
    el("totals").innerHTML =
        `<span class="chip">Owed to host <b>${fmt(d.totals.owed_to_host_cents)}</b></span>` +
            `<span class="chip">Held for players <b>${fmt(d.totals.held_for_players_cents)}</b></span>` +
            `<span class="chip">Net <b>${fmt(d.totals.net_cents)}</b></span>`;
    el("download-all").href = "/api/credit/statements.txt?" + zoneQuery();
    el("accounts").innerHTML = d.accounts.length === 0
        ? "No players yet. Add players first, then run their credit here."
        : `<table class="credit-table"><tr><th>Player</th><th class="num">Balance</th>
       <th>Status</th><th>Debt age</th><th class="num">Limit / headroom</th><th></th></tr>` +
            d.accounts.map(a => `<tr data-search-key="${esc(playerLabel(a))}">
        <td><b>${esc(a.name)}</b>${a.active ? "" : ' <span class="muted">(inactive)</span>'}</td>
        <td class="num">${fmt(a.balance_cents)}</td>
        <td>${statusText(a)}${a.overdue ? ' <span class="badge paused">overdue</span>' : ""}</td>
        <td>${a.days_owing == null ? "—" : a.days_owing + " day" + (a.days_owing === 1 ? "" : "s")}</td>
        <td class="num">${a.effective_limit_cents == null ? "—"
                : fmt(a.effective_limit_cents) + " / " + fmt(a.headroom_cents)}</td>
        <td><button class="small" onclick="selectPlayer(${a.player_id})">Open</button></td>
      </tr>`).join("") + "</table>";
    fillSettings();
    if (selected)
        await selectPlayer(selected, true);
}
function fillSettings() {
    el("set-host").value = settings.host_name;
    el("set-currency").value = settings.currency_symbol;
    el("set-recent").value = settings.statement_recent_count;
    el("set-grace").value = settings.grace_days;
    el("set-rate").value = String(settings.interest_rate_bps / 100);
    el("set-default-limit").value = settings.default_credit_limit_cents == null
        ? "" : centsToDollars(settings.default_credit_limit_cents);
    el("set-limit-mode").value = settings.credit_limit_mode;
    el("set-same-night").checked = settings.same_night_reminder;
    el("set-instructions").value = settings.payment_instructions;
}
async function saveSettings() {
    el("error").textContent = "";
    try {
        const limit = el("set-default-limit").value.trim();
        await put("/api/credit/settings", {
            host_name: el("set-host").value.trim(),
            currency_symbol: el("set-currency").value.trim(),
            statement_recent_count: parseInt(el("set-recent").value) || 17,
            grace_days: parseInt(el("set-grace").value) || 0,
            interest_rate_bps: Math.round((parseFloat(el("set-rate").value) || 0) * 100),
            same_night_reminder: el("set-same-night").checked,
            default_credit_limit_cents: limit === "" ? null : dollarsToCents(limit),
            credit_limit_mode: el("set-limit-mode").value,
            payment_instructions: el("set-instructions").value,
        });
        await load();
    }
    catch (e) {
        fail(e);
    }
}
async function selectPlayer(playerId, keepScroll) {
    const generation = ++playerGeneration;
    if (selected !== playerId) {
        el("txn-amount").value = "";
        el("txn-kind").selectedIndex = 0;
        el("txn-note").value = "";
        el("txn-when").value = "";
        el("import-file").value = "";
    }
    selected = playerId;
    el("detail-card").hidden = true;
    const query = zoneQuery();
    const d = await api(`/api/credit/players/${playerId}?${query}`).catch(fail);
    if (!d || generation !== playerGeneration)
        return;
    settings = d.settings;
    el("detail-card").hidden = false;
    el("detail-title").textContent = d.name;
    el("detail-summary").innerHTML =
        `Balance <b>${fmt(d.balance_cents)}</b> · ${statusText(d)}` +
            (d.days_owing != null ? ` · owing for ${d.days_owing} day(s)` : "") +
            (d.overdue ? ` · <b>overdue</b> (grace ${settings.grace_days} days)` : "") +
            (d.accrued_interest_cents > 0
                ? ` · accrued interest ${fmt(d.accrued_interest_cents)}` : "");
    el("post-interest").hidden = !(d.accrued_interest_cents > 0);
    el("statement-download").href =
        `/api/credit/players/${playerId}/statement.txt?${query}`;
    el("statement-status").textContent = "";
    el("statement-text").hidden = true;
    el("statement-text").value = d.statement;
    const mail = el("statement-mail");
    mail.hidden = !d.email;
    mail.removeAttribute("href");
    if (d.email) {
        const recipient = encodeURIComponent(d.email.trim()).replace("%40", "@");
        mail.href = "mailto:" + recipient + "?subject=Credit%20statement&body=" +
            encodeURIComponent(d.statement.replace(/\r?\n/g, "\r\n"));
    }
    el("acct-limit").value = d.credit_limit_cents == null
        ? "" : centsToDollars(d.credit_limit_cents);
    const voided = new Set(d.transactions.map(t => t.reverses_id));
    el("history").innerHTML = d.transactions.length === 0
        ? "No transactions yet."
        : `<table><tr><th>When</th><th>What</th><th class="num">Amount</th>
       <th class="num">Balance</th><th>Note</th><th></th></tr>` +
            d.transactions.map(t => `<tr>
        <td>${new Date(t.created_at * 1000).toLocaleString()}</td>
        <td>${esc(t.label)}${t.reverses_id ? ' <span class="muted">(void)</span>' : ""}</td>
        <td class="num">${fmt(t.amount_cents)}</td>
        <td class="num">${fmt(t.balance_after_cents)}</td>
        <td>${esc(t.note)}</td>
        <td>${t.reverses_id ? "" : voided.has(t.id) ? "Voided" : `<button class="small" onclick="voidTxn(${t.id})">Void</button>`}</td>
      </tr>`).join("") + "</table>";
    if (!keepScroll)
        el("detail-card").scrollIntoView({ behavior: "smooth" });
}
async function recordTxn() {
    el("error").textContent = "";
    if (!selected || el("detail-card").hidden)
        return;
    const generation = playerGeneration;
    try {
        const when = el("txn-when").value;
        const data = await submitMoney(`/api/credit/players/${selected}/transactions`, {
            kind: el("txn-kind").value,
            amount_cents: dollarsToCents(el("txn-amount").value),
            note: el("txn-note").value.trim(),
            created_at: when ? Math.floor(new Date(when).getTime() / 1000) : null,
        }, () => generation === playerGeneration, "POST", el("record-txn"));
        if (!data)
            return;
        el("txn-amount").value = "";
        el("txn-note").value = "";
        el("txn-when").value = "";
        if (data.reminder)
            alert(data.reminder);
        await load();
    }
    catch (e) {
        fail(e);
    }
}
async function voidTxn(txnId) {
    if (!confirm("Void this transaction? An offsetting adjustment entry is recorded; the original stays in the ledger."))
        return;
    try {
        const generation = playerGeneration;
        const url = `/api/credit/players/${selected}/transactions/${txnId}/void`;
        const res = await fetch(url, { method: "POST", headers: { "Content-Type": "application/json" }, body: "{}" });
        const data = await res.json().catch(() => ({}));
        if (generation !== playerGeneration)
            return;
        if (res.status === 409 && data.requires_confirmation) {
            const dialog = el("void-dialog");
            el("void-warning").textContent = data.warnings.join(" ");
            el("void-payment").hidden = !data.settlement;
            el("keep-paid").checked = false;
            dialog.returnValue = "";
            dialog.showModal();
            await new Promise(resolve => dialog.addEventListener("close", resolve, { once: true }));
            if (generation !== playerGeneration || dialog.returnValue !== "void")
                return;
            await post(url, { confirm: true, keep_paid: data.settlement && el("keep-paid").checked });
        }
        else if (!res.ok)
            throw new Error(data.error || "HTTP " + res.status);
        await load();
    }
    catch (e) {
        fail(e);
    }
}
async function postInterest() {
    if (!confirm("Post the accrued interest as a transaction?"))
        return;
    try {
        await post(`/api/credit/players/${selected}/post-interest`, {});
        await load();
    }
    catch (e) {
        fail(e);
    }
}
async function saveAccount() {
    el("error").textContent = "";
    try {
        const limit = el("acct-limit").value.trim();
        await put(`/api/credit/players/${selected}/account`, {
            credit_limit_cents: limit === "" ? null : dollarsToCents(limit),
        });
        await load();
    }
    catch (e) {
        fail(e);
    }
}
async function copyStatement() {
    const field = el("statement-text");
    const status = el("statement-status");
    const text = field.value;
    const player = selected;
    let copied = false;
    if (navigator.clipboard?.writeText) {
        try {
            await navigator.clipboard.writeText(text);
            copied = true;
        }
        catch { /* Browser permission denied. Try selection below. */ }
    }
    if (selected !== player || field.value !== text)
        return;
    if (!copied) {
        // LAN HTTP has no Clipboard API. Keep the selection for manual copy
        // if the browser also blocks the legacy copy command.
        field.hidden = false;
        field.focus();
        field.select();
        try {
            copied = document.execCommand("copy");
        }
        catch { /* manual copy */ }
    }
    field.hidden = copied;
    status.textContent = copied ? "Statement copied." :
        "Automatic copy is unavailable. Use Copy on the selected text below.";
}
async function importStatement() {
    el("error").textContent = "";
    const file = el("import-file").files[0];
    if (!file) {
        fail(new Error("Choose a statement .txt file first"));
        return;
    }
    try {
        const generation = playerGeneration;
        const player = selected;
        const text = await file.text();
        if (generation !== playerGeneration || el("import-file").files[0] !== file)
            return;
        const d = await post(`/api/credit/players/${player}/import-statement`, { text, tz_offset_minutes: tz(), time_zone: zone() });
        if (generation !== playerGeneration)
            return;
        alert(`Imported ${d.imported_transactions} transaction(s). Balance ${fmt(d.balance_cents)}.`);
        el("import-file").value = "";
        await load();
    }
    catch (e) {
        fail(e);
    }
}
load().catch(fail);
