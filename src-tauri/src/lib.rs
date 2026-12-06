mod actions;
mod auth;
mod commands;
mod devices;
mod files;
mod history;
mod links;
mod netinfo;
mod outbox;
mod pairing;
mod server;
mod settings;
mod state;
mod tray;
mod updater;

use std::sync::Arc;

use tauri::{DragDropEvent, Emitter, Manager, RunEvent, WindowEvent};

use crate::state::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt().with_target(false).try_init();

    let app = tauri::Builder::default()
        // single-instance must be registered first
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            tray::show_main_window(app);
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            commands::get_status,
            commands::get_pairing,
            commands::set_selected_ip,
            commands::get_history,
            commands::clear_history,
            commands::copy_history_item,
            commands::open_target_folder,
            commands::reveal_history_file,
            commands::set_open_links,
            commands::remove_device,
            commands::remove_all_devices,
            commands::check_update,
            commands::get_outbox,
            commands::send_text_to_phone,
            commands::pick_files_for_phone,
            commands::remove_outbox_item,
            commands::clear_outbox,
            commands::install_update,
        ])
        .setup(|app| {
            let state = Arc::new(AppState::new(app.handle().clone())?);
            app.manage(state.clone());

            tray::setup(app)?;

            // Debug builds only: `ISYNQ_DEV_OUTBOX="C:\a.pdf|Hallo|https://x.y"` fills the
            // outbox for integration tests (existing paths become files, the rest text).
            #[cfg(debug_assertions)]
            if let Ok(spec) = std::env::var("ISYNQ_DEV_OUTBOX") {
                tracing::warn!("DEV: outbox filled from ISYNQ_DEV_OUTBOX");
                for part in spec.split('|').filter(|p| !p.is_empty()) {
                    let path = std::path::PathBuf::from(part);
                    if path.exists() {
                        state.outbox_add_files(&[path]);
                    } else {
                        let _ = state.outbox_add_text(part);
                    }
                }
            }

            // Warm the network-profile cache so the first get_status is fast.
            let warm = state.clone();
            tauri::async_runtime::spawn_blocking(move || {
                warm.refresh_network_public();
            });

            // Half uploads left behind by a crash or power loss (only older ones,
            // so a just-started upload is never touched).
            tauri::async_runtime::spawn_blocking(|| {
                let n = files::cleanup_stale_parts(std::time::Duration::from_secs(10 * 60));
                if n > 0 {
                    tracing::info!("removed {n} stale .part file(s)");
                }
            });

            // LAN server for the iPhone
            tauri::async_runtime::spawn(server::run(state));
            Ok(())
        })
        .on_window_event(|window, event| {
            // Files dropped onto the window go to the iPhone outbox. The paths come
            // from Windows (Rust side), never from the web view.
            if let WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) = event
                && window.label() == "main"
                && let Some(state) = window.try_state::<Arc<AppState>>()
            {
                let (added, skipped) = state.outbox_add_files(paths);
                let _ = window.emit(
                    "outbox-dropped",
                    serde_json::json!({ "added": added.len(), "skipped": skipped }),
                );
            }
            // Closing the window only hides it; the app lives in the tray.
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.label() == "main"
            {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .build(tauri::generate_context!());

    let app = match app {
        Ok(a) => a,
        Err(e) => {
            tracing::error!("iSynq could not start: {e}");
            std::process::exit(1);
        }
    };

    app.run(|_app, event| {
        // Keep running in the tray when the last window is gone; only "Beenden"
        // (app.exit with an explicit code) ends the process.
        if let RunEvent::ExitRequested { code: None, api, .. } = event {
            api.prevent_exit();
        }
    });
}
