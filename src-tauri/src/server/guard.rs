//! Middlewares: security headers, source-IP / Host / Origin / Sec-Fetch-Site / OPTIONS
//! checks, and authentication with per-IP failure backoff.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::{
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};

use crate::auth;
use crate::netinfo::{self, HostAllowList};
use crate::state::AppState;

use super::response::{ApiError, too_many_requests};

/// CSP for everything the server sends (spec section 4).
pub const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
img-src 'self' data: blob:; connect-src 'self'; manifest-src 'self'; base-uri 'none'; \
form-action 'self'; frame-ancestors 'none'";

pub fn is_api_path(path: &str) -> bool {
    path == "/api" || path.starts_with("/api/")
}

/// Outermost layer: security headers on every response, `no-store` on `/api`.
pub async fn security_headers(req: Request, next: Next) -> Response {
    let api = is_api_path(req.uri().path());
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    // A handler may set a stricter CSP (downloads: sandbox); keep it.
    if !h.contains_key(header::CONTENT_SECURITY_POLICY) {
        h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    }
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    if api {
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    res
}

#[derive(Debug, PartialEq, Eq)]
pub enum Reject {
    /// 421 – Host not in the allow-list (DNS rebinding).
    Misdirected,
    /// 403 – OPTIONS, foreign Origin, cross-site fetch.
    Forbidden,
}

/// Pure request check (everything except the source IP).
pub fn check_request(
    list: &HostAllowList,
    method: &Method,
    path: &str,
    headers: &HeaderMap,
) -> Result<(), Reject> {
    if method == Method::OPTIONS {
        return Err(Reject::Forbidden);
    }
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok());
    match host {
        Some(h) if list.allows_host_header(h) => {}
        _ => return Err(Reject::Misdirected),
    }
    if let Some(origin) = headers.get(header::ORIGIN) {
        match origin.to_str() {
            Ok(o) if list.allows_origin(o) => {}
            _ => return Err(Reject::Forbidden),
        }
    }
    if is_api_path(path)
        && let Some(site) = headers.get("sec-fetch-site")
        && site.as_bytes().eq_ignore_ascii_case(b"cross-site")
    {
        return Err(Reject::Forbidden);
    }
    Ok(())
}

/// Source-IP filter + Host/Origin/OPTIONS/Sec-Fetch-Site checks for every request.
/// IP part of a Host header value: `192.168.1.5:47474` -> `192.168.1.5`,
/// `[fe80::1]:47474` -> `fe80::1`. Names are returned unchanged (and then
/// ignored by `note_lan_contact`, which only accepts IP addresses).
fn host_ip_of(host: &str) -> &str {
    if let Some(rest) = host.strip_prefix('[') {
        return rest.split(']').next().unwrap_or(rest);
    }
    host.rsplit_once(':').map_or(host, |(h, _)| h)
}

pub async fn request_guard(
    State(state): State<Arc<AppState>>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    if !netinfo::is_allowed_source(remote.ip()) {
        return ApiError::forbidden().into_response();
    }
    let path = req.uri().path().to_string();
    let mut result = check_request(&state.allow_list(false), req.method(), &path, req.headers());
    if result == Err(Reject::Misdirected) {
        // The IP may have just changed: re-read the interfaces once.
        result = check_request(&state.allow_list(true), req.method(), &path, req.headers());
    }
    match result {
        Ok(()) => {
            if let Some(host) = req.headers().get(header::HOST).and_then(|v| v.to_str().ok()) {
                state.note_lan_contact(remote.ip(), host_ip_of(host));
            }
            next.run(req).await
        }
        Err(Reject::Misdirected) => ApiError::new(
            StatusCode::MISDIRECTED_REQUEST,
            "bad_host",
            "Unbekannte Adresse.",
        )
        .into_response(),
        Err(Reject::Forbidden) => ApiError::forbidden().into_response(),
    }
}

/// Auth for protected `/api/*` routes: cookie `isynq_t` or `Authorization: Bearer`.
/// Locked IPs get 429 without any token check. Wrong tokens count as failures;
/// a missing token does not (nothing was guessed).
pub async fn require_auth(
    State(state): State<Arc<AppState>>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    mut req: Request,
    next: Next,
) -> Response {
    let ip = remote.ip();
    if let Some(wait) = state.locked_for(ip) {
        return too_many_requests(wait.as_secs());
    }
    let headers = req.headers();
    let bearer = auth::bearer_token(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
    );
    let (token, via_cookie) = match bearer {
        Some(t) => (Some(t), false),
        None => (
            auth::cookie_token(
                headers
                    .get_all(header::COOKIE)
                    .iter()
                    .filter_map(|v| v.to_str().ok()),
            ),
            true,
        ),
    };
    let presented_any = token.is_some()
        || headers.contains_key(header::AUTHORIZATION)
        || headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .any(|c| c.contains(auth::COOKIE_NAME));

    let Some(token) = token else {
        if presented_any {
            state.record_failure(ip);
        }
        return ApiError::unauthorized().into_response();
    };
    match state.authenticate(&token, via_cookie) {
        Some(device) => {
            state.record_success(ip);
            req.extensions_mut().insert(device);
            next.run(req).await
        }
        None => {
            state.record_failure(ip);
            ApiError::unauthorized().into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_ip_strips_port_and_brackets() {
        assert_eq!(host_ip_of("192.168.1.5:47474"), "192.168.1.5");
        assert_eq!(host_ip_of("192.168.1.5"), "192.168.1.5");
        assert_eq!(host_ip_of("[fe80::1]:47474"), "fe80::1");
        assert_eq!(host_ip_of("laptop:47474"), "laptop");
    }
    use std::net::Ipv4Addr;

    fn list() -> HostAllowList {
        HostAllowList::new(&[Ipv4Addr::new(192, 168, 178, 20)], "LAPTOP")
    }

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(*k, HeaderValue::from_static(v));
        }
        h
    }

    #[test]
    fn host_is_required_and_checked() {
        let l = list();
        assert_eq!(
            check_request(&l, &Method::GET, "/", &headers(&[])),
            Err(Reject::Misdirected)
        );
        assert_eq!(
            check_request(&l, &Method::GET, "/", &headers(&[("host", "evil.example:47474")])),
            Err(Reject::Misdirected)
        );
        assert_eq!(
            check_request(&l, &Method::GET, "/", &headers(&[("host", "192.168.178.20:47474")])),
            Ok(())
        );
    }

    #[test]
    fn origin_options_and_fetch_site() {
        let l = list();
        let ok_host = ("host", "192.168.178.20:47474");
        assert_eq!(
            check_request(&l, &Method::OPTIONS, "/api/text", &headers(&[ok_host])),
            Err(Reject::Forbidden)
        );
        assert_eq!(
            check_request(
                &l,
                &Method::POST,
                "/api/text",
                &headers(&[ok_host, ("origin", "http://evil.example")])
            ),
            Err(Reject::Forbidden)
        );
        assert_eq!(
            check_request(&l, &Method::POST, "/api/text", &headers(&[ok_host, ("origin", "null")])),
            Err(Reject::Forbidden)
        );
        assert_eq!(
            check_request(
                &l,
                &Method::POST,
                "/api/text",
                &headers(&[ok_host, ("origin", "http://192.168.178.20:47474")])
            ),
            Ok(())
        );
        assert_eq!(
            check_request(
                &l,
                &Method::POST,
                "/api/text",
                &headers(&[ok_host, ("sec-fetch-site", "cross-site")])
            ),
            Err(Reject::Forbidden)
        );
        assert_eq!(
            check_request(
                &l,
                &Method::POST,
                "/api/text",
                &headers(&[ok_host, ("sec-fetch-site", "same-origin")])
            ),
            Ok(())
        );
        // No Origin at all (iOS Shortcut) is fine.
        assert_eq!(check_request(&l, &Method::POST, "/api/text", &headers(&[ok_host])), Ok(()));
    }

    #[test]
    fn api_path_detection() {
        assert!(is_api_path("/api"));
        assert!(is_api_path("/api/health"));
        assert!(!is_api_path("/apix"));
        assert!(!is_api_path("/index.html"));
    }
}
