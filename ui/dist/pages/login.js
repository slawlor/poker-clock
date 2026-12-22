// Generated from ui/pages/login.ts by npm run build.
document.getElementById("form").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    try {
        await post("/admin/login", { pin: document.getElementById("pin").value });
        location.href = "/admin";
    }
    catch (e) {
        showError(document.getElementById("error"), e);
    }
});
