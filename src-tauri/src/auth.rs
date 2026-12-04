//! Device tokens, token hashes, cookie/Bearer parsing and the per-IP failure backoff.
//!
//! Tokens are never logged. Only SHA-256 hashes are stored (hex in devices.json).

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::time::{Duration, Instant};

use base64::Engine;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// Cookie name for the PWA login.
pub const COOKIE_NAME: &str = "isynq_t";

/// A secret device token. `Debug` never shows the value.
pub struct Token(String);

impl Token {
    /// 32 bytes from the OS CSPRNG, base64url without padding (43 chars).
    pub fn generate() -> Result<Self, getrandom::Error> {
        let mut buf = [0u8; 32];
        getrandom::fill(&mut buf)?;
        Ok(Token(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buf)))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Hex SHA-256, the only form that is stored.
    pub fn hash_hex(&self) -> String {
        to_hex(&sha256(self.0.as_bytes()))
    }

    /// `Set-Cookie` value for this token (no `Secure`: plain http on the LAN).
    pub fn set_cookie_value(&self) -> String {
        format!(
            "{COOKIE_NAME}={}; Path=/; HttpOnly; SameSite=Strict; Max-Age=315360000",
            self.0
        )
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(***)")
    }
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(data);
    let mut out = [0u8; 32];
    out.copy_from_slice(digest.as_slice());
    out
}

pub fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

pub fn from_hex32(s: &str) -> Option<[u8; 32]> {
    let bytes = s.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, chunk) in bytes.chunks(2).enumerate() {
        let hi = (chunk[0] as char).to_digit(16)?;
        let lo = (chunk[1] as char).to_digit(16)?;
        out[i] = (hi * 16 + lo) as u8;
    }
    Some(out)
}

/// Returns the index of the stored hash that matches `presented`, comparing the
/// SHA-256 of the presented token against every stored hash in constant time.
/// All hashes are always compared (no early exit).
pub fn find_matching_hash<'a, I>(presented: &str, stored_hex: I) -> Option<usize>
where
    I: IntoIterator<Item = &'a str>,
{
    let presented_hash = sha256(presented.as_bytes());
    let mut found: Option<usize> = None;
    for (i, hex) in stored_hex.into_iter().enumerate() {
        // A malformed stored hash compares against zeros and therefore never matches.
        let parsed = from_hex32(hex);
        let valid = parsed.is_some();
        let stored = parsed.unwrap_or([0u8; 32]);
        let eq: bool = presented_hash.ct_eq(&stored).into();
        if eq && valid && found.is_none() {
            found = Some(i);
        }
    }
    found
}

/// Token from `Authorization: Bearer <t>`, if present and plausible.
pub fn bearer_token(authorization: Option<&str>) -> Option<String> {
    let v = authorization?.trim();
    let (scheme, rest) = v.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let t = rest.trim();
    plausible_token(t).then(|| t.to_string())
}

/// Token from the `isynq_t` cookie in one or more `Cookie` header values.
pub fn cookie_token<'a, I>(cookie_headers: I) -> Option<String>
where
    I: IntoIterator<Item = &'a str>,
{
    for header in cookie_headers {
        for part in header.split(';') {
            if let Some((name, value)) = part.trim().split_once('=')
                && name.trim() == COOKIE_NAME
            {
                let t = value.trim().trim_matches('"');
                if plausible_token(t) {
                    return Some(t.to_string());
                }
            }
        }
    }
    None
}

/// Cheap shape check so arbitrary garbage is never hashed in bulk.
fn plausible_token(t: &str) -> bool {
    !t.is_empty()
        && t.len() <= 128
        && t
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

// ---------------------------------------------------------------------------
// Failure backoff (RAM only)
// ---------------------------------------------------------------------------

pub const FAIL_WINDOW: Duration = Duration::from_secs(60);
pub const FAIL_LIMIT: usize = 5;
pub const FIRST_LOCK: Duration = Duration::from_secs(60);
pub const MAX_LOCK: Duration = Duration::from_secs(15 * 60);
/// After this long without failures and without a lock, an IP's history is forgotten.
const FORGET_AFTER: Duration = Duration::from_secs(30 * 60);
const PRUNE_ABOVE: usize = 256;

#[derive(Debug, Default)]
struct Entry {
    failures: VecDeque<Instant>,
    locked_until: Option<Instant>,
    lock_count: u32,
    last_event: Option<Instant>,
}

/// Per-IP failed-login counter: 5 failures within 60 s lock the IP for 60 s;
/// every further lock doubles, up to 15 min.
#[derive(Debug, Default)]
pub struct Backoff {
    entries: HashMap<IpAddr, Entry>,
}

impl Backoff {
    pub fn new() -> Self {
        Self::default()
    }

    /// Remaining lock time, if the IP is locked right now.
    pub fn locked(&self, ip: IpAddr, now: Instant) -> Option<Duration> {
        let until = self.entries.get(&ip)?.locked_until?;
        (until > now).then(|| until - now)
    }

    /// Records a failure. Returns the lock duration if this failure triggered a lock.
    pub fn record_failure(&mut self, ip: IpAddr, now: Instant) -> Option<Duration> {
        if self.entries.len() > PRUNE_ABOVE {
            self.prune(now);
        }
        let e = self.entries.entry(ip).or_default();
        e.last_event = Some(now);
        while let Some(&first) = e.failures.front() {
            if now.duration_since(first) >= FAIL_WINDOW {
                e.failures.pop_front();
            } else {
                break;
            }
        }
        e.failures.push_back(now);
        if e.failures.len() >= FAIL_LIMIT {
            let factor = 1u32.checked_shl(e.lock_count).unwrap_or(u32::MAX);
            let lock = FIRST_LOCK
                .checked_mul(factor)
                .unwrap_or(MAX_LOCK)
                .min(MAX_LOCK);
            e.locked_until = Some(now + lock);
            e.lock_count = e.lock_count.saturating_add(1);
            e.failures.clear();
            return Some(lock);
        }
        None
    }

    /// A successful login from this IP forgets its failures.
    pub fn record_success(&mut self, ip: IpAddr) {
        self.entries.remove(&ip);
    }

    fn prune(&mut self, now: Instant) {
        self.entries.retain(|_, e| {
            let locked = e.locked_until.is_some_and(|u| u > now);
            let recent = e
                .last_event
                .is_some_and(|t| now.duration_since(t) < FORGET_AFTER);
            locked || recent
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn token_shape_and_debug() {
        let t = Token::generate().expect("os rng");
        assert_eq!(t.as_str().len(), 43);
        assert!(plausible_token(t.as_str()));
        assert_eq!(format!("{t:?}"), "Token(***)");
        assert_eq!(t.hash_hex().len(), 64);
    }

    #[test]
    fn hash_compare_finds_only_the_right_token() {
        let a = Token::generate().expect("os rng");
        let b = Token::generate().expect("os rng");
        let hashes = [a.hash_hex(), "zz".repeat(32), b.hash_hex()];
        let refs: Vec<&str> = hashes.iter().map(String::as_str).collect();
        assert_eq!(find_matching_hash(a.as_str(), refs.iter().copied()), Some(0));
        assert_eq!(find_matching_hash(b.as_str(), refs.iter().copied()), Some(2));
        assert_eq!(find_matching_hash("wrong", refs.iter().copied()), None);
        assert_eq!(find_matching_hash(a.as_str(), std::iter::empty()), None);
        // A malformed stored hash (all zeros after fallback) must never match.
        assert_eq!(find_matching_hash("x", ["not-hex"]), None);
    }

    #[test]
    fn hex_roundtrip() {
        let h = sha256(b"abc");
        assert_eq!(
            to_hex(&h),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(from_hex32(&to_hex(&h)), Some(h));
        assert_eq!(from_hex32("abc"), None);
    }

    #[test]
    fn bearer_and_cookie_parsing() {
        assert_eq!(bearer_token(Some("Bearer abc_DEF-1")), Some("abc_DEF-1".into()));
        assert_eq!(bearer_token(Some("bearer  abc ")), Some("abc".into()));
        assert_eq!(bearer_token(Some("Basic abc")), None);
        assert_eq!(bearer_token(Some("Bearer a b")), None);
        assert_eq!(bearer_token(None), None);
        assert_eq!(
            cookie_token(["foo=1; isynq_t=tok-en_1; bar=2"]),
            Some("tok-en_1".into())
        );
        assert_eq!(cookie_token(["isynq_tx=abc"]), None);
        assert_eq!(cookie_token(["a=b", "isynq_t=zz"]), Some("zz".into()));
        assert_eq!(cookie_token(["isynq_t=<script>"]), None);
    }

    #[test]
    fn cookie_attributes() {
        let t = Token::generate().expect("os rng");
        let c = t.set_cookie_value();
        assert!(c.starts_with("isynq_t="));
        assert!(c.contains("HttpOnly"));
        assert!(c.contains("SameSite=Strict"));
        assert!(c.contains("Path=/"));
        assert!(c.contains("Max-Age=315360000"));
        assert!(!c.contains("Secure"));
    }

    #[test]
    fn backoff_locks_after_five_and_doubles() {
        let ip = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50));
        let other = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 51));
        let mut b = Backoff::new();
        let t0 = Instant::now();
        for i in 0..4 {
            assert_eq!(b.record_failure(ip, t0 + Duration::from_secs(i)), None);
        }
        assert_eq!(b.locked(ip, t0 + Duration::from_secs(4)), None);
        assert_eq!(
            b.record_failure(ip, t0 + Duration::from_secs(4)),
            Some(Duration::from_secs(60))
        );
        assert!(b.locked(ip, t0 + Duration::from_secs(5)).is_some());
        assert_eq!(b.locked(other, t0 + Duration::from_secs(5)), None);
        assert_eq!(b.locked(ip, t0 + Duration::from_secs(64)), None);

        // Second lock: 120 s
        let t1 = t0 + Duration::from_secs(100);
        let mut last = None;
        for i in 0..5 {
            last = b.record_failure(ip, t1 + Duration::from_secs(i));
        }
        assert_eq!(last, Some(Duration::from_secs(120)));

        // Lock duration is capped at 15 min.
        let mut t = t1 + Duration::from_secs(1000);
        for _ in 0..10 {
            for _ in 0..5 {
                last = b.record_failure(ip, t);
            }
            t += Duration::from_secs(2000);
        }
        assert_eq!(last, Some(MAX_LOCK));
    }

    #[test]
    fn backoff_window_slides_and_success_resets() {
        let ip = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2));
        let mut b = Backoff::new();
        let t0 = Instant::now();
        // 4 failures, then a gap > 60 s: the old ones expire.
        for i in 0..4 {
            b.record_failure(ip, t0 + Duration::from_secs(i));
        }
        assert_eq!(b.record_failure(ip, t0 + Duration::from_secs(70)), None);
        // Success clears everything.
        for i in 0..3 {
            b.record_failure(ip, t0 + Duration::from_secs(71 + i));
        }
        b.record_success(ip);
        for i in 0..4 {
            assert_eq!(b.record_failure(ip, t0 + Duration::from_secs(80 + i)), None);
        }
    }
}
