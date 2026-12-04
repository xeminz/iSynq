import { invoke } from "@tauri-apps/api/core";

window.addEventListener("DOMContentLoaded", async () => {
  const statusEl = document.querySelector<HTMLElement>("#status");
  if (!statusEl) return;
  try {
    const port = await invoke<number>("server_port");
    statusEl.textContent = `Server-Port: ${port}`;
  } catch (e) {
    statusEl.textContent = `Fehler: ${String(e)}`;
  }
});
