//! Tauri commands for the tray window (spec section 5). All arguments are re-validated
//! here; the UI only ever passes IDs, never paths.

use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tauri::State;

use crate::actions;
use crate::devices::DeviceView;
use crate::history::{HistoryItem, ItemKind};
use crate::netinfo::Address;
use crate::outbox::OutItem;
use crate::pairing;
use crate::server::PORT;
use crate::state::AppState;
use crate::updater::{self, UpdateInfo};

type AppStateRef<'a> = State<'a, Arc<AppState>>;
type CmdResult<T> = Result<T, String>;

const NET_PROFILE_TIMEOUT: Duration = Duration::from_secs(6);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsDto {
    open_links: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusDto {
    port: u16,
    pc_name: String,
    addresses: Vec<Address>,
    selected_ip: Option<String>,
    url: Option<String>,
    network_public: Option<bool>,
    /// Another device in the network has reached the selected address since start.
    lan_reachable: bool,
    devices: Vec<DeviceView>,
    settings: SettingsDto,
    server_running: bool,
    server_error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingDto {
    code: String,
    expires_at: String,
    url: String,
    qr_svg: String,
}

/// Network profile from cache, or detected now (PowerShell, hidden, with timeout).
pub async fn network_public(state: &Arc<AppState>) -> Option<bool> {
    if let Some(v) = state.cached_network_public() {
        return v;
    }
    let st = state.clone();
    let task = tauri::async_runtime::spawn_blocking(move || st.refresh_network_public());
    match tokio::time::timeout(NET_PROFILE_TIMEOUT, task).await {
        Ok(Ok(v)) => v,
        _ => None,
    }
}

#[tauri::command]
pub async fn get_status(state: AppStateRef<'_>) -> CmdResult<StatusDto> {
    let state: Arc<AppState> = state.inner().clone();
    let network_public = network_public(&state).await;
    let addresses = state.addresses();
    let selected_ip = state.selected_ip(&addresses);
    let url = selected_ip.as_ref().map(|ip| format!("http://{ip}:{PORT}"));
    let lan_reachable = selected_ip.as_deref().is_some_and(|ip| state.lan_reached(ip));
    let server = state.server_status();
    Ok(StatusDto {
        port: PORT,
        pc_name: state.pc_name().to_string(),
        addresses,
        selected_ip,
        url,
        network_public,
        lan_reachable,
        devices: state.device_views(),
        settings: SettingsDto {
            open_links: state.settings().open_links,
        },
        server_running: server.running,
        server_error: server.error,
    })
}

#[tauri::command]
pub async fn get_pairing(state: AppStateRef<'_>, renew: Option<bool>) -> CmdResult<PairingDto> {
    let p = state
        .current_pairing(renew.unwrap_or(false))
        .ok_or_else(|| "Kopplungscode konnte nicht erzeugt werden.".to_string())?;
    let url = format!("{}/#p={}", state.base_url(), p.code());
    let qr_svg =
        pairing::qr_svg(&url).ok_or_else(|| "QR-Code konnte nicht erzeugt werden.".to_string())?;
    // Debug-only fixed codes have no expiry: report a far-away date.
    let expires_at = p
        .expires_at()
        .unwrap_or_else(|| chrono::Utc::now() + chrono::Duration::days(3650))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    Ok(PairingDto {
        code: p.code().to_string(),
        expires_at,
        url,
        qr_svg,
    })
}

#[tauri::command]
pub async fn set_selected_ip(state: AppStateRef<'_>, ip: String) -> CmdResult<()> {
    let addresses = state.addresses();
    if !addresses.iter().any(|a| a.ip == ip) {
        return Err("Diese Adresse gibt es gerade nicht.".to_string());
    }
    state.set_selected_ip(Some(ip));
    Ok(())
}

#[tauri::command]
pub async fn get_history(state: AppStateRef<'_>) -> CmdResult<Vec<HistoryItem>> {
    Ok(state.history())
}

#[tauri::command]
pub async fn clear_history(state: AppStateRef<'_>) -> CmdResult<()> {
    state.clear_history();
    Ok(())
}

#[tauri::command]
pub async fn copy_history_item(state: AppStateRef<'_>, id: String) -> CmdResult<()> {
    let entry = state
        .history_entry(&id)
        .ok_or_else(|| "Eintrag nicht gefunden.".to_string())?;
    let text = match entry.item.kind {
        ItemKind::Text => entry.item.text,
        ItemKind::Link => entry.item.url,
        ItemKind::File => None,
    }
    .ok_or_else(|| "Dieser Eintrag lässt sich nicht kopieren.".to_string())?;
    if actions::write_clipboard(&state.app, text).await {
        Ok(())
    } else {
        Err("Zwischenablage ist gerade blockiert.".to_string())
    }
}

#[tauri::command]
pub async fn open_target_folder(state: AppStateRef<'_>) -> CmdResult<()> {
    actions::open_target_folder(&state.app)
}

#[tauri::command]
pub async fn reveal_history_file(state: AppStateRef<'_>, id: String) -> CmdResult<()> {
    let entry = state
        .history_entry(&id)
        .ok_or_else(|| "Eintrag nicht gefunden.".to_string())?;
    let path = entry
        .path
        .filter(|_| entry.item.kind == ItemKind::File)
        .ok_or_else(|| "Dieser Eintrag ist keine Datei.".to_string())?;
    if !path.is_file() {
        return Err("Die Datei ist nicht mehr da.".to_string());
    }
    if actions::reveal_file(&state.app, &path) {
        Ok(())
    } else {
        Err("Explorer konnte nicht geöffnet werden.".to_string())
    }
}

#[tauri::command]
pub async fn set_open_links(state: AppStateRef<'_>, value: bool) -> CmdResult<()> {
    state.set_open_links(value);
    Ok(())
}

#[tauri::command]
pub async fn remove_device(state: AppStateRef<'_>, id: String) -> CmdResult<()> {
    if state.remove_device(&id) {
        Ok(())
    } else {
        Err("Gerät nicht gefunden.".to_string())
    }
}

#[tauri::command]
pub async fn remove_all_devices(state: AppStateRef<'_>) -> CmdResult<()> {
    state.remove_all_devices();
    Ok(())
}

#[tauri::command]
pub async fn check_update() -> CmdResult<UpdateInfo> {
    updater::check().await
}

/// Downloads the newest installer, verifies it, starts it and quits the app.
#[tauri::command]
pub async fn install_update(state: AppStateRef<'_>) -> CmdResult<()> {
    updater::install(&state.app).await
}

// ------------------------------------------------------------------ outbox (PC → iPhone)

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddFilesDto {
    added: usize,
    skipped: usize,
}

#[tauri::command]
pub async fn get_outbox(state: AppStateRef<'_>) -> CmdResult<Vec<OutItem>> {
    Ok(state.outbox_items())
}

#[tauri::command]
pub async fn send_text_to_phone(state: AppStateRef<'_>, text: String) -> CmdResult<OutItem> {
    state.outbox_add_text(&text)
}

/// Opens the native file picker in Rust; paths never come from the web view.
#[tauri::command]
pub async fn pick_files_for_phone(state: AppStateRef<'_>) -> CmdResult<AddFilesDto> {
    use tauri_plugin_dialog::DialogExt;
    let app = state.app.clone();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app.dialog().file().set_title("Dateien ans iPhone senden").blocking_pick_files()
    })
    .await
    .map_err(|_| "Dateiauswahl fehlgeschlagen.".to_string())?;
    let Some(picked) = picked else {
        return Ok(AddFilesDto { added: 0, skipped: 0 });
    };
    let paths: Vec<std::path::PathBuf> = picked.into_iter().filter_map(|p| p.into_path().ok()).collect();
    let (added, skipped) = state.outbox_add_files(&paths);
    Ok(AddFilesDto { added: added.len(), skipped })
}

#[tauri::command]
pub async fn remove_outbox_item(state: AppStateRef<'_>, id: String) -> CmdResult<()> {
    if state.outbox_remove(&id) {
        Ok(())
    } else {
        Err("Eintrag nicht gefunden.".to_string())
    }
}

#[tauri::command]
pub async fn clear_outbox(state: AppStateRef<'_>) -> CmdResult<()> {
    state.outbox_clear();
    Ok(())
}
