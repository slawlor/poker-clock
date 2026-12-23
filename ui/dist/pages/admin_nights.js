// Generated from ui/pages/admin_nights.ts by npm run build.
const el = document.getElementById.bind(document);
el("nav").innerHTML = nav("Game night");
const fail = e => { showError(el("night-error"), e); el("night-error").scrollIntoView({ block: "center" }); };
let nights = [], selected = null;
let roster = [], guests = [];
let saving = false, dirty = false;
function localTime(d) {
    return new Date(d.getTime() - d.getTimezoneOffset() * 60000).toISOString().slice(0, 16);
}
const nameOf = (id) => roster.find(p => p.id === id)?.name || "Player #" + id;
function guestList() {
    el("guest-list").innerHTML = guests.length ? `<table><tr><th>Name</th><th>RSVP</th><th></th></tr>` +
        guests.map(g => `<tr><td>${esc(nameOf(g.player_id))}</td><td><select aria-label="RSVP" onchange="reply(${g.player_id},this.value)">${["invited", "yes", "maybe", "no"].map(r => `<option ${r === g.response ? "selected" : ""}>${r}</option>`).join("")}</select></td><td><button type="button" onclick="reply(${g.player_id},'remove')">Remove</button></td></tr>`).join("") + "</table>" : "";
    rsvpCount();
}
function rsvpCount() {
    el("rsvp-count").textContent = guests.filter(g => g.response === "yes").length + " yes · " + guests.length + " invited";
}
function reply(id, response) {
    dirty = true;
    if (response === "remove") {
        guests = guests.filter(g => g.player_id !== id);
        guestList();
        return;
    }
    guests.find(g => g.player_id === id).response = response;
    rsvpCount();
}
function addGuest() {
    const player_id = Number(el("guest").value);
    if (player_id && !guests.some(g => g.player_id === player_id)) {
        guests.push({ player_id, response: "invited" });
        dirty = true;
        guestList();
    }
}
function choose(item) {
    selected = item;
    el("include-next").checked = false;
    for (const option of el("recap-options").querySelectorAll("input"))
        option.checked = false;
    el("night-select").value = String(item?.id || "");
    el("night-form").reset();
    const n = item?.night;
    const d = n ? new Date(n.starts_at * 1000) : new Date();
    if (!n)
        d.setHours(19, 0, 0, 0);
    el("night-date").value = localTime(d);
    el("night-label").value = n?.label || "";
    el("invite").value = n?.invitation || "";
    el("link-event").value = String(n?.tournament_id || "");
    el("mix-publish").checked = !!n?.published;
    el("rotation-mode").value = n?.mode || "manual";
    el("interval").value = String(n?.interval || 1);
    if (n)
        el("night-games").value = n.games.join("\n");
    guests = n ? n.guests.map(g => ({ ...g })) : [];
    guestList();
    el("recurrence").hidden = !!item;
    el("repeat-last").disabled = !item;
    el("live-mix").hidden = !n?.published;
    el("mix-tv").href = "/rotation/" + item?.id;
    el("hand-plus").hidden = el("hand-minus").hidden = n?.mode !== "hands";
    el("advance-game").textContent = n?.mode === "orbit" ? "Orbit complete" : "Next game";
    el("night-error").textContent = el("message").value = el("copy-status").textContent = "";
    dirty = false;
    updateRotation();
}
function newNight(copy = false) {
    if (saving || dirty && !confirm("Discard unsaved edits?"))
        return;
    if (!copy)
        return choose(null);
    const n = selected.night;
    const d = new Date(n.starts_at * 1000);
    d.setDate(d.getDate() + 7);
    // The copy drops the tournament link, and level rotation
    // requires one — keeping the mode would make the copy
    // unsaveable as-is. Fall back to manual and say so.
    const level = n.mode === "level";
    choose({ id: null, revision: 0, repeats: [], night: { ...n, starts_at: d.getTime() / 1000, guests: n.guests.map(g => ({ ...g, response: "invited" })), tournament_id: null, published: false, offset: 0, hands: 0, mode: level ? "manual" : n.mode } });
    if (level)
        el("night-error").textContent = "Level rotation needs a linked tournament, so this copy uses manual rotation. Link a tournament and switch back if you want level rotation.";
    selected = null;
    el("recurrence").hidden = false;
    el("repeat-last").disabled = true;
    dirty = true;
}
el("night-select").onchange = () => {
    if (saving || (dirty && !confirm("Discard unsaved edits?"))) {
        el("night-select").value = String(selected?.id || "");
        return;
    }
    choose(nights.find(n => String(n.id) === el("night-select").value));
};
el("night-form").oninput = () => { dirty = true; };
async function updateRotation() {
    const item = selected;
    if (!item?.night.published)
        return;
    try {
        const { rotation: r } = await api("/api/nights/" + item.id + "/rotation");
        if (selected === item)
            el("mix-current").textContent = r.current + " → " + r.next + (item.night.mode === "hands" ? " · " + item.night.hands + " hands" : "");
    }
    catch {
        if (selected === item)
            el("mix-current").textContent = "Rotation unavailable";
    }
}
async function loadNights(id) {
    nights = (await api("/api/nights")).nights;
    nights.sort((a, b) => b.night.starts_at - a.night.starts_at);
    el("night-select").innerHTML = '<option value="">New night</option>' + nights.map(x => `<option value="${x.id}">${esc(x.night.label)} · ${esc(new Date(x.night.starts_at * 1000).toLocaleString())}</option>`).join("");
    choose(id ? nights.find(x => x.id === id) : nights.find(x => x.night.published) || nights[0]);
}
async function save(night, repeats = [], advanceOnly = false) {
    if (saving)
        return;
    const request = { id: selected?.id ?? null, revision: selected?.revision ?? 0, night, repeats };
    saving = true;
    el("live-mix").inert = true;
    el("night-save").disabled = true;
    el("night-form").inert = true;
    try {
        const d = await post("/api/nights", request);
        if (advanceOnly) {
            // The revision check protects this local copy. Avoid downloading all
            // invitations and resetting the form after every hand.
            selected.night = night;
            selected.revision = d.revision;
            await updateRotation();
        }
        else {
            await loadNights(d.id);
        }
    }
    catch (e) {
        fail(e);
    }
    finally {
        saving = false;
        el("live-mix").inert = false;
        el("night-save").disabled = false;
        el("night-form").inert = false;
    }
}
function advance(delta) {
    if (dirty)
        return fail(Error("Save changes before advancing."));
    save({ ...selected.night, offset: selected.night.offset + delta }, [], true);
}
function hand(delta) {
    if (dirty)
        return fail(Error("Save changes before counting hands."));
    save({ ...selected.night, hands: Math.max(0, selected.night.hands + delta) }, [], true);
}
el("night-form").onsubmit = e => {
    e.preventDefault();
    const d = new Date(el("night-date").value);
    const repeats = [];
    if (!selected)
        for (let i = 1; i < Number(el("occurrences").value); i++) {
            const next = new Date(d);
            next.setDate(d.getDate() + 7 * i);
            repeats.push(next.getTime() / 1000);
        }
    save({ label: el("night-label").value, starts_at: d.getTime() / 1000, invitation: el("invite").value, guests,
        tournament_id: Number(el("link-event").value) || null, published: el("mix-publish").checked,
        games: el("night-games").value.split("\n").map(g => g.trim()).filter(Boolean), mode: el("rotation-mode").value,
        interval: Number(el("interval").value), offset: selected?.night.offset || 0, hands: selected?.night.hands || 0 }, repeats);
};
function message(lines) {
    el("message").value = lines.filter(Boolean).join("\n");
    el("copy-status").textContent = "";
    el("message").scrollIntoView({ block: "center" });
}
function inviteText() {
    message([el("night-label").value, new Date(el("night-date").value).toLocaleString(), el("invite").value, el("night-games").value.split("\n").join(" → "), "Please reply yes, no or maybe."]);
}
async function recap() {
    const current = selected;
    if (!current || dirty)
        return fail(Error("Save or select the night first."));
    const n = current.night, lines = [n.label + " · " + new Date(n.starts_at * 1000).toLocaleDateString()];
    try {
        if (n.tournament_id) {
            const t = await api("/api/tournaments/" + n.tournament_id + "/state");
            if (t.status !== "finished")
                throw Error("Finalize the tournament to include results.");
            lines.push(t.name);
            for (const p of t.players.filter(p => p.finish_position && p.finish_position <= 3).sort((a, b) => a.finish_position - b.finish_position)) {
                lines.push(`#${p.finish_position} ${p.name} · ${money(p.payout_cents)}`);
            }
            const top = Math.max(0, ...t.players.map(p => p.bounty_cents));
            if (top)
                lines.push("Biggest bounty payout · " + t.players.filter(p => p.bounty_cents === top).map(p => p.name).join(", ") + " · " + money(top));
            if (t.season_id && (await loadFeatures()).seasons) {
                const d = await api("/api/dashboard?today=" + localDate());
                if (d.season?.id === t.season_id)
                    lines.push("Current season standings · " + d.standings_top.slice(0, 3).map(p => "#" + p.rank + " " + p.name + (p.movement ? " (" + (p.movement > 0 ? "+" : "") + p.movement + " since latest event)" : "")).join(", "));
            }
        }
        for (const box of el("recap-options").querySelectorAll("input:checked"))
            lines.push(box.value);
        const next = nights.slice().reverse().find(x => x.night.starts_at > n.starts_at && x.night.starts_at > Date.now() / 1000);
        if (next && el("include-next").checked)
            lines.push("Next · " + next.night.label + " · " + new Date(next.night.starts_at * 1000).toLocaleString());
        if (current === selected)
            message(lines);
    }
    catch (e) {
        fail(e);
    }
}
async function copyNight() {
    const field = el("message");
    if (!field.value)
        return;
    try {
        if (navigator.clipboard)
            await navigator.clipboard.writeText(field.value);
        else {
            field.focus();
            field.select();
            if (!document.execCommand("copy"))
                throw Error();
        }
        el("copy-status").textContent = "Copied.";
    }
    catch {
        field.focus();
        field.select();
        el("copy-status").textContent = "Text selected. Choose Copy.";
    }
}
async function shareNight() {
    try {
        if (el("message").value)
            await navigator.share({ text: el("message").value });
    }
    catch (e) {
        if (e.name !== "AbortError")
            fail(e);
    }
}
async function init() {
    el("share-night").hidden = !navigator.share;
    const features = await loadFeatures();
    const [people, events, promos] = await Promise.all([api("/api/players?all=1"), features.tournaments ? api("/api/tournaments") : { tournaments: [] }, api("/api/promotions")]);
    roster = people.players;
    el("guest").innerHTML = roster.filter(p => p.active).map(p => `<option value="${p.id}">${esc(playerLabel(p))}</option>`).join("");
    el("tournament-link").hidden = !features.tournaments;
    el("link-event").innerHTML = '<option value="" data-searchable>None</option>' + events.tournaments.map(t => `<option value="${t.id}">#${t.id} ${esc(t.name)}</option>`).join("");
    const options = [];
    for (const f of promos.book.funds) {
        if (!f.visible)
            continue;
        options.push(f.rules.name + " available · " + money(promoAvailable(f)));
        for (const a of f.awards.slice(-10))
            options.push(f.rules.name + " #" + a.event + " · " + a.shares.map(s => nameOf(s.player) + " " + money(s.cents)).join(", "));
    }
    el("recap-options").innerHTML = options.map(o => `<label class="check"><input type="checkbox" value="${esc(o)}">${esc(o)}</label>`).join("");
    await loadNights();
    setInterval(updateRotation, 5000);
}
init().catch(fail);
// Matches the TV board: the reserve stays in the fund, so only the
// amount above it can be awarded.
function promoAvailable(f) {
    return Math.max(0, f.available - f.rules.reserve_cents);
}
// These tools work in hundredths of a unit and never post transactions.
function amount(value) {
    const n = dollarsToCents(value);
    if (n < 0 || n > 1e12)
        throw Error("Use amounts between 0 and 10 billion.");
    return n;
}
const units = (n) => (n / 100).toLocaleString(undefined, { maximumFractionDigits: 2 });
function potLimit(pot, call, prior, stack) {
    if (pot < prior + call)
        throw Error("Include all current bets in the pot.");
    const additional = Math.min(pot + 2 * call, stack ?? Infinity);
    return { additional, total: prior + additional };
}
function updateLimit() {
    const stack = el("pot-stack").value.trim();
    const answer = el("pot-answer");
    try {
        if (!el("pot-size").value.trim()) {
            answer.textContent = "";
            return;
        }
        const call = amount(el("pot-call").value);
        const { additional, total } = potLimit(amount(el("pot-size").value), call, amount(el("pot-in").value), stack ? amount(stack) : null);
        const action = additional <= call ? "All-in only" : call ? "Maximum raise to" : "Maximum bet to";
        answer.textContent = action + " " + units(total) + " · Add " + units(additional);
    }
    catch (e) {
        answer.textContent = e.message;
    }
}
function splitPots(seats) {
    const pots = [];
    const levels = [...new Set(seats.map(s => s.bet).filter(Boolean))].sort((a, b) => a - b);
    let previous = 0;
    for (const level of levels) {
        const paid = seats.map((_, i) => i).filter(i => seats[i].bet >= level);
        const refund = paid.length === 1;
        const eligible = paid.filter(i => refund || !seats[i].folded);
        if (!eligible.length)
            throw Error("Check folds. A pot has no eligible players.");
        const cents = (level - previous) * paid.length;
        const last = pots.at(-1);
        if (last && !refund && last.eligible.join() === eligible.join())
            last.cents += cents;
        else
            pots.push({ cents, eligible, refund });
        previous = level;
    }
    return pots;
}
function updatePots() {
    const result = el("pots");
    try {
        const seats = Array.from(el("pot-seats").children, (row, i) => {
            const [label, bet, fold] = row.querySelectorAll("input");
            return { name: label.value.trim() || "Seat " + (i + 1), bet: amount(bet.value), folded: fold.checked };
        });
        result.innerHTML = splitPots(seats).map(({ cents, eligible, refund }, i) => {
            const label = refund ? "Return uncalled" : i ? "Side pot " + i : "Main pot";
            return `<p><strong>${label} · ${units(cents)}</strong> — ${eligible.map(j => esc(seats[j].name)).join(", ")}</p>`;
        }).join("");
    }
    catch (e) {
        result.textContent = e.message;
    }
}
function addPotSeat() {
    if (el("pot-seats").children.length >= 20)
        return;
    const row = document.createElement("div");
    row.className = "row";
    row.innerHTML = '<input aria-label="Name" placeholder="Name or seat" size="12"><input inputmode="decimal" size="10" aria-label="Contribution" placeholder="Amount"><label class="check"><input type="checkbox"> Folded</label><button>Remove</button>';
    row.querySelector("button").onclick = () => { row.remove(); updatePots(); };
    el("pot-seats").append(row);
}
function clearPots() {
    el("pot-seats").replaceChildren();
    for (let i = 0; i < 3; i++)
        addPotSeat();
    updatePots();
}
for (const id of ["pot-size", "pot-in", "pot-call", "pot-stack"])
    el(id).oninput = updateLimit;
el("pot-seats").oninput = updatePots;
clearPots();
