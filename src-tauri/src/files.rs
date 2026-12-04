//! Receiving files from the iPhone: target folder, filename sanitising,
//! streaming to disk without overwriting, Mark-of-the-Web.
//!
//! OWNER: files agent. The public API below is fixed by docs/spezifikation.md
//! (section "Rust-Modulgrenzen"). Rules: docs/sicherheit-mvp.md section 5.

use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use unicode_normalization::UnicodeNormalization;

/// Result of a successfully stored upload.
#[derive(Debug, Clone)]
pub struct SavedFile {
    /// Final absolute path inside the target folder.
    pub path: PathBuf,
    /// Final file name (after sanitising and " (n)" suffix).
    pub file_name: String,
    /// Bytes written.
    pub size: u64,
    /// False if the Mark-of-the-Web could not be written (e.g. FAT32/exFAT).
    /// The caller must tell the user (sicherheit-mvp.md section 5).
    pub motw: bool,
}

/// Why storing an upload failed. `Display` texts are safe to show to users
/// (German, no paths).
#[derive(Debug)]
pub enum SaveError {
    /// The file exceeded `max_bytes`.
    TooLarge,
    /// Less than the required free space would remain on the disk.
    DiskFull,
    /// Target folder missing/not creatable or is a reparse point.
    TargetFolder,
    /// The upload stream broke off (client disconnected, multipart error).
    Aborted,
    /// Any other I/O error.
    Io(std::io::Error),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SaveError::TooLarge => write!(f, "Datei ist zu groß"),
            SaveError::DiskFull => write!(f, "Nicht genug Speicherplatz am PC"),
            SaveError::TargetFolder => write!(f, "Zielordner nicht verfügbar"),
            SaveError::Aborted => write!(f, "Übertragung abgebrochen"),
            SaveError::Io(_) => write!(f, "Datei konnte nicht gespeichert werden"),
        }
    }
}

impl std::error::Error for SaveError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            SaveError::Io(e) => Some(e),
            _ => None,
        }
    }
}

/// Name of the folder inside Downloads.
const APP_FOLDER: &str = "iSynq";
/// Hidden-ish staging folder inside the target folder (same volume -> atomic rename).
const INCOMING: &str = ".incoming";
/// At least this much must stay free on the disk (2 GiB).
const MIN_FREE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Re-check free space after this many written bytes.
const FREE_CHECK_INTERVAL: u64 = 32 * 1024 * 1024;
/// Upload idle timeout per chunk (sicherheit-mvp.md section 4).
const CHUNK_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// Max file name length in UTF-16 units (step 8).
const MAX_NAME_UNITS: usize = 180;
/// Max length of an extension (incl. the dot) that step 8 keeps.
const MAX_EXT_CHARS: usize = 16;
/// Highest " (n)" suffix.
const MAX_SUFFIX: u32 = 999;
/// Content of the Zone.Identifier stream.
const MOTW: &str = "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=about:internet\r\n";
/// Windows file attribute for symlinks, junctions and other reparse points.
#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

/// Shell-processed extensions that get ".txt" appended (step 7), lower case.
const SHELL_EXTS: [&str; 6] = [
    ".lnk",
    ".url",
    ".scf",
    ".library-ms",
    ".searchconnector-ms",
    ".settingcontent-ms",
];

// ---------------------------------------------------------------------------
// Target folder
// ---------------------------------------------------------------------------

/// `<Known Folder Downloads>\iSynq`, created if missing. Refuses reparse points.
pub fn target_dir() -> Result<PathBuf, SaveError> {
    // dirs::download_dir() uses SHGetKnownFolderPath(FOLDERID_Downloads) on Windows.
    let downloads = dirs::download_dir().ok_or(SaveError::TargetFolder)?;
    let dir = downloads.join(APP_FOLDER);
    ensure_plain_dir(&dir)?;
    Ok(dir)
}

/// Creates `dir` if missing and makes sure it is a real directory, not a
/// symlink/junction/other reparse point.
fn ensure_plain_dir(dir: &Path) -> Result<(), SaveError> {
    if let Err(e) = std::fs::create_dir_all(dir) {
        // create_dir_all fails if the path exists as a file; checked below anyway.
        if e.kind() != io::ErrorKind::AlreadyExists {
            tracing::warn!("Zielordner kann nicht angelegt werden: {:?}", e.kind());
            return Err(SaveError::TargetFolder);
        }
    }
    check_plain_dir(dir)
}

/// Fails with `TargetFolder` unless `dir` exists, is a directory and no reparse point.
fn check_plain_dir(dir: &Path) -> Result<(), SaveError> {
    let meta = std::fs::symlink_metadata(dir).map_err(|_| SaveError::TargetFolder)?;
    if is_reparse_point(&meta) || !meta.is_dir() {
        tracing::warn!("Zielordner ist kein normaler Ordner (Reparse-Point oder Datei)");
        return Err(SaveError::TargetFolder);
    }
    Ok(())
}

#[cfg(windows)]
fn is_reparse_point(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_reparse_point(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

// ---------------------------------------------------------------------------
// File name sanitising (9 steps, docs/sicherheit-mvp.md section 5)
// ---------------------------------------------------------------------------

/// Turns an untrusted client file name into a safe Windows file name
/// (all 9 steps of docs/sicherheit-mvp.md section 5). Never returns an empty string.
pub fn sanitize_filename(raw: &str) -> String {
    // 1. Only the last component after '/' and '\'.
    let last = raw.rsplit(['/', '\\']).next().unwrap_or("");

    // 2. NFC, drop control chars and bidi overrides (NFC again: removal may
    //    leave a non-normalised sequence behind).
    let cleaned: String = last
        .nfc()
        .filter(|c| !is_hidden_char(*c))
        .collect::<String>()
        .nfc()
        .collect();

    // 3. Characters Windows forbids; ':' would create an alternate data stream.
    let replaced: String = cleaned
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c => c,
        })
        .collect();

    // 4. Leading and trailing dots and spaces.
    let mut name = trim_dots_spaces(&replaced).to_string();

    // 5. Reserved device names (also with extension).
    if is_reserved_device_name(&name) {
        name.insert(0, '_');
    }

    // 6. Files Explorer evaluates, and dot files.
    if is_explorer_special(&name) {
        name.insert(0, '_');
    }

    // 7. Shell-processed extensions.
    if has_shell_ext(&name) {
        name.push_str(".txt");
    }

    // 8. Length limit, keeping the extension.
    let name = limit_length(name);

    // 9. Never empty. Nothing left to derive an extension from -> ".bin".
    if name.is_empty() {
        return "datei.bin".to_string();
    }
    name
}

/// Control chars (C0 + DEL) and bidi controls (overrides, embeddings,
/// isolates, plus LRM/RLM/ALM which are just as invisible).
fn is_hidden_char(c: char) -> bool {
    matches!(c,
        '\u{0000}'..='\u{001F}'
        | '\u{007F}'
        | '\u{202A}'..='\u{202E}'
        | '\u{2066}'..='\u{2069}'
        | '\u{200E}' | '\u{200F}' | '\u{061C}')
}

fn trim_dots_spaces(s: &str) -> &str {
    s.trim_matches(['.', ' '])
}

/// `CON PRN AUX NUL COM0-9 LPT0-9 COM¹²³ LPT¹²³ CONIN$ CONOUT$`, case-insensitive,
/// also with an extension (`nul.txt`, `con .txt`).
fn is_reserved_device_name(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or("");
    let base = base.trim_end_matches(' ').to_uppercase();
    match base.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" => true,
        _ => {
            let rest = base
                .strip_prefix("COM")
                .or_else(|| base.strip_prefix("LPT"));
            match rest {
                Some(r) => {
                    let mut chars = r.chars();
                    matches!(
                        (chars.next(), chars.next()),
                        (Some('0'..='9' | '\u{00B9}' | '\u{00B2}' | '\u{00B3}'), None)
                    )
                }
                None => false,
            }
        }
    }
}

fn is_explorer_special(name: &str) -> bool {
    let lower = name.to_lowercase();
    matches!(lower.as_str(), "desktop.ini" | "thumbs.db" | "autorun.inf") || name.starts_with('.')
}

fn has_shell_ext(name: &str) -> bool {
    let lower = name.to_lowercase();
    SHELL_EXTS.iter().any(|ext| lower.ends_with(ext))
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Longest prefix of `s` with at most `max` UTF-16 units (never splits a char).
fn truncate_utf16(s: &str, max: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > max {
            return &s[..i];
        }
    }
    s
}

/// Step 8: at most 180 UTF-16 units; keeps an extension of up to 16 chars.
fn limit_length(name: String) -> String {
    if utf16_len(&name) <= MAX_NAME_UNITS {
        return name;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 && name[i..].chars().count() <= MAX_EXT_CHARS => (&name[..i], &name[i..]),
        _ => (name.as_str(), ""),
    };
    let stem = truncate_utf16(stem, MAX_NAME_UNITS - utf16_len(ext));
    let stem = stem.trim_end_matches(['.', ' ']);
    let mut out = format!("{stem}{ext}");
    // Without a kept extension the cut may expose a dangerous one ("x.lnk.verylong…").
    if ext.is_empty() && has_shell_ext(&out) {
        let shorter = truncate_utf16(&out, MAX_NAME_UNITS - 4).trim_end_matches(['.', ' ']);
        out = format!("{shorter}.txt");
    }
    out
}

/// Splits "name.ext" into ("name", ".ext"); a leading dot is not an extension.
fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// True if `name` is exactly one normal path component (no separators, no prefix).
fn is_single_component(name: &str) -> bool {
    let mut comps = Path::new(name).components();
    matches!(comps.next(), Some(Component::Normal(_))) && comps.next().is_none()
}

// ---------------------------------------------------------------------------
// Saving
// ---------------------------------------------------------------------------

/// Streams one multipart field to `<dir>\.incoming\<random>.part`, then renames it to a
/// unique, sanitised name in `dir` (never overwrites, " (1)".." (999)") and writes the
/// Mark-of-the-Web. Deletes the .part file on any error.
pub async fn save_field(
    dir: &Path,
    raw_name: &str,
    field: &mut axum::extract::multipart::Field<'_>,
    max_bytes: u64,
) -> Result<SavedFile, SaveError> {
    save_field_with(dir, raw_name, field, max_bytes, MIN_FREE_BYTES).await
}

/// `save_field` with a configurable free-space reserve (tests use 0).
async fn save_field_with(
    dir: &Path,
    raw_name: &str,
    field: &mut axum::extract::multipart::Field<'_>,
    max_bytes: u64,
    min_free: u64,
) -> Result<SavedFile, SaveError> {
    let name = sanitize_filename(raw_name);

    // Target folder: real directory, canonical form for the parent check.
    check_plain_dir(dir)?;
    let canon_dir = std::fs::canonicalize(dir).map_err(|_| SaveError::TargetFolder)?;
    let incoming = dir.join(INCOMING);
    ensure_plain_dir(&incoming)?;
    let canon_incoming = std::fs::canonicalize(&incoming).map_err(|_| SaveError::TargetFolder)?;
    if canon_incoming.parent() != Some(canon_dir.as_path()) {
        return Err(SaveError::TargetFolder);
    }

    check_free_space(&canon_dir, min_free)?;

    let part_path = canon_incoming.join(format!("{}.part", uuid::Uuid::new_v4().simple()));
    let file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&part_path)
        .await
        .map_err(io_err)?;
    // From here on the .part file is removed on every early return and also when
    // this future is dropped (client gone, handler cancelled).
    let mut guard = PartGuard {
        path: part_path.clone(),
        armed: true,
    };

    let size = stream_to_file(file, field, max_bytes, &canon_dir, min_free).await?;
    check_free_space(&canon_dir, min_free)?;

    // MotW on the .part file: NTFS keeps alternate streams on rename, so the file
    // never shows up in the target folder without the mark.
    let motw = match write_mark_of_the_web(&part_path) {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!(
                "Mark-of-the-Web konnte nicht gesetzt werden (Dateisystem ohne NTFS-Streams?): {:?}",
                e.kind()
            );
            false
        }
    };

    let file_name = move_unique(&part_path, &canon_dir, &name)?;
    guard.armed = false;

    // Defense in depth: the stored file must sit directly in the target folder.
    let path = dir.join(&file_name);
    match std::fs::canonicalize(&path) {
        Ok(c) if c.parent() == Some(canon_dir.as_path()) => {}
        _ => {
            let _ = std::fs::remove_file(canon_dir.join(&file_name));
            return Err(SaveError::Io(io::Error::other(
                "Ziel liegt nicht im Zielordner",
            )));
        }
    }

    tracing::debug!("Datei gespeichert: {} ({} Bytes)", file_name, size);
    Ok(SavedFile {
        path,
        file_name,
        size,
        motw,
    })
}

/// Removes `.part` files left in `<target>.incoming` by a crash, a forced kill or a
/// power loss. Only files older than `min_age` are touched. Does nothing if the
/// folders do not exist or are no plain directories. Returns the number removed.
pub fn cleanup_stale_parts(min_age: Duration) -> usize {
    let Some(downloads) = dirs::download_dir() else {
        return 0;
    };
    cleanup_stale_parts_in(&downloads.join(APP_FOLDER), min_age)
}

fn cleanup_stale_parts_in(dir: &Path, min_age: Duration) -> usize {
    let incoming = dir.join(INCOMING);
    if check_plain_dir(dir).is_err() || check_plain_dir(&incoming).is_err() {
        return 0;
    }
    let Ok(entries) = std::fs::read_dir(&incoming) else {
        return 0;
    };
    let now = std::time::SystemTime::now();
    let mut removed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let is_part = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("part"));
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !is_part || !meta.is_file() || is_reparse_point(&meta) {
            continue;
        }
        let old_enough = meta
            .modified()
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .is_some_and(|age| age >= min_age);
        if old_enough && std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Deletes the .part file on drop unless disarmed.
struct PartGuard {
    path: PathBuf,
    armed: bool,
}

impl Drop for PartGuard {
    fn drop(&mut self) {
        if self.armed {
            // std opens files with FILE_SHARE_DELETE, so this works even while a
            // (cancelled) write still holds the handle.
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn io_err(e: io::Error) -> SaveError {
    if e.kind() == io::ErrorKind::StorageFull {
        SaveError::DiskFull
    } else {
        SaveError::Io(e)
    }
}

/// Copies the field chunk by chunk into `file` and closes it. Returns the byte count.
async fn stream_to_file(
    mut file: tokio::fs::File,
    field: &mut axum::extract::multipart::Field<'_>,
    max_bytes: u64,
    canon_dir: &Path,
    min_free: u64,
) -> Result<u64, SaveError> {
    let mut size: u64 = 0;
    let mut since_check: u64 = 0;
    loop {
        let chunk = match tokio::time::timeout(CHUNK_IDLE_TIMEOUT, field.chunk()).await {
            Err(_) => return Err(SaveError::Aborted),
            Ok(Err(e)) => {
                // A request body limit (DefaultBodyLimit) shows up as 413.
                return Err(if e.status() == axum::http::StatusCode::PAYLOAD_TOO_LARGE {
                    SaveError::TooLarge
                } else {
                    SaveError::Aborted
                });
            }
            Ok(Ok(None)) => break,
            Ok(Ok(Some(chunk))) => chunk,
        };
        let len = chunk.len() as u64;
        size = size.checked_add(len).ok_or(SaveError::TooLarge)?;
        if size > max_bytes {
            return Err(SaveError::TooLarge);
        }
        since_check += len;
        if since_check >= FREE_CHECK_INTERVAL {
            since_check = 0;
            check_free_space(canon_dir, min_free)?;
        }
        file.write_all(&chunk).await.map_err(io_err)?;
    }
    file.flush().await.map_err(io_err)?;
    drop(file);
    Ok(size)
}

/// Fails with `DiskFull` if less than `min_free` bytes are available. If the free
/// space cannot be determined the upload is not blocked.
fn check_free_space(dir: &Path, min_free: u64) -> Result<(), SaveError> {
    if min_free == 0 {
        return Ok(());
    }
    match free_bytes(dir) {
        Some(free) if free < min_free => Err(SaveError::DiskFull),
        Some(_) => Ok(()),
        None => {
            tracing::debug!("Freier Speicher nicht ermittelbar, Prüfung übersprungen");
            Ok(())
        }
    }
}

/// Renames `part` to `<canon_dir>\<name>`, adding " (1)".." (999)" before the
/// extension on collisions. Never replaces an existing file. Returns the final name.
fn move_unique(part: &Path, canon_dir: &Path, name: &str) -> Result<String, SaveError> {
    let (stem, ext) = split_ext(name);
    for n in 0..=MAX_SUFFIX {
        let candidate = if n == 0 {
            name.to_string()
        } else {
            format!("{stem} ({n}){ext}")
        };
        if !is_single_component(&candidate) {
            return Err(SaveError::Io(io::Error::from(io::ErrorKind::InvalidInput)));
        }
        let target = canon_dir.join(&candidate);
        if target.parent() != Some(canon_dir) {
            return Err(SaveError::Io(io::Error::from(io::ErrorKind::InvalidInput)));
        }
        match move_no_replace(part, &target) {
            Ok(()) => return Ok(candidate),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            // e.g. a folder with that name, or a file locked for deletion.
            Err(e)
                if e.kind() == io::ErrorKind::PermissionDenied
                    && std::fs::symlink_metadata(&target).is_ok() =>
            {
                continue;
            }
            Err(e) => return Err(io_err(e)),
        }
    }
    Err(SaveError::Io(io::Error::from(io::ErrorKind::AlreadyExists)))
}

/// Writes `<path>:Zone.Identifier` with ZoneId=3. Errors are returned, callers log them.
pub fn write_mark_of_the_web(path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        let mut ads = path.as_os_str().to_os_string();
        ads.push(":Zone.Identifier");
        std::fs::write(PathBuf::from(ads), MOTW)
    }
    #[cfg(not(windows))]
    {
        let _ = (path, MOTW);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Windows FFI (kernel32, no extra crate)
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod win {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
        pub fn GetDiskFreeSpaceExW(
            directory: *const u16,
            free_bytes_available_to_caller: *mut u64,
            total_bytes: *mut u64,
            total_free_bytes: *mut u64,
        ) -> i32;
    }

    /// NUL-terminated UTF-16; rejects interior NULs.
    pub fn wide(p: &std::path::Path) -> std::io::Result<Vec<u16>> {
        use std::os::windows::ffi::OsStrExt;
        let mut v: Vec<u16> = p.as_os_str().encode_wide().collect();
        if v.contains(&0) {
            return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
        }
        v.push(0);
        Ok(v)
    }
}

/// Rename without MOVEFILE_REPLACE_EXISTING (std::fs::rename would overwrite).
#[cfg(windows)]
fn move_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    let from_w = win::wide(from)?;
    let to_w = win::wide(to)?;
    // SAFETY: both buffers are valid, NUL-terminated UTF-16 strings that outlive the call.
    let ok = unsafe { win::MoveFileExW(from_w.as_ptr(), to_w.as_ptr(), 0) };
    if ok != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(windows))]
fn move_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::hard_link(from, to)?;
    std::fs::remove_file(from)
}

/// Bytes available to the current user on the volume of `dir`.
#[cfg(windows)]
fn free_bytes(dir: &Path) -> Option<u64> {
    let dir_w = win::wide(dir).ok()?;
    let mut available: u64 = 0;
    // SAFETY: valid NUL-terminated path; the out pointer is a valid u64 (ULARGE_INTEGER),
    // the other two out pointers may be null per the API docs.
    let ok = unsafe {
        win::GetDiskFreeSpaceExW(
            dir_w.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(available)
}

#[cfg(not(windows))]
fn free_bytes(_dir: &Path) -> Option<u64> {
    None
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::{FromRequest, Multipart};

    // ---- sanitize_filename ------------------------------------------------

    #[test]
    fn traversal_and_absolute_paths() {
        assert_eq!(sanitize_filename("../../x"), "x");
        assert_eq!(sanitize_filename("..\\..\\x"), "x");
        assert_eq!(sanitize_filename("C:\\x"), "x");
        assert_eq!(sanitize_filename("\\\\server\\share\\x"), "x");
        assert_eq!(
            sanitize_filename("..\\..\\Windows\\System32\\evil.dll"),
            "evil.dll"
        );
        assert_eq!(sanitize_filename("/etc/passwd"), "passwd");
        assert_eq!(sanitize_filename(".."), "datei.bin");
    }

    #[test]
    fn colon_and_forbidden_chars() {
        assert_eq!(sanitize_filename("a:b.exe"), "a_b.exe");
        assert_eq!(sanitize_filename("foto.jpg:evil.exe"), "foto.jpg_evil.exe");
        assert_eq!(sanitize_filename("C:x"), "C_x");
        assert_eq!(sanitize_filename("<>\"|?*.txt"), "______.txt");
    }

    #[test]
    fn reserved_device_names() {
        assert_eq!(sanitize_filename("CON"), "_CON");
        assert_eq!(sanitize_filename("con"), "_con");
        assert_eq!(sanitize_filename("nul.txt"), "_nul.txt");
        assert_eq!(sanitize_filename("NUL.tar.gz"), "_NUL.tar.gz");
        assert_eq!(sanitize_filename("con .txt"), "_con .txt");
        assert_eq!(sanitize_filename("COM¹"), "_COM¹");
        assert_eq!(sanitize_filename("lpt³.log"), "_lpt³.log");
        assert_eq!(sanitize_filename("COM1"), "_COM1");
        assert_eq!(sanitize_filename("LPT0.txt"), "_LPT0.txt");
        assert_eq!(sanitize_filename("CONIN$"), "_CONIN$");
        assert_eq!(sanitize_filename("conout$.txt"), "_conout$.txt");
        assert_eq!(sanitize_filename("aux"), "_aux");
        assert_eq!(sanitize_filename("prn.pdf"), "_prn.pdf");
        // not reserved
        assert_eq!(sanitize_filename("COM10"), "COM10");
        assert_eq!(sanitize_filename("console.txt"), "console.txt");
        assert_eq!(sanitize_filename("nulle.txt"), "nulle.txt");
    }

    #[test]
    fn trailing_dots_and_spaces() {
        assert_eq!(sanitize_filename("x.exe."), "x.exe");
        assert_eq!(sanitize_filename("x.exe "), "x.exe");
        assert_eq!(sanitize_filename("x.exe . . "), "x.exe");
        assert_eq!(sanitize_filename("  x.jpg"), "x.jpg");
        assert_eq!(sanitize_filename(".htaccess"), "htaccess");
    }

    #[test]
    fn explorer_special_files() {
        assert_eq!(sanitize_filename("desktop.ini"), "_desktop.ini");
        assert_eq!(sanitize_filename("Desktop.INI"), "_Desktop.INI");
        assert_eq!(sanitize_filename("thumbs.db"), "_thumbs.db");
        assert_eq!(sanitize_filename("autorun.inf"), "_autorun.inf");
        assert!(is_explorer_special(".hidden"));
    }

    #[test]
    fn shell_extensions_get_txt() {
        assert_eq!(sanitize_filename("a.lnk"), "a.lnk.txt");
        assert_eq!(sanitize_filename("A.LNK"), "A.LNK.txt");
        assert_eq!(sanitize_filename("x.url"), "x.url.txt");
        assert_eq!(sanitize_filename("x.scf"), "x.scf.txt");
        assert_eq!(sanitize_filename("x.library-ms"), "x.library-ms.txt");
        assert_eq!(
            sanitize_filename("x.searchConnector-ms"),
            "x.searchConnector-ms.txt"
        );
        assert_eq!(
            sanitize_filename("x.settingcontent-ms"),
            "x.settingcontent-ms.txt"
        );
        assert_eq!(sanitize_filename("a.lnk "), "a.lnk.txt");
        assert_eq!(sanitize_filename("a.lnk."), "a.lnk.txt");
    }

    #[test]
    fn bidi_and_control_chars() {
        assert_eq!(
            sanitize_filename("rechnung\u{202E}fdp.exe"),
            "rechnungfdp.exe"
        );
        assert_eq!(
            sanitize_filename("a\u{202A}b\u{202B}c\u{202C}d\u{202D}.txt"),
            "abcd.txt"
        );
        assert_eq!(
            sanitize_filename("a\u{2066}b\u{2067}c\u{2068}d\u{2069}.txt"),
            "abcd.txt"
        );
        assert_eq!(sanitize_filename("a\u{200E}b\u{200F}.txt"), "ab.txt");
        assert_eq!(
            sanitize_filename("a\u{0000}b\u{001F}c\u{007F}\r\n.txt"),
            "abc.txt"
        );
        assert_eq!(sanitize_filename("\u{202E}"), "datei.bin");
    }

    #[test]
    fn nfc_normalisation() {
        let out = sanitize_filename("Cafe\u{0301}.txt");
        assert_eq!(out, "Caf\u{00E9}.txt");
        assert_eq!(out.chars().count(), 8);
    }

    #[test]
    fn empty_names() {
        assert_eq!(sanitize_filename(""), "datei.bin");
        assert_eq!(sanitize_filename("   "), "datei.bin");
        assert_eq!(sanitize_filename("..."), "datei.bin");
        assert_eq!(sanitize_filename("/"), "datei.bin");
        assert_eq!(sanitize_filename("foto.jpg/"), "datei.bin");
        assert_eq!(sanitize_filename("C:\\"), "datei.bin");
    }

    #[test]
    fn long_names() {
        let long = format!("{}.jpg", "a".repeat(300));
        let out = sanitize_filename(&long);
        assert_eq!(utf16_len(&out), 180);
        assert!(out.ends_with(".jpg"));

        let out = sanitize_filename(&"b".repeat(300));
        assert_eq!(out, "b".repeat(180));

        // Non-BMP chars: 2 UTF-16 units each, never split.
        let out = sanitize_filename(&format!("{}.heic", "😀".repeat(300)));
        assert!(utf16_len(&out) <= 180);
        assert!(out.ends_with(".heic"));
        assert!(out.trim_end_matches(".heic").chars().all(|c| c == '😀'));

        // Extension longer than 16 chars is not kept; the cut must not expose ".lnk".
        let tricky = format!("{}.lnk.{}", "c".repeat(176), "x".repeat(30));
        let out = sanitize_filename(&tricky);
        assert!(utf16_len(&out) <= 180);
        assert!(!out.to_lowercase().ends_with(".lnk"), "{out}");
        assert!(out.ends_with(".txt"));

        // Long dangerous name keeps ".txt" as extension.
        let out = sanitize_filename(&format!("{}.lnk", "d".repeat(300)));
        assert!(utf16_len(&out) <= 180);
        assert!(out.ends_with(".txt"));

        // No trailing space after the cut.
        let out = sanitize_filename(&format!("{}{}", "e".repeat(179), " fff".repeat(40)));
        assert!(!out.ends_with(' ') && !out.ends_with('.'));
    }

    #[test]
    fn normal_names_unchanged() {
        for n in [
            "IMG_0001.HEIC",
            "Rechnung März 2026.pdf",
            "foto (1).jpg",
            "a.b.c.txt",
        ] {
            assert_eq!(sanitize_filename(n), n);
        }
    }

    #[test]
    fn invariants_hold_for_nasty_inputs() {
        let nasty = [
            "../../x",
            "..\\..\\x",
            "C:\\x",
            "\\\\server\\share\\x",
            "a:b.exe",
            "CON",
            "nul.txt",
            "COM¹",
            "x.exe.",
            "x.exe ",
            "desktop.ini",
            "a.lnk",
            "rechnung\u{202E}fdp.exe",
            "",
            " . . ",
            "\\\\?\\C:\\Windows\\x",
            "a\u{0000}b",
            "x::$DATA",
            "foo.txt:Zone.Identifier",
        ];
        let long = "z".repeat(300);
        for raw in nasty.iter().copied().chain([long.as_str()]) {
            let out = sanitize_filename(raw);
            assert!(!out.is_empty(), "{raw:?}");
            assert!(is_single_component(&out), "{raw:?} -> {out:?}");
            assert!(utf16_len(&out) <= MAX_NAME_UNITS, "{raw:?}");
            assert!(!out.ends_with(['.', ' ']), "{raw:?} -> {out:?}");
            assert!(!out.starts_with(['.', ' ']), "{raw:?} -> {out:?}");
            assert!(
                !out.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*']),
                "{raw:?}"
            );
            assert!(!out.chars().any(is_hidden_char), "{raw:?}");
            assert!(!is_reserved_device_name(&out), "{raw:?} -> {out:?}");
            assert!(!has_shell_ext(&out), "{raw:?} -> {out:?}");
        }
    }

    // ---- helpers for file system tests -------------------------------------

    /// Temporary folder removed on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let p =
                std::env::temp_dir().join(format!("isynq-test-{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir_all(&p).unwrap();
            TempDir(p)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const BOUNDARY: &str = "isynqTESTboundary";

    async fn multipart(name: &str, data: &[u8], complete: bool) -> Multipart {
        let mut body = format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        )
        .into_bytes();
        body.extend_from_slice(data);
        if complete {
            body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
        }
        let req = axum::http::Request::builder()
            .method("POST")
            .uri("/api/upload")
            .header(
                "content-type",
                format!("multipart/form-data; boundary={BOUNDARY}"),
            )
            .body(axum::body::Body::from(body))
            .unwrap();
        Multipart::from_request(req, &()).await.unwrap()
    }

    async fn save(dir: &Path, name: &str, data: &[u8], max: u64) -> Result<SavedFile, SaveError> {
        let mut mp = multipart(name, data, true).await;
        let mut field = mp.next_field().await.unwrap().unwrap();
        save_field_with(dir, name, &mut field, max, 0).await
    }

    fn incoming_is_empty(dir: &Path) -> bool {
        match std::fs::read_dir(dir.join(INCOMING)) {
            Ok(mut rd) => rd.next().is_none(),
            Err(_) => true,
        }
    }

    fn files_in(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    // ---- saving --------------------------------------------------------------

    #[tokio::test]
    async fn saves_file_with_content_and_motw() {
        let tmp = TempDir::new();
        let saved = save(&tmp.0, "IMG_0001.HEIC", b"hello iphone", 1024)
            .await
            .unwrap();
        assert_eq!(saved.file_name, "IMG_0001.HEIC");
        assert_eq!(saved.size, 12);
        assert_eq!(saved.path, tmp.0.join("IMG_0001.HEIC"));
        assert_eq!(std::fs::read(&saved.path).unwrap(), b"hello iphone");
        assert!(incoming_is_empty(&tmp.0));
        assert!(saved.motw);
        #[cfg(windows)]
        {
            let mut ads = saved.path.as_os_str().to_os_string();
            ads.push(":Zone.Identifier");
            let motw = std::fs::read_to_string(PathBuf::from(ads)).unwrap();
            assert_eq!(
                motw,
                "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=about:internet\r\n"
            );
        }
    }

    #[test]
    fn cleanup_removes_only_old_part_files() {
        let tmp = TempDir::new();
        let incoming = tmp.0.join(INCOMING);
        std::fs::create_dir_all(&incoming).unwrap();
        std::fs::write(incoming.join("abc.part"), b"half").unwrap();
        std::fs::write(incoming.join("keep.txt"), b"x").unwrap();
        std::fs::write(tmp.0.join("done.part"), b"x").unwrap();
        // too young: nothing removed
        assert_eq!(cleanup_stale_parts_in(&tmp.0, Duration::from_secs(3600)), 0);
        assert!(incoming.join("abc.part").exists());
        // old enough
        assert_eq!(cleanup_stale_parts_in(&tmp.0, Duration::ZERO), 1);
        assert!(!incoming.join("abc.part").exists());
        assert!(incoming.join("keep.txt").exists());
        assert!(tmp.0.join("done.part").exists());
        // missing folder: no error
        assert_eq!(cleanup_stale_parts_in(&tmp.0.join("nope"), Duration::ZERO), 0);
    }

    #[tokio::test]
    async fn never_overwrites_and_adds_suffix() {
        let tmp = TempDir::new();
        std::fs::write(tmp.0.join("a.txt"), b"original").unwrap();
        let s1 = save(&tmp.0, "a.txt", b"one", 100).await.unwrap();
        let s2 = save(&tmp.0, "a.txt", b"two", 100).await.unwrap();
        let s3 = save(&tmp.0, "noext", b"x", 100).await.unwrap();
        let s4 = save(&tmp.0, "noext", b"y", 100).await.unwrap();
        assert_eq!(s1.file_name, "a (1).txt");
        assert_eq!(s2.file_name, "a (2).txt");
        assert_eq!(s3.file_name, "noext");
        assert_eq!(s4.file_name, "noext (1)");
        assert_eq!(std::fs::read(tmp.0.join("a.txt")).unwrap(), b"original");
        assert_eq!(std::fs::read(tmp.0.join("a (1).txt")).unwrap(), b"one");
        assert_eq!(std::fs::read(tmp.0.join("a (2).txt")).unwrap(), b"two");
        assert!(incoming_is_empty(&tmp.0));
    }

    #[tokio::test]
    async fn suffix_skips_existing_folder() {
        let tmp = TempDir::new();
        std::fs::create_dir(tmp.0.join("b.txt")).unwrap();
        let s = save(&tmp.0, "b.txt", b"x", 100).await.unwrap();
        assert_eq!(s.file_name, "b (1).txt");
    }

    #[test]
    fn suffix_gives_up_after_999() {
        let tmp = TempDir::new();
        let canon = std::fs::canonicalize(&tmp.0).unwrap();
        std::fs::write(canon.join("f.bin"), b"").unwrap();
        for n in 1..=MAX_SUFFIX {
            std::fs::write(canon.join(format!("f ({n}).bin")), b"").unwrap();
        }
        let part = canon.join("p.part");
        std::fs::write(&part, b"data").unwrap();
        assert!(matches!(
            move_unique(&part, &canon, "f.bin"),
            Err(SaveError::Io(_))
        ));
        assert!(part.exists());
        std::fs::remove_file(canon.join("f (5).bin")).unwrap();
        assert_eq!(move_unique(&part, &canon, "f.bin").unwrap(), "f (5).bin");
    }

    #[tokio::test]
    async fn malicious_name_lands_in_target_dir() {
        let tmp = TempDir::new();
        let s = save(&tmp.0, "..\\..\\evil.lnk", b"x", 100).await.unwrap();
        assert_eq!(s.file_name, "evil.lnk.txt");
        assert_eq!(s.path.parent(), Some(tmp.0.as_path()));
        assert_eq!(files_in(&tmp.0), vec!["evil.lnk.txt".to_string()]);
    }

    #[tokio::test]
    async fn too_large_is_rejected_and_part_removed() {
        let tmp = TempDir::new();
        let r = save(&tmp.0, "big.bin", &[7u8; 100], 10).await;
        assert!(matches!(r, Err(SaveError::TooLarge)));
        assert!(incoming_is_empty(&tmp.0));
        assert!(files_in(&tmp.0).is_empty());
        // exactly at the limit is fine
        let s = save(&tmp.0, "ok.bin", &[7u8; 10], 10).await.unwrap();
        assert_eq!(s.size, 10);
    }

    #[tokio::test]
    async fn aborted_stream_removes_part() {
        let tmp = TempDir::new();
        let mut mp = multipart("cut.jpg", &[1u8; 5000], false).await;
        let mut field = mp.next_field().await.unwrap().unwrap();
        let r = save_field_with(&tmp.0, "cut.jpg", &mut field, 1 << 20, 0).await;
        assert!(matches!(r, Err(SaveError::Aborted)), "{r:?}");
        assert!(incoming_is_empty(&tmp.0));
        assert!(files_in(&tmp.0).is_empty());
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn disk_full_when_reserve_not_met() {
        let tmp = TempDir::new();
        let mut mp = multipart("x.bin", b"abc", true).await;
        let mut field = mp.next_field().await.unwrap().unwrap();
        let r = save_field_with(&tmp.0, "x.bin", &mut field, 100, u64::MAX).await;
        assert!(matches!(r, Err(SaveError::DiskFull)));
        assert!(incoming_is_empty(&tmp.0));
        assert!(files_in(&tmp.0).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn free_space_is_readable() {
        let tmp = TempDir::new();
        let canon = std::fs::canonicalize(&tmp.0).unwrap();
        assert!(free_bytes(&tmp.0).unwrap() > 0);
        assert!(free_bytes(&canon).unwrap() > 0);
    }

    #[test]
    fn motw_on_temp_file() {
        let tmp = TempDir::new();
        let f = tmp.0.join("doc.pdf");
        std::fs::write(&f, b"%PDF").unwrap();
        write_mark_of_the_web(&f).unwrap();
        #[cfg(windows)]
        {
            let mut ads = f.as_os_str().to_os_string();
            ads.push(":Zone.Identifier");
            assert_eq!(std::fs::read_to_string(PathBuf::from(ads)).unwrap(), MOTW);
        }
        // main stream untouched
        assert_eq!(std::fs::read(&f).unwrap(), b"%PDF");
    }

    #[test]
    fn target_folder_must_not_be_a_file() {
        let tmp = TempDir::new();
        let f = tmp.0.join("iSynq");
        std::fs::write(&f, b"").unwrap();
        assert!(matches!(ensure_plain_dir(&f), Err(SaveError::TargetFolder)));
        let d = tmp.0.join("real");
        ensure_plain_dir(&d).unwrap();
        assert!(d.is_dir());
    }

    #[cfg(windows)]
    #[test]
    fn junction_is_refused() {
        let tmp = TempDir::new();
        let real = tmp.0.join("real");
        let link = tmp.0.join("link");
        std::fs::create_dir(&real).unwrap();
        // Junctions need no admin rights; skip if mklink is unavailable.
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&real)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        if !matches!(status, Ok(s) if s.success()) {
            eprintln!("mklink /J nicht möglich, Test übersprungen");
            return;
        }
        assert!(matches!(
            ensure_plain_dir(&link),
            Err(SaveError::TargetFolder)
        ));
        assert!(matches!(
            check_plain_dir(&link),
            Err(SaveError::TargetFolder)
        ));
        let _ = std::fs::remove_dir(&link);
    }

    #[test]
    fn display_texts_have_no_paths() {
        let e = SaveError::Io(io::Error::other("C:\\secret\\path"));
        assert_eq!(e.to_string(), "Datei konnte nicht gespeichert werden");
        assert_eq!(SaveError::TooLarge.to_string(), "Datei ist zu groß");
    }
}
