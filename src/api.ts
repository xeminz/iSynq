// Typed wrappers around the Tauri commands from spec section 5.
// Command names and payload shapes must match the Rust side exactly (camelCase).
import { invoke } from "@tauri-apps/api/core";

export interface Address {
  ip: string;
  adapter: string;
}

export type DeviceKind = "web" | "shortcut";

export interface Device {
  id: string;
  name: string;
  kind: DeviceKind;
  createdAt: string;
  lastSeen: string | null;
}

export interface Settings {
  openLinks: boolean;
}

export interface Status {
  port: number;
  pcName: string;
  addresses: Address[];
  selectedIp: string | null;
  /** null if the PC has no private LAN address. */
  url: string | null;
  networkPublic: boolean | null;
  /** Another device in the network has reached the selected address since start. */
  lanReachable: boolean;
  devices: Device[];
  settings: Settings;
  serverRunning: boolean;
  serverError: string | null;
}

/** expiresAt: ISO-8601 string or Unix time (seconds or milliseconds). */
export interface Pairing {
  code: string;
  expiresAt: string | number;
  url: string;
  qrSvg: string;
}

export type HistoryKind = "text" | "link" | "file";

export interface HistoryItem {
  id: string;
  kind: HistoryKind;
  direction: "in";
  text?: string;
  url?: string;
  fileName?: string;
  size?: number;
  createdAt: string;
  deviceName?: string;
}

export interface UpdateInfo {
  current: string;
  latest: string;
  available: boolean;
}

export const api = {
  checkUpdate: () => invoke<UpdateInfo>("check_update"),
  installUpdate: () => invoke<null>("install_update"),
  getStatus: () => invoke<Status>("get_status"),
  getPairing: (renew: boolean) => invoke<Pairing>("get_pairing", { renew }),
  setSelectedIp: (ip: string) => invoke<null>("set_selected_ip", { ip }),
  getHistory: () => invoke<HistoryItem[]>("get_history"),
  clearHistory: () => invoke<null>("clear_history"),
  copyHistoryItem: (id: string) => invoke<null>("copy_history_item", { id }),
  openTargetFolder: () => invoke<null>("open_target_folder"),
  revealHistoryFile: (id: string) => invoke<null>("reveal_history_file", { id }),
  setOpenLinks: (value: boolean) => invoke<null>("set_open_links", { value }),
  removeDevice: (id: string) => invoke<null>("remove_device", { id }),
  removeAllDevices: () => invoke<null>("remove_all_devices"),
};

export const EVENT_HISTORY_CHANGED = "history-changed";
export const EVENT_DEVICES_CHANGED = "devices-changed";
