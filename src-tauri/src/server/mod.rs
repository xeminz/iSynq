//! Local HTTP server for the iPhone (plain HTTP on the LAN, port 47474).
//!
//! Bound to 0.0.0.0; connections from non-private source IPs are dropped at accept
//! time and rejected again in the middleware (defense in depth).

mod api;
mod assets;
mod guard;
mod response;

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::{
    Router,
    extract::DefaultBodyLimit,
    middleware,
    routing::{any, get, post},
    serve::{Listener, ListenerExt},
};
use tokio::net::{TcpListener, TcpStream};

use crate::netinfo;
use crate::state::AppState;

/// Fixed port the PWA and the Shortcut talk to.
pub const PORT: u16 = 47474;

/// Default body limit (text, JSON).
pub const BODY_LIMIT: usize = 1024 * 1024;
/// Body limit of `POST /api/upload` (4 GiB per request).
pub const UPLOAD_BODY_LIMIT: u64 = 4 * 1024 * 1024 * 1024;
/// Max. concurrently processed requests.
const MAX_CONCURRENT_REQUESTS: usize = 64;

/// TCP listener that silently drops connections from non-private source addresses.
struct LanListener(TcpListener);

impl Listener for LanListener {
    type Io = TcpStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            match self.0.accept().await {
                Ok((stream, addr)) => {
                    if netinfo::is_allowed_source(addr.ip()) {
                        return (stream, addr);
                    }
                    tracing::warn!("server: dropped connection from non-local {}", addr.ip());
                    drop(stream);
                }
                Err(e) => {
                    // e.g. too many open files: back off instead of spinning
                    tracing::debug!("server: accept error: {e}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.0.local_addr()
    }
}

/// Builds the axum router with all middlewares.
pub fn router(state: Arc<AppState>) -> Router {
    let upload_limit = usize::try_from(UPLOAD_BODY_LIMIT).unwrap_or(usize::MAX);

    let protected = Router::new()
        .route("/api/session", get(api::session))
        .route("/api/text", post(api::text))
        .route(
            "/api/upload",
            post(api::upload).layer(DefaultBodyLimit::max(upload_limit)),
        )
        .route("/api/history", get(api::history).delete(api::clear_history))
        .route("/api/shortcut-token", post(api::shortcut_token))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            guard::require_auth,
        ));

    let public = Router::new()
        .route("/api/health", get(api::health))
        .route("/api/pair", post(api::pair))
        .route("/api", any(api::not_found))
        .route("/api/{*rest}", any(api::not_found));

    Router::new()
        .merge(public)
        .merge(protected)
        .fallback(assets::static_handler)
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            guard::request_guard,
        ))
        .layer(middleware::from_fn(guard::security_headers))
        .layer(tower::limit::ConcurrencyLimitLayer::new(MAX_CONCURRENT_REQUESTS))
        .with_state(state)
}

/// Binds `0.0.0.0:47474` and serves until the process exits.
/// A bind failure (e.g. port taken) is reported to the UI via the server status.
pub async fn run(state: Arc<AppState>) {
    let addr = SocketAddr::from(([0, 0, 0, 0], PORT));
    let listener = match TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(e) => {
            tracing::error!("server: could not bind port {PORT}: {e}");
            let msg = if e.kind() == io::ErrorKind::AddrInUse {
                format!("Port {PORT} ist schon belegt. Läuft iSynq schon?")
            } else {
                format!("Server konnte nicht starten (Port {PORT}).")
            };
            state.set_server_status(false, Some(msg));
            return;
        }
    };
    tracing::info!("server: listening on port {PORT}");
    state.set_server_status(true, None);

    let listener = LanListener(listener).tap_io(|tcp| {
        let _ = tcp.set_nodelay(true);
    });
    let app = router(state.clone()).into_make_service_with_connect_info::<SocketAddr>();
    if let Err(e) = axum::serve(listener, app).await {
        tracing::error!("server: stopped: {e}");
        state.set_server_status(false, Some("Server wurde beendet.".to_string()));
    }
}
