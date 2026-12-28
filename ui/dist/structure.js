// Generated from ui/structure.ts by npm run build.
"use strict";
// Shared by the profile editor and one-off tournament setup.
document.getElementById("structure-editor").innerHTML = `
  <section class="card">
    <h2 style="margin-top:0">Late registration</h2>
    <div class="field">
      <label for="registration">First buy-ins</label>
      <select id="registration" onchange="updateCutoff()"></select>
    </div>
    <p class="muted">A level cutoff includes the break that follows it. Re-entries have their own cutoff.</p>
    <details id="amount-settings">
      <summary>Buy-in, bounties, starting stack and extra entries</summary>
      <div class="form-grid" style="margin-top:1rem">
        <div class="field"><label>Buy-in ($)</label><input id="f-buyin" type="number" step="0.01" min="0"></div>
        <div class="field"><label>Starting stack</label><input id="f-stack" type="number" step="1" min="0"></div>
        <div class="field"><label>Bounty portion of buy-in ($, 0 = none)</label><input id="f-bounty" type="number" step="0.01" min="0"></div>
        <div class="field"><label>Promo portion of buy-in ($, 0 = none)</label><input id="f-promo" type="number" step="0.01" min="0"></div>
        <div class="field"><label>House fee portion of buy-in ($, 0 = none)</label><input id="f-house" type="number" step="0.01" min="0"></div>
        <div class="field"><label>Event credit per buy-in / re-entry ($, 0 = off)</label><input id="f-event-credit" type="number" step="0.01" min="0"></div>
      </div>
      <div class="field">
        <label for="bounty-mode">Bounty format</label>
        <select id="bounty-mode" onchange="showBountySettings()">
          <option value="fixed">Fixed (or none at $0)</option>
          <option value="progressive">Progressive · 50% cash, 50% added to your bounty</option>
          <option value="mystery">Mystery · draw a prize at each knockout</option>
        </select>
      </div>
      <div id="surrender-bounty-settings">
        <div class="field">
          <label for="surrender-bounty">Surrendered bounty goes to</label>
          <select id="surrender-bounty">
            <option value="prize_pool">Prize pool · added to the pot</option>
            <option value="winner">Winner · unclaimed, champion collects it</option>
            <option value="removed">Removed · leaves play, bounty pool shrinks</option>
          </select>
        </div>
        <p class="muted">When a live player surrenders their stack and re-enters, their current bounty (the grown head in progressive games) is disposed of this way. Not applicable to mystery bounties, where surrender is unavailable.</p>
      </div>
      <div id="mystery-settings" hidden>
        <div class="field">
          <label for="mystery-prizes">Mystery prizes ($, comma-separated)</label>
          <input id="mystery-prizes" placeholder="Automatic · half and one-and-a-half times the bounty">
        </div>
        <p class="muted">Prizes must average the contribution per entry. For $25, try 10, 10, 20, 60. Each full group funds another set. Extra entries fund standard bounties. The champion gets the last prize.</p>
      </div>
      <h2 style="margin-top:0">Re-entry / rebuy / add-on</h2>
      <div class="check"><input type="checkbox" id="f-reentry-on"><label for="f-reentry-on">Re-entries allowed</label></div>
      <div class="form-grid">
        <div class="field"><label>Re-entry cost ($)</label><input id="f-reentry-cost" type="number" step="0.01" min="0"></div>
        <div class="field"><label>Re-entry chips</label><input id="f-reentry-chips" type="number" step="1" min="0"></div>
        <div class="field"><label>Max re-entries per player (0 = unlimited)</label><input id="f-reentry-max" type="number" min="0"></div>
        <div class="field"><label>Re-entry through level (play levels, breaks don't count; 0 = no limit)</label><input id="f-reentry-until" type="number" min="0"></div>
      </div>
      <div class="check"><input type="checkbox" id="f-rebuy-on"><label for="f-rebuy-on">Rebuys allowed</label></div>
      <div class="form-grid">
        <div class="field"><label>Rebuy cost ($)</label><input id="f-rebuy-cost" type="number" step="0.01" min="0"></div>
        <div class="field"><label>Rebuy chips</label><input id="f-rebuy-chips" type="number" step="1" min="0"></div>
        <div class="field"><label>Max rebuys per player (0 = unlimited)</label><input id="f-rebuy-max" type="number" min="0"></div>
        <div class="field"><label>Rebuy through level (play levels, breaks don't count; 0 = no limit)</label><input id="f-rebuy-until" type="number" min="0"></div>
      </div>
      <div class="check"><input type="checkbox" id="f-addon-on"><label for="f-addon-on">Add-on allowed (once per player)</label></div>
      <div class="form-grid">
        <div class="field"><label>Add-on cost ($)</label><input id="f-addon-cost" type="number" step="0.01" min="0"></div>
        <div class="field"><label>Add-on chips</label><input id="f-addon-chips" type="number" step="1" min="0"></div>
      </div>
    </details>
  </section>
  <details class="card">
    <summary>Tables, chip colours and clock appearance</summary>
    <div class="form-grid" style="margin-top:1rem">
      <div class="field"><label for="seat-size">Automatic seating</label><select id="seat-size">
        <option value="0">Off</option>
        ${Array.from({ length: 11 }, (_, i) => `<option value="${i + 2}">${i + 2} seats per table</option>`).join("")}
      </select></div>
    </div>
    ${appearanceFields()}
    <label class="check"><input type="checkbox" id="show-finish"> Show estimated finish</label>
    <label class="check"><input type="checkbox" id="voice-announcements"> Voice announcements (each clock screen taps Voice once to enable)</label>
    <div class="form-grid">
      <div class="field"><label for="voice-rate">Voice rate</label><select id="voice-rate">
        <option value="0.8">0.8×</option><option value="0.9">0.9×</option>
        <option value="1">1.0×</option><option value="1.1">1.1×</option>
        <option value="1.25">1.25×</option><option value="1.5">1.5×</option>
      </select></div>
      <div class="field"><label for="panel-interval">Rotating panel interval (seconds)</label>
        <input id="panel-interval" type="number" min="3" max="120" step="1"></div>
    </div>
    <label class="check"><input type="checkbox" id="panels-enabled"> Rotating clock info panels (payouts / players / bounty leaders / info)</label>
    <label class="check"><input type="checkbox" id="seat-qr-enabled"> Seat-lookup QR code on the clock and dashboard (needs automatic seating; players scan it to find their table and seat)</label>
    <p class="muted">Schedule colour-ups after a play level. Zero keeps the chip in play.</p>
    <div id="chip-rows"></div>
    <button class="small" type="button" onclick="addChip()">+ Denomination</button>
  </details>
  <details class="card">
    <summary>Event sounds</summary>
    <p class="muted" style="margin-top:1rem">Choose how each clock event
      sounds: built-in tone, automated voice, an uploaded custom sound,
      a combination, or off. Manage custom clips under
      <a href="/admin/sounds">Admin → Sounds</a>. Short clips work best —
      the 10-second warning repeats through the final countdown.</p>
    <p class="muted">Each clock screen still has master Sound and Voice
      buttons (browser autoplay rules): tone/custom need Sound on for that
      screen, voice needs Voice on. So an event set to Voice only is silent
      on a screen with Sound on but Voice off. Switching an event away from
      a custom mode keeps its assigned clip stored for later.</p>
    <div id="sound-assignments" class="form-grid"></div>
    <p class="muted" id="sound-library-status"></p>
  </details>
  <details class="card">
    <summary>Blind structure · <span class="muted" id="structure-summary"></span></summary>
    <div class="row" style="margin:1rem 0">
      <label for="all-minutes">Minutes per play level</label>
      <input style="width:6rem" id="all-minutes" type="number" step="any" min="0.01">
      <button type="button" class="small" onclick="applyMinutes()">Apply to all except breaks</button>
    </div>
    <button type="button" class="small" onclick="equalBlinds()">Pot-limit · match small blind to big blind and clear antes</button>
    <details style="margin-top:1rem">
      <summary>Plan my structure…</summary>
      <p class="muted">Tell it how many players and how long you want to play.
        It suggests chip denominations (or uses yours), a starting stack with an
        exact per-player chip breakdown, how many chips you need in total, and a
        blind structure snapped to the chips in play. Nothing changes until you
        press <strong>Apply plan</strong>, and levels stay editable afterwards.</p>
      <div class="form-grid">
        <div class="field"><label>Players</label>
          <input id="gen-entries" type="number" min="2" value="20"></div>
        <div class="field"><label>Extra stacks (re-entries/add-ons; blank = estimate)</label>
          <input id="plan-extra" type="number" min="0" placeholder="auto"></div>
        <div class="field"><label>Target duration (hours)</label>
          <input id="plan-hours" type="number" min="0.5" step="0.25" value="5"></div>
        <div class="field"><label>Minutes per level (blank = derive)</label>
          <input id="gen-minutes" type="number" min="1" max="120" placeholder="auto"></div>
        <div class="field"><label>Starting-stack depth</label>
          <select id="plan-depth">
            <option value="100">Turbo · ~100 big blinds</option>
            <option value="250" selected>Standard · ~250 big blinds</option>
            <option value="400">Deep · ~400 big blinds</option>
          </select></div>
        <div class="field"><label>Starting stack (0 = suggest)</label>
          <input id="plan-stack" type="number" min="0" value="0"></div>
        <div class="field"><label>Ante style</label>
          <select id="gen-ante">
            <option value="bb_from">Big-blind ante from a level</option>
            <option value="bb">Big-blind ante from level 1</option>
            <option value="none">No antes</option>
          </select></div>
        <div class="field"><label>Ante from level</label>
          <input id="gen-ante-from" type="number" min="1" value="5"></div>
        <div class="field"><label>Break every N levels (0 = none)</label>
          <input id="gen-break-every" type="number" min="0" value="7"></div>
        <div class="field"><label>Break minutes</label>
          <input id="gen-break-minutes" type="number" min="0" value="10"></div>
      </div>
      <label class="check"><input type="checkbox" id="plan-suggest" checked>
        Suggest chip denominations for me</label>
      <div class="form-grid">
        <div class="field"><label>Smallest chip (when suggesting)</label>
          <input id="plan-smallest" type="number" min="1" value="25"></div>
        <div class="field"><label>Denominations (when suggesting)</label>
          <input id="plan-count" type="number" min="3" max="8" value="5"></div>
        <div class="field"><label>Chips you own, smallest first (optional, comma-separated)</label>
          <input id="plan-inventory" placeholder="e.g. 300, 300, 200, 100, 60"></div>
      </div>
      <p class="muted">Untick “suggest” to plan around the denominations in
        <em>Tables, chip colours and clock appearance</em> above.</p>
      <label class="check"><input type="checkbox" id="gen-pot-limit"> Pot-limit (equal blinds, no antes)</label>
      <div class="row">
        <button type="button" class="small primary" onclick="planStructure()">Plan structure</button>
        <span class="muted" id="gen-summary"></span>
      </div>
      <div id="plan-preview"></div>
    </details>
    <div style="overflow-x:auto">
      <table style="min-width:700px">
        <thead><tr><th>Level</th><th>Small blind</th><th>Big blind</th><th>Ante</th><th>Minutes</th><th>Break</th><th></th></tr></thead>
        <tbody id="levels"></tbody>
      </table>
    </div>
    <div class="row" style="margin-top:0.8rem">
      <button type="button" class="small" onclick="addLevel(false)">+ Level</button>
      <button type="button" class="small" onclick="addLevel(true)">+ Break</button>
    </div>
  </details>`;
let levels = [];
// Event sound modes + custom assignments. The library loads async;
// values from loadStructure are kept in pendingSoundAssignments /
// pendingSoundModes and applied to the selects whenever they
// (re)render, so a slow library fetch can never silently clear a
// profile's assignments or modes on save.
const SOUND_EVENTS = [
    ["level_change", "Level change"],
    ["break_start", "Break starts"],
    ["break_end", "Break ends / play resumes"],
    ["warning_60", "Warning · 60 seconds left"],
    ["warning_10", "Warning · 10 seconds + final countdown"],
    ["registration_closing", "Registration / re-entry closes"],
    ["bubble", "On the bubble"],
    ["in_the_money", "In the money"],
    ["heads_up", "Heads-up"],
    ["hand_for_hand", "Hand-for-hand starts"],
    ["winner", "Winner / tournament complete"],
];
let soundLibrary = null; // null until /api/sounds answers
let pendingSoundAssignments = {};
let pendingSoundModes = {};
const SOUND_MODES = [
    ["tone_voice", "Tone + voice (default)"],
    ["tone", "Tone only"],
    ["voice", "Voice only"],
    ["custom", "Custom sound only"],
    ["custom_voice", "Custom sound + voice"],
    ["off", "Off"],
];
const SOUND_PREVIEW_SPEECH = {
    level_change: "Level 8. Blinds 600, 1200. Ante 1200.",
    break_start: "Break. 10 minutes.",
    break_end: "Level 8. Blinds 600, 1200. Ante 1200.",
    warning_60: "One minute left in this level.",
    warning_10: "Ten seconds left in this level.",
    registration_closing: "Registration is now closed.",
    bubble: "On the bubble.",
    in_the_money: "In the money.",
    heads_up: "Heads up.",
    hand_for_hand: "Hand for hand. The clock is paused.",
    winner: "Tournament complete.",
};
function soundMode(event) {
    return pendingSoundModes[event] || "tone_voice";
}
function renderSoundAssignments() {
    const wrap = document.getElementById("sound-assignments");
    if (!wrap)
        return;
    wrap.innerHTML = SOUND_EVENTS.map(([event, label]) => {
        const assigned = pendingSoundAssignments[event] ?? "";
        const mode = soundMode(event);
        const modeOptions = SOUND_MODES.map(([value, text]) => `<option value="${value}"${value === mode ? " selected" : ""}>${text}</option>`);
        const options = [`<option value="">Choose a custom sound…</option>`]
            .concat((soundLibrary || []).map(s => `<option value="${s.id}"${String(s.id) === String(assigned) ? " selected" : ""}>${esc(s.name)}</option>`));
        if (assigned && soundLibrary && !soundLibrary.some(s => String(s.id) === String(assigned))) {
            options.push(`<option value="${assigned}" selected>(missing sound #${assigned})</option>`);
        }
        const custom = soundModeUsesCustom(mode);
        return `<div class="field">
      <label for="sound-mode-${event}">${label}</label>
      <select id="sound-mode-${event}" aria-label="${label} sound mode"
        onchange="setSoundMode('${event}', this.value)">${modeOptions.join("")}</select>
      <div class="row" style="flex-wrap:nowrap;margin-top:0.4rem">
        <select id="sound-${event}" data-search="sounds" aria-label="${label} custom sound" ${custom ? "" : "disabled"}
          onchange="pendingSoundAssignments['${event}'] = this.value ? Number(this.value) : null">${options.join("")}</select>
        <button type="button" class="small" id="sound-preview-${event}"
          aria-label="Preview ${label} sound" ${mode === "off" ? "disabled" : ""}
          onclick="previewSound('${event}')">▶</button>
      </div>
    </div>`;
    }).join("");
    initSearch(wrap);
}
function setSoundMode(event, mode) {
    pendingSoundModes[event] = mode;
    const picker = document.getElementById("sound-" + event);
    if (picker)
        picker.disabled = !soundModeUsesCustom(mode);
    const preview = document.getElementById("sound-preview-" + event);
    if (preview)
        preview.disabled = mode === "off";
}
let previewAudio = null;
function previewTone() {
    try {
        previewAudio ??= new AudioContext();
        previewAudio.resume();
        const oscillator = previewAudio.createOscillator();
        const gain = previewAudio.createGain();
        oscillator.frequency.value = 660;
        oscillator.connect(gain).connect(previewAudio.destination);
        gain.gain.setValueAtTime(0.18, previewAudio.currentTime);
        gain.gain.exponentialRampToValueAtTime(0.001, previewAudio.currentTime + 0.3);
        oscillator.start();
        oscillator.stop(previewAudio.currentTime + 0.3);
    }
    catch (_) { /* audio unavailable in this browser */ }
}
function previewSpeech(event) {
    if (!("speechSynthesis" in window))
        return;
    const utterance = new SpeechSynthesisUtterance(SOUND_PREVIEW_SPEECH[event] || "Announcement.");
    utterance.rate = parseFloat(document.getElementById("voice-rate")?.value) || 1;
    speechSynthesis.speak(utterance);
}
function previewSound(event) {
    const mode = soundMode(event);
    if (mode === "off")
        return;
    if (soundModeUsesTone(mode))
        previewTone();
    if (soundModeUsesCustom(mode)) {
        const id = pendingSoundAssignments[event];
        if (id)
            new Audio("/api/sounds/" + id).play().catch(() => { });
    }
    if (soundModeUsesVoice(mode))
        previewSpeech(event);
}
api("/api/sounds").then(d => {
    soundLibrary = d.sounds;
    renderSoundAssignments();
    const status = document.getElementById("sound-library-status");
    if (status && !d.sounds.length) {
        status.textContent = "The library is empty — upload a sound under Admin → Sounds first.";
    }
}).catch(() => {
    const status = document.getElementById("sound-library-status");
    if (status)
        status.textContent = "Could not load the sound library; assignments are unchanged.";
});
renderSoundAssignments();
let plannedStructure = null;
async function planStructure() {
    const num = (id) => Number(document.getElementById(id).value) || 0;
    const summary = document.getElementById("gen-summary");
    const suggest = document.getElementById("plan-suggest").checked;
    const inventory = document.getElementById("plan-inventory").value.trim()
        ? document.getElementById("plan-inventory").value.split(",").map(v => {
            const n = Number(v.trim());
            return Number.isFinite(n) && v.trim() !== "" ? n : null;
        })
        : [];
    let chips;
    if (suggest) {
        chips = inventory.map(n => ({ value: 0, color: "", inventory: n }));
    }
    else {
        chips = Array.from(document.getElementById("chip-rows").children, (row, i) => {
            const [value, color] = row.querySelectorAll("input");
            return { value: value.valueAsNumber, color: color.value.trim(),
                inventory: inventory[i] ?? null };
        }).filter(c => c.value > 0);
        if (!chips.length) {
            summary.textContent = "Add denominations above, or tick “Suggest chip denominations”.";
            return;
        }
    }
    const players = num("gen-entries");
    const extraField = document.getElementById("plan-extra").value.trim();
    const extra = extraField !== "" ? Number(extraField) || 0
        : (document.getElementById("f-reentry-on").checked ||
            document.getElementById("f-rebuy-on").checked ||
            document.getElementById("f-addon-on").checked)
            ? Math.ceil(players * 0.25) : 0;
    try {
        plannedStructure = await post("/api/structure/plan", {
            entries: players,
            extra_entries: extra,
            target_minutes: Math.round(num("plan-hours") * 60),
            level_minutes: num("gen-minutes"),
            depth_bb: num("plan-depth"),
            starting_stack: num("plan-stack"),
            ante_style: document.getElementById("gen-ante").value,
            ante_from_level: num("gen-ante-from"),
            break_every_levels: num("gen-break-every"),
            break_minutes: num("gen-break-minutes"),
            pot_limit: document.getElementById("gen-pot-limit").checked,
            suggest_chips: suggest,
            smallest_chip: num("plan-smallest"),
            denomination_count: num("plan-count"),
            chips,
        });
        summary.textContent = "";
        renderPlan();
    }
    catch (e) {
        plannedStructure = null;
        document.getElementById("plan-preview").innerHTML = "";
        summary.textContent = errorMessage(e);
    }
}
function renderPlan() {
    const plan = plannedStructure;
    if (!plan)
        return;
    const rows = plan.chips.map((c, i) => `<tr>
      <td><input type="number" min="1" value="${c.value}" data-plan-value="${i}" style="width:7rem"></td>
      <td><input maxlength="32" value="${esc(c.color)}" data-plan-color="${i}" style="width:8rem"></td>
      <td><input type="number" min="0" value="${c.per_player}" data-plan-count="${i}" style="width:6rem"></td>
      <td>${chips(c.total_needed)}${c.shortfall > 0
        ? ` <strong>(${chips(c.shortfall)} short of your ${chips(c.inventory)})</strong>` : ""}</td>
      <td>${c.remove_after_level > 0 ? "after level " + c.remove_after_level : "—"}</td>
    </tr>`).join("");
    document.getElementById("plan-preview").innerHTML = `
    <p><strong>${chips(plan.starting_stack)}</strong> starting stack
      (${plan.depth_bb} big blinds at ${chips(plan.starting_small_blind)}/${chips(plan.starting_big_blind)}) ·
      ${plan.play_levels} levels of ${plan.level_minutes} minutes ·
      estimated ${Math.floor(plan.total_minutes / 60)}h ${plan.total_minutes % 60}m
      (target ${Math.floor(plan.target_minutes / 60)}h ${plan.target_minutes % 60}m) ·
      final big blind ${chips(plan.final_big_blind)}</p>
    <div style="overflow-x:auto"><table style="min-width:560px">
      <thead><tr><th>Denomination</th><th>Colour</th><th>Per player</th>
      <th>Total for ${plan.total_stacks} stacks</th><th>Colour up</th></tr></thead>
      <tbody>${rows}</tbody>
    </table></div>
    ${plan.warnings.map(w => `<p class="muted">${esc(w)}</p>`).join("")}
    <div class="row">
      <button type="button" class="small primary" onclick="applyPlan()">Apply plan</button>
      <span class="muted" id="plan-apply-summary">Writes denominations, starting
        stack and levels into this form — save the profile to keep them.</span>
    </div>`;
}
function applyPlan() {
    const plan = plannedStructure;
    if (!plan)
        return;
    const note = document.getElementById("plan-apply-summary");
    const edited = plan.chips.map((c, i) => ({
        value: Number(document.querySelector(`[data-plan-value="${i}"]`).value) || 0,
        color: document.querySelector(`[data-plan-color="${i}"]`).value.trim(),
        per_player: Number(document.querySelector(`[data-plan-count="${i}"]`).value) || 0,
        remove_after: c.remove_after_level,
    }));
    const sum = edited.reduce((a, c) => a + c.value * c.per_player, 0);
    if (edited.some(c => c.value <= 0 || !c.color)) {
        note.textContent = "Every denomination needs a value and a colour.";
        return;
    }
    if (sum !== plan.starting_stack) {
        note.textContent = `Breakdown sums to ${chips(sum)}, not the ${chips(plan.starting_stack)} stack — adjust counts or re-plan.`;
        return;
    }
    const oldStack = Number(document.getElementById("f-stack").value) || 0;
    document.getElementById("chip-rows").innerHTML = "";
    edited.forEach(c => addChip(c));
    document.getElementById("f-stack").value = String(plan.starting_stack);
    // Keep extra-entry chip amounts in step when they tracked the stack.
    for (const [onId, chipsId] of [["f-reentry-on", "f-reentry-chips"],
        ["f-rebuy-on", "f-rebuy-chips"],
        ["f-addon-on", "f-addon-chips"]]) {
        const field = document.getElementById(chipsId);
        if (document.getElementById(onId).checked &&
            (!Number(field.value) || Number(field.value) === oldStack)) {
            field.value = String(plan.starting_stack);
        }
    }
    levels = plan.levels;
    renderLevels();
    note.textContent = "Applied — review the levels below, then save.";
}
function equalBlinds() {
    for (const l of levels) {
        if (l.is_break)
            continue;
        l.small_blind = l.big_blind;
        l.ante = 0;
    }
    renderLevels();
}
function addChip(chip = { value: "", color: "", remove_after: 0 }) {
    const row = document.createElement("div");
    row.className = "row";
    row.style.marginBottom = "0.8rem";
    row.innerHTML = `
    <label>Value<input type="number" required min="1" value="${chip.value}"></label>
    <label>Colour<input required maxlength="32" value="${esc(chip.color)}"></label>
    <label>Remove after level<input type="number" required min="0" value="${chip.remove_after}"></label>
    <button type="button" class="small danger" onclick="this.parentNode.remove()">Remove</button>`;
    document.getElementById("chip-rows").appendChild(row);
}
function levelRow(l, i, number) {
    const dis = l.is_break ? "disabled" : "";
    return `<tr data-i="${i}">
    <td>${l.is_break ? "Break" : number}</td>
    <td><input type="number" min="0" required value="${l.small_blind}" ${dis} oninput="upd(${i},'small_blind',this.value)"></td>
    <td><input type="number" min="1" required value="${l.big_blind}" ${dis} oninput="upd(${i},'big_blind',this.value)"></td>
    <td><input type="number" min="0" required value="${l.ante}" ${dis} oninput="upd(${i},'ante',this.value)"></td>
    <td><input type="number" required min="0.01" step="any" value="${l.duration_secs / 60}" oninput="upd(${i},'minutes',this.value)"></td>
    <td><input type="checkbox" ${l.is_break ? "checked" : ""} oninput="upd(${i},'is_break',this.checked)" style="width:auto"></td>
    <td class="num" style="white-space:nowrap">
      <button type="button" class="small" onclick="move(${i},-1)" ${i === 0 ? "disabled" : ""}>↑</button>
      <button type="button" class="small" onclick="move(${i},1)" ${i === levels.length - 1 ? "disabled" : ""}>↓</button>
      <button type="button" class="small danger" onclick="removeLevel(${i})">✕</button>
    </td>
  </tr>`;
}
function renderLevels(cutoff) {
    let count = 0;
    document.getElementById("levels").innerHTML = levels.map((l, i) => levelRow(l, i, l.is_break ? null : ++count)).join("");
    updateCutoff(cutoff);
    updateSummary();
}
function updateCutoff(previous = Number(document.getElementById("registration").value)) {
    const cutoff = document.getElementById("registration");
    const count = levels.filter(l => !l.is_break).length;
    cutoff.innerHTML = '<option value="-1">Close at start</option><option value="0">No cutoff</option>';
    for (let n = 1; n <= count; n++) {
        cutoff.add(new Option("Through level " + n + (n === count ? " (final level)" : ""), String(n)));
    }
    if (previous > count)
        cutoff.add(new Option("Level " + previous + " removed — choose again", String(previous)));
    cutoff.value = String(previous);
    cutoff.setCustomValidity(previous > count ? "Choose a cutoff within the remaining levels." : "");
}
function updateSummary() {
    const total = levels.reduce((a, l) => a + l.duration_secs, 0);
    const play = levels.filter(l => !l.is_break).length;
    const breaks = levels.length - play;
    document.getElementById("structure-summary").textContent =
        `${play} level${play === 1 ? "" : "s"} · ${breaks} break${breaks === 1 ? "" : "s"} · ` +
            Math.floor(total / 3600) + "h " + Math.floor(total % 3600 / 60) + "m" +
            (total % 60 ? " " + total % 60 + "s" : "");
}
function upd(i, field, value) {
    if (field === "is_break") {
        levels[i].is_break = value;
        renderLevels();
    }
    else if (field === "minutes") {
        levels[i].duration_secs = Math.round(Number(value) * 60);
        updateSummary();
    }
    else {
        levels[i][field] = Number(value);
    }
}
function applyMinutes() {
    const input = document.getElementById("all-minutes");
    if (!input.reportValidity() || !input.value)
        return;
    for (const l of levels) {
        if (!l.is_break)
            l.duration_secs = Math.round(input.valueAsNumber * 60);
    }
    renderLevels();
}
function move(i, dir) {
    const j = i + dir;
    if (j < 0 || j >= levels.length)
        return;
    [levels[i], levels[j]] = [levels[j], levels[i]];
    renderLevels();
}
function removeLevel(i) { levels.splice(i, 1); renderLevels(); }
function addLevel(isBreak) {
    const lastPlay = [...levels].reverse().find(l => !l.is_break);
    levels.push(isBreak
        ? { small_blind: 0, big_blind: 0, ante: 0, duration_secs: 600, is_break: true }
        : {
            small_blind: lastPlay ? lastPlay.big_blind * (lastPlay.small_blind === lastPlay.big_blind ? 2 : 1) : 100,
            big_blind: lastPlay ? lastPlay.big_blind * 2 : 200,
            ante: lastPlay ? lastPlay.ante : 0,
            duration_secs: lastPlay ? lastPlay.duration_secs : 1200,
            is_break: false,
        });
    renderLevels();
}
function showBountySettings() {
    const mystery = document.getElementById("bounty-mode").value === "mystery";
    document.getElementById("mystery-settings").hidden = !mystery;
    document.getElementById("surrender-bounty-settings").hidden = mystery;
}
function loadStructure(p) {
    const set = (id, v) => document.getElementById(id).value = String(v);
    const check = (id, v) => document.getElementById(id).checked = !!v;
    const options = p.options || {};
    set("bounty-mode", options.mystery ? "mystery" : options.progressive ? "progressive" : "fixed");
    set("mystery-prizes", (options.mystery_prizes_cents || []).map(centsToDollars).join(", "));
    set("surrender-bounty", options.surrender_bounty || "prize_pool");
    showBountySettings();
    check("show-finish", !options.hide_finish);
    check("voice-announcements", options.voice_announcements);
    const rate = document.getElementById("voice-rate");
    rate.value = String(options.voice_rate || 1);
    if (rate.value === "")
        rate.value = "1";
    check("panels-enabled", options.panels_enabled !== false);
    check("seat-qr-enabled", options.seat_qr_enabled !== false);
    set("panel-interval", options.panel_interval_secs || 10);
    pendingSoundAssignments = { ...(options.sounds || {}) };
    pendingSoundModes = { ...(options.sound_modes || {}) };
    renderSoundAssignments();
    loadAppearance(options);
    set("seat-size", options.seats_per_table || 0);
    document.getElementById("chip-rows").innerHTML = "";
    (options.chips || []).forEach(addChip);
    set("f-buyin", centsToDollars(p.buyin_cents));
    set("f-stack", p.starting_stack);
    set("f-bounty", centsToDollars(p.bounty_cents));
    set("f-promo", centsToDollars(p.promo_cents || 0));
    set("f-house", centsToDollars(p.house_fee_cents || 0));
    set("f-event-credit", centsToDollars(p.event_credit_cents || 0));
    check("f-reentry-on", p.reentry_enabled);
    set("f-reentry-cost", centsToDollars(p.reentry_cost_cents));
    set("f-reentry-chips", p.reentry_chips);
    set("f-reentry-max", p.reentry_max);
    set("f-reentry-until", p.reentry_until_level);
    check("f-rebuy-on", p.rebuy_enabled);
    set("f-rebuy-cost", centsToDollars(p.rebuy_cost_cents));
    set("f-rebuy-chips", p.rebuy_chips);
    set("f-rebuy-max", p.rebuy_max);
    set("f-rebuy-until", p.rebuy_until_level);
    check("f-addon-on", p.addon_enabled);
    set("f-addon-cost", centsToDollars(p.addon_cost_cents));
    set("f-addon-chips", p.addon_chips);
    levels = p.levels.map(l => ({ ...l }));
    set("all-minutes", "");
    renderLevels(p.registration_until_level ?? 0);
}
function structureValues() {
    const val = (id) => document.getElementById(id).value;
    const num = id => Number(val(id));
    const on = (id) => document.getElementById(id).checked;
    const mystery = val("bounty-mode") === "mystery";
    const prizes = val("mystery-prizes").trim();
    return {
        options: {
            progressive: val("bounty-mode") === "progressive",
            mystery,
            mystery_prizes_cents: mystery && prizes ? prizes.split(",").map(v => /^\d+(\.\d{1,2})?$/.test(v.trim()) ? dollarsToCents(v) : 0) : [],
            surrender_bounty: val("surrender-bounty"),
            seats_per_table: num("seat-size"),
            ...appearanceValues(),
            hide_finish: !on("show-finish"),
            voice_announcements: on("voice-announcements"),
            voice_rate: parseFloat(val("voice-rate")) || 1,
            sounds: Object.fromEntries(SOUND_EVENTS.map(([event]) => [event, pendingSoundAssignments[event] ?? null])),
            sound_modes: Object.fromEntries(SOUND_EVENTS.map(([event]) => [event, soundMode(event)])),
            panels_enabled: on("panels-enabled"),
            seat_qr_enabled: on("seat-qr-enabled"),
            panel_interval_secs: Math.min(120, Math.max(3, num("panel-interval") || 10)),
            chips: Array.from(document.getElementById("chip-rows").children, row => {
                const [value, color, after] = row.querySelectorAll("input");
                return { value: value.valueAsNumber, color: color.value.trim(), remove_after: after.valueAsNumber };
            }),
        },
        registration_until_level: num("registration"),
        buyin_cents: dollarsToCents(val("f-buyin")),
        starting_stack: num("f-stack"),
        bounty_cents: dollarsToCents(val("f-bounty")),
        promo_cents: dollarsToCents(val("f-promo")),
        house_fee_cents: dollarsToCents(val("f-house")),
        event_credit_cents: dollarsToCents(val("f-event-credit")),
        reentry_enabled: on("f-reentry-on"),
        reentry_cost_cents: dollarsToCents(val("f-reentry-cost")),
        reentry_chips: num("f-reentry-chips"),
        reentry_max: num("f-reentry-max"),
        reentry_until_level: num("f-reentry-until"),
        rebuy_enabled: on("f-rebuy-on"),
        rebuy_cost_cents: dollarsToCents(val("f-rebuy-cost")),
        rebuy_chips: num("f-rebuy-chips"),
        rebuy_max: num("f-rebuy-max"),
        rebuy_until_level: num("f-rebuy-until"),
        addon_enabled: on("f-addon-on"),
        addon_cost_cents: dollarsToCents(val("f-addon-cost")),
        addon_chips: num("f-addon-chips"),
        levels,
    };
}
