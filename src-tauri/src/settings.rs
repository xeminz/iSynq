//! User settings (settings.json).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Open received links in the default browser. Off by default.
    pub open_links: bool,
    /// LAN IP chosen in the tray window (must be one of the current addresses).
    pub selected_ip: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_partial_json() {
        let s = Settings::default();
        assert!(!s.open_links);
        let p: Settings = serde_json::from_str("{}").expect("json");
        assert!(!p.open_links);
        assert!(p.selected_ip.is_none());
        let q: Settings = serde_json::from_str(r#"{"openLinks":true}"#).expect("json");
        assert!(q.open_links);
    }
}
