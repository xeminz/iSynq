//! Link detection and validation (docs/sicherheit-mvp.md section 6).
//!
//! OWNER: files agent. Public API fixed by docs/spezifikation.md.
#![allow(dead_code, unused_variables)]

use url::Url;

/// If the whole (trimmed) text is exactly one http/https URL with a non-empty host and
/// at most 2048 chars, returns it. Everything else (other schemes, text around the URL,
/// several URLs, whitespace inside) returns None.
pub fn as_single_link(text: &str) -> Option<Url> {
    todo!("files agent")
}

/// True if the URL points to this machine or loopback (localhost, 127.0.0.0/8, [::1],
/// 0.0.0.0, or one of `own_ips`). Such links are never opened automatically.
pub fn is_local_target(url: &Url, own_ips: &[std::net::IpAddr]) -> bool {
    todo!("files agent")
}
