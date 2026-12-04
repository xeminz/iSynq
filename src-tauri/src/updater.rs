//! Update check and install via GitHub Releases.
//!
//! - Check: `GET api.github.com/repos/xeminz/iSynq/releases/latest`, compare the tag with
//!   the running version.
//! - Install: download the NSIS installer of that release (only from the repo's own
//!   release-download URL), verify its SHA-256 against the `digest` GitHub reports for the
//!   asset, start it via ShellExecute (so Windows can show the UAC prompt) and quit, so the
//!   installer can replace the running files.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;
use tokio::io::AsyncWriteExt;

const LATEST_API: &str = "https://api.github.com/repos/xeminz/iSynq/releases/latest";
const DOWNLOAD_PREFIX: &str = "https://github.com/xeminz/iSynq/releases/download/";
const MAX_INSTALLER_BYTES: u64 = 200 * 1024 * 1024;

static INSTALLING: AtomicBool = AtomicBool::new(false);

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize, Clone)]
struct Asset {
    name: String,
    size: u64,
    browser_download_url: String,
    #[serde(default)]
    digest: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current: String,
    pub latest: String,
    pub available: bool,
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// "v1.2.3" / "1.2.3" -> (1, 2, 3). Pre-release or malformed tags -> None.
fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let v = v.strip_prefix('v').unwrap_or(v);
    let mut parts = v.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

/// The x64 NSIS installer of the release, only if it is served from this repo's
/// release-download URL for exactly this tag.
fn installer_asset(release: &Release) -> Option<&Asset> {
    let prefix = format!("{DOWNLOAD_PREFIX}{}/", release.tag_name);
    release.assets.iter().find(|a| {
        a.name.starts_with("iSynq_")
            && a.name.ends_with("_x64-setup.exe")
            && !a.name.contains(['/', '\\'])
            && a.browser_download_url == format!("{prefix}{}", a.name)
    })
}

/// "sha256:<64 hex>" -> lowercase hex.
fn expected_sha256(digest: Option<&str>) -> Option<String> {
    let hex = digest?.strip_prefix("sha256:")?;
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| hex.to_ascii_lowercase())
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(concat!("iSynq-Updater/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .https_only(true)
        .build()
        .map_err(|e| {
            tracing::warn!("http client: {e}");
            "Update-Prüfung nicht möglich.".to_string()
        })
}

async fn fetch_latest(client: &reqwest::Client) -> Result<Release, String> {
    let offline = || "Keine Verbindung zu GitHub. Bist du online?".to_string();
    let resp = client
        .get(LATEST_API)
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| {
            tracing::warn!("update check: {e}");
            offline()
        })?;
    if !resp.status().is_success() {
        tracing::warn!("update check: HTTP {}", resp.status());
        return Err("GitHub hat nicht geantwortet. Versuch es später noch einmal.".to_string());
    }
    let release: Release = resp.json().await.map_err(|e| {
        tracing::warn!("update check: bad JSON: {e}");
        "Antwort von GitHub nicht lesbar.".to_string()
    })?;
    if release.draft || release.prerelease {
        return Err("Keine fertige Version gefunden.".to_string());
    }
    Ok(release)
}

pub async fn check() -> Result<UpdateInfo, String> {
    let release = fetch_latest(&client()?).await?;
    let latest = release.tag_name.trim_start_matches('v').to_string();
    Ok(UpdateInfo {
        current: current_version().to_string(),
        available: is_newer(&release.tag_name, current_version()) && installer_asset(&release).is_some(),
        latest,
    })
}

pub async fn install(app: &AppHandle) -> Result<(), String> {
    if INSTALLING.swap(true, Ordering::SeqCst) {
        return Err("Das Update läuft schon.".to_string());
    }
    let result = download_and_start(app).await;
    if result.is_err() {
        INSTALLING.store(false, Ordering::SeqCst);
    }
    result
}

async fn download_and_start(app: &AppHandle) -> Result<(), String> {
    let client = client()?;
    let release = fetch_latest(&client).await?;
    if !is_newer(&release.tag_name, current_version()) {
        return Err("Du hast schon die neueste Version.".to_string());
    }
    let asset = installer_asset(&release)
        .ok_or_else(|| "In der neuen Version fehlt der Installer.".to_string())?
        .clone();
    let expected = expected_sha256(asset.digest.as_deref())
        .ok_or_else(|| "Der Installer hat keine Prüfsumme. Lade ihn von der Website.".to_string())?;
    if asset.size == 0 || asset.size > MAX_INSTALLER_BYTES {
        return Err("Der Installer hat eine ungültige Größe.".to_string());
    }

    let dir = std::env::temp_dir().join("iSynq-update");
    tokio::fs::create_dir_all(&dir).await.map_err(|e| {
        tracing::warn!("update dir: {e}");
        "Kein Platz für den Download.".to_string()
    })?;
    let target = dir.join(&asset.name);
    let part = dir.join(format!("{}.part", asset.name));
    let downloaded = download(&client, &asset, &part, &expected).await;
    if let Err(e) = downloaded {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(e);
    }
    let _ = tokio::fs::remove_file(&target).await;
    tokio::fs::rename(&part, &target).await.map_err(|e| {
        tracing::warn!("update rename: {e}");
        "Download konnte nicht gespeichert werden.".to_string()
    })?;

    start_installer(app, &target)?;
    // Give ShellExecute a moment, then quit so the installer can replace the files.
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        app.exit(0);
    });
    Ok(())
}

async fn download(client: &reqwest::Client, asset: &Asset, part: &Path, expected: &str) -> Result<(), String> {
    let failed = || "Download abgebrochen. Versuch es noch einmal.".to_string();
    let mut resp = client
        .get(&asset.browser_download_url)
        .timeout(Duration::from_secs(10 * 60))
        .send()
        .await
        .map_err(|e| {
            tracing::warn!("update download: {e}");
            failed()
        })?;
    if !resp.status().is_success() {
        tracing::warn!("update download: HTTP {}", resp.status());
        return Err(failed());
    }
    let mut file = tokio::fs::File::create(part).await.map_err(|e| {
        tracing::warn!("update file: {e}");
        "Download konnte nicht gespeichert werden.".to_string()
    })?;
    let mut hasher = Sha256::new();
    let mut total: u64 = 0;
    while let Some(chunk) = resp.chunk().await.map_err(|e| {
        tracing::warn!("update download: {e}");
        failed()
    })? {
        total += chunk.len() as u64;
        if total > asset.size {
            return Err("Der Download ist größer als angekündigt.".to_string());
        }
        hasher.update(&chunk);
        file.write_all(&chunk).await.map_err(|_| failed())?;
    }
    file.flush().await.map_err(|_| failed())?;
    drop(file);
    if total != asset.size {
        return Err(failed());
    }
    let actual = hex(&hasher.finalize());
    if actual != expected {
        tracing::warn!("update: sha256 mismatch ({actual} != {expected})");
        return Err("Prüfsumme stimmt nicht. Das Update wurde nicht gestartet.".to_string());
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn start_installer(app: &AppHandle, path: &Path) -> Result<(), String> {
    app.opener()
        .open_path(path.to_string_lossy(), None::<&str>)
        .map_err(|e| {
            tracing::warn!("update start: {e}");
            "Installer konnte nicht gestartet werden.".to_string()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(name: &str, url: &str) -> Asset {
        Asset { name: name.into(), size: 1, browser_download_url: url.into(), digest: None }
    }

    #[test]
    fn versions() {
        assert!(is_newer("v0.1.2", "0.1.1"));
        assert!(is_newer("v0.2.0", "0.1.9"));
        assert!(is_newer("v1.0.0", "0.9.9"));
        assert!(!is_newer("v0.1.1", "0.1.1"));
        assert!(!is_newer("v0.1.0", "0.1.1"));
        assert!(!is_newer("v0.2.0-beta.1", "0.1.1"));
        assert!(!is_newer("garbage", "0.1.1"));
    }

    #[test]
    fn picks_only_own_installer() {
        let ok = "https://github.com/xeminz/iSynq/releases/download/v0.1.2/iSynq_0.1.2_x64-setup.exe";
        let r = Release {
            tag_name: "v0.1.2".into(),
            draft: false,
            prerelease: false,
            assets: vec![
                asset("iSynq-setup.exe", "https://github.com/xeminz/iSynq/releases/download/v0.1.2/iSynq-setup.exe"),
                asset("iSynq_0.1.2_x64-setup.exe", "https://evil.example/iSynq_0.1.2_x64-setup.exe"),
                asset("iSynq_0.1.2_x64-setup.exe", ok),
            ],
        };
        assert_eq!(installer_asset(&r).unwrap().browser_download_url, ok);

        let other_tag = Release {
            tag_name: "v0.1.3".into(),
            draft: false,
            prerelease: false,
            assets: vec![asset("iSynq_0.1.2_x64-setup.exe", ok)],
        };
        assert!(installer_asset(&other_tag).is_none());
    }

    /// Talks to the real GitHub: `cargo test updater -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore]
    async fn live_check_and_verified_download() {
        let info = check().await.expect("check");
        println!("current {} latest {} available {}", info.current, info.latest, info.available);

        let ok = "https://github.com/xeminz/iSynq/releases/download/v0.1.0/iSynq_0.1.0_x64-setup.exe";
        let mut a = Asset {
            name: "iSynq_0.1.0_x64-setup.exe".into(),
            size: 2_889_471,
            browser_download_url: ok.into(),
            digest: Some("sha256:c31b1c3a8f6b6b72d3895598eb404439f07a4dcfde2407db6373156c68596704".into()),
        };
        let part = std::env::temp_dir().join("isynq-updater-test.part");
        let expected = expected_sha256(a.digest.as_deref()).unwrap();
        download(&client().unwrap(), &a, &part, &expected).await.expect("verified download");

        a.digest = Some(format!("sha256:{}", "0".repeat(64)));
        let wrong = expected_sha256(a.digest.as_deref()).unwrap();
        let err = download(&client().unwrap(), &a, &part, &wrong).await.unwrap_err();
        assert!(err.contains("Prüfsumme"), "{err}");
        let _ = std::fs::remove_file(&part);
    }

    #[test]
    fn digest_parsing() {
        let h = "C31B1C3A8F6B6B72D3895598EB404439F07A4DCFDE2407DB6373156C68596704";
        assert_eq!(expected_sha256(Some(&format!("sha256:{h}"))).unwrap(), h.to_ascii_lowercase());
        assert!(expected_sha256(Some("sha1:abc")).is_none());
        assert!(expected_sha256(Some("sha256:xyz")).is_none());
        assert!(expected_sha256(None).is_none());
    }
}
