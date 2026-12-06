//! Tray icon and menu: Öffnen, Zwischenablage an iPhone senden, Ordner iSynq öffnen, Beenden. Left click opens the window.

use std::sync::Arc;

use tauri::{
    App, AppHandle, Manager,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

use crate::actions;
use crate::state::AppState;

/// Shows, unminimizes and focuses the main window and refreshes the network profile.
pub fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
    if let Some(state) = app.try_state::<Arc<AppState>>() {
        let state = state.inner().clone();
        tauri::async_runtime::spawn_blocking(move || {
            state.refresh_network_public();
        });
    }
}

/// Tray: current clipboard text → outbox, with a Windows notification as feedback.
fn clipboard_to_phone(app: &AppHandle) {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    let Some(state) = app.try_state::<Arc<AppState>>() else { return };
    let text = app.clipboard().read_text().unwrap_or_default();
    match state.outbox_add_text(&text) {
        Ok(_) => actions::notify(app, &format!("Bereit fürs iPhone
{}", actions::preview(&text))),
        Err(_) => actions::notify(app, "In der Zwischenablage ist kein Text."),
    }
}

pub fn setup(app: &App) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Öffnen", true, None::<&str>)?;
    let folder = MenuItem::with_id(app, "folder", "Ordner iSynq öffnen", true, None::<&str>)?;
    let clip = MenuItem::with_id(app, "clip_to_phone", "Zwischenablage an iPhone senden", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Beenden", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &clip, &folder, &sep, &quit])?;

    let mut tray = TrayIconBuilder::with_id("main-tray")
        .tooltip("iSynq")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show_main_window(app),
            "folder" => {
                if let Err(e) = actions::open_target_folder(app) {
                    tracing::warn!("tray: {e}");
                }
            }
            "clip_to_phone" => clipboard_to_phone(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}
