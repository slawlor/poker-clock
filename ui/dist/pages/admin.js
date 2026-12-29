// Generated from ui/pages/admin.ts by npm run build.
document.getElementById("nav").innerHTML = nav("Admin");
async function logout() {
    await post("/admin/logout", {});
    location.href = "/admin/login";
}
async function loadLogo() {
    const d = await api("/api/branding");
    const preview = document.getElementById("logo-preview");
    const status = document.getElementById("logo-status");
    const remove = document.getElementById("logo-remove");
    if (d.has_logo) {
        preview.src = "/api/branding/logo?v=" + d.updated_at;
        preview.style.display = "";
        status.textContent = d.content_type + " · " + Math.round(d.bytes / 1024) + " KiB";
        remove.style.display = "";
    }
    else {
        preview.style.display = "none";
        status.textContent = "No logo set.";
        remove.style.display = "none";
    }
}
async function uploadLogo() {
    const file = document.getElementById("logo-file").files[0];
    const error = document.getElementById("logo-error");
    error.textContent = "";
    if (!file) {
        error.textContent = "Choose an image file first.";
        return;
    }
    try {
        const response = await fetch("/api/branding/logo", {
            method: "POST",
            headers: { "Content-Type": file.type || "application/octet-stream" },
            body: file,
        });
        const data = await response.json().catch(() => ({}));
        if (!response.ok)
            throw new Error(data.error || "Upload failed");
        await loadLogo();
    }
    catch (e) {
        error.textContent = errorMessage(e);
    }
}
async function removeLogo() {
    if (!confirm("Remove the club logo?"))
        return;
    await del("/api/branding/logo");
    await loadLogo();
}
loadLogo().catch(e => showError(document.getElementById("logo-status"), e));
api("/api/update").then(d => {
    if (!d.update_available)
        return;
    document.getElementById("update-text").textContent =
        "version " + d.latest_version + " (you are running " + d.current_version + ").";
    document.getElementById("update-link").href = d.release_url;
    document.getElementById("update-banner").style.display = "";
    document.getElementById("update-dismiss").onclick = async () => {
        await post("/api/update/dismiss", { version: d.latest_version });
        document.getElementById("update-banner").style.display = "none";
    };
}).catch(() => { });
loadFeatures().then(d => {
    if (d.credit)
        document.getElementById("credit-card").style.display = "";
    if (!d.cash)
        document.getElementById("cash-card").style.display = "none";
    if (!d.tournaments) {
        for (const id of ["tournaments-card", "profiles-card", "sounds-card", "event-credit-card"]) {
            document.getElementById(id).style.display = "none";
        }
    }
    if (!d.seasons)
        document.getElementById("seasons-card").style.display = "none";
    if (d.casting) {
        document.getElementById("cast-card").style.display = "";
        renderCastPicker(document.getElementById("cast-picker"), {})
            .catch(e => showError(document.getElementById("cast-picker"), e));
    }
});
api("/api/tls").then(d => {
    if (!d.enabled)
        return;
    document.getElementById("https-card").style.display = "";
    document.getElementById("https-body").innerHTML = `
    <p style="margin-top:0">Serving HTTPS with a ${d.generated ? "self-signed" : "provided"}
      certificate for: ${d.sans.map(esc).join(", ")}.</p>
    <p>SHA-256 fingerprint:<br><code style="word-break:break-all">${esc(d.fingerprint)}</code></p>
    <p>Each phone/tablet trusts it once, then the browser warning goes
      away and the app can be installed:</p>
    <ol>
      <li><a class="btn small primary" href="/cert.pem" download>Download certificate</a>
        on the device (or copy the file over).</li>
      <li><b>Android:</b> Settings → Security &amp; privacy → More security
        settings → Install a certificate → CA certificate, pick the file.</li>
      <li><b>iPhone/iPad:</b> open the file, install the profile
        (Settings → General → VPN &amp; Device Management), then
        Settings → General → About → Certificate Trust Settings and
        enable full trust for Poker Clock.</li>
      <li>Reload this page — no warning means it worked. Check the
        fingerprint matches if the browser shows one.</li>
    </ol>`;
}).catch(() => { });
api("/api/dashboard").then(d => {
    document.getElementById("live").innerHTML = d.live.length === 0
        ? "Nothing running."
        : d.live.map(t => `<p><b>${esc(t.name)}</b>
        <span class="badge ${esc(t.status)}">${esc(t.status)}</span>
        <span class="muted">${t.current_level ? (t.current_level.is_break ? "Break" : "Level " + t.current_level.play_level_no + " · " + blindsText(t.current_level)) : "—"} · ${t.players_remaining} left</span><br>
        <a class="btn small primary" href="/admin/tournaments/${t.id}">Control room</a>
        <a class="btn small" href="/clock/${t.id}">Clock display</a></p>`).join("");
}).catch(e => showError(document.getElementById("live"), e));
