// Generated from ui/pages/offline.ts by npm run build.
// Reload automatically as soon as the server answers again.
setInterval(() => {
    fetch("/health", { cache: "no-store" })
        .then((r) => { if (r.ok)
        location.reload(); })
        .catch(() => { });
}, 5000);
window.addEventListener("online", () => location.reload());
