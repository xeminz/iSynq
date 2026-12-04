//! Pairing code (8 chars, 10 min, reusable until expiry) and the QR code SVG.

use chrono::{DateTime, Duration, Utc};
use qrcode::{EcLevel, QrCode, render::svg};
use subtle::ConstantTimeEq;

/// 32 characters without 0/O, 1/I – so `byte & 31` is unbiased.
pub const ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
pub const CODE_LEN: usize = 8;
pub const VALIDITY_MINUTES: i64 = 10;

#[derive(Clone)]
pub struct PairingCode {
    code: String,
    /// `None` = never expires (debug-only dev hook).
    expires_at: Option<DateTime<Utc>>,
}

impl std::fmt::Debug for PairingCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PairingCode")
            .field("code", &"***")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

impl PairingCode {
    /// New random code, valid for 10 minutes from `now`.
    pub fn generate(now: DateTime<Utc>) -> Result<Self, getrandom::Error> {
        let mut buf = [0u8; CODE_LEN];
        getrandom::fill(&mut buf)?;
        let code = buf
            .iter()
            .map(|b| ALPHABET[(b & 31) as usize] as char)
            .collect();
        Ok(Self {
            code,
            expires_at: Some(now + Duration::minutes(VALIDITY_MINUTES)),
        })
    }

    /// Fixed code without expiry. Only used by the debug-build dev hook.
    pub fn fixed(code: &str) -> Option<Self> {
        is_valid_format(code).then(|| Self {
            code: code.to_string(),
            expires_at: None,
        })
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    pub fn expires_at(&self) -> Option<DateTime<Utc>> {
        self.expires_at
    }

    pub fn is_valid_at(&self, now: DateTime<Utc>) -> bool {
        self.expires_at.is_none_or(|e| now < e)
    }

    /// Constant-time check of a user-entered code (normalised first).
    pub fn matches(&self, input: &str, now: DateTime<Utc>) -> bool {
        if !self.is_valid_at(now) {
            return false;
        }
        let normalized = normalize_input(input);
        if normalized.len() != CODE_LEN {
            return false;
        }
        normalized.as_bytes().ct_eq(self.code.as_bytes()).into()
    }
}

/// Upper-case, drop spaces and dashes ("abcd-2345" → "ABCD2345").
pub fn normalize_input(input: &str) -> String {
    input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .take(64)
        .collect::<String>()
        .to_ascii_uppercase()
}

pub fn is_valid_format(code: &str) -> bool {
    code.len() == CODE_LEN && code.bytes().all(|b| ALPHABET.contains(&b))
}

/// QR code as an SVG string (black on white, with quiet zone).
pub fn qr_svg(data: &str) -> Option<String> {
    let code = QrCode::with_error_correction_level(data.as_bytes(), EcLevel::M).ok()?;
    Some(
        code.render::<svg::Color>()
            .min_dimensions(240, 240)
            .quiet_zone(true)
            .dark_color(svg::Color("#000000"))
            .light_color(svg::Color("#ffffff"))
            .build(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_code_has_right_format() {
        let now = Utc::now();
        for _ in 0..200 {
            let p = PairingCode::generate(now).expect("os rng");
            assert!(is_valid_format(p.code()), "bad code");
            assert_eq!(p.code().len(), 8);
            assert!(!p.code().contains(['0', 'O', '1', 'I']));
        }
    }

    #[test]
    fn code_expires_after_ten_minutes_and_is_reusable() {
        let now = Utc::now();
        let p = PairingCode::generate(now).expect("os rng");
        let code = p.code().to_string();
        assert!(p.matches(&code, now));
        assert!(p.matches(&code, now + Duration::minutes(5)), "reusable");
        assert!(p.matches(&code.to_lowercase(), now + Duration::minutes(9)));
        assert!(!p.matches(&code, now + Duration::minutes(10)));
        assert!(!p.matches(&code, now + Duration::minutes(11)));
        assert!(!p.is_valid_at(now + Duration::minutes(10)));
    }

    #[test]
    fn wrong_or_malformed_codes_fail() {
        let now = Utc::now();
        let p = PairingCode::fixed("ABCD2345").expect("valid");
        assert!(p.matches("ABCD2345", now));
        assert!(p.matches("abcd-2345", now));
        assert!(p.matches(" ABCD 2345 ", now));
        assert!(!p.matches("ABCD2346", now));
        assert!(!p.matches("ABCD234", now));
        assert!(!p.matches("ABCD23455", now));
        assert!(!p.matches("", now));
        // fixed codes never expire
        assert!(p.is_valid_at(now + Duration::days(3650)));
    }

    #[test]
    fn format_check() {
        assert!(is_valid_format("TEST2345"));
        assert!(!is_valid_format("TEST2340")); // 0 not in alphabet
        assert!(!is_valid_format("test2345"));
        assert!(!is_valid_format("TEST234"));
        assert!(PairingCode::fixed("TEST1234").is_none()); // 1 not in alphabet
    }

    #[test]
    fn qr_svg_is_svg() {
        let s = qr_svg("http://192.168.1.20:47474/#p=ABCD2345").expect("qr");
        assert!(s.contains("<svg"));
    }
}
