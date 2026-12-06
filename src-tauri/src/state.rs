//! Shared application state for the Tauri side and the HTTP server.
//! Persisted atomically (temp file + rename) as JSON in `app_data_dir`.

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tauri::{AppHandle, Emitter, Manager};

use crate::auth::{self, Backoff, Token};
use crate::devices::{Device, DeviceKind, DeviceView, MAX_DEVICES};
use crate::history::{History, HistoryItem, StoredItem};
use crate::netinfo::{self, Address, HostAllowList};
use crate::outbox::{OutFile, OutItem, Outbox};
use crate::pairing::PairingCode;
use crate::server::PORT;
use crate::settings::Settings;

const DEVICES_FILE: &str = "devices.json";
const HISTORY_FILE: &str = "history.json";
const SETTINGS_FILE: &str = "settings.json";

/// `lastSeen` is written to disk at most this often per device.
const LAST_SEEN_PERSIST: chrono::TimeDelta = chrono::TimeDelta::minutes(5);
const ALLOW_LIST_TTL: Duration = Duration::from_secs(10);
const ALLOW_LIST_MIN_REFRESH: Duration = Duration::from_secs(1);
const NET_PROFILE_TTL: Duration = Duration::from_secs(30);

pub const EVENT_HISTORY: &str = "history-changed";
pub const EVENT_DEVICES: &str = "devices-changed";
pub const EVENT_OUTBOX: &str = "outbox-changed";

/// Locks a mutex; a poisoned lock is recovered (the data is still consistent enough
/// for this app – every critical section is short and panic-free by design).
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug, Clone, Default)]
pub struct ServerStatus {
    pub running: bool,
    pub error: Option<String>,
}

/// The device that made the current request (inserted by the auth middleware).
#[derive(Debug, Clone)]
pub struct AuthDevice {
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub via_cookie: bool,
}

#[derive(Debug)]
pub enum AddDeviceError {
    TooMany,
    Random,
}

pub struct AppState {
    pub app: AppHandle,
    data_dir: PathBuf,
    pc_name: String,
    devices: Mutex<Vec<Device>>,
    history: Mutex<History>,
    settings: Mutex<Settings>,
    pairing: Mutex<Option<PairingCode>>,
    /// True if the debug dev hook fixed the pairing code.
    pairing_fixed: bool,
    backoff: Mutex<Backoff>,
    server: Mutex<ServerStatus>,
    allow_list: Mutex<Option<(Instant, HostAllowList)>>,
    net_profile: Mutex<Option<(Instant, Option<bool>)>>,
    /// PC addresses (as written in the Host header) that another device on the
    /// network has reached since start. Proves the firewall lets traffic through.
    lan_reached: Mutex<Vec<String>>,
    /// PC → iPhone (in memory only).
    outbox: Outbox,
}

impl AppState {
    pub fn new(app: AppHandle) -> Result<Self, Box<dyn std::error::Error>> {
        let data_dir = app.path().app_data_dir()?;
        std::fs::create_dir_all(&data_dir)?;

        let devices: Vec<Device> = load_json(&data_dir.join(DEVICES_FILE));
        let history: Vec<StoredItem> = load_json(&data_dir.join(HISTORY_FILE));
        let settings: Settings = load_json(&data_dir.join(SETTINGS_FILE));

        let (pairing, pairing_fixed) = dev_pairing_code();

        Ok(Self {
            app,
            data_dir,
            pc_name: netinfo::pc_name(),
            devices: Mutex::new(devices),
            history: Mutex::new(History::from_vec(history)),
            settings: Mutex::new(settings),
            pairing: Mutex::new(pairing),
            pairing_fixed,
            backoff: Mutex::new(Backoff::new()),
            server: Mutex::new(ServerStatus::default()),
            allow_list: Mutex::new(None),
            net_profile: Mutex::new(None),
            lan_reached: Mutex::new(Vec::new()),
            outbox: Outbox::default(),
        })
    }

    pub fn pc_name(&self) -> &str {
        &self.pc_name
    }

    fn path(&self, file: &str) -> PathBuf {
        self.data_dir.join(file)
    }

    /// Records that a request from `remote` arrived for the PC address `host_ip`
    /// (Host header, port and brackets stripped). Requests from this PC itself
    /// (loopback, or remote == host) prove nothing and are ignored. Emits
    /// `devices-changed` the first time an address is reached, so the window
    /// re-reads the status and can drop the network warning.
    pub fn note_lan_contact(&self, remote: IpAddr, host_ip: &str) {
        let Ok(host) = host_ip.parse::<IpAddr>() else { return };
        if remote.is_loopback() || remote == host {
            return;
        }
        let host = host.to_string();
        let mut reached = lock(&self.lan_reached);
        if reached.contains(&host) {
            return;
        }
        reached.push(host);
        drop(reached);
        self.emit(EVENT_DEVICES);
    }

    /// True if another device has reached the PC under `ip` since start.
    pub fn lan_reached(&self, ip: &str) -> bool {
        lock(&self.lan_reached).iter().any(|h| h == ip)
    }

    fn emit(&self, event: &str) {
        let _ = self.app.emit(event, ());
    }

    // ---------------------------------------------------------------- devices

    /// Finds the device for a presented token (constant-time hash compare) and
    /// updates its `lastSeen`.
    pub fn authenticate(&self, token: &str, via_cookie: bool) -> Option<AuthDevice> {
        let mut devices = lock(&self.devices);
        let idx = auth::find_matching_hash(token, devices.iter().map(|d| d.token_hash.as_str()))?;
        let now = Utc::now();
        let dev = devices.get_mut(idx)?;
        let persist = now - dev.last_seen > LAST_SEEN_PERSIST;
        dev.last_seen = now;
        let result = AuthDevice {
            id: dev.id.clone(),
            name: dev.name.clone(),
            kind: dev.kind,
            via_cookie,
        };
        if persist {
            self.save_devices(&devices);
        }
        Some(result)
    }

    pub fn add_device(&self, name: String, kind: DeviceKind) -> Result<(Device, Token), AddDeviceError> {
        let token = Token::generate().map_err(|_| AddDeviceError::Random)?;
        let device = Device::new(name, kind, token.hash_hex());
        {
            let mut devices = lock(&self.devices);
            if devices.len() >= MAX_DEVICES {
                return Err(AddDeviceError::TooMany);
            }
            devices.push(device.clone());
            self.save_devices(&devices);
        }
        self.emit(EVENT_DEVICES);
        Ok((device, token))
    }

    pub fn device_views(&self) -> Vec<DeviceView> {
        lock(&self.devices).iter().map(Device::view).collect()
    }

    pub fn remove_device(&self, id: &str) -> bool {
        let removed = {
            let mut devices = lock(&self.devices);
            let before = devices.len();
            devices.retain(|d| d.id != id);
            let removed = devices.len() != before;
            if removed {
                self.save_devices(&devices);
            }
            removed
        };
        if removed {
            self.emit(EVENT_DEVICES);
        }
        removed
    }

    pub fn remove_all_devices(&self) {
        {
            let mut devices = lock(&self.devices);
            devices.clear();
            self.save_devices(&devices);
        }
        // Security doc §9: re-pairing empties the outbox.
        self.outbox.clear();
        self.emit(EVENT_DEVICES);
        self.emit(EVENT_OUTBOX);
    }

    fn save_devices(&self, devices: &[Device]) {
        if let Err(e) = write_json_atomic(&self.path(DEVICES_FILE), &devices) {
            tracing::error!("devices.json could not be written: {e}");
        }
    }

    // ----------------------------------------------------------------- outbox

    pub fn outbox_items(&self) -> Vec<OutItem> {
        self.outbox.list()
    }

    pub fn outbox_add_text(&self, text: &str) -> Result<OutItem, String> {
        let item = self.outbox.add_text(text)?;
        self.emit(EVENT_OUTBOX);
        Ok(item)
    }

    /// Returns (added, skipped).
    pub fn outbox_add_files(&self, paths: &[PathBuf]) -> (Vec<OutItem>, usize) {
        let result = self.outbox.add_files(paths);
        if !result.0.is_empty() {
            self.emit(EVENT_OUTBOX);
        }
        result
    }

    pub fn outbox_file(&self, id: &str) -> Option<OutFile> {
        self.outbox.file(id)
    }

    pub fn outbox_mark_fetched(&self, id: &str) {
        if self.outbox.mark_fetched(id) {
            self.emit(EVENT_OUTBOX);
        }
    }

    pub fn outbox_remove(&self, id: &str) -> bool {
        let removed = self.outbox.remove(id);
        if removed {
            self.emit(EVENT_OUTBOX);
        }
        removed
    }

    pub fn outbox_clear(&self) {
        self.outbox.clear();
        self.emit(EVENT_OUTBOX);
    }

    // ---------------------------------------------------------------- history

    pub fn push_history(&self, items: Vec<StoredItem>) {
        if items.is_empty() {
            return;
        }
        {
            let mut h = lock(&self.history);
            for item in items {
                h.push(item);
            }
            if let Err(e) = write_json_atomic(&self.path(HISTORY_FILE), &h.stored()) {
                tracing::error!("history.json could not be written: {e}");
            }
        }
        self.emit(EVENT_HISTORY);
    }

    pub fn history(&self) -> Vec<HistoryItem> {
        lock(&self.history).public_items()
    }

    pub fn history_entry(&self, id: &str) -> Option<StoredItem> {
        lock(&self.history).get(id).cloned()
    }

    /// Empties the history and really deletes history.json.
    pub fn clear_history(&self) {
        {
            let mut h = lock(&self.history);
            h.clear();
            let path = self.path(HISTORY_FILE);
            if let Err(e) = std::fs::remove_file(&path)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                tracing::error!("history.json could not be deleted: {e}");
            }
        }
        self.emit(EVENT_HISTORY);
    }

    // --------------------------------------------------------------- settings

    pub fn settings(&self) -> Settings {
        lock(&self.settings).clone()
    }

    pub fn set_open_links(&self, value: bool) {
        let mut s = lock(&self.settings);
        s.open_links = value;
        self.save_settings(&s);
    }

    pub fn set_selected_ip(&self, ip: Option<String>) {
        let mut s = lock(&self.settings);
        s.selected_ip = ip;
        self.save_settings(&s);
    }

    fn save_settings(&self, s: &Settings) {
        if let Err(e) = write_json_atomic(&self.path(SETTINGS_FILE), s) {
            tracing::error!("settings.json could not be written: {e}");
        }
    }

    // ---------------------------------------------------------------- network

    pub fn addresses(&self) -> Vec<Address> {
        netinfo::list_addresses()
    }

    /// The selected IP if still available, else the preferred one.
    pub fn selected_ip(&self, addresses: &[Address]) -> Option<String> {
        let s = lock(&self.settings);
        netinfo::choose_ip(addresses, s.selected_ip.as_deref())
    }

    /// `http://<ip>:47474` (falls back to the computer name if there is no LAN IP).
    pub fn base_url(&self) -> String {
        let addresses = self.addresses();
        let host = self
            .selected_ip(&addresses)
            .unwrap_or_else(|| self.pc_name.to_lowercase());
        format!("http://{host}:{PORT}")
    }

    /// Cached Host/Origin allow-list (refreshed every 10 s; `force_refresh` re-reads
    /// the interfaces at most once per second, e.g. right after a network change).
    pub fn allow_list(&self, force_refresh: bool) -> HostAllowList {
        let mut guard = lock(&self.allow_list);
        if let Some((at, list)) = guard.as_ref() {
            let ttl = if force_refresh { ALLOW_LIST_MIN_REFRESH } else { ALLOW_LIST_TTL };
            if at.elapsed() < ttl {
                return list.clone();
            }
        }
        let list = HostAllowList::current();
        *guard = Some((Instant::now(), list.clone()));
        list
    }

    /// Own IPs (for "is this link pointing at this PC?").
    pub fn own_ips(&self) -> Vec<IpAddr> {
        netinfo::all_local_ipv4().into_iter().map(IpAddr::V4).collect()
    }

    /// Cached network profile result; `None` inside the cache = unknown.
    pub fn cached_network_public(&self) -> Option<Option<bool>> {
        let guard = lock(&self.net_profile);
        match guard.as_ref() {
            Some((at, v)) if at.elapsed() < NET_PROFILE_TTL => Some(*v),
            _ => None,
        }
    }

    /// Runs the (slow) PowerShell detection and caches the result.
    pub fn refresh_network_public(&self) -> Option<bool> {
        let addresses = self.addresses();
        let selected = self.selected_ip(&addresses);
        let adapter = selected
            .as_deref()
            .and_then(|ip| addresses.iter().find(|a| a.ip == ip))
            .map(|a| a.adapter.clone());
        let v = netinfo::detect_network_public(adapter.as_deref());
        *lock(&self.net_profile) = Some((Instant::now(), v));
        v
    }

    // ---------------------------------------------------------------- pairing

    /// Current pairing code; creates a new one if `renew`, missing or expired.
    pub fn current_pairing(&self, renew: bool) -> Option<PairingCode> {
        let now = Utc::now();
        let mut guard = lock(&self.pairing);
        if self.pairing_fixed {
            return guard.clone();
        }
        let needs_new = renew || guard.as_ref().is_none_or(|p| !p.is_valid_at(now));
        if needs_new {
            match PairingCode::generate(now) {
                Ok(p) => *guard = Some(p),
                Err(_) => {
                    tracing::error!("pairing: OS randomness unavailable");
                    *guard = None;
                }
            }
        }
        guard.clone()
    }

    /// Checks a code sent by the iPhone (constant time, expiry respected).
    pub fn check_pairing_code(&self, input: &str) -> bool {
        let now: DateTime<Utc> = Utc::now();
        lock(&self.pairing)
            .as_ref()
            .is_some_and(|p| p.matches(input, now))
    }

    // ---------------------------------------------------------------- backoff

    pub fn locked_for(&self, ip: IpAddr) -> Option<Duration> {
        lock(&self.backoff).locked(ip, Instant::now())
    }

    pub fn record_failure(&self, ip: IpAddr) {
        if lock(&self.backoff).record_failure(ip, Instant::now()).is_some() {
            tracing::warn!("auth: {ip} locked after repeated failures");
        }
    }

    pub fn record_success(&self, ip: IpAddr) {
        lock(&self.backoff).record_success(ip);
    }

    // ----------------------------------------------------------------- server

    pub fn set_server_status(&self, running: bool, error: Option<String>) {
        *lock(&self.server) = ServerStatus { running, error };
    }

    pub fn server_status(&self) -> ServerStatus {
        lock(&self.server).clone()
    }
}

/// Debug builds only: `ISYNQ_DEV_PAIR_CODE=ABCD2345` fixes the pairing code (no expiry)
/// for integration tests. Never active in release builds.
#[cfg(debug_assertions)]
fn dev_pairing_code() -> (Option<PairingCode>, bool) {
    match std::env::var("ISYNQ_DEV_PAIR_CODE") {
        Ok(code) => match PairingCode::fixed(code.trim()) {
            Some(p) => {
                tracing::warn!("DEV: fixed pairing code from ISYNQ_DEV_PAIR_CODE is active");
                (Some(p), true)
            }
            None => {
                tracing::warn!("DEV: ISYNQ_DEV_PAIR_CODE ignored (needs 8 chars from the code alphabet)");
                (None, false)
            }
        },
        Err(_) => (None, false),
    }
}

#[cfg(not(debug_assertions))]
fn dev_pairing_code() -> (Option<PairingCode>, bool) {
    (None, false)
}

fn load_json<T: DeserializeOwned + Default>(path: &Path) -> T {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            tracing::warn!("{} unreadable, starting empty: {e}", file_label(path));
            T::default()
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => T::default(),
        Err(e) => {
            tracing::warn!("{} unreadable, starting empty: {e}", file_label(path));
            T::default()
        }
    }
}

fn file_label(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Writes `<file>.tmp`, flushes it and renames it over `<file>` (atomic on NTFS).
pub fn write_json_atomic<T: Serialize + ?Sized>(path: &Path, value: &T) -> std::io::Result<()> {
    use std::io::Write;
    let bytes = serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_replaces_file() {
        let dir = std::env::temp_dir().join(format!("isynq-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let p = dir.join("settings.json");
        write_json_atomic(&p, &Settings { open_links: true, selected_ip: None }).expect("write");
        write_json_atomic(&p, &Settings { open_links: false, selected_ip: Some("10.0.0.2".into()) })
            .expect("write");
        let s: Settings = load_json(&p);
        assert!(!s.open_links);
        assert_eq!(s.selected_ip.as_deref(), Some("10.0.0.2"));
        assert!(!dir.join("settings.json.tmp").exists());
        let missing: Settings = load_json(&dir.join("nope.json"));
        assert!(!missing.open_links);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
