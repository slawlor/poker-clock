// Generated from ui/pages/admin_sounds.ts by npm run build.
document.getElementById("nav").innerHTML = nav("Sounds");
const el = document.getElementById.bind(document);
function sizeText(bytes) {
    return bytes >= 1024 * 1024
        ? (bytes / (1024 * 1024)).toFixed(1) + " MiB"
        : Math.max(1, Math.round(bytes / 1024)) + " KiB";
}
async function loadSounds() {
    const d = await api("/api/sounds");
    el("library-status").textContent = d.sounds.length
        ? `${d.sounds.length} of ${d.max_sounds} sounds · ${sizeText(d.total_bytes)} of ${sizeText(d.max_library_bytes)}`
        : "No sounds yet. Upload one above, then assign it in a profile.";
    el("sound-list").innerHTML = d.sounds.map(s => `
    <div data-search-key="${esc(s.name)}" class="row" style="justify-content:space-between;border-bottom:1px solid var(--border);padding:0.6rem 0">
      <div style="min-width:10rem">
        <b>${esc(s.name)}</b><br>
        <span class="muted">${esc(s.content_type)} · ${sizeText(s.bytes)}</span>
      </div>
      <audio controls preload="none" src="/api/sounds/${s.id}" style="max-width:100%"></audio>
      <button class="small danger" onclick="deleteSound(${s.id}, ${esc(JSON.stringify(s.name))})">Delete</button>
    </div>`).join("");
}
el("sound-file").onchange = () => {
    const file = el("sound-file").files[0];
    if (file && !el("sound-name").value.trim()) {
        el("sound-name").value = file.name.replace(/\.[^.]+$/, "");
    }
};
async function uploadSound() {
    const file = el("sound-file").files[0];
    const name = el("sound-name").value.trim();
    const error = el("sound-error");
    error.textContent = "";
    if (!file) {
        error.textContent = "Choose an audio file first.";
        return;
    }
    if (!name) {
        error.textContent = "Give the sound a name.";
        return;
    }
    try {
        const response = await fetch("/api/sounds?name=" + encodeURIComponent(name), {
            method: "POST",
            headers: { "Content-Type": file.type || "application/octet-stream" },
            body: file,
        });
        const data = await response.json().catch(() => ({}));
        if (!response.ok)
            throw new Error(data.error || "Upload failed");
        el("sound-file").value = "";
        el("sound-name").value = "";
        await loadSounds();
    }
    catch (e) {
        error.textContent = errorMessage(e);
    }
}
async function deleteSound(id, name) {
    if (!confirm(`Delete “${name}”? It will be unassigned from every profile and tournament.`))
        return;
    try {
        const d = await del("/api/sounds/" + id);
        if (d.unassigned) {
            el("sound-error").textContent =
                `Deleted; removed ${d.unassigned} event assignment${d.unassigned === 1 ? "" : "s"}.`;
        }
        await loadSounds();
    }
    catch (e) {
        el("sound-error").textContent = errorMessage(e);
    }
}
loadSounds().catch(e => showError(el("library-status"), e));
