//! Local HTTP server for the iPhone PWA (plain HTTP on the LAN).
//!
//! Placeholder: `GET /api/ping` and the embedded `pwa/` folder at `/`.

use std::net::SocketAddr;

use axum::{
    Json, Router,
    http::{StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::get,
};
use rust_embed::RustEmbed;
use serde_json::{Value, json};

/// Fixed port the PWA talks to.
pub const PORT: u16 = 47474;

/// The iPhone web app, embedded into the binary at compile time.
#[derive(RustEmbed)]
#[folder = "../pwa/"]
struct PwaAssets;

/// Builds the axum router.
pub fn router() -> Router {
    Router::new()
        .route("/api/ping", get(ping))
        .fallback(get(static_handler))
}

/// Binds `0.0.0.0:PORT` and serves until the process exits.
/// A bind failure (e.g. port already taken) is logged, never fatal.
pub async fn run() {
    let addr = SocketAddr::from(([0, 0, 0, 0], PORT));
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(e) => {
            tracing::error!("server: could not bind {addr}: {e} (port taken?) - server disabled");
            return;
        }
    };
    match listener.local_addr() {
        Ok(bound) => tracing::info!("server: listening on http://{bound}"),
        Err(_) => tracing::info!("server: listening on http://{addr}"),
    }
    if let Err(e) = axum::serve(listener, router()).await {
        tracing::error!("server: stopped with error: {e}");
    }
}

async fn ping() -> Json<Value> {
    Json(json!({ "ok": true, "app": "isynq" }))
}

async fn static_handler(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };

    match PwaAssets::get(path) {
        Some(file) => {
            let mime = mime_guess::from_path(path).first_or_octet_stream();
            (
                [
                    (header::CONTENT_TYPE, mime.as_ref().to_string()),
                    (header::CACHE_CONTROL, "no-cache".to_string()),
                ],
                file.data.into_owned(),
            )
                .into_response()
        }
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}
