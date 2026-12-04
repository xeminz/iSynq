//! Paired devices (stored in devices.json, tokens only as SHA-256 hex).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Upper bound so a leaked pairing code can't flood devices.json.
pub const MAX_DEVICES: usize = 32;
const MAX_NAME_CHARS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceKind {
    Web,
    Shortcut,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub created_at: DateTime<Utc>,
    pub last_seen: DateTime<Utc>,
    pub token_hash: String,
}

/// Device as shown in the tray window (no hash).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceView {
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub created_at: DateTime<Utc>,
    pub last_seen: DateTime<Utc>,
}

impl Device {
    pub fn new(name: String, kind: DeviceKind, token_hash: String) -> Self {
        let now = Utc::now();
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            kind,
            created_at: now,
            last_seen: now,
            token_hash,
        }
    }

    pub fn view(&self) -> DeviceView {
        DeviceView {
            id: self.id.clone(),
            name: self.name.clone(),
            kind: self.kind,
            created_at: self.created_at,
            last_seen: self.last_seen,
        }
    }
}

/// Trims, drops control/bidi characters and limits the length. Falls back to `default`.
pub fn clean_name(raw: Option<&str>, default: &str) -> String {
    let cleaned: String = raw
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control() && !is_bidi_control(*c))
        .take(MAX_NAME_CHARS)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        default.to_string()
    } else {
        trimmed.to_string()
    }
}

fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name(None, "iPhone"), "iPhone");
        assert_eq!(clean_name(Some("   "), "iPhone"), "iPhone");
        assert_eq!(clean_name(Some(" Emins\u{0}iPhone\u{202E} "), "x"), "EminsiPhone");
        assert_eq!(clean_name(Some(&"a".repeat(200)), "x").chars().count(), 64);
    }

    #[test]
    fn view_has_no_hash() {
        let d = Device::new("iPhone".into(), DeviceKind::Web, "ab".repeat(32));
        let json = serde_json::to_string(&d.view()).expect("json");
        assert!(!json.contains("tokenHash"));
        assert!(json.contains("\"kind\":\"web\""));
        assert!(json.contains("\"lastSeen\""));
    }
}
