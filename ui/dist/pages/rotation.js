// Generated from ui/pages/rotation.ts by npm run build.
let end = 0;
function tick() {
    document.getElementById("game-remaining").textContent = end ? hms(Math.max(0, Math.ceil(end - performance.now() / 1000))) : "";
}
async function load() {
    try {
        const d = await api("/api/nights/" + pathId() + "/rotation", { cache: "no-store" });
        const r = d.rotation;
        document.getElementById("game-now").textContent = r.current;
        document.getElementById("game-next").textContent = "Next · " + r.next;
        end = r.change_at ? performance.now() / 1000 + r.change_at - d.now : 0;
    }
    catch {
        document.getElementById("game-now").textContent = "Rotation unavailable";
        document.getElementById("game-next").textContent = "";
        end = 0;
    }
    tick();
    setTimeout(load, 3000);
}
setInterval(tick, 500);
load();
