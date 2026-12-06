//! Local HTTP server for the iPhone (plain HTTP on the LAN, port 47474).
//!
//! Bound to 0.0.0.0; connections from non-private source IPs are dropped at accept
//! time and rejected again in the middleware (defense in depth).
//!
//! Own accept loop (instead of `axum::serve`) so that hyper gets a timer: header read
//! timeout 10 s, plus limits on open connections (total and per IP).

mod api;
mod assets;
mod guard;
mod response;

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::{
    Router,
    extract::{ConnectInfo, DefaultBodyLimit, Request},
    middleware,
    routing::{any, delete, get, post},
};
use hyper::body::Incoming;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tower::ServiceExt;

use crate::netinfo;
use crate::state::{AppState, lock};

/// Fixed port the PWA and the Shortcut talk to.
pub const PORT: u16 = 47474;

/// Default body limit (text, JSON).
pub const BODY_LIMIT: usize = 1024 * 1024;
/// Body limit of `POST /api/upload` (4 GiB per request).
pub const UPLOAD_BODY_LIMIT: u64 = 4 * 1024 * 1024 * 1024;
/// Max. concurrently processed requests (one semaphore for the whole router).
const MAX_CONCURRENT_REQUESTS: usize = 64;
/// Max. open TCP connections in total (sicherheit-mvp §4).
const MAX_CONNECTIONS: usize = 128;
/// Max. open TCP connections per source IP, so one LAN device cannot lock out the iPhone.
const MAX_CONNECTIONS_PER_IP: usize = 16;
/// Request line and all headers must arrive within this time (anti-Slowloris).
/// Also ends idle keep-alive connections.
const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(10);
/// A request body that sends nothing for this long is aborted (upload idle timeout).
const BODY_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// Open connections per source IP. A slot is released when its [`IpSlot`] drops.
#[derive(Default)]
struct PerIpConnections(Mutex<HashMap<IpAddr, usize>>);

struct IpSlot {
    map: Arc<PerIpConnections>,
    ip: IpAddr,
}

impl PerIpConnections {
    fn try_acquire(self: &Arc<Self>, ip: IpAddr) -> Option<IpSlot> {
        let mut map = lock(&self.0);
        let n = map.entry(ip).or_insert(0);
        if *n >= MAX_CONNECTIONS_PER_IP {
            return None;
        }
        *n += 1;
        Some(IpSlot {
            map: self.clone(),
            ip,
        })
    }
}

impl Drop for IpSlot {
    fn drop(&mut self) {
        let mut map = lock(&self.map.0);
        if let Some(n) = map.get_mut(&self.ip) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                map.remove(&self.ip);
            }
        }
    }
}

/// Waits for the next connection from a private source address that fits into the
/// connection limits. Everything else is closed right away.
async fn accept_lan(
    listener: &TcpListener,
    total: &Arc<Semaphore>,
    per_ip: &Arc<PerIpConnections>,
) -> (TcpStream, SocketAddr, OwnedSemaphorePermit, IpSlot) {
    loop {
        match listener.accept().await {
            Ok((stream, addr)) => {
                if !netinfo::is_allowed_source(addr.ip()) {
                    tracing::warn!("server: dropped connection from non-local {}", addr.ip());
                    drop(stream);
                    continue;
                }
                let Ok(permit) = total.clone().try_acquire_owned() else {
                    tracing::debug!("server: connection limit reached, dropped {}", addr.ip());
                    drop(stream);
                    continue;
                };
                let Some(slot) = per_ip.try_acquire(addr.ip()) else {
                    tracing::debug!("server: per-IP connection limit reached for {}", addr.ip());
                    drop(stream);
                    continue;
                };
                return (stream, addr, permit, slot);
            }
            Err(e) => {
                // e.g. too many open files: back off instead of spinning
                tracing::debug!("server: accept error: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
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
        .route("/api/outbox", get(api::outbox))
        .route("/api/outbox/{id}", delete(api::outbox_remove))
        .route("/api/outbox/{id}/file", get(api::outbox_file))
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
        // One shared semaphore for all routes. (ConcurrencyLimitLayer would create
        // a separate one per route, because Router::layer applies it per endpoint.)
        .layer(tower::limit::GlobalConcurrencyLimitLayer::new(
            MAX_CONCURRENT_REQUESTS,
        ))
        // Idle timeout per body frame: stalled bodies cannot hold a permit forever.
        .layer(tower_http::timeout::RequestBodyTimeoutLayer::new(
            BODY_IDLE_TIMEOUT,
        ))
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

    let app = router(state);
    let total = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let per_ip = Arc::new(PerIpConnections::default());
    let mut http = hyper::server::conn::http1::Builder::new();
    http.timer(TokioTimer::new())
        .header_read_timeout(HEADER_READ_TIMEOUT);

    loop {
        let (stream, remote, permit, slot) = accept_lan(&listener, &total, &per_ip).await;
        let _ = stream.set_nodelay(true);
        let service = app
            .clone()
            .map_request(move |mut req: Request<Incoming>| {
                req.extensions_mut().insert(ConnectInfo(remote));
                req
            });
        let conn = http.serve_connection(TokioIo::new(stream), TowerToHyperService::new(service));
        tokio::spawn(async move {
            if let Err(e) = conn.await {
                tracing::debug!("server: connection closed: {e}");
            }
            // Free the connection slots only once the connection is gone.
            drop(permit);
            drop(slot);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_ip_connection_limit() {
        let map = Arc::new(PerIpConnections::default());
        let ip: IpAddr = "192.168.1.20".parse().expect("ip");
        let other: IpAddr = "192.168.1.21".parse().expect("ip");
        let mut slots: Vec<IpSlot> = (0..MAX_CONNECTIONS_PER_IP)
            .map(|_| map.try_acquire(ip).expect("slot"))
            .collect();
        assert!(map.try_acquire(ip).is_none());
        assert!(map.try_acquire(other).is_some());
        slots.pop();
        assert!(map.try_acquire(ip).is_some());
        drop(slots);
        assert!(!lock(&map.0).contains_key(&ip));
    }
}
