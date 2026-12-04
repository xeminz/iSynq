//! History ring buffer (50 entries, newest first).

use std::collections::VecDeque;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub const HISTORY_CAP: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    Text,
    Link,
    File,
}

/// What the PWA and the tray window see. Never contains a file path.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryItem {
    pub id: String,
    pub kind: ItemKind,
    pub direction: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub file_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub size: Option<u64>,
    pub created_at: DateTime<Utc>,
    pub device_name: String,
}

/// What is stored in history.json: the public item plus the local file path.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredItem {
    #[serde(flatten)]
    pub item: HistoryItem,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub path: Option<PathBuf>,
}

impl StoredItem {
    fn base(kind: ItemKind, device_name: &str) -> HistoryItem {
        HistoryItem {
            id: uuid::Uuid::new_v4().to_string(),
            kind,
            direction: "in".to_string(),
            text: None,
            url: None,
            file_name: None,
            size: None,
            created_at: Utc::now(),
            device_name: device_name.to_string(),
        }
    }

    pub fn text(text: String, device_name: &str) -> Self {
        let mut item = Self::base(ItemKind::Text, device_name);
        item.text = Some(text);
        Self { item, path: None }
    }

    pub fn link(url: String, device_name: &str) -> Self {
        let mut item = Self::base(ItemKind::Link, device_name);
        item.url = Some(url);
        Self { item, path: None }
    }

    pub fn file(file_name: String, size: u64, path: PathBuf, device_name: &str) -> Self {
        let mut item = Self::base(ItemKind::File, device_name);
        item.file_name = Some(file_name);
        item.size = Some(size);
        Self {
            item,
            path: Some(path),
        }
    }
}

/// Newest first, capped at [`HISTORY_CAP`].
#[derive(Debug, Default)]
pub struct History {
    items: VecDeque<StoredItem>,
}

impl History {
    pub fn from_vec(mut items: Vec<StoredItem>) -> Self {
        items.truncate(HISTORY_CAP);
        Self {
            items: items.into(),
        }
    }

    pub fn push(&mut self, item: StoredItem) {
        self.items.push_front(item);
        self.items.truncate(HISTORY_CAP);
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn get(&self, id: &str) -> Option<&StoredItem> {
        self.items.iter().find(|i| i.item.id == id)
    }

    /// Public view, newest first.
    pub fn public_items(&self) -> Vec<HistoryItem> {
        self.items.iter().map(|i| i.item.clone()).collect()
    }

    pub fn stored(&self) -> Vec<StoredItem> {
        self.items.iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_buffer_caps_at_fifty_newest_first() {
        let mut h = History::default();
        for i in 0..70 {
            h.push(StoredItem::text(format!("t{i}"), "iPhone"));
        }
        assert_eq!(h.len(), HISTORY_CAP);
        let items = h.public_items();
        assert_eq!(items[0].text.as_deref(), Some("t69"));
        assert_eq!(items[49].text.as_deref(), Some("t20"));
        h.clear();
        assert_eq!(h.len(), 0);
    }

    #[test]
    fn from_vec_truncates() {
        let v: Vec<_> = (0..60)
            .map(|i| StoredItem::text(i.to_string(), "x"))
            .collect();
        assert_eq!(History::from_vec(v).len(), HISTORY_CAP);
    }

    #[test]
    fn public_json_has_no_path_and_camel_case() {
        let s = StoredItem::file(
            "IMG_0001.heic".into(),
            123,
            PathBuf::from(r"C:\Users\x\Downloads\iSynq\IMG_0001.heic"),
            "iPhone",
        );
        let public = serde_json::to_string(&s.item).expect("json");
        assert!(public.contains("\"fileName\":\"IMG_0001.heic\""));
        assert!(public.contains("\"kind\":\"file\""));
        assert!(public.contains("\"direction\":\"in\""));
        assert!(public.contains("\"createdAt\""));
        assert!(public.contains("\"deviceName\""));
        assert!(!public.contains("Downloads"));
        assert!(!public.contains("\"text\""));
        // stored form keeps the path and round-trips
        let stored = serde_json::to_string(&s).expect("json");
        let back: StoredItem = serde_json::from_str(&stored).expect("parse");
        assert_eq!(back.path, s.path);
        assert_eq!(back.item.id, s.item.id);
    }
}
