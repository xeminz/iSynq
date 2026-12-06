// DEV ONLY. Fake Tauri backend so the UI renders in a normal browser
// (`npm run dev`, then open http://localhost:1420). main.ts only imports
// this when import.meta.env.DEV is true and __TAURI_INTERNALS__ is missing,
// so it is not part of the production bundle.
//
// URL switches: ?leer (no history/devices), ?fehler (server error),
// ?privat (network profile private, no warning), ?eineip (one address).
import { mockIPC } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import type { Device, HistoryItem, OutItem, Pairing, Status } from "./api";

const ALPHABET = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

function randomCode(): string {
  const bytes = new Uint8Array(8);
  crypto.getRandomValues(bytes);
  return Array.from(bytes, (b) => ALPHABET[b % ALPHABET.length]).join("");
}

function uuid(): string {
  return crypto.randomUUID();
}

/** Fake QR-like SVG (not scannable), deterministic per code. */
function fakeQr(seed: string): string {
  const n = 25;
  let x = 0;
  for (const c of seed) x = (x * 31 + c.charCodeAt(0)) >>> 0;
  const rnd = () => {
    x ^= x << 13;
    x ^= x >>> 17;
    x ^= x << 5;
    x >>>= 0;
    return x / 0xffffffff;
  };
  const rects: string[] = [];
  const finder = (cx: number, cy: number) => {
    rects.push(`<rect x="${cx}" y="${cy}" width="7" height="7"/>`);
    rects.push(`<rect x="${cx + 1}" y="${cy + 1}" width="5" height="5" fill="#fff"/>`);
    rects.push(`<rect x="${cx + 2}" y="${cy + 2}" width="3" height="3"/>`);
  };
  for (let r = 0; r < n; r++) {
    for (let c = 0; c < n; c++) {
      const inFinder = (r < 8 && c < 8) || (r < 8 && c >= n - 8) || (r >= n - 8 && c < 8);
      if (!inFinder && rnd() > 0.52) rects.push(`<rect x="${c}" y="${r}" width="1" height="1"/>`);
    }
  }
  finder(0, 0);
  finder(n - 7, 0);
  finder(0, n - 7);
  return (
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="-2 -2 ${n + 4} ${n + 4}" shape-rendering="crispEdges">` +
    `<rect x="-2" y="-2" width="${n + 4}" height="${n + 4}" fill="#fff"/><g fill="#000">${rects.join("")}</g></svg>`
  );
}

export function installMock(): void {
  const q = new URLSearchParams(location.search);
  const empty = q.has("leer");
  const minutesAgo = (m: number) => new Date(Date.now() - m * 60_000).toISOString();

  const devices: Device[] = empty
    ? []
    : [
        { id: uuid(), name: "Mein iPhone", kind: "web", createdAt: minutesAgo(3000), lastSeen: minutesAgo(2) },
        { id: uuid(), name: "Kurzbefehl", kind: "shortcut", createdAt: minutesAgo(2900), lastSeen: minutesAgo(1600) },
      ];

  let outbox: OutItem[] = empty
    ? []
    : [
        { id: "o1", kind: "file", fileName: "Rechnung Dezember 2026.pdf", size: 188_416, createdAt: minutesAgo(3), fetched: false },
        { id: "o2", kind: "link", url: "https://github.com/xeminz/iSynq", createdAt: minutesAgo(9), fetched: false },
        { id: "o3", kind: "file", fileName: "Urlaub.jpg", size: 2_831_155, createdAt: minutesAgo(40), fetched: true },
      ];
  let history: HistoryItem[] = empty
    ? []
    : [
        {
          id: uuid(), kind: "text", direction: "in", createdAt: minutesAgo(1), deviceName: "Mein iPhone",
          text: "Treffpunkt morgen 9 Uhr am Haupteingang. Bring bitte den Schlüssel für den Keller mit, und denk an die Unterlagen für das Meeting <b>nicht fett</b>.",
        },
        { id: uuid(), kind: "link", direction: "in", createdAt: minutesAgo(5), deviceName: "Kurzbefehl", url: "https://www.example.com/artikel/2026/12/sehr-langer-pfad?ref=iphone&x=1" },
        { id: uuid(), kind: "file", direction: "in", createdAt: minutesAgo(12), deviceName: "Mein iPhone", fileName: "IMG_0042.HEIC", size: 2_734_112 },
        { id: uuid(), kind: "file", direction: "in", createdAt: minutesAgo(13), deviceName: "Mein iPhone", fileName: "Rechnung Dezember 2026 – Stadtwerke Kundennummer 123456.pdf", size: 184_320 },
        { id: uuid(), kind: "link", direction: "in", createdAt: minutesAgo(1500), deviceName: "Kurzbefehl", url: "https://xn--mnchen-3ya.example/" },
      ];

  const addresses = q.has("eineip")
    ? [{ ip: "192.168.178.24", adapter: "WLAN" }]
    : [
        { ip: "192.168.178.24", adapter: "WLAN" },
        { ip: "10.0.0.7", adapter: "Ethernet" },
      ];
  let selectedIp = addresses[0].ip;
  let openLinks = false;
  let pairing: Pairing | null = null;

  const status = (): Status => ({
    port: 47474,
    pcName: "MEIN-PC",
    addresses,
    selectedIp,
    url: `http://${selectedIp}:47474`,
    networkPublic: q.has("privat") ? false : true,
    lanReachable: q.has("erreicht"),
    devices,
    settings: { openLinks },
    serverRunning: !q.has("fehler"),
    serverError: q.has("fehler") ? "Port 47474 ist schon belegt" : null,
  });

  const newPairing = (): Pairing => {
    const code = randomCode();
    const url = `http://${selectedIp}:47474/#p=${code}`;
    return { code, expiresAt: new Date(Date.now() + 10 * 60_000).toISOString(), url, qrSvg: fakeQr(url) };
  };

  const later = (event: string) => window.setTimeout(() => void emit(event), 0);

  mockIPC(
    (cmd, payload) => {
      const args = (payload ?? {}) as Record<string, unknown>;
      switch (cmd) {
        case "get_status":
          return status();
        case "get_pairing": {
          const expired = !pairing || Date.parse(String(pairing.expiresAt)) <= Date.now();
          if (args.renew === true || expired) pairing = newPairing();
          return pairing;
        }
        case "set_selected_ip": {
          const ip = String(args.ip);
          if (!addresses.some((a) => a.ip === ip)) throw "Diese Adresse gibt es nicht.";
          selectedIp = ip;
          pairing = pairing ? { ...pairing, url: `http://${ip}:47474/#p=${pairing.code}`, qrSvg: fakeQr(ip + pairing.code) } : null;
          return null;
        }
        case "get_history":
          return history;
        case "clear_history":
          history = [];
          later("history-changed");
          return null;
        case "copy_history_item":
        case "reveal_history_file":
        case "open_target_folder":
          return null;
        case "set_open_links":
          openLinks = args.value === true;
          return null;
        case "remove_device": {
          const i = devices.findIndex((d) => d.id === args.id);
          if (i >= 0) devices.splice(i, 1);
          later("devices-changed");
          return null;
        }
        case "get_outbox":
          return outbox;
        case "send_text_to_phone": {
          const text = String(args.text ?? "");
          if (!text.trim()) throw "Kein Text eingegeben.";
          const isLink = /^https?:\/\/\S+$/.test(text.trim());
          const item: OutItem = isLink
            ? { id: uuid(), kind: "link", url: text.trim(), createdAt: new Date().toISOString(), fetched: false }
            : { id: uuid(), kind: "text", text, createdAt: new Date().toISOString(), fetched: false };
          outbox = [item, ...outbox];
          later("outbox-changed");
          return item;
        }
        case "pick_files_for_phone":
          outbox = [{ id: uuid(), kind: "file", fileName: "Präsentation.pptx", size: 5_242_880, createdAt: new Date().toISOString(), fetched: false }, ...outbox];
          later("outbox-changed");
          return { added: 1, skipped: 0 };
        case "remove_outbox_item": {
          const id = args.id;
          outbox = outbox.filter((o) => o.id !== id);
          later("outbox-changed");
          return null;
        }
        case "clear_outbox":
          outbox = [];
          later("outbox-changed");
          return null;
        case "check_update":
          return { current: "0.1.2", latest: q.has("update") ? "0.1.3" : "0.1.2", available: q.has("update") };
        case "install_update":
          throw "Mock: kein echtes Update.";
        case "remove_all_devices":
          devices.splice(0);
          later("devices-changed");
          return null;
        default:
          throw `Mock: unbekannter Befehl ${cmd}`;
      }
    },
    { shouldMockEvents: true },
  );

  // Simulate an incoming text every 45 s so the event path is exercised.
  window.setInterval(() => {
    const item: HistoryItem = {
      id: uuid(), kind: "text", direction: "in", createdAt: new Date().toISOString(), deviceName: "Mein iPhone",
      text: `Testtext ${new Date().toLocaleTimeString("de-DE")}`,
    };
    history = [item, ...history].slice(0, 50);
    void emit("history-changed");
  }, 45_000);

  console.info("[iSynq] Mock-Backend aktiv (nur Entwicklung)");
}
