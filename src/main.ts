import { listen } from "@tauri-apps/api/event";
import {
  api,
  EVENT_DEVICES_CHANGED,
  EVENT_HISTORY_CHANGED,
  EVENT_OUTBOX_CHANGED,
  EVENT_OUTBOX_DROPPED,
  type AddFilesResult,
  type OutItem,
  type Device,
  type HistoryItem,
  type Pairing,
  type Status,
  type UpdateInfo,
} from "./api";
import {
  button,
  byId,
  errorText,
  formatCountdown,
  formatSize,
  formatTime,
  formatWhen,
  groupCode,
  h,
  icon,
  toDate,
} from "./dom";

// ---- Elements ------------------------------------------------------------

const el = {
  logo: byId<HTMLImageElement>("logo"),
  pill: byId("status-pill"),
  url: byId("status-url"),
  qr: byId<HTMLImageElement>("qr"),
  code: byId("pair-code"),
  expiry: byId("pair-expiry"),
  renew: byId<HTMLButtonElement>("btn-renew"),
  ipWrap: byId("ip-wrap"),
  ipSelect: byId<HTMLSelectElement>("ip-select"),
  publicWarning: byId("public-warning"),
  warnIcon: byId("warn-icon"),
  historyList: byId<HTMLUListElement>("history-list"),
  historyEmpty: byId("history-empty"),
  clearHistory: byId<HTMLButtonElement>("btn-clear-history"),
  openLinks: byId<HTMLInputElement>("toggle-open-links"),
  deviceList: byId<HTMLUListElement>("device-list"),
  deviceEmpty: byId("device-empty"),
  removeAll: byId<HTMLButtonElement>("btn-remove-all"),
  openFolder: byId<HTMLButtonElement>("btn-open-folder"),
  dialog: byId<HTMLDialogElement>("confirm"),
  dialogText: byId("confirm-text"),
  dialogOk: byId<HTMLButtonElement>("confirm-ok"),
  dialogCancel: byId<HTMLButtonElement>("confirm-cancel"),
  toast: byId("toast"),
  sendText: byId<HTMLTextAreaElement>("send-text"),
  sendTextBtn: byId<HTMLButtonElement>("btn-send-text"),
  pickFiles: byId<HTMLButtonElement>("btn-pick-files"),
  outboxList: byId<HTMLUListElement>("outbox-list"),
  clearOutbox: byId<HTMLButtonElement>("btn-clear-outbox"),
  updateCard: byId("update-card"),
  updateText: byId("update-text"),
  updateBtn: byId<HTMLButtonElement>("btn-update"),
  versionText: byId("version-text"),
  checkUpdate: byId<HTMLButtonElement>("btn-check-update"),
};

// ---- State ---------------------------------------------------------------

let pairing: Pairing | null = null;
let pairingExpiresMs = 0;
let pairingBusy = false;
let nextAutoRenew = 0; // backoff for auto refresh after expiry

// ---- Toast + confirm -------------------------------------------------------

let toastTimer: number | undefined;
function toast(msg: string, isError = false): void {
  el.toast.textContent = msg;
  el.toast.classList.toggle("toast-error", isError);
  el.toast.hidden = false;
  window.clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => {
    el.toast.hidden = true;
  }, isError ? 5000 : 2200);
}

function fail(e: unknown): void {
  toast(errorText(e), true);
}

function confirmDialog(text: string, okLabel: string, danger = true): Promise<boolean> {
  return new Promise((resolve) => {
    el.dialogText.textContent = text;
    el.dialogOk.textContent = okLabel;
    el.dialogOk.className = danger ? "btn btn-danger" : "btn btn-primary";
    const done = (v: boolean) => {
      el.dialogOk.removeEventListener("click", onOk);
      el.dialogCancel.removeEventListener("click", onCancel);
      el.dialog.removeEventListener("close", onClose);
      if (el.dialog.open) el.dialog.close();
      resolve(v);
    };
    const onOk = () => done(true);
    const onCancel = () => done(false);
    const onClose = () => done(false); // Esc
    el.dialogOk.addEventListener("click", onOk);
    el.dialogCancel.addEventListener("click", onCancel);
    el.dialog.addEventListener("close", onClose);
    el.dialog.showModal();
    el.dialogCancel.focus();
  });
}

// ---- Status ---------------------------------------------------------------

async function loadStatus(): Promise<void> {
  try {
    renderStatus(await api.getStatus());
  } catch (e) {
    el.pill.className = "pill pill-error";
    el.pill.textContent = "Keine Verbindung zur App";
    el.url.textContent = errorText(e);
  }
}

function renderStatus(s: Status): void {
  if (s.serverRunning) {
    el.pill.className = "pill pill-ok";
    el.pill.textContent = "Server läuft";
    el.pill.removeAttribute("title");
  } else if (s.serverError) {
    el.pill.className = "pill pill-error";
    el.pill.textContent = `Server-Fehler: ${s.serverError}`;
    el.pill.title = s.serverError;
  } else {
    el.pill.className = "pill pill-wait";
    el.pill.textContent = "Startet …";
  }
  // Without a LAN address the QR code only holds the PC name, which the iPhone
  // usually cannot resolve.
  el.url.textContent = s.url ?? "Keine WLAN-Adresse gefunden. Bist du mit dem WLAN verbunden?";
  el.qr.classList.toggle("no-lan", !s.url);

  // Address dropdown only when there is a choice.
  if (s.addresses.length > 1) {
    const sel = el.ipSelect;
    const focused = document.activeElement === sel;
    if (!focused) {
      sel.replaceChildren(
        ...s.addresses.map((a) => {
          const o = h("option", { text: a.adapter ? `${a.ip} (${a.adapter})` : a.ip });
          o.value = a.ip;
          return o;
        }),
      );
      if (s.selectedIp) sel.value = s.selectedIp;
    }
    el.ipWrap.hidden = false;
  } else {
    el.ipWrap.hidden = true;
  }

  // Only warn while nothing from the network got through: once the iPhone has
  // reached the PC, the connection demonstrably works despite the profile.
  el.publicWarning.hidden = s.networkPublic !== true || s.lanReachable;

  if (document.activeElement !== el.openLinks) {
    el.openLinks.checked = s.settings.openLinks;
  }

  renderDevices(s.devices);
}

function renderDevices(devices: Device[]): void {
  el.deviceEmpty.hidden = devices.length > 0;
  el.removeAll.hidden = devices.length === 0;
  el.deviceList.replaceChildren(
    ...devices.map((d) => {
      const kindLabel = d.kind === "shortcut" ? "Kurzbefehl" : "Web-App";
      const seen = formatWhen(d.lastSeen);
      const meta = seen ? `${kindLabel} · zuletzt ${seen}` : kindLabel;
      return h(
        "li",
        { class: "item" },
        h("span", { class: "item-icon" }, icon(d.kind === "shortcut" ? "shortcut" : "web")),
        h("div", { class: "item-body" }, h("div", { class: "item-title", text: d.name }), h("div", { class: "muted small", text: meta })),
        h(
          "div",
          { class: "item-actions" },
          button("Entfernen", "btn btn-small btn-danger-subtle", async (b) => {
            b.disabled = true;
            try {
              await api.removeDevice(d.id);
              toast(`${d.name} entfernt`);
              await loadStatus();
            } catch (e) {
              fail(e);
              b.disabled = false;
            }
          }),
        ),
      );
    }),
  );
}

// ---- Pairing -------------------------------------------------------------

async function loadPairing(renew: boolean): Promise<void> {
  if (pairingBusy) return;
  pairingBusy = true;
  el.renew.disabled = true;
  try {
    renderPairing(await api.getPairing(renew));
  } catch (e) {
    fail(e);
  } finally {
    pairingBusy = false;
    el.renew.disabled = false;
  }
}

function renderPairing(p: Pairing): void {
  const changed = !pairing || pairing.qrSvg !== p.qrSvg;
  pairing = p;
  pairingExpiresMs = toDate(p.expiresAt)?.getTime() ?? 0;
  if (changed) {
    // Never via innerHTML: the SVG goes into an <img> as data URL.
    el.qr.src = "data:image/svg+xml;utf8," + encodeURIComponent(p.qrSvg);
  }
  el.code.textContent = groupCode(p.code);
  tick();
}

function tick(): void {
  if (!pairing || !pairingExpiresMs) {
    el.expiry.textContent = "";
    return;
  }
  const left = pairingExpiresMs - Date.now();
  if (left > 0) {
    el.expiry.textContent = `gültig bis ${formatTime(new Date(pairingExpiresMs))} (noch ${formatCountdown(left)})`;
    el.qr.classList.remove("expired");
    return;
  }
  el.expiry.textContent = "abgelaufen – neuer Code kommt …";
  el.qr.classList.add("expired");
  // get_pairing {renew:false} returns the current or a fresh code.
  if (!pairingBusy && Date.now() >= nextAutoRenew) {
    nextAutoRenew = Date.now() + 5000;
    void loadPairing(false);
  }
}

// ---- History ---------------------------------------------------------------

async function loadHistory(): Promise<void> {
  try {
    renderHistory(await api.getHistory());
  } catch (e) {
    fail(e);
  }
}

function linkParts(raw: string): { host: string; rest: string } {
  try {
    const u = new URL(raw);
    // URL.hostname shows punycode (xn--) for IDN, which is what we want.
    return { host: u.hostname, rest: raw };
  } catch {
    return { host: "", rest: raw };
  }
}

function renderHistory(items: HistoryItem[]): void {
  el.historyEmpty.hidden = items.length > 0;
  el.clearHistory.hidden = items.length === 0;
  el.historyList.replaceChildren(...items.map(historyRow));
}

function historyRow(item: HistoryItem): HTMLLIElement {
  const body = h("div", { class: "item-body" });
  const meta: string[] = [formatWhen(item.createdAt)];
  if (item.deviceName) meta.push(item.deviceName);

  let action: HTMLButtonElement;
  if (item.kind === "file") {
    body.append(h("div", { class: "item-title ellipsis", text: item.fileName ?? "Datei" }));
    const size = formatSize(item.size);
    if (size) meta.push(size);
    action = button("Im Ordner zeigen", "btn btn-small", async () => {
      try {
        await api.revealHistoryFile(item.id);
      } catch (e) {
        fail(e);
      }
    });
  } else {
    if (item.kind === "link") {
      const { host, rest } = linkParts(item.url ?? item.text ?? "");
      if (host) body.append(h("div", { class: "item-title ellipsis", text: host }));
      body.append(h("div", { class: "preview ellipsis small", text: rest }));
    } else {
      body.append(h("div", { class: "preview clamp", text: item.text ?? "" }));
    }
    action = button("Kopieren", "btn btn-small", async (b) => {
      try {
        await api.copyHistoryItem(item.id);
        b.textContent = "Kopiert";
        window.setTimeout(() => (b.textContent = "Kopieren"), 1500);
      } catch (e) {
        fail(e);
      }
    });
  }
  body.append(h("div", { class: "muted small", text: meta.filter(Boolean).join(" · ") }));

  return h(
    "li",
    { class: `item item-${item.kind}` },
    h("span", { class: "item-icon" }, icon(item.kind)),
    body,
    h("div", { class: "item-actions" }, action),
  );
}

// ---- Outbox (PC → iPhone) ----------------------------------------------------

async function loadOutbox(): Promise<void> {
  try {
    renderOutbox(await api.getOutbox());
  } catch (e) {
    fail(e);
  }
}

function renderOutbox(items: OutItem[]): void {
  el.clearOutbox.hidden = items.length === 0;
  el.outboxList.replaceChildren(...items.map(outboxRow));
}

function outboxRow(item: OutItem): HTMLLIElement {
  const body = h("div", { class: "item-body" });
  const meta: string[] = [formatWhen(item.createdAt)];
  if (item.kind === "file") {
    body.append(h("div", { class: "item-title ellipsis", text: item.fileName ?? "Datei" }));
    const size = formatSize(item.size);
    if (size) meta.push(size);
    meta.push(item.fetched ? "abgeholt" : "wartet aufs iPhone");
  } else if (item.kind === "link") {
    const { host, rest } = linkParts(item.url ?? "");
    if (host) body.append(h("div", { class: "item-title ellipsis", text: host }));
    body.append(h("div", { class: "preview ellipsis small", text: rest }));
  } else {
    body.append(h("div", { class: "preview clamp", text: item.text ?? "" }));
  }
  body.append(h("div", { class: "muted small", text: meta.join(" · ") }));
  const remove = button("Entfernen", "btn btn-subtle btn-small", async () => {
    try {
      await api.removeOutboxItem(item.id);
    } catch (e) {
      fail(e);
    }
    await loadOutbox();
  });
  return h(
    "li",
    { class: `item item-${item.kind}` },
    h("span", { class: "item-icon" }, icon(item.kind)),
    body,
    h("div", { class: "item-actions" }, remove),
  );
}

async function sendText(): Promise<void> {
  const text = el.sendText.value;
  if (!text.trim()) {
    el.sendText.focus();
    return;
  }
  el.sendTextBtn.disabled = true;
  try {
    await api.sendTextToPhone(text);
    el.sendText.value = "";
    toast("Bereit fürs iPhone");
    await loadOutbox();
  } catch (e) {
    fail(e);
  } finally {
    el.sendTextBtn.disabled = false;
  }
}

function filesToast(r: AddFilesResult): void {
  if (r.added === 0 && r.skipped === 0) return;
  const parts: string[] = [];
  if (r.added > 0) parts.push(r.added === 1 ? "1 Datei bereit fürs iPhone" : `${r.added} Dateien bereit fürs iPhone`);
  if (r.skipped > 0) parts.push(r.skipped === 1 ? "1 übersprungen (Ordner oder nicht lesbar)" : `${r.skipped} übersprungen (Ordner oder nicht lesbar)`);
  toast(parts.join(", "), r.added === 0);
}

async function pickFiles(): Promise<void> {
  el.pickFiles.disabled = true;
  try {
    filesToast(await api.pickFilesForPhone());
  } catch (e) {
    fail(e);
  } finally {
    el.pickFiles.disabled = false;
  }
}

// ---- Updates -----------------------------------------------------------------

const UPDATE_INTERVAL_MS = 6 * 60 * 60 * 1000;
let update: UpdateInfo | null = null;
let updateBusy = false;

function renderUpdate(): void {
  el.updateCard.hidden = !update?.available;
  if (update) {
    el.versionText.textContent = update.available
      ? `Installiert: ${update.current} · neu: ${update.latest}`
      : `Version ${update.current} · aktuell`;
    el.updateText.textContent = `Version ${update.latest} ist da, du hast ${update.current}.`;
  }
}

async function checkUpdate(manual: boolean): Promise<void> {
  if (updateBusy) return;
  updateBusy = true;
  el.checkUpdate.disabled = true;
  try {
    update = await api.checkUpdate();
    renderUpdate();
    if (manual && !update.available) toast("Du hast die neueste Version.");
  } catch (e) {
    if (manual) fail(e);
  } finally {
    updateBusy = false;
    el.checkUpdate.disabled = false;
  }
}

async function installUpdate(): Promise<void> {
  if (!update?.available || updateBusy) return;
  const ok = await confirmDialog(
    `Auf Version ${update.latest} aktualisieren? iSynq lädt den Installer, schließt sich und Windows fragt nach Adminrechten. Kopplungen und Verlauf bleiben erhalten.`,
    "Aktualisieren",
    false,
  );
  if (!ok) return;
  updateBusy = true;
  el.updateBtn.disabled = true;
  el.checkUpdate.disabled = true;
  el.updateBtn.textContent = "Lädt …";
  try {
    await api.installUpdate();
    el.updateBtn.textContent = "Installer startet …";
  } catch (e) {
    fail(e);
    el.updateBtn.textContent = "Jetzt aktualisieren";
    el.updateBtn.disabled = false;
    el.checkUpdate.disabled = false;
    updateBusy = false;
  }
}

// ---- Wiring ------------------------------------------------------------------

function wire(): void {
  el.logo.addEventListener("error", () => {
    el.logo.hidden = true;
  });
  el.warnIcon.append(icon("warning"));

  el.renew.addEventListener("click", () => {
    nextAutoRenew = 0;
    void loadPairing(true);
  });

  el.ipSelect.addEventListener("change", async () => {
    const ip = el.ipSelect.value;
    try {
      await api.setSelectedIp(ip);
      el.ipSelect.blur();
      await Promise.all([loadStatus(), loadPairing(false)]);
    } catch (e) {
      fail(e);
      await loadStatus();
    }
  });

  el.openLinks.addEventListener("change", async () => {
    const value = el.openLinks.checked;
    try {
      await api.setOpenLinks(value);
    } catch (e) {
      el.openLinks.checked = !value;
      fail(e);
    }
  });

  el.clearHistory.addEventListener("click", async () => {
    if (!(await confirmDialog("Ganzen Verlauf löschen? Empfangene Dateien bleiben im Ordner.", "Löschen"))) return;
    try {
      await api.clearHistory();
      await loadHistory();
    } catch (e) {
      fail(e);
    }
  });

  el.removeAll.addEventListener("click", async () => {
    if (!(await confirmDialog("Alle Geräte entfernen? Danach musst du jedes Gerät neu koppeln.", "Alle entfernen"))) return;
    try {
      await api.removeAllDevices();
      toast("Alle Geräte entfernt");
      await loadStatus();
    } catch (e) {
      fail(e);
    }
  });

  el.openFolder.addEventListener("click", async () => {
    try {
      await api.openTargetFolder();
    } catch (e) {
      fail(e);
    }
  });

  // Refresh when the window comes back (tray click shows + focuses it).
  const refresh = () => {
    void loadStatus();
    void loadPairing(false);
  };
  window.addEventListener("focus", refresh);
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible") refresh();
  });

  el.sendTextBtn.addEventListener("click", () => void sendText());
  el.sendText.addEventListener("keydown", (ev) => {
    if (ev.key === "Enter" && (ev.ctrlKey || ev.metaKey)) {
      ev.preventDefault();
      void sendText();
    }
  });
  el.pickFiles.addEventListener("click", () => void pickFiles());
  el.clearOutbox.addEventListener("click", async () => {
    if (!(await confirmDialog("Alles entfernen, was noch fürs iPhone bereitliegt?", "Entfernen"))) return;
    try {
      await api.clearOutbox();
    } catch (e) {
      fail(e);
    }
    await loadOutbox();
  });

  el.updateBtn.addEventListener("click", () => void installUpdate());
  el.checkUpdate.addEventListener("click", () => void checkUpdate(true));
  window.setInterval(() => void checkUpdate(false), UPDATE_INTERVAL_MS);

  window.setInterval(tick, 1000);
}

async function start(): Promise<void> {
  wire();
  await Promise.all([loadStatus(), loadPairing(false), loadHistory(), loadOutbox()]);
  void checkUpdate(false);
  try {
    await listen(EVENT_HISTORY_CHANGED, () => void loadHistory());
    await listen(EVENT_DEVICES_CHANGED, () => void loadStatus());
    await listen(EVENT_OUTBOX_CHANGED, () => void loadOutbox());
    await listen<AddFilesResult>(EVENT_OUTBOX_DROPPED, (ev) => filesToast(ev.payload));
  } catch (e) {
    fail(e);
  }
}

async function boot(): Promise<void> {
  // Dev only: fake backend so the page renders in a normal browser.
  // import.meta.env.DEV is false in `vite build`, so this branch and the
  // mock chunk are dropped from the production bundle.
  if (import.meta.env.DEV && !("__TAURI_INTERNALS__" in window)) {
    const { installMock } = await import("./mock");
    installMock();
  }
  await start();
}

void boot();
