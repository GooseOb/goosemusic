use std::{
    collections::HashMap,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{domain::catalog::ProviderId, infrastructure::providers};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CacheEntry {
    size_bytes: u64,
    last_accessed: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct CacheIndex {
    entries: HashMap<String, CacheEntry>,
}

pub struct StreamCache {
    max_size_bytes: u64,
    index_path: PathBuf,
    index: CacheIndex,
    current_total: u64,
    protected_key: Option<String>,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn parse_key(key: &str) -> (ProviderId, String) {
    if let Some((p, id)) = key.split_once(':') {
        (
            ProviderId::from_slug(p).unwrap_or(ProviderId::Local),
            id.to_string(),
        )
    } else {
        (ProviderId::YouTube, key.to_string())
    }
}

/// Pre-slug `Debug:id` index key (e.g. `YouTube:…`, `LastFm:…`) as a
/// `(provider, id)` pair. Only used by the one-time [`migrate_index_keys`];
/// new code exclusively writes [`cache_key`](ProviderId::cache_key) keys
/// parsed by [`parse_key`].
fn parse_legacy_key(key: &str) -> Option<(ProviderId, String)> {
    let (p, id) = key.split_once(':')?;
    Some((ProviderId::from_legacy_key(p)?, id.to_string()))
}
/// One-time rewrite of pre-slug index keys to the `slug:id` format so old
/// entries stay reachable after the directory migration; on collision the
/// fresher entry wins. Returns the rewritten index and whether any key
/// changed (so the caller can persist the migration immediately).
fn migrate_index_keys(entries: HashMap<String, CacheEntry>) -> (HashMap<String, CacheEntry>, bool) {
    let mut remapped: HashMap<String, CacheEntry> = HashMap::new();
    let mut migrated = false;
    for (old_key, entry) in entries {
        let (provider, id) = parse_legacy_key(&old_key).unwrap_or_else(|| parse_key(&old_key));
        let new_key = provider.cache_key(&id);
        migrated |= new_key != old_key;
        if let Some(existing) = remapped.get_mut(&new_key) {
            if entry.last_accessed > existing.last_accessed {
                *existing = entry;
            }
        } else {
            remapped.insert(new_key, entry);
        }
    }
    (remapped, migrated)
}

fn cache_dir() -> PathBuf {
    super::cache_path("streams")
}

fn provider_dir(provider: ProviderId) -> PathBuf {
    cache_dir().join(provider.slug().as_ref())
}

/// One-time move from pre-slug (`Debug`-named, e.g. `YouTube/`) cache
/// directories to slug-named ones (`youtube/`). Merges when both exist and
/// ignores failures: the cache is regenerable.
fn migrate_legacy_dirs() {
    for &provider in ProviderId::builtin_all() {
        let legacy = cache_dir().join(format!("{provider:?}"));
        let current = provider_dir(provider);
        if legacy == current || !legacy.exists() {
            continue;
        }
        if !current.exists() {
            if std::fs::rename(&legacy, &current).is_ok() {
                continue;
            }
            let _ = std::fs::create_dir_all(&current);
        }
        if let Ok(read) = std::fs::read_dir(&legacy) {
            for entry in read.flatten() {
                let dest = current.join(entry.file_name());
                if dest.exists() {
                    let _ = std::fs::remove_file(entry.path());
                } else {
                    let _ = std::fs::rename(entry.path(), &dest);
                }
            }
        }
        let _ = std::fs::remove_dir(&legacy);
    }
}

fn index_path() -> PathBuf {
    cache_dir().join("cache_index.json")
}

impl StreamCache {
    pub fn new(max_size_mb: u64) -> Self {
        let index_path = index_path();
        let _ = std::fs::create_dir_all(cache_dir());
        migrate_legacy_dirs();

        let (index, current_total, index_migrated) = std::fs::read_to_string(&index_path)
            .ok()
            .and_then(|s| serde_json::from_str::<CacheIndex>(&s).ok())
            .map_or_default(|idx| {
                let (remapped, migrated) = migrate_index_keys(idx.entries);
                let total: u64 = remapped.values().map(|e| e.size_bytes).sum();
                (CacheIndex { entries: remapped }, total, migrated)
            });

        let this = Self {
            max_size_bytes: max_size_mb * 1024 * 1024,
            index_path,
            index,
            current_total,
            protected_key: None,
        };
        if index_migrated {
            this.save();
        }
        this
    }

    pub fn path_for(provider: ProviderId, id: &str) -> PathBuf {
        provider_dir(provider).join(format!("{}.cache", crate::util::file_segment(id)))
    }

    /// Update the cache size cap (used by the Settings view). Eviction itself
    /// is deferred to the next `insert`, so this only changes the threshold.
    pub fn set_max_size_mb(&mut self, mb: u64) {
        self.max_size_bytes = mb * 1024 * 1024;
    }

    pub fn used_bytes(&self) -> u64 {
        self.current_total
    }

    /// Pin the entry currently fed to the audio decoder so eviction cannot
    /// unlink it mid-playback. Callers clear it when playback moves on.
    pub fn protect(&mut self, provider: ProviderId, id: &str) {
        self.protected_key = Some(provider.cache_key(id));
    }

    pub fn clear_protection(&mut self) {
        self.protected_key = None;
    }

    pub fn contains(&self, provider: ProviderId, id: &str) -> bool {
        self.index.entries.contains_key(&provider.cache_key(id))
            && Self::path_for(provider, id).exists()
    }

    pub fn remove(&mut self, provider: ProviderId, id: &str) -> bool {
        self.remove_many([(provider, id)]) > 0
    }

    /// Remove several cache entries with one index save. Returns how many
    /// entries or files were removed.
    pub fn remove_many<'a>(
        &mut self,
        entries: impl IntoIterator<Item = (ProviderId, &'a str)>,
    ) -> usize {
        let mut removed = 0;
        let mut index_changed = false;
        for (provider, id) in entries {
            let had_entry = self.forget_entry(&provider.cache_key(id));
            index_changed |= had_entry;
            let removed_file = std::fs::remove_file(Self::path_for(provider, id)).is_ok();
            if had_entry || removed_file {
                removed += 1;
            }
        }
        if index_changed {
            self.save();
        }
        removed
    }

    pub fn cached_providers_for(&self, track: &crate::domain::library::Track) -> Vec<ProviderId> {
        providers::known()
            .iter()
            .copied()
            .filter(|p| {
                track
                    .provider_id(*p)
                    .is_some_and(|id| self.index_contains(*p, id))
            })
            .collect()
    }

    /// In-memory check of whether `id` has a completed cache entry in the
    /// index. Unlike `contains`, this does NOT touch the filesystem — the
    /// index is loaded into memory at startup and updated as streams finish,
    /// so it's safe to call on every redraw.
    pub fn index_contains(&self, provider: ProviderId, id: &str) -> bool {
        self.index.entries.contains_key(&provider.cache_key(id))
    }

    fn forget_entry(&mut self, key: &str) -> bool {
        if let Some(entry) = self.index.entries.remove(key) {
            self.current_total = self.current_total.saturating_sub(entry.size_bytes);
            true
        } else {
            false
        }
    }

    fn record_entry(&mut self, key: String, size: u64, now: u64) {
        if let Some(entry) = self.index.entries.get_mut(&key) {
            let previous = entry.size_bytes;
            entry.size_bytes = size;
            entry.last_accessed = now;
            if size >= previous {
                self.current_total = self.current_total.saturating_add(size - previous);
            } else {
                self.current_total = self.current_total.saturating_sub(previous - size);
            }
        } else {
            self.index.entries.insert(
                key,
                CacheEntry {
                    size_bytes: size,
                    last_accessed: now,
                },
            );
            self.current_total = self.current_total.saturating_add(size);
        }
    }

    pub fn insert(&mut self, provider: ProviderId, id: &str) -> bool {
        let key = provider.cache_key(id);
        let path = Self::path_for(provider, id);
        if !path.exists() {
            return false;
        }
        let size = path.metadata().map_or(0, |m| m.len());
        if size < 4096 {
            let _ = std::fs::remove_file(&path);
            if self.forget_entry(&key) {
                self.save();
            }
            return false;
        }
        if size > self.max_size_bytes {
            let _ = std::fs::remove_file(&path);
            if self.forget_entry(&key) {
                self.save();
            }
            return false;
        }
        self.record_entry(key.clone(), size, now_secs());
        self.evict_with_protected(Some(&key));
        self.save();
        true
    }

    #[cfg(test)]
    fn evict(&mut self) {
        self.evict_with_protected(None);
    }

    fn evict_with_protected(&mut self, extra_protected: Option<&str>) {
        if self.current_total <= self.max_size_bytes {
            return;
        }

        let mut sorted: Vec<(String, CacheEntry)> = self.index.entries.drain().collect();
        sorted.sort_by_key(|(_, e)| e.last_accessed);

        let mut kept: HashMap<String, CacheEntry> = HashMap::new();
        for (key, entry) in sorted {
            let protected = self.protected_key.as_deref() == Some(key.as_str())
                || extra_protected == Some(key.as_str());
            if self.current_total > self.max_size_bytes && !protected {
                let (provider, id) = parse_key(&key);
                let path = Self::path_for(provider, &id);
                match std::fs::remove_file(&path) {
                    Ok(()) => {
                        self.current_total = self.current_total.saturating_sub(entry.size_bytes);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        self.current_total = self.current_total.saturating_sub(entry.size_bytes);
                    }
                    Err(_) => {
                        kept.insert(key, entry);
                    }
                }
            } else {
                kept.insert(key, entry);
            }
        }
        self.index.entries = kept;
    }

    fn save(&self) {
        let Ok(s) = serde_json::to_string_pretty(&self.index) else {
            return;
        };
        let tmp = self.index_path.with_extension("json.tmp");
        if std::fs::write(&tmp, s).is_err() {
            return;
        }
        if std::fs::rename(&tmp, &self.index_path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static TEST_ID: AtomicU64 = AtomicU64::new(0);

    fn test_id(prefix: &str) -> String {
        format!(
            "{prefix}-{}-{}",
            std::process::id(),
            TEST_ID.fetch_add(1, Ordering::Relaxed)
        )
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(test_id(name));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_cache_file(provider: ProviderId, id: &str, size: usize) -> PathBuf {
        let path = StreamCache::path_for(provider, id);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, vec![0u8; size]).unwrap();
        path
    }

    #[test]
    fn keys_round_trip_per_provider() {
        for provider in providers::all() {
            let (parsed, id) = parse_key(&provider.cache_key("abc123"));
            assert_eq!(parsed, provider);
            assert_eq!(id, "abc123");
        }
    }

    #[test]
    fn keys_keep_colons_in_id() {
        let (provider, id) = parse_key(&ProviderId::Bandcamp.cache_key("1:2:a"));
        assert_eq!(provider, ProviderId::Bandcamp);
        assert_eq!(id, "1:2:a");
    }

    #[test]
    fn migration_rewrites_legacy_keys() {
        for provider in providers::all() {
            let Some(legacy) = [
                "YouTube",
                "SoundCloud",
                "MusicBrainz",
                "Bandcamp",
                "LastFm",
                "Local",
            ]
            .into_iter()
            .find(|p| ProviderId::from_legacy_key(p) == Some(provider)) else {
                continue;
            };
            let (migrated, changed) = migrate_index_keys(HashMap::from([(
                format!("{legacy}:x"),
                CacheEntry {
                    size_bytes: 1,
                    last_accessed: 1,
                },
            )]));
            assert_eq!(
                migrated.keys().collect::<Vec<_>>(),
                [provider.cache_key("x")].iter().collect::<Vec<_>>()
            );
            assert!(changed);
        }
    }

    #[test]
    fn migration_reports_unchanged_index() {
        let entry = CacheEntry {
            size_bytes: 1,
            last_accessed: 1,
        };
        let (_, changed) =
            migrate_index_keys(HashMap::from([(ProviderId::YouTube.cache_key("x"), entry)]));
        assert!(!changed);
    }

    #[test]
    fn migration_collision_keeps_fresher_entry() {
        let old = CacheEntry {
            size_bytes: 10,
            last_accessed: 1,
        };
        let fresh = CacheEntry {
            size_bytes: 20,
            last_accessed: 2,
        };
        let (migrated, _) = migrate_index_keys(HashMap::from([
            ("YouTube:x".to_string(), old),
            ("youtube:x".to_string(), fresh),
        ]));
        assert_eq!(migrated.len(), 1);
        assert_eq!(migrated[&ProviderId::YouTube.cache_key("x")].size_bytes, 20);
    }

    #[test]
    fn unknown_prefix_falls_back_to_local() {
        assert_eq!(parse_key("nope:x").0, ProviderId::Local);
    }

    #[test]
    fn provider_dirs_use_slugs() {
        for provider in providers::all() {
            let slug = provider.slug();
            let dir = provider_dir(provider);
            assert_eq!(
                dir.file_name().and_then(|n| n.to_str()),
                Some(slug.as_ref())
            );
        }
    }

    #[test]
    fn cache_paths_stay_inside_the_provider_directory() {
        let provider = ProviderId::Custom(crate::domain::catalog::CustomProviderKind::S3, 4);
        let path = StreamCache::path_for(provider, "music/../../etc/passwd");
        assert_eq!(path.parent(), Some(provider_dir(provider).as_path()));
        assert!(path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| !name.contains('/')));
    }

    fn empty_cache(max_size_bytes: u64) -> StreamCache {
        StreamCache {
            max_size_bytes,
            index_path: PathBuf::new(),
            index: CacheIndex::default(),
            current_total: 0,
            protected_key: None,
        }
    }

    #[test]
    fn reinserting_a_key_refreshes_its_recorded_size() {
        let key = ProviderId::YouTube.cache_key("abc");
        let mut cache = empty_cache(u64::MAX);

        cache.record_entry(key.clone(), 10_000, 1);
        assert_eq!(cache.used_bytes(), 10_000);

        cache.record_entry(key.clone(), 25_000, 2);
        assert_eq!(cache.used_bytes(), 25_000);
        assert_eq!(cache.index.entries[&key].size_bytes, 25_000);
        assert_eq!(cache.index.entries[&key].last_accessed, 2);

        cache.record_entry(key.clone(), 5_000, 3);
        assert_eq!(cache.used_bytes(), 5_000);
        assert_eq!(cache.index.entries.len(), 1);
    }

    #[test]
    fn forgetting_an_entry_adjusts_the_total() {
        let key = ProviderId::YouTube.cache_key("abc");
        let mut cache = empty_cache(u64::MAX);
        cache.record_entry(key.clone(), 10_000, 1);

        assert!(cache.forget_entry(&key));
        assert!(!cache.forget_entry(&key));
        assert_eq!(cache.used_bytes(), 0);
        assert!(cache.index.entries.is_empty());
    }

    #[test]
    fn eviction_uses_the_refreshed_size() {
        let stale = ProviderId::YouTube.cache_key("old");
        let fresh = ProviderId::YouTube.cache_key("new");
        let mut cache = empty_cache(20_000);

        cache.record_entry(stale.clone(), 10_000, 1);
        cache.record_entry(stale.clone(), 18_000, 2);
        cache.record_entry(fresh.clone(), 15_000, 3);
        cache.evict();

        assert!(!cache.index.entries.contains_key(&stale));
        assert!(cache.index.entries.contains_key(&fresh));
        assert_eq!(cache.used_bytes(), 15_000);
    }

    #[test]
    fn eviction_skips_the_protected_entry() {
        let keep_id = test_id("keep");
        let drop_id = test_id("drop");
        let keep_path = write_cache_file(ProviderId::YouTube, &keep_id, 16);
        let drop_path = write_cache_file(ProviderId::YouTube, &drop_id, 16);
        let keep_key = ProviderId::YouTube.cache_key(&keep_id);
        let drop_key = ProviderId::YouTube.cache_key(&drop_id);
        let mut cache = empty_cache(100);

        cache.record_entry(keep_key.clone(), 100, 1);
        cache.record_entry(drop_key.clone(), 50, 2);
        cache.protect(ProviderId::YouTube, &keep_id);
        cache.evict();

        assert!(keep_path.exists());
        assert!(!drop_path.exists());
        assert!(cache.index.entries.contains_key(&keep_key));
        assert!(!cache.index.entries.contains_key(&drop_key));
        assert_eq!(cache.used_bytes(), 100);
        let _ = std::fs::remove_file(keep_path);
        let _ = std::fs::remove_file(drop_path);
    }

    #[test]
    fn eviction_forgets_missing_files() {
        let id = test_id("missing");
        let key = ProviderId::YouTube.cache_key(&id);
        let _ = std::fs::remove_file(StreamCache::path_for(ProviderId::YouTube, &id));
        let mut cache = empty_cache(5_000);
        cache.record_entry(key.clone(), 10_000, 1);

        cache.evict();

        assert!(!cache.index.entries.contains_key(&key));
        assert_eq!(cache.used_bytes(), 0);
    }

    #[test]
    fn eviction_keeps_entries_whose_file_cannot_be_removed() {
        let id = test_id("unremovable");
        let path = StreamCache::path_for(ProviderId::YouTube, &id);
        std::fs::create_dir_all(&path).unwrap();
        let key = ProviderId::YouTube.cache_key(&id);
        let mut cache = empty_cache(5_000);
        cache.record_entry(key.clone(), 10_000, 1);

        cache.evict();

        assert!(cache.index.entries.contains_key(&key));
        assert_eq!(cache.used_bytes(), 10_000);
        let _ = std::fs::remove_dir_all(&path);
    }

    #[test]
    fn oversized_insert_removes_the_file_and_index_entry() {
        let dir = temp_dir("oversized");
        let index_path = dir.join("cache_index.json");
        let id = test_id("oversized");
        let path = write_cache_file(ProviderId::YouTube, &id, 8192);
        let key = ProviderId::YouTube.cache_key(&id);
        let mut cache = StreamCache {
            max_size_bytes: 4096,
            index_path: index_path.clone(),
            index: CacheIndex::default(),
            current_total: 0,
            protected_key: None,
        };
        cache.record_entry(key.clone(), 6000, 1);

        assert!(!cache.insert(ProviderId::YouTube, &id));
        assert!(!path.exists());
        assert!(!cache.index.entries.contains_key(&key));
        assert_eq!(cache.used_bytes(), 0);
        let saved: CacheIndex =
            serde_json::from_str(&std::fs::read_to_string(&index_path).unwrap()).unwrap();
        assert!(saved.entries.is_empty());
        assert!(!index_path.with_extension("json.tmp").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn insertion_protects_the_new_entry_from_immediate_eviction() {
        let dir = temp_dir("insert");
        let index_path = dir.join("cache_index.json");
        let old_id = test_id("old");
        let new_id = test_id("new");
        let old_path = write_cache_file(ProviderId::YouTube, &old_id, 50_000);
        let new_path = write_cache_file(ProviderId::YouTube, &new_id, 80_000);
        let old_key = ProviderId::YouTube.cache_key(&old_id);
        let new_key = ProviderId::YouTube.cache_key(&new_id);
        let mut cache = StreamCache {
            max_size_bytes: 100_000,
            index_path: index_path.clone(),
            index: CacheIndex::default(),
            current_total: 0,
            protected_key: None,
        };
        cache.record_entry(old_key.clone(), 50_000, 1);

        assert!(cache.insert(ProviderId::YouTube, &new_id));
        assert!(new_path.exists());
        assert!(!old_path.exists());
        assert!(cache.index.entries.contains_key(&new_key));
        assert!(!cache.index.entries.contains_key(&old_key));
        assert_eq!(cache.used_bytes(), 80_000);
        let _ = std::fs::remove_file(new_path);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn save_replaces_the_index_atomically() {
        let dir = temp_dir("atomic");
        let index_path = dir.join("cache_index.json");
        std::fs::write(&index_path, "stale").unwrap();
        let key = ProviderId::YouTube.cache_key("atomic-entry");
        let mut cache = StreamCache {
            max_size_bytes: 100_000,
            index_path: index_path.clone(),
            index: CacheIndex::default(),
            current_total: 0,
            protected_key: None,
        };
        cache.record_entry(key.clone(), 123, 42);

        cache.save();

        let saved: CacheIndex =
            serde_json::from_str(&std::fs::read_to_string(&index_path).unwrap()).unwrap();
        assert_eq!(saved.entries[&key].size_bytes, 123);
        assert!(!index_path.with_extension("json.tmp").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
