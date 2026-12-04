mod actions;
mod auth;
mod commands;
mod devices;
mod files;
mod history;
mod links;
mod netinfo;
mod pairing;
mod server;
mod settings;
mod state;
mod tray;
mod updater;

use std::sync::Arc;

use tauri::{Manager, RunEvent, WindowEvent};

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
            commands::install_update,
        ])
        .setup(|app| {
            let state = Arc::new(AppState::new(app.handle().clone())?);
            app.manage(state.clone());

            tray::setup(app)?;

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
