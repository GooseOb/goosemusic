//! Persistence layer: every on-disk store the app owns.
//!
//! All stores share the same shape — read a JSON file out of a platform base
//! directory, mutate it in memory, write it back. The [`JsonStore`] contract
//! lives in the application layer; this module supplies platform paths.

use std::path::{Path, PathBuf};

use crate::application::ports::{JsonStore, StoreLocation};

pub mod cache;
pub mod config;
pub mod custom_providers;
pub mod downloads;
pub mod home_cache;
pub mod library;
pub mod listening_history;
pub mod lyrics_cache;
pub mod palette_state;
pub mod playlists;
pub mod s3_playlists;
pub mod search_history;
pub mod server_playlists;
pub mod thumbnails;
pub mod trashbin;

/// The app's platform directories. Falls back to the current directory when
/// the OS can't provide them (e.g. a stripped-down container).
fn project_dirs() -> Option<&'static directories::ProjectDirs> {
    static DIRS: std::sync::LazyLock<Option<directories::ProjectDirs>> =
        std::sync::LazyLock::new(|| directories::ProjectDirs::from("", "", "goosemusic"));
    DIRS.as_ref()
}

/// Absolute path to a store's file in the directory its location selects.
pub fn store_path(location: StoreLocation, file: &str) -> PathBuf {
    match location {
        StoreLocation::Config => config_path(file),
        StoreLocation::Data => data_path(file),
        StoreLocation::Cache => cache_path(file),
    }
}

/// Absolute path to `file` inside the config directory, or a bare relative
/// path when the platform directories are unavailable.
pub fn config_path(file: &str) -> PathBuf {
    project_dirs().map_or_else(|| PathBuf::from(file), |d| d.config_dir().join(file))
}

/// Absolute path to `sub` inside the cache directory, or a bare relative path
/// when the platform directories are unavailable.
pub fn cache_path(sub: &str) -> PathBuf {
    project_dirs().map_or_else(|| PathBuf::from(sub), |d| d.cache_dir().join(sub))
}

/// Absolute path to `file` inside the data directory, or a bare relative path
/// when the platform directories are unavailable.
pub fn data_path(file: &str) -> PathBuf {
    project_dirs().map_or_else(|| PathBuf::from(file), |d| d.data_local_dir().join(file))
}

/// File-backed implementation of [`JsonStore`].
///
/// The application port only describes a store's identity; the platform path
/// and the JSON read/write policy are infrastructure concerns, so the default
/// methods live here. A store with a non-standard path overrides [`Self::path`].
/// Under `cfg(test)` `load` returns the default value and `save` is a no-op, so
/// tests never touch real user directories.
pub trait JsonFileStore: JsonStore {
    fn path() -> PathBuf {
        store_path(Self::LOCATION, Self::FILE)
    }

    #[cfg(not(test))]
    fn load() -> Self {
        let mut store: Self = std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        store.after_load();
        store
    }

    #[cfg(test)]
    fn load() -> Self {
        let mut store = Self::default();
        store.after_load();
        store
    }

    #[cfg(not(test))]
    fn save(&self) {
        write_json(&Self::path(), self);
    }

    #[cfg(test)]
    fn save(&self) {}
}

impl<T: JsonStore> JsonFileStore for T {}

/// Raw text of a store's file, for callers that migrate legacy formats before
/// deserializing. Missing or unreadable files are `None`.
pub fn read_store_text(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// Write `value` to `path` as pretty JSON, creating the parent directory.
/// `JsonStore::save` is a no-op under `cfg(test)` so tests never touch the real
/// user directories, but this helper stays callable from tests.
fn write_json<T: serde::Serialize>(path: &Path, value: &T) {
    if let Some(dir) = path.parent() {
        if let Err(e) = create_private_dir(dir) {
            tracing::warn!("Failed to create {}: {e}", dir.display());
            return;
        }
    }
    let Ok(s) = serde_json::to_string_pretty(value) else {
        tracing::warn!("Failed to serialize {}", path.display());
        return;
    };
    let tmp = path.with_extension("tmp");
    if let Err(e) = write_private_file(&tmp, s.as_bytes()) {
        tracing::warn!("Failed to write {}: {e}", tmp.display());
        return;
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        tracing::warn!("Failed to rename {}: {e}", path.display());
        let _ = std::fs::remove_file(&tmp);
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)) {
            tracing::warn!("Failed to restrict {}: {e}", path.display());
        }
        if let Some(dir) = path.parent() {
            if let Err(e) = std::fs::File::open(dir).and_then(|d| d.sync_all()) {
                tracing::warn!("Failed to sync {}: {e}", dir.display());
            }
        }
    }
}

#[cfg(unix)]
fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

#[cfg(not(unix))]
fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)
}

#[cfg(unix)]
fn write_private_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::{
        io::Write,
        os::unix::fs::{OpenOptionsExt, PermissionsExt},
    };
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    file.write_all(bytes)?;
    file.flush()?;
    file.sync_all()
}

#[cfg(not(unix))]
fn write_private_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::File::create(path)?;
    file.write_all(bytes)?;
    file.flush()?;
    file.sync_all()
}

/// Push `item` to the front of a newest-first list, moving duplicates up and
/// capping the length. Returns whether anything changed, so stores only save
/// when it did.
fn push_recent(list: &mut Vec<String>, item: String, max: usize) -> bool {
    if list.first() == Some(&item) {
        return false;
    }
    list.retain(|existing| existing != &item);
    list.insert(0, item);
    list.truncate(max);
    true
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    #[derive(serde::Serialize, serde::Deserialize, Default)]
    struct Probe {
        value: u32,
    }

    impl JsonStore for Probe {
        const FILE: &'static str = "probe.json";
    }

    static TEST_DIR: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(name: &str) -> PathBuf {
        let n = TEST_DIR.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("goosemusic-json-{name}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[cfg(unix)]
    #[test]
    fn write_json_keeps_file_and_dir_private() {
        let root = temp_dir("perms");
        let dir = root.join("store");
        let path = dir.join(Probe::FILE);

        write_json(&path, &Probe { value: 7 });

        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(&dir), 0o700);
        let loaded: Probe = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(loaded.value, 7);

        write_json(&path, &Probe { value: 8 });

        assert_eq!(mode(&path), 0o600);
        let loaded: Probe = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(loaded.value, 8);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn failed_write_preserves_existing_file() {
        let root = temp_dir("failed");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join(Probe::FILE);
        let original = b"{\"value\":1}";
        std::fs::write(&path, original).unwrap();
        let tmp = path.with_extension("tmp");
        std::fs::create_dir(&tmp).unwrap();

        write_json(&path, &Probe { value: 2 });

        assert_eq!(std::fs::read(&path).unwrap(), original.to_vec());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rename_failure_removes_temp_file() {
        let root = temp_dir("rename-failure");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join(Probe::FILE);
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("keep"), b"x").unwrap();
        let tmp = path.with_extension("tmp");

        write_json(&path, &Probe { value: 3 });

        assert!(path.is_dir());
        assert!(!tmp.exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
