//! In-app updater: check GitHub Releases and replace the running binary.
//!
//! Users do not need to reinstall via Setup each time — the app downloads the
//! matching portable binary (`opusmail.exe` / `opusmail-linux-x86_64`) and
//! swaps it in place, then restarts.

use crate::error::{Error, Result};
use semver::Version;
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tracing::{info, warn};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

const DEFAULT_OWNER: &str = "fuskeedk";
const DEFAULT_REPO: &str = "ggwp-xrsps-server";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    pub current_version: Version,
    pub latest_version: Version,
    pub release_name: String,
    pub release_notes: String,
    pub asset_name: String,
    pub download_url: String,
    pub html_url: String,
}

#[derive(Debug, Clone)]
pub struct UpdateConfig {
    pub owner: String,
    pub repo: String,
    /// Optional override for tests / private mirrors.
    pub api_base: String,
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self {
            owner: std::env::var("OPUSMAIL_UPDATE_OWNER").unwrap_or_else(|_| DEFAULT_OWNER.into()),
            repo: std::env::var("OPUSMAIL_UPDATE_REPO").unwrap_or_else(|_| DEFAULT_REPO.into()),
            api_base: std::env::var("OPUSMAIL_UPDATE_API")
                .unwrap_or_else(|_| "https://api.github.com".into()),
        }
    }
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    name: Option<String>,
    body: Option<String>,
    html_url: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

/// Preferred portable asset for this platform (not the full Setup installer).
pub fn expected_asset_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "opusmail.exe"
    } else {
        "opusmail-linux-x86_64"
    }
}

pub fn parse_version_tag(tag: &str) -> Result<Version> {
    let cleaned = tag
        .trim()
        .trim_start_matches("opusmail-v")
        .trim_start_matches("opusmail-")
        .trim_start_matches('v');
    Version::parse(cleaned).map_err(|e| Error::Invalid(format!("bad version tag '{tag}': {e}")))
}

pub fn current_version() -> Result<Version> {
    Version::parse(CURRENT_VERSION).map_err(|e| Error::Invalid(format!("bad package version: {e}")))
}

/// Check GitHub Releases for a newer portable binary.
pub fn check_for_update(config: &UpdateConfig) -> Result<Option<UpdateInfo>> {
    let current = current_version()?;
    let url = format!(
        "{}/repos/{}/{}/releases/latest",
        config.api_base.trim_end_matches('/'),
        config.owner,
        config.repo
    );

    let client = reqwest::blocking::Client::builder()
        .user_agent(format!("OpusMail/{CURRENT_VERSION}"))
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| Error::Other(anyhow::anyhow!(e)))?;

    let response = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .map_err(|e| Error::Other(anyhow::anyhow!("update check failed: {e}")))?;

    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(Error::Other(anyhow::anyhow!(
            "update check HTTP {}",
            response.status()
        )));
    }

    let release: GhRelease = response
        .json()
        .map_err(|e| Error::Other(anyhow::anyhow!("parse release: {e}")))?;

    if release.draft || release.prerelease {
        return Ok(None);
    }

    select_update_from_release(&release, current)
}

fn select_update_from_release(release: &GhRelease, current: Version) -> Result<Option<UpdateInfo>> {
    let latest = parse_version_tag(&release.tag_name)?;
    if latest <= current {
        return Ok(None);
    }

    let want = expected_asset_name();
    let asset = release
        .assets
        .iter()
        .find(|a| a.name == want)
        .ok_or_else(|| {
            Error::NotFound(format!(
                "release {} has no asset named {want}",
                release.tag_name
            ))
        })?;

    Ok(Some(UpdateInfo {
        current_version: current,
        latest_version: latest,
        release_name: release
            .name
            .clone()
            .unwrap_or_else(|| release.tag_name.clone()),
        release_notes: release.body.clone().unwrap_or_default(),
        asset_name: asset.name.clone(),
        download_url: asset.browser_download_url.clone(),
        html_url: release.html_url.clone(),
    }))
}

/// Download the update asset next to the running executable.
pub fn download_update(info: &UpdateInfo) -> Result<PathBuf> {
    let current_exe = std::env::current_exe().map_err(Error::Io)?;
    let dir = current_exe
        .parent()
        .ok_or_else(|| Error::Invalid("current exe has no parent directory".into()))?;

    let staged = dir.join(format!(".opusmail-update-{}", info.latest_version));
    // Keep platform extension on Windows so the OS treats it as executable.
    let staged = if cfg!(target_os = "windows") {
        staged.with_extension("exe")
    } else {
        staged
    };

    info!(url = %info.download_url, dest = %staged.display(), "downloading update");

    let client = reqwest::blocking::Client::builder()
        .user_agent(format!("OpusMail/{CURRENT_VERSION}"))
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .map_err(|e| Error::Other(anyhow::anyhow!(e)))?;

    let bytes = client
        .get(&info.download_url)
        .send()
        .map_err(|e| Error::Other(anyhow::anyhow!("download failed: {e}")))?
        .error_for_status()
        .map_err(|e| Error::Other(anyhow::anyhow!("download HTTP error: {e}")))?
        .bytes()
        .map_err(|e| Error::Other(anyhow::anyhow!("download body: {e}")))?;

    if bytes.len() < 1024 {
        return Err(Error::Invalid(format!(
            "downloaded update looks too small ({} bytes)",
            bytes.len()
        )));
    }

    fs::write(&staged, &bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&staged)?.permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&staged, perms)?;
    }

    Ok(staged)
}

/// Replace the running binary with `staged` and restart OpusMail.
///
/// On Windows a helper script performs the swap after this process exits.
/// On Unix the binary is replaced via rename (safe while running) and the new
/// process is spawned before exit.
pub fn apply_update_and_restart(staged: &Path) -> Result<()> {
    let current_exe = std::env::current_exe().map_err(Error::Io)?;
    let current_exe = fs::canonicalize(&current_exe).unwrap_or(current_exe);

    if !staged.exists() {
        return Err(Error::NotFound(format!(
            "staged update missing: {}",
            staged.display()
        )));
    }

    #[cfg(target_os = "windows")]
    {
        apply_windows(&current_exe, staged)?;
    }
    #[cfg(not(target_os = "windows"))]
    {
        apply_unix(&current_exe, staged)?;
    }

    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn apply_unix(current_exe: &Path, staged: &Path) -> Result<()> {
    let backup = current_exe.with_extension("bak");
    let _ = fs::remove_file(&backup);
    fs::rename(current_exe, &backup).map_err(Error::Io)?;
    if let Err(e) = fs::rename(staged, current_exe) {
        // Try to restore backup.
        let _ = fs::rename(&backup, current_exe);
        return Err(Error::Io(e));
    }
    let _ = fs::remove_file(&backup);

    Command::new(current_exe).spawn().map_err(Error::Io)?;
    info!("update applied; restarting");
    std::process::exit(0);
}

#[cfg(target_os = "windows")]
fn apply_windows(current_exe: &Path, staged: &Path) -> Result<()> {
    let dir = current_exe
        .parent()
        .ok_or_else(|| Error::Invalid("exe parent missing".into()))?;
    let helper = dir.join("opusmail-update.cmd");
    let backup = current_exe.with_extension("exe.bak");

    // cmd script: wait for process exit, swap files, relaunch, cleanup.
    let script = format!(
        "@echo off\r\n\
         setlocal\r\n\
         timeout /t 2 /nobreak >nul\r\n\
         move /Y \"{cur}\" \"{bak}\"\r\n\
         move /Y \"{staged}\" \"{cur}\"\r\n\
         start \"\" \"{cur}\"\r\n\
         del \"{bak}\" >nul 2>&1\r\n\
         del \"%~f0\"\r\n",
        cur = current_exe.display(),
        bak = backup.display(),
        staged = staged.display(),
    );
    fs::write(&helper, script)?;

    Command::new("cmd")
        .args(["/C", &helper.to_string_lossy()])
        .spawn()
        .map_err(Error::Io)?;

    info!("update helper launched; exiting for binary swap");
    std::process::exit(0);
}

/// High-level: check → download → apply/restart. Returns Ok(None) if up to date.
pub fn update_now(config: &UpdateConfig) -> Result<Option<UpdateInfo>> {
    let Some(info) = check_for_update(config)? else {
        return Ok(None);
    };
    warn!(
        from = %info.current_version,
        to = %info.latest_version,
        "applying OpusMail update"
    );
    let staged = download_update(&info)?;
    apply_update_and_restart(&staged)?;
    Ok(Some(info))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_release_json(tag: &str, asset: &str) -> GhRelease {
        GhRelease {
            tag_name: tag.into(),
            name: Some(format!("OpusMail {tag}")),
            body: Some("fixes".into()),
            html_url: "https://github.com/example/repo/releases/tag/x".into(),
            draft: false,
            prerelease: false,
            assets: vec![GhAsset {
                name: asset.into(),
                browser_download_url: format!("https://example.com/{asset}"),
            }],
        }
    }

    #[test]
    fn parses_version_tags() {
        assert_eq!(parse_version_tag("v0.2.0").unwrap(), Version::new(0, 2, 0));
        assert_eq!(
            parse_version_tag("opusmail-v1.0.0").unwrap(),
            Version::new(1, 0, 0)
        );
    }

    #[test]
    fn detects_newer_release() {
        let current = Version::new(0, 1, 0);
        let release = sample_release_json("v0.2.0", expected_asset_name());
        let info = select_update_from_release(&release, current)
            .unwrap()
            .expect("update");
        assert_eq!(info.latest_version, Version::new(0, 2, 0));
        assert_eq!(info.asset_name, expected_asset_name());
    }

    #[test]
    fn ignores_same_or_older() {
        let current = Version::new(0, 2, 0);
        let release = sample_release_json("v0.2.0", expected_asset_name());
        assert!(select_update_from_release(&release, current)
            .unwrap()
            .is_none());
    }

    #[test]
    fn errors_when_asset_missing() {
        let current = Version::new(0, 1, 0);
        let release = sample_release_json("v0.2.0", "wrong-name.bin");
        assert!(select_update_from_release(&release, current).is_err());
    }
}
