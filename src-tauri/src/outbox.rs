//! PC → iPhone outbox (security doc §9).
//!
//! - Only what the user actively put here (window, drag & drop, tray menu).
//! - In memory only; entries expire after 24 h and are dropped when all devices
//!   are removed. At most 50 entries, oldest dropped first.
//! - Files are addressed by random IDs; the ID → path mapping never leaves this
//!   process, and the iPhone never sends a path.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::files;
use crate::history::ItemKind;
use crate::links;
use crate::state::lock;

pub const OUTBOX_CAP: usize = 50;
pub const OUTBOX_TTL: Duration = Duration::from_secs(24 * 60 * 60);
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;
pub const MAX_FILES_PER_ADD: usize = 50;

/// What the PWA and the tray window see. Never contains a file path.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OutItem {
    pub id: String,
    pub kind: ItemKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    pub created_at: DateTime<Utc>,
    /// The file was downloaded at least once.
    pub fetched: bool,
}

struct Entry {
    item: OutItem,
    path: Option<PathBuf>,
    added: Instant,
}

/// A file the server may stream: path plus the cleaned display name.
pub struct OutFile {
    pub path: PathBuf,
    pub name: String,
}

#[derive(Default)]
pub struct Outbox {
    entries: Mutex<Vec<Entry>>,
}

fn new_item(kind: ItemKind) -> OutItem {
    OutItem {
        id: uuid::Uuid::new_v4().to_string(),
        kind,
        text: None,
        url: None,
        file_name: None,
        size: None,
        created_at: Utc::now(),
        fetched: false,
    }
}

/// Text or single http(s) link for the outbox. NUL removed, size-capped.
pub fn text_item(text: &str) -> Result<OutItem, String> {
    let text = text.replace('\0', "");
    if text.trim().is_empty() {
        return Err("Kein Text eingegeben.".to_string());
    }
    if text.len() > MAX_TEXT_BYTES {
        return Err("Der Text ist zu lang (höchstens 1 MB).".to_string());
    }
    Ok(match links::as_single_link(text.trim()) {
        Some(url) => OutItem { url: Some(url.as_str().to_string()), ..new_item(ItemKind::Link) },
        None => OutItem { text: Some(text), ..new_item(ItemKind::Text) },
    })
}

/// A regular file the user picked or dropped. Folders and unreadable paths are refused.
fn file_entry(path: &Path) -> Option<Entry> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let raw = path.file_name()?.to_string_lossy();
    let name = files::sanitize_filename(&raw);
    Some(Entry {
        item: OutItem { file_name: Some(name), size: Some(meta.len()), ..new_item(ItemKind::File) },
        path: Some(path.to_path_buf()),
        added: Instant::now(),
    })
}

impl Outbox {
    fn prune(entries: &mut Vec<Entry>) {
        entries.retain(|e| e.added.elapsed() < OUTBOX_TTL);
    }

    fn push(entries: &mut Vec<Entry>, new: Vec<Entry>) {
        Self::prune(entries);
        entries.extend(new);
        if entries.len() > OUTBOX_CAP {
            let excess = entries.len() - OUTBOX_CAP;
            entries.drain(..excess);
        }
    }

    pub fn add_text(&self, text: &str) -> Result<OutItem, String> {
        let item = text_item(text)?;
        let entry = Entry { item: item.clone(), path: None, added: Instant::now() };
        Self::push(&mut lock(&self.entries), vec![entry]);
        Ok(item)
    }

    /// Adds regular files; returns (added, skipped count). Folders, missing files and
    /// everything beyond `MAX_FILES_PER_ADD` are skipped.
    pub fn add_files(&self, paths: &[PathBuf]) -> (Vec<OutItem>, usize) {
        let mut new = Vec::new();
        let mut skipped = 0;
        for p in paths {
            match (new.len() < MAX_FILES_PER_ADD).then(|| file_entry(p)).flatten() {
                Some(e) => new.push(e),
                None => skipped += 1,
            }
        }
        let added: Vec<OutItem> = new.iter().map(|e| e.item.clone()).collect();
        if !new.is_empty() {
            Self::push(&mut lock(&self.entries), new);
        }
        (added, skipped)
    }

    /// Newest first.
    pub fn list(&self) -> Vec<OutItem> {
        let mut entries = lock(&self.entries);
        Self::prune(&mut entries);
        entries.iter().rev().map(|e| e.item.clone()).collect()
    }

    /// The file behind `id`, if it is a live file entry.
    pub fn file(&self, id: &str) -> Option<OutFile> {
        let mut entries = lock(&self.entries);
        Self::prune(&mut entries);
        entries.iter().find(|e| e.item.id == id).and_then(|e| {
            Some(OutFile { path: e.path.clone()?, name: e.item.file_name.clone()? })
        })
    }

    /// Marks a file as downloaded. Returns true if it was not marked before.
    pub fn mark_fetched(&self, id: &str) -> bool {
        let mut entries = lock(&self.entries);
        match entries.iter_mut().find(|e| e.item.id == id) {
            Some(e) if !e.item.fetched => {
                e.item.fetched = true;
                true
            }
            _ => false,
        }
    }

    pub fn remove(&self, id: &str) -> bool {
        let mut entries = lock(&self.entries);
        let before = entries.len();
        entries.retain(|e| e.item.id != id);
        entries.len() != before
    }

    pub fn clear(&self) {
        lock(&self.entries).clear();
    }
}

/// `Content-Disposition` for a download: ASCII fallback plus RFC 5987 UTF-8 name.
/// `"`, `\`, control characters and non-ASCII never reach the quoted part.
pub fn content_disposition(name: &str) -> String {
    let fallback: String = name
        .chars()
        .map(|c| if c.is_ascii_graphic() && c != '"' && c != '\\' || c == ' ' { c } else { '_' })
        .collect();
    let fallback = if fallback.trim().is_empty() { "download".to_string() } else { fallback };
    let mut encoded = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&b) {
            encoded.push(b as char);
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    format!("attachment; filename=\"{fallback}\"; filename*=UTF-8''{encoded}")
}

/// Content type for a download: images on the allow-list keep theirs (preview),
/// everything else is `application/octet-stream`.
pub fn content_type(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "heic" => "image/heic",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_and_links() {
        let t = text_item("Hallo\0 Welt").unwrap();
        assert_eq!(t.kind, ItemKind::Text);
        assert_eq!(t.text.as_deref(), Some("Hallo Welt"));
        let l = text_item("  https://example.com/a?b=1 ").unwrap();
        assert_eq!(l.kind, ItemKind::Link);
        assert_eq!(l.url.as_deref(), Some("https://example.com/a?b=1"));
        assert_eq!(text_item("javascript:alert(1)").unwrap().kind, ItemKind::Text);
        assert!(text_item("  \n ").is_err());
        assert!(text_item(&"x".repeat(MAX_TEXT_BYTES + 1)).is_err());
    }

    #[test]
    fn files_folders_cap_and_lookup() {
        let dir = std::env::temp_dir().join(format!("isynq-outbox-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("Bericht Grüße.pdf");
        std::fs::write(&f, b"1234").unwrap();

        let ob = Outbox::default();
        let (added, skipped) = ob.add_files(&[f.clone(), dir.clone(), dir.join("fehlt.txt")]);
        assert_eq!((added.len(), skipped), (1, 2));
        let item = &added[0];
        assert_eq!(item.size, Some(4));
        assert_eq!(item.file_name.as_deref(), Some("Bericht Grüße.pdf"));

        let file = ob.file(&item.id).unwrap();
        assert_eq!(file.path, f);
        assert!(ob.file("nicht-da").is_none());
        let text = ob.add_text("hi").unwrap();
        assert!(ob.file(&text.id).is_none(), "text has no file");

        assert!(ob.mark_fetched(&item.id));
        assert!(!ob.mark_fetched(&item.id));
        assert_eq!(ob.list()[0].id, text.id, "newest first");
        assert!(ob.remove(&item.id));
        assert!(!ob.remove(&item.id));
        assert!(ob.file(&item.id).is_none());

        for i in 0..OUTBOX_CAP + 5 {
            ob.add_text(&format!("t{i}")).unwrap();
        }
        let list = ob.list();
        assert_eq!(list.len(), OUTBOX_CAP);
        assert_eq!(list[0].text.as_deref(), Some(&*format!("t{}", OUTBOX_CAP + 4)));
        ob.clear();
        assert!(ob.list().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn disposition_is_safe() {
        let d = content_disposition("Grüße \"x\"\r\n.txt");
        assert!(d.starts_with("attachment; filename=\""));
        assert!(!d.contains('\r') && !d.contains('\n'));
        let quoted = d.split('"').nth(1).unwrap();
        assert!(quoted.is_ascii() && !quoted.contains('\\'));
        assert!(d.contains("filename*=UTF-8''Gr%C3%BC%C3%9Fe%20%22x%22%0D%0A.txt"));
        assert_eq!(content_type("a.JPG"), "image/jpeg");
        assert_eq!(content_type("a.svg"), "application/octet-stream");
        assert_eq!(content_type("a.html"), "application/octet-stream");
    }
}
