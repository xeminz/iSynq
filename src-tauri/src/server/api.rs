//! `/api/*` handlers (spec section 4).

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use axum::{
    Extension,
    body::Bytes,
    body::Body,
    extract::{ConnectInfo, Multipart, Path, State, rejection::BytesRejection, multipart::MultipartRejection},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::json;

use crate::actions;
use crate::devices::{self, DeviceKind};
use crate::files::{self, SaveError};
use crate::history::{HistoryItem, StoredItem};
use crate::links;
use crate::outbox;
use crate::state::{AddDeviceError, AppState, AuthDevice};

use super::PORT;
use super::response::{ApiError, json, too_many_requests};

type Shared = State<Arc<AppState>>;

pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
pub const MAX_FILES_PER_REQUEST: usize = 50;

pub async fn health() -> Response {
    json(StatusCode::OK, &json!({ "ok": true }))
}

pub async fn not_found() -> Response {
    ApiError::not_found().into_response()
}

// ------------------------------------------------------------------- pairing

#[derive(Deserialize)]
pub struct PairBody {
    code: Option<String>,
    name: Option<String>,
}

pub async fn pair(
    State(state): Shared,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let ip = remote.ip();
    if let Some(wait) = state.locked_for(ip) {
        return too_many_requests(wait.as_secs());
    }
    let body = match body {
        Ok(b) => b,
        Err(e) => return rejection_error(e.status()).into_response(),
    };
    let Ok(parsed) = serde_json::from_slice::<PairBody>(&body) else {
        return ApiError::bad_request("bad_json", "Ungültige Anfrage.").into_response();
    };
    let code = parsed.code.unwrap_or_default();
    if !state.check_pairing_code(&code) {
        state.record_failure(ip);
        return ApiError::new(
            StatusCode::UNAUTHORIZED,
            "bad_code",
            "Code falsch oder abgelaufen. Hol dir am PC einen neuen Code.",
        )
        .into_response();
    }
    state.record_success(ip);
    let name = devices::clean_name(parsed.name.as_deref(), "iPhone");
    let (device, token) = match state.add_device(name, DeviceKind::Web) {
        Ok(v) => v,
        Err(e) => return add_device_error(e).into_response(),
    };
    tracing::info!("pair: new device {} from {ip}", device.id);
    let mut res = json(
        StatusCode::OK,
        &json!({
            "token": token.as_str(),
            "deviceId": device.id,
            "pcName": state.pc_name(),
        }),
    );
    if let Ok(v) = HeaderValue::from_str(&token.set_cookie_value()) {
        res.headers_mut().insert(header::SET_COOKIE, v);
    }
    res
}

fn add_device_error(e: AddDeviceError) -> ApiError {
    match e {
        AddDeviceError::TooMany => ApiError::new(
            StatusCode::CONFLICT,
            "too_many_devices",
            "Zu viele Geräte gekoppelt. Entferne alte Geräte am PC.",
        ),
        AddDeviceError::Random => ApiError::internal("Interner Fehler."),
    }
}

// ------------------------------------------------------------------- session

pub async fn session(State(state): Shared, Extension(dev): Extension<AuthDevice>) -> Response {
    let settings = state.settings();
    json(
        StatusCode::OK,
        &json!({
            "deviceId": dev.id,
            "deviceName": dev.name,
            "kind": dev.kind,
            "pcName": state.pc_name(),
            "settings": { "openLinks": settings.open_links },
        }),
    )
}

// ---------------------------------------------------------------------- text

#[derive(Deserialize)]
struct TextBody {
    text: String,
}

fn rejection_error(status: StatusCode) -> ApiError {
    if status == StatusCode::PAYLOAD_TOO_LARGE {
        ApiError::too_large()
    } else {
        ApiError::bad_request("bad_request", "Ungültige Anfrage.")
    }
}

/// Decodes the text body: JSON `{"text": "…"}` or raw text. NUL removed.
pub fn decode_text(content_type: Option<&str>, body: &[u8]) -> Result<String, ApiError> {
    let is_json = content_type
        .map(|c| c.trim().to_ascii_lowercase().starts_with("application/json"))
        .unwrap_or(false);
    let text = if is_json {
        serde_json::from_slice::<TextBody>(body)
            .map_err(|_| ApiError::bad_request("bad_json", "Ungültiges JSON. Erwartet: {\"text\": \"…\"}"))?
            .text
    } else {
        String::from_utf8(body.to_vec())
            .map_err(|_| ApiError::bad_request("invalid_utf8", "Text ist kein gültiges UTF-8."))?
    };
    let text = text.replace('\0', "");
    if text.trim().is_empty() {
        return Err(ApiError::bad_request("empty", "Kein Text empfangen."));
    }
    Ok(text)
}

pub async fn text(
    State(state): Shared,
    Extension(dev): Extension<AuthDevice>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Result<Response, ApiError> {
    let body = body.map_err(|e| rejection_error(e.status()))?;
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok());
    let text = decode_text(content_type, &body)?;

    let item = if let Some(url) = links::as_single_link(text.trim()) {
        let link = url.as_str().to_string();
        if !actions::write_clipboard(&state.app, link.clone()).await {
            return Err(clipboard_error());
        }
        let open_links = state.settings().open_links;
        if open_links && !links::is_local_target(&url, &state.own_ips()) {
            actions::open_link(&state.app, &url);
        }
        let domain = url.host_str().unwrap_or_default().to_string();
        actions::notify(&state.app, &format!("Link empfangen\n{domain}"));
        StoredItem::link(link, &dev.name)
    } else {
        let preview = actions::preview(&text);
        if !actions::write_clipboard(&state.app, text.clone()).await {
            return Err(clipboard_error());
        }
        actions::notify(&state.app, &format!("Text in Zwischenablage\n{preview}"));
        StoredItem::text(text, &dev.name)
    };
    let public = item.item.clone();
    state.push_history(vec![item]);
    Ok(json(StatusCode::OK, &json!({ "ok": true, "item": public })))
}

fn clipboard_error() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "clipboard",
        "Zwischenablage am PC ist gerade blockiert. Versuch es gleich noch mal.",
    )
}

// -------------------------------------------------------------------- upload

fn save_error(e: &SaveError) -> ApiError {
    let (status, code) = match e {
        SaveError::TooLarge => (StatusCode::PAYLOAD_TOO_LARGE, "too_large"),
        SaveError::DiskFull => (StatusCode::INSUFFICIENT_STORAGE, "disk_full"),
        SaveError::TargetFolder => (StatusCode::INTERNAL_SERVER_ERROR, "target_folder"),
        SaveError::Aborted => (StatusCode::BAD_REQUEST, "aborted"),
        SaveError::Io(_) => (StatusCode::INTERNAL_SERVER_ERROR, "io"),
    };
    ApiError::new(status, code, e.to_string())
}

fn is_image_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [
        ".jpg", ".jpeg", ".png", ".heic", ".heif", ".gif", ".webp", ".tif", ".tiff", ".bmp", ".dng",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

/// Added to the notification if a file could not get the Mark-of-the-Web
/// (e.g. Downloads on FAT32/exFAT), so Windows will not warn before opening it.
const MOTW_WARNING: &str = "
Achtung: ohne Internet-Markierung gespeichert. Nicht unbedacht öffnen.";

/// Notification text for one upload request.
pub fn upload_notification(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] if is_image_name(one) => format!("Foto empfangen\n{one}"),
        [one] => format!("Datei empfangen\n{one}"),
        many => {
            let all_images = many.iter().all(|n| is_image_name(n));
            let what = if all_images { "Fotos" } else { "Dateien" };
            let mut list = many.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
            if many.len() > 3 {
                list.push_str(", …");
            }
            format!("{} {what} empfangen\n{list}", many.len())
        }
    }
}

pub async fn upload(
    State(state): Shared,
    Extension(dev): Extension<AuthDevice>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Response {
    let mut multipart = match multipart {
        Ok(m) => m,
        Err(_) => {
            return ApiError::bad_request("bad_request", "Erwartet: multipart/form-data mit Feld \"file\".")
                .into_response();
        }
    };
    let dir = match tauri::async_runtime::spawn_blocking(files::target_dir).await {
        Ok(Ok(d)) => d,
        Ok(Err(e)) => return save_error(&e).into_response(),
        Err(_) => return ApiError::internal("Interner Fehler.").into_response(),
    };

    let mut saved: Vec<StoredItem> = Vec::new();
    let mut without_motw = false;
    let mut failure: Option<ApiError> = None;
    let mut count = 0usize;
    loop {
        let mut field = match multipart.next_field().await {
            Ok(Some(f)) => f,
            Ok(None) => break,
            Err(e) => {
                failure = Some(if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
                    ApiError::too_large()
                } else {
                    ApiError::bad_request("aborted", "Übertragung abgebrochen.")
                });
                break;
            }
        };
        if field.name() != Some("file") {
            continue;
        }
        count += 1;
        if count > MAX_FILES_PER_REQUEST {
            failure = Some(ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_many_files",
                "Höchstens 50 Dateien pro Anfrage.",
            ));
            break;
        }
        let raw_name = field.file_name().unwrap_or("").to_string();
        match files::save_field(&dir, &raw_name, &mut field, MAX_FILE_BYTES).await {
            Ok(f) => {
                tracing::debug!("upload: stored {} bytes", f.size);
                without_motw |= !f.motw;
                saved.push(StoredItem::file(f.file_name, f.size, f.path, &dev.name));
            }
            Err(e) => {
                tracing::warn!("upload: file not stored ({e})");
                failure = Some(save_error(&e));
                break;
            }
        }
    }

    let public: Vec<HistoryItem> = saved.iter().map(|s| s.item.clone()).collect();
    if !saved.is_empty() {
        let names: Vec<String> = public.iter().filter_map(|i| i.file_name.clone()).collect();
        let mut message = upload_notification(&names);
        if without_motw {
            message.push_str(MOTW_WARNING);
        }
        actions::notify(&state.app, &message);
        tracing::info!("upload: {} file(s) received", saved.len());
        state.push_history(saved);
    }

    match failure {
        Some(err) => {
            let mut body = err.body();
            body["items"] = json!(public);
            json(err.status, &body)
        }
        None if public.is_empty() => {
            ApiError::bad_request("no_file", "Keine Datei empfangen (Feld \"file\" fehlt).").into_response()
        }
        None => json(StatusCode::OK, &json!({ "ok": true, "items": public })),
    }
}

// ------------------------------------------------------------------- history

pub async fn history(State(state): Shared) -> Response {
    json(StatusCode::OK, &json!({ "items": state.history() }))
}

pub async fn clear_history(State(state): Shared) -> Response {
    state.clear_history();
    json(StatusCode::OK, &json!({ "ok": true }))
}

// ------------------------------------------------------------ shortcut token

fn may_create_shortcut_token(dev: &AuthDevice) -> bool {
    dev.via_cookie && dev.kind == DeviceKind::Web
}

#[derive(Deserialize, Default)]
struct ShortcutBody {
    name: Option<String>,
}

pub async fn shortcut_token(
    State(state): Shared,
    Extension(dev): Extension<AuthDevice>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    // Only the paired Safari/PWA device may create Shortcut tokens. A Shortcut token
    // sent as cookie must not mint new tokens.
    if !may_create_shortcut_token(&dev) {
        return ApiError::forbidden().into_response();
    }
    let body = match body {
        Ok(b) => b,
        Err(e) => return rejection_error(e.status()).into_response(),
    };
    let parsed: ShortcutBody = if body.iter().all(u8::is_ascii_whitespace) {
        ShortcutBody::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(p) => p,
            Err(_) => return ApiError::bad_request("bad_json", "Ungültige Anfrage.").into_response(),
        }
    };
    let name = devices::clean_name(parsed.name.as_deref(), "Kurzbefehl");
    let (device, token) = match state.add_device(name, DeviceKind::Shortcut) {
        Ok(v) => v,
        Err(e) => return add_device_error(e).into_response(),
    };
    tracing::info!("shortcut token created for device {}", device.id);
    // The IP the iPhone actually used is the best URL for the Shortcut.
    let url = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .and_then(|h| h.split(':').next())
        .and_then(|h| h.parse::<Ipv4Addr>().ok())
        .filter(|ip| !ip.is_loopback())
        .map(|ip| format!("http://{ip}:{PORT}"))
        .unwrap_or_else(|| state.base_url());
    json(StatusCode::OK, &json!({ "token": token.as_str(), "url": url }))
}

// ------------------------------------------------------------------ outbox (PC → iPhone)

/// `GET /api/outbox`: what the PC has put out for the iPhone, newest first.
pub async fn outbox(State(state): Shared) -> Response {
    json(StatusCode::OK, &json!({ "items": state.outbox_items() }))
}

/// `DELETE /api/outbox/{id}`: the iPhone is done with an entry.
pub async fn outbox_remove(State(state): Shared, Path(id): Path<String>) -> Response {
    if state.outbox_remove(&id) {
        json(StatusCode::OK, &json!({ "ok": true }))
    } else {
        ApiError::not_found().into_response()
    }
}

/// `GET /api/outbox/{id}/file`: streams a file the user put into the outbox.
/// Addressed only by the random ID; always `attachment`, sandbox CSP, no caching.
pub async fn outbox_file(State(state): Shared, Path(id): Path<String>) -> Result<Response, ApiError> {
    let file = state.outbox_file(&id).ok_or_else(ApiError::not_found)?;
    let handle = tokio::fs::File::open(&file.path).await.map_err(|e| {
        tracing::warn!("outbox: file not readable: {}", e.kind());
        ApiError::new(StatusCode::GONE, "gone", "Die Datei ist auf dem PC nicht mehr da.")
    })?;
    let meta = handle.metadata().await.map_err(|_| ApiError::internal("Datei nicht lesbar."))?;
    if !meta.is_file() {
        return Err(ApiError::new(StatusCode::GONE, "gone", "Die Datei ist auf dem PC nicht mehr da."));
    }
    state.outbox_mark_fetched(&id);

    let body = Body::from_stream(tokio_util::io::ReaderStream::with_capacity(handle, 64 * 1024));
    let mut res = Response::new(body);
    let h = res.headers_mut();
    let disposition = HeaderValue::from_str(&outbox::content_disposition(&file.name))
        .unwrap_or_else(|_| HeaderValue::from_static("attachment; filename=\"download\""));
    h.insert(header::CONTENT_DISPOSITION, disposition);
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(outbox::content_type(&file.name)));
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(meta.len()));
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'; sandbox"));
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_decoding() {
        assert_eq!(
            decode_text(Some("application/json; charset=utf-8"), br#"{"text":"hi\u0000x"}"#)
                .expect("ok"),
            "hix"
        );
        assert_eq!(decode_text(Some("text/plain"), "Grüße".as_bytes()).expect("ok"), "Grüße");
        assert_eq!(decode_text(None, b"raw").expect("ok"), "raw");
        assert_eq!(decode_text(None, b"  \n").err().map(|e| e.code), Some("empty"));
        assert_eq!(decode_text(None, &[0xff, 0xfe]).err().map(|e| e.code), Some("invalid_utf8"));
        assert_eq!(
            decode_text(Some("application/json"), b"{\"nope\":1}").err().map(|e| e.code),
            Some("bad_json")
        );
    }

    #[test]
    fn shortcut_token_only_for_web_device_via_cookie() {
        let dev = |kind, via_cookie| AuthDevice {
            id: "d".into(),
            name: "n".into(),
            kind,
            via_cookie,
        };
        assert!(may_create_shortcut_token(&dev(DeviceKind::Web, true)));
        assert!(!may_create_shortcut_token(&dev(DeviceKind::Web, false)));
        assert!(!may_create_shortcut_token(&dev(DeviceKind::Shortcut, true)));
        assert!(!may_create_shortcut_token(&dev(DeviceKind::Shortcut, false)));
    }

    #[test]
    fn notification_texts() {
        assert_eq!(upload_notification(&["IMG_1.HEIC".into()]), "Foto empfangen\nIMG_1.HEIC");
        assert_eq!(upload_notification(&["a.pdf".into()]), "Datei empfangen\na.pdf");
        assert_eq!(
            upload_notification(&["a.pdf".into(), "b.jpg".into(), "c.txt".into()]),
            "3 Dateien empfangen\na.pdf, b.jpg, c.txt"
        );
        assert_eq!(
            upload_notification(&["a.jpg".into(), "b.jpg".into()]),
            "2 Fotos empfangen\na.jpg, b.jpg"
        );
    }
}

