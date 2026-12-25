//! Automatic version checking and self-update.
//!
//! A background thread queries the latest stable 1.x version on crates.io,
//! compares it against the compiled-in [`APP_VERSION`], and — when a newer
//! release exists and the binary was not installed via a package manager —
//! downloads the matching platform asset from the GitHub release page
//! (`.../releases/download/v{version}/{asset}`), verifies its SHA-256
//! against the published `.sha256` sidecar, stages the replacement, and
//! spawns a detached updater that swaps in the new binary once this process
//! exits.

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};

use serde::Deserialize;

use crate::{
    infrastructure::support::net,
    presentation::model::{message::BackendResult, MusicPlayer},
    util::version_gt,
};

/// Current app version (from `Cargo.toml` at compile time).
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// GitHub repository hosting the release binaries.
const GITHUB_REPO: &str = "GooseOb/music_plr";

/// Crate name on crates.io, the source of truth for the latest version.
const CRATES_IO_NAME: &str = "goosemusic";

/// Live status of the version-check / update pipeline for this session,
/// surfaced by the Settings `Updates` section and the update-toast logic.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum UpdateStatus {
    #[default]
    Unchecked,
    Checking,
    UpToDate,
    Available {
        version: String,
        release_url: String,
        asset_url: String,
    },
    /// `progress` is `(downloaded, total)` in bytes.
    Updating {
        progress: (u64, u64),
    },
    /// The update was downloaded and staged; the app is about to restart.
    UpdateApplied {
        version: String,
    },
    Error(String),
    /// Installed via a package manager — can't self-update.
    PackageManaged,
}

/// Outcome of a background version check, delivered as
/// [`BackendResult::VersionChecked`](crate::presentation::model::message::BackendResult).
#[derive(Debug, Clone)]
pub enum VersionCheckOutcome {
    /// Installed via a package manager — can't self-update.
    PackageManaged,
    /// No newer stable version on crates.io.
    UpToDate,
    Available {
        version: String,
        release_url: String,
        asset_url: String,
    },
}

/// Check whether the running binary can be replaced — i.e. whether we have
/// write access to the directory containing it. This is a direct permission
/// test instead of a path-based guess: it correctly catches package-managed
/// installs (read-only dirs), read-only filesystems, and any other scenario
/// where the user can't write the new binary.
pub fn can_self_update() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let dir = exe.parent().unwrap_or_else(|| std::path::Path::new("."));

    // Probe by creating and removing a small temp file in the exe directory.
    let probe = dir.join(format!(".goosemusic_write_test_{}", std::process::id()));
    std::fs::write(&probe, []).is_ok() && std::fs::remove_file(&probe).is_ok()
}

/// Minimal crates.io response shape: one entry per published version.
#[derive(Deserialize)]
struct CratesIoVersionsResponse {
    versions: Vec<CratesIoVersion>,
}

#[derive(Deserialize)]
struct CratesIoVersion {
    num: String,
    yanked: bool,
}

/// Release page URL for a bare version, e.g. `.../releases/tag/v1.2.3`.
fn release_url(version: &str) -> String {
    format!("https://github.com/{GITHUB_REPO}/releases/tag/v{version}")
}

/// Predictable download URL for this platform's asset in release `v{version}`,
/// served from the GitHub release page.
fn constructed_asset_url(version: &str) -> String {
    format!(
        "https://github.com/{GITHUB_REPO}/releases/download/v{version}/{}",
        asset_name()
    )
}

/// Parse a three-part semver string (`major.minor.patch`, ignoring any
/// prerelease/build suffix). Returns `None` for anything else, including
/// two-part or prerelease-only numbers.
fn parse_semver(s: &str) -> Option<(u32, u32, u32)> {
    let core = s.split(['-', '+']).next().unwrap_or(s);
    let mut parts = core.split('.');
    let (major, minor, patch) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    Some((
        major.parse().ok()?,
        minor.parse().ok()?,
        patch.parse().ok()?,
    ))
}

/// Query crates.io for the latest stable, non-yanked release on the same
/// major line as the running binary (a fresh 2.x must not be offered to 1.x
/// installs — switching majors is a separate, manual decision).
fn fetch_latest_version() -> Result<String, String> {
    let url = format!("https://crates.io/api/v1/crates/{CRATES_IO_NAME}/versions");
    let mut resp = net::agent()
        .get(&url)
        .header("User-Agent", net::user_agent())
        .call()
        .map_err(|e| format!("Version check request failed: {e}"))?;
    let parsed: CratesIoVersionsResponse = resp
        .body_mut()
        .read_json()
        .map_err(|e| format!("Failed to parse crates.io response: {e}"))?;
    let current = parse_semver(APP_VERSION)
        .ok_or_else(|| format!("unknown current version {APP_VERSION}"))?;
    let latest = parsed
        .versions
        .iter()
        .filter(|v| !v.yanked)
        .filter_map(|v| parse_semver(&v.num))
        .filter(|(major, ..)| *major == current.0)
        .max();
    latest
        .map(|(a, b, c)| format!("{a}.{b}.{c}"))
        .ok_or_else(|| "crates.io returned no valid 1.x version".to_string())
}

/// Parse a `sha256sum` sidecar body (`<hex>  <filename>` or bare hex) into the
/// expected digest. Rejects anything that isn't 64 hex characters.
fn parse_sha256_sidecar(body: &str) -> Result<String, String> {
    let hex = body.split_whitespace().next().unwrap_or("").to_lowercase();
    if net::is_sha256_hex(&hex) {
        Ok(hex)
    } else {
        Err("Release checksum file is invalid".to_string())
    }
}

/// Fetch the `.sha256` sidecar published next to the release asset. A `404`
/// means the release has no binary for this platform.
fn fetch_expected_sha256(asset_url: &str) -> Result<String, String> {
    let url = format!("{asset_url}.sha256");
    let resp = net::agent()
        .get(&url)
        .header("User-Agent", net::user_agent())
        .call()
        .map_err(|e| match e {
            ureq::Error::StatusCode(404) => {
                format!(
                    "No sha256 checksum file found for this platform ({})",
                    asset_name()
                )
            }
            _ => format!("Checksum download failed: {e}"),
        })?;
    let body =
        net::read_body(resp, |_, _| {}).map_err(|e| format!("Checksum download failed: {e}"))?;
    parse_sha256_sidecar(&String::from_utf8_lossy(&body))
}

/// Release asset filename for the current compilation target, e.g.
/// `goosemusic-x86_64-unknown-linux-gnu.tar.gz`.
fn asset_name() -> &'static str {
    #[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
    {
        "goosemusic-x86_64-unknown-linux-gnu.tar.gz"
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64", target_env = "gnu"))]
    {
        "goosemusic-aarch64-unknown-linux-gnu.tar.gz"
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "goosemusic-x86_64-pc-windows-msvc.zip"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "goosemusic-x86_64-apple-darwin.tar.gz"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "goosemusic-aarch64-apple-darwin.tar.gz"
    }
    #[cfg(not(any(
        all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"),
        all(target_os = "linux", target_arch = "aarch64", target_env = "gnu"),
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64"),
    )))]
    {
        "goosemusic-unknown"
    }
}

/// Spawn a detached thread that queries crates.io for the latest stable
/// version on the current major line, compares it against [`APP_VERSION`],
/// and reports the outcome through `tx` as
/// [`BackendResult::VersionChecked`]. The asset URL is
/// constructed from the version and the current platform.
pub fn spawn_version_check(tx: tokio::sync::mpsc::UnboundedSender<BackendResult>) {
    std::thread::spawn(move || {
        if !can_self_update() {
            let _ = tx.send(BackendResult::VersionChecked(Ok(
                VersionCheckOutcome::PackageManaged,
            )));
            return;
        }

        let result: Result<VersionCheckOutcome, String> = (|| {
            let latest = fetch_latest_version()?;

            if !version_gt(&latest, APP_VERSION) {
                return Ok(VersionCheckOutcome::UpToDate);
            }

            Ok(VersionCheckOutcome::Available {
                release_url: release_url(&latest),
                asset_url: constructed_asset_url(&latest),
                version: latest,
            })
        })();

        let _ = tx.send(BackendResult::VersionChecked(result));
    });
}

/// Spawn a detached thread that downloads the release asset, verifies it,
/// extracts the binary, stages it next to the current executable, and spawns
/// a detached updater helper. Progress is reported through `tx` as
/// [`BackendResult::UpdateProgress`] and completion as
/// [`BackendResult::UpdateComplete`].
pub fn spawn_update_download(
    tx: tokio::sync::mpsc::UnboundedSender<BackendResult>,
    asset_url: String,
    version: String,
) {
    std::thread::spawn(move || {
        let result: Result<String, String> = download_and_staged_apply(&asset_url, {
            let tx = tx.clone();
            move |downloaded, total| {
                let _ = tx.send(BackendResult::UpdateProgress(downloaded, total));
            }
        })
        .map(|()| version);
        let _ = tx.send(BackendResult::UpdateComplete(result));
    });
}

/// Recursively search `dir` for an executable file named `goosemusic` (or
/// `goosemusic.exe` on Windows). Returns the first match found.
fn find_binary_in_dir(dir: &std::path::Path) -> Option<std::path::PathBuf> {
    let target = if cfg!(windows) {
        "goosemusic.exe"
    } else {
        "goosemusic"
    };
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && path.file_name().is_some_and(|n| n == target) {
                return Some(path);
            }
            if path.is_dir() {
                stack.push(path);
            }
        }
    }
    None
}

/// Create a fresh directory under the system temp dir with a unique name and
/// user-only permissions, retrying on the unlikely name collision.
fn create_private_dir(prefix: &str) -> std::io::Result<std::path::PathBuf> {
    let base = std::env::temp_dir();
    for attempt in 0..100u32 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let path = base.join(format!("{prefix}-{}-{nanos}-{attempt}", std::process::id()));
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = std::fs::DirBuilder::new();
            builder.mode(0o700);
            builder
        };
        #[cfg(not(unix))]
        let builder = std::fs::DirBuilder::new();
        match builder.create(&path) {
            Ok(()) => {
                #[cfg(unix)]
                {
                    if let Err(error) =
                        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o700))
                    {
                        let _ = std::fs::remove_dir(&path);
                        return Err(error);
                    }
                }
                return Ok(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not create a unique temporary directory",
    ))
}

/// Fetch sidecar → download → verify SHA-256 → extract → stage → spawn
/// updater. On success the updater has been spawned and the app should exit.
fn download_and_staged_apply(
    url: &str,
    progress: impl Fn(u64, u64) + Send + 'static,
) -> std::result::Result<(), String> {
    let expected_sha256 = fetch_expected_sha256(url)?;

    let resp = net::download_agent()
        .get(url)
        .header("User-Agent", net::user_agent())
        .call()
        .map_err(|e| match e {
            ureq::Error::StatusCode(404) => {
                format!("No binary asset for this platform ({})", asset_name())
            }
            _ => format!("Download request failed: {e}"),
        })?;
    let bytes = net::read_body(resp, progress).map_err(|e| format!("Download read failed: {e}"))?;

    let actual = net::sha256(&bytes);
    if actual != expected_sha256 {
        return Err(format!(
            "Checksum mismatch — expected {expected_sha256}, got {actual}"
        ));
    }

    let exe = std::env::current_exe().map_err(|e| format!("Cannot resolve exe path: {e}"))?;
    let exe_dir = exe.parent().unwrap_or_else(|| std::path::Path::new("."));

    let temp_base = create_private_dir("goosemusic-update")
        .map_err(|e| format!("Cannot create temp dir: {e}"))?;

    let outcome = (|| -> std::result::Result<(), String> {
        let archive_path = temp_base.join(asset_name());
        {
            use std::io::Write as _;
            let mut archive = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&archive_path)
                .map_err(|e| format!("Cannot create archive: {e}"))?;
            archive
                .write_all(&bytes)
                .map_err(|e| format!("Cannot write archive: {e}"))?;
        }
        if !archive_path.is_file() {
            return Err(format!(
                "Archive is not a regular file: {}",
                archive_path.display()
            ));
        }

        let extract_dir = temp_base.join("extracted");
        std::fs::create_dir(&extract_dir).map_err(|e| format!("Cannot create extract dir: {e}"))?;

        let mut tar = Command::new("tar");
        tar.arg("xf").arg(&archive_path).arg("-C").arg(&extract_dir);
        #[cfg(target_os = "linux")]
        tar.arg("--no-same-owner").arg("--no-same-permissions");
        let status = tar
            .status()
            .map_err(|e| format!("Extraction failed: {e}"))?;
        if !status.success() {
            return Err("Extraction failed".to_string());
        }

        let binary_name = if cfg!(windows) {
            "goosemusic.exe"
        } else {
            "goosemusic"
        };
        let mut new_binary = extract_dir.join(binary_name);
        if !new_binary.exists() {
            new_binary = find_binary_in_dir(&extract_dir)
                .ok_or_else(|| "No binary found in archive".to_string())?;
        }
        if !new_binary.is_file() {
            return Err(format!(
                "Extracted path is not a regular file: {}",
                new_binary.display()
            ));
        }

        let staging_name = if cfg!(windows) {
            "goosemusic.updating.exe"
        } else {
            "goosemusic.updating"
        };
        let staged = exe_dir.join(staging_name);
        std::fs::copy(&new_binary, &staged).map_err(|e| format!("Cannot stage new binary: {e}"))?;

        #[cfg(unix)]
        {
            std::fs::set_permissions(&staged, PermissionsExt::from_mode(0o755))
                .map_err(|e| format!("Cannot set permissions: {e}"))?;
        }

        spawn_updater(std::process::id(), &exe, &staged)
            .map_err(|e| format!("Cannot spawn updater: {e}"))
    })();

    let _ = std::fs::remove_dir_all(&temp_base);
    outcome
}

/// Write a small updater script into a private temp directory and spawn it
/// detached. The updater waits for `pid` to exit, then moves the staged binary
/// over the real one and relaunches. Paths are passed as arguments, never
/// interpolated into the script text.
fn spawn_updater(
    pid: u32,
    old: &std::path::Path,
    new: &std::path::Path,
) -> std::result::Result<(), std::io::Error> {
    let helper_dir = create_private_dir("goosemusic-updater")?;
    let outcome = (|| -> std::result::Result<(), std::io::Error> {
        #[cfg(unix)]
        {
            let script = include_str!("./updater.sh").replace("{PID}", &pid.to_string());
            let helper = helper_dir.join("updater.sh");
            std::fs::write(&helper, script)?;
            std::fs::set_permissions(&helper, PermissionsExt::from_mode(0o700))?;
            Command::new(&helper)
                .arg(old)
                .arg(new)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
        }

        #[cfg(windows)]
        {
            let script = include_str!("./updater.bat").replace("{PID}", &pid.to_string());
            let helper = helper_dir.join("updater.bat");
            std::fs::write(&helper, script)?;
            Command::new(&helper)
                .arg(old)
                .arg(new)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
        }

        Ok(())
    })();

    if outcome.is_err() {
        let _ = std::fs::remove_dir_all(&helper_dir);
    }
    outcome
}

/// Remove a stale `goosemusic.updating` file left by a previous failed/cancelled
/// update, so it doesn't interfere with the next launch.
pub fn cleanup_stale_update() {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for name in ["goosemusic.updating", "goosemusic.updating.exe"] {
                let _ = std::fs::remove_file(dir.join(name));
            }
        }
    }
}

impl MusicPlayer {
    /// Begin a background version check. Idempotent while a check or update is
    /// already in flight; a `PackageManaged` status short-circuits.
    pub fn check_for_updates(&mut self) {
        if matches!(
            self.update_status,
            UpdateStatus::Checking | UpdateStatus::Updating { .. } | UpdateStatus::PackageManaged
        ) {
            return;
        }
        self.update_status = UpdateStatus::Checking;
        let tx = self.result_tx.clone();
        crate::presentation::features::updates::spawn_version_check(tx);
    }

    /// Download, verify, and stage the available update, then signal the app
    /// to restart.
    pub fn start_update(&mut self) {
        let (asset_url, version) = match &self.update_status {
            UpdateStatus::Available {
                version, asset_url, ..
            } => (asset_url.clone(), version.clone()),
            _ => return,
        };
        self.update_status = UpdateStatus::Updating { progress: (0, 0) };
        let tx = self.result_tx.clone();
        std::thread::spawn(move || {
            crate::presentation::features::updates::spawn_update_download(tx, asset_url, version);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crates_response_parses_versions() {
        let body = r#"{"versions": [{"num": "1.3.5", "yanked": false}, {"num": "2.0.0", "yanked": true}]}"#;
        let parsed: CratesIoVersionsResponse = serde_json::from_str(body).unwrap();
        assert_eq!(parsed.versions.len(), 2);
        assert_eq!(parsed.versions[0].num, "1.3.5");
        assert!(parsed.versions[1].yanked);
    }

    #[test]
    fn parse_semver_handles_core_and_suffixes() {
        assert_eq!(parse_semver("1.4.1"), Some((1, 4, 1)));
        assert_eq!(parse_semver("1.4.1-rc1"), Some((1, 4, 1)));
        assert_eq!(parse_semver("1.4.1+build"), Some((1, 4, 1)));
        assert_eq!(parse_semver("1.4"), None);
        assert_eq!(parse_semver("1.4.a"), None);
        assert!(parse_semver("alpha").is_none());
    }

    #[test]
    fn version_selection_keeps_current_major() {
        let current_major = parse_semver(APP_VERSION).unwrap().0;
        let picks = |nums: &[&str]| -> Option<(u32, u32, u32)> {
            nums.iter()
                .filter_map(|n| parse_semver(n))
                .filter(|(major, ..)| *major == current_major)
                .max()
        };
        assert_eq!(
            picks(&["2.0.0", "1.4.1", "1.4.0", "0.9.9"]),
            Some((1, 4, 1))
        );
        assert_eq!(picks(&["2.0.0", "1.4.1-rc2"]), Some((1, 4, 1)));
        assert_eq!(picks(&["2.1.0"]), None);
    }

    #[test]
    fn constructed_urls_follow_release_layout() {
        let asset_url = constructed_asset_url("1.3.6");
        assert_eq!(
            asset_url,
            format!(
                "https://github.com/GooseOb/music_plr/releases/download/v1.3.6/{}",
                asset_name()
            )
        );
        assert_eq!(
            release_url("1.3.6"),
            "https://github.com/GooseOb/music_plr/releases/tag/v1.3.6"
        );
    }

    #[test]
    fn sidecar_parses_sha256sum_format() {
        let hex = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert_eq!(
            parse_sha256_sidecar(&format!("{hex}  goosemusic-x.tar.gz\n")).unwrap(),
            hex
        );
        assert_eq!(parse_sha256_sidecar(&format!("{hex}\n")).unwrap(), hex);
        assert_eq!(parse_sha256_sidecar(&hex.to_uppercase()).unwrap(), hex);
    }

    #[test]
    fn sidecar_rejects_garbage() {
        assert!(parse_sha256_sidecar("").is_err());
        assert!(parse_sha256_sidecar("not-a-checksum\n").is_err());
        assert!(parse_sha256_sidecar("abc123  file.tar.gz\n").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn private_temp_dirs_are_unique_and_user_only() {
        use std::os::unix::fs::PermissionsExt as _;

        let first = create_private_dir("goosemusic-test").unwrap();
        let second = create_private_dir("goosemusic-test").unwrap();
        assert_ne!(first, second);
        let mode = std::fs::metadata(&first).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        std::fs::remove_dir_all(&first).unwrap();
        std::fs::remove_dir_all(&second).unwrap();
    }

    #[test]
    fn updater_scripts_take_paths_as_arguments() {
        let sh = include_str!("./updater.sh");
        let bat = include_str!("./updater.bat");
        for script in [sh, bat] {
            assert!(!script.contains("{OLD}"));
            assert!(!script.contains("{NEW}"));
        }
        assert!(sh.contains("old=\"$1\""));
        assert!(sh.contains("new=\"$2\""));
        assert!(sh.contains("mv \"$new\" \"$old\""));
        assert!(bat.contains("set \"OLD=%~1\""));
        assert!(bat.contains("set \"NEW=%~2\""));
        assert!(bat.contains("move /Y \"%NEW%\" \"%OLD%\""));
    }
}
