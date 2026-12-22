import type {} from "../models";

document.getElementById("form").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  try {
    await post("/admin/login", { pin: document.getElementById("pin").value });
    location.href = "/admin";
  } catch (e) {
    showError(document.getElementById("error"), e);
  }
});
