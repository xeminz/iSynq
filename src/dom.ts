// Small DOM helpers. Data is only ever set via textContent / attributes,
// never via innerHTML (see sicherheit-mvp.md §8).

type Child = Node | string | null | undefined | false;

export function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: { class?: string; text?: string; attrs?: Record<string, string> } = {},
  ...children: Child[]
): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag);
  if (props.class) el.className = props.class;
  if (props.text !== undefined) el.textContent = props.text;
  if (props.attrs) {
    for (const [k, v] of Object.entries(props.attrs)) el.setAttribute(k, v);
  }
  for (const c of children) {
    if (c === null || c === undefined || c === false) continue;
    el.append(typeof c === "string" ? document.createTextNode(c) : c);
  }
  return el;
}

export function byId<T extends HTMLElement = HTMLElement>(id: string): T {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Element #${id} fehlt`);
  return el as T;
}

export function button(label: string, cls: string, onClick: (btn: HTMLButtonElement) => void): HTMLButtonElement {
  const b = h("button", { class: cls, text: label, attrs: { type: "button" } });
  b.addEventListener("click", () => onClick(b));
  return b;
}

const SVG_NS = "http://www.w3.org/2000/svg";

// Static icon paths (24x24, stroke based). No data goes in here.
const ICONS: Record<string, string[]> = {
  text: ["M5 6h14", "M5 10h14", "M5 14h10", "M5 18h7"],
  link: [
    "M10 14a4 4 0 0 0 5.66 0l3-3a4 4 0 0 0-5.66-5.66l-1 1",
    "M14 10a4 4 0 0 0-5.66 0l-3 3a4 4 0 0 0 5.66 5.66l1-1",
  ],
  file: ["M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z", "M14 3v5h5"],
  web: ["M8 3h8a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z", "M11 18h2"],
  shortcut: ["M13 3 5 14h6l-1 7 8-11h-6z"],
  warning: ["M12 4 2.5 20h19z", "M12 10v4", "M12 17h.01"],
};

export function icon(name: keyof typeof ICONS | string, cls = "icon"): SVGSVGElement {
  const svg = document.createElementNS(SVG_NS, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("class", cls);
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("fill", "none");
  svg.setAttribute("stroke", "currentColor");
  svg.setAttribute("stroke-width", "1.8");
  svg.setAttribute("stroke-linecap", "round");
  svg.setAttribute("stroke-linejoin", "round");
  for (const d of ICONS[name] ?? ICONS.file) {
    const p = document.createElementNS(SVG_NS, "path");
    p.setAttribute("d", d);
    svg.append(p);
  }
  return svg;
}

// ---- Formatting ---------------------------------------------------------

const timeFmt = new Intl.DateTimeFormat("de-DE", { hour: "2-digit", minute: "2-digit" });
const dateFmt = new Intl.DateTimeFormat("de-DE", { day: "2-digit", month: "2-digit" });

/** Accepts ISO strings or Unix time in seconds / milliseconds. */
export function toDate(v: string | number | null | undefined): Date | null {
  if (v === null || v === undefined || v === "") return null;
  let d: Date;
  if (typeof v === "number") {
    d = new Date(v < 1e12 ? v * 1000 : v);
  } else if (/^\d+$/.test(v)) {
    const n = Number(v);
    d = new Date(n < 1e12 ? n * 1000 : n);
  } else {
    d = new Date(v);
  }
  return Number.isNaN(d.getTime()) ? null : d;
}

export function formatTime(d: Date): string {
  return timeFmt.format(d);
}

/** "18:42" for today, "gestern, 18:42", otherwise "03.12., 18:42". */
export function formatWhen(v: string | number | null | undefined): string {
  const d = toDate(v);
  if (!d) return "";
  const now = new Date();
  const startToday = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const t = d.getTime();
  if (t >= startToday) return formatTime(d);
  if (t >= startToday - 86_400_000) return `gestern, ${formatTime(d)}`;
  return `${dateFmt.format(d)}, ${formatTime(d)}`;
}

export function formatCountdown(ms: number): string {
  const total = Math.max(0, Math.ceil(ms / 1000));
  const m = Math.floor(total / 60);
  const s = total % 60;
  return `${m}:${s.toString().padStart(2, "0")}`;
}

/** 1000-based like iOS and the PWA, so both apps show the same size. */
export function formatSize(bytes: number | undefined): string {
  if (bytes === undefined || !Number.isFinite(bytes) || bytes < 0) return "";
  if (bytes < 1000) return `${bytes} B`;
  const units = ["KB", "MB", "GB"];
  let v = bytes / 1000;
  let i = 0;
  while (v >= 1000 && i < units.length - 1) {
    v /= 1000;
    i++;
  }
  return `${v.toLocaleString("de-DE", { maximumFractionDigits: 1 })} ${units[i]}`;
}

/** "ABCD2345" -> "ABCD 2345" */
export function groupCode(code: string): string {
  return code.replace(/\s+/g, "").replace(/(.{4})(?=.)/g, "$1 ");
}

export function errorText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e && typeof e === "object") {
    const o = e as { message?: unknown };
    if (typeof o.message === "string") return o.message;
  }
  return "Unbekannter Fehler";
}
