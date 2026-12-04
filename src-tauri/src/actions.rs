//! Side effects on the PC: clipboard, notifications, opening links and folders.
//! Nothing here logs clipboard contents, texts or URLs.

use std::path::Path;
use std::time::Duration;

use tauri::AppHandle;
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;
use url::Url;

const CLIPBOARD_ATTEMPTS: u32 = 3;
const CLIPBOARD_RETRY_PAUSE: Duration = Duration::from_millis(100);
pub const PREVIEW_CHARS: usize = 100;

/// Writes plain text (CF_UNICODETEXT) to the Windows clipboard on a blocking thread,
/// 3 attempts with 100 ms pause (the clipboard is often briefly locked by other apps).
pub async fn write_clipboard(app: &AppHandle, text: String) -> bool {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        for attempt in 1..=CLIPBOARD_ATTEMPTS {
            if app.clipboard().write_text(text.as_str()).is_ok() {
                return true;
            }
            if attempt < CLIPBOARD_ATTEMPTS {
                std::thread::sleep(CLIPBOARD_RETRY_PAUSE);
            }
        }
        tracing::warn!("clipboard: write failed after {CLIPBOARD_ATTEMPTS} attempts");
        false
    })
    .await
    .unwrap_or(false)
}

/// Windows notification with title "iSynq". Failures are only logged.
pub fn notify(app: &AppHandle, body: &str) {
    if let Err(e) = app.notification().builder().title("iSynq").body(body).show() {
        tracing::warn!("notification failed: {e}");
    }
}

/// First 100 characters, control characters replaced by spaces (plain text only).
pub fn preview(text: &str) -> String {
    let mut out: String = text
        .trim()
        .chars()
        .take(PREVIEW_CHARS)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if text.trim().chars().count() > PREVIEW_CHARS {
        out.push('…');
    }
    out
}

/// Opens an already validated http(s) URL in the default browser via tauri-plugin-opener.
pub fn open_link(app: &AppHandle, url: &Url) -> bool {
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    match app.opener().open_url(url.as_str(), None::<&str>) {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!("open link failed: {e}");
            false
        }
    }
}

/// Opens a folder in Explorer.
pub fn open_folder(app: &AppHandle, dir: &Path) -> bool {
    match app.opener().open_path(dir.to_string_lossy(), None::<&str>) {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!("open folder failed: {e}");
            false
        }
    }
}

/// Explorer with the file selected (never opens/executes the file).
pub fn reveal_file(app: &AppHandle, path: &Path) -> bool {
    match app.opener().reveal_item_in_dir(path) {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!("reveal failed: {e}");
            false
        }
    }
}

/// Opens `Downloads\iSynq` (created if missing).
pub fn open_target_folder(app: &AppHandle) -> Result<(), String> {
    let dir = crate::files::target_dir().map_err(|e| e.to_string())?;
    if open_folder(app, &dir) {
        Ok(())
    } else {
        Err("Ordner konnte nicht geöffnet werden.".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_is_short_and_plain() {
        assert_eq!(preview("  hallo\nwelt "), "hallo welt");
        let long = "x".repeat(150);
        let p = preview(&long);
        assert_eq!(p.chars().count(), PREVIEW_CHARS + 1);
        assert!(p.ends_with('…'));
    }
}
