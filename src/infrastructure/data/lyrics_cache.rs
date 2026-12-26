//! On-disk lyrics cache keyed by provider-namespaced track key
//! (`slug:id`, matching the stream cache index).
use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::JsonFileStore;
use crate::{
    application::ports::{JsonStore, StoreLocation},
    infrastructure::lyrics::{LyricLine, Lyrics, LyricsProvider},
};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CustomLyricsEntry {
    pub name: String,
    pub plain: String,
    pub lines: Vec<LyricLine>,
}

impl From<&CustomLyricsEntry> for Lyrics {
    fn from(entry: &CustomLyricsEntry) -> Self {
        Lyrics {
            lines: entry.lines.clone(),
            plain: entry.plain.clone(),
            provider: LyricsProvider::Custom,
            translations: Vec::new(),
        }
    }
}

/// Bumped whenever fetched entries may be stale or malformed so one load
/// drops them; user-authored `custom` entries are irreplaceable and survive.
/// Since cache version 2, keys are provider-namespaced `slug:id` (matching the
/// stream cache index), so ids from different providers cannot collide.
const LYRICS_CACHE_VERSION: u32 = 2;

pub(crate) const DEFAULT_MAX_FETCHED_KEYS: usize = 2000;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LyricsCache {
    #[serde(default)]
    version: u32,
    entries: HashMap<String, Vec<Lyrics>>,
    #[serde(default)]
    custom: HashMap<String, Vec<CustomLyricsEntry>>,
    #[serde(default)]
    order: Vec<String>,
}

impl JsonStore for LyricsCache {
    const FILE: &'static str = "lyrics_cache.json";
    const LOCATION: StoreLocation = StoreLocation::Cache;

    fn after_load(&mut self) {
        self.rebuild_order();
    }
}

impl LyricsCache {
    /// Load the cache, once dropping pre-`version` fetched entries (e.g.
    /// Genius lyrics scraped truncated before the embedded-state fix) while
    /// keeping user custom lyrics.
    pub fn load_migrated() -> Self {
        let mut cache = Self::load();
        cache.migrate();
        cache
    }

    fn migrate(&mut self) {
        if self.version < LYRICS_CACHE_VERSION {
            self.entries.clear();
            self.order.clear();
            self.namespace_bare_custom_keys();
            self.version = LYRICS_CACHE_VERSION;
            self.save();
        }
    }

    fn rebuild_order(&mut self) {
        use std::collections::HashSet;
        let entries = &self.entries;
        self.order.retain(|key| entries.contains_key(key));
        let mut seen: HashSet<String> = self.order.iter().cloned().collect();
        for key in self.entries.keys() {
            if seen.insert(key.clone()) {
                self.order.push(key.clone());
            }
        }
    }

    pub fn trim_to(&mut self, max_entries: usize) -> bool {
        let max_entries = max_entries.max(1);
        let mut removed = false;
        while self.entries.len() > max_entries {
            let oldest = self
                .order
                .iter()
                .position(|key| self.entries.contains_key(key));
            let Some(index) = oldest else {
                break;
            };
            let key = self.order.remove(index);
            self.entries.remove(&key);
            removed = true;
        }
        removed
    }

    fn touch(&mut self, track_key: &str) {
        self.order.retain(|key| key != track_key);
        self.order.push(track_key.to_string());
    }

    /// One-time rewrite of pre-v2 bare-id custom keys to provider-namespaced
    /// keys. The old keys stored no provider, so they are assumed to be
    /// `YouTube` (the default provider and source of nearly all tracks);
    /// keys already carrying a known slug are left untouched.
    fn namespace_bare_custom_keys(&mut self) {
        use crate::domain::catalog::ProviderId;
        let mut remapped: HashMap<String, Vec<CustomLyricsEntry>> =
            HashMap::with_capacity(self.custom.len());
        for (old_key, entries) in self.custom.drain() {
            let namespaced = match old_key.split_once(':') {
                Some((prefix, _)) if ProviderId::from_slug(prefix).is_some() => old_key,
                _ => ProviderId::YouTube.cache_key(&old_key),
            };
            remapped.entry(namespaced).or_default().extend(entries);
        }
        self.custom = remapped;
    }
}

impl LyricsCache {
    /// Look up the cached lyrics for a specific provider, if present.
    /// `track_key` is the provider-namespaced `slug:id` key (see
    /// [`key_for`]); pre-v2 bare-id entries are not consulted for fetched
    /// lyrics since the v2 migration drops them.
    pub fn get_for(&self, track_key: &str, provider: LyricsProvider) -> Option<Lyrics> {
        self.entries
            .get(track_key)
            .and_then(|list| list.iter().find(|e| e.provider == provider))
            .cloned()
    }

    /// Store lyrics for a track key, upserting the per-provider entry (the
    /// same provider's prior entry is replaced; other providers are
    /// preserved). `track_key` must be the provider-namespaced `slug:id` key.
    /// Does not write to disk: the caller batches a [`save`](JsonStore::save)
    /// after its updates.
    pub fn insert(&mut self, track_key: &str, lyrics: Lyrics, max_entries: usize) {
        let list = self.entries.entry(track_key.to_string()).or_default();
        if let Some(slot) = list.iter_mut().find(|e| e.provider == lyrics.provider) {
            *slot = lyrics;
        } else {
            list.push(lyrics);
        }
        self.touch(track_key);
        self.trim_to(max_entries);
    }

    pub fn fetched_count(&self) -> usize {
        self.entries.len()
    }

    /// Names of the user-added custom lyrics for a track, in creation order.
    pub fn custom_names(&self, track_key: &str) -> Vec<String> {
        self.custom
            .get(track_key)
            .map_or_default(|list| list.iter().map(|e| e.name.clone()).collect())
    }

    pub fn get_custom(&self, track_key: &str, name: &str) -> Option<Lyrics> {
        self.custom
            .get(track_key)?
            .iter()
            .find(|e| e.name == name)
            .map(Lyrics::from)
    }

    /// Store a named custom entry, upserting on the name. Does not write to
    /// disk; the caller saves once after its updates.
    pub fn insert_custom(&mut self, track_key: &str, name: &str, lyrics: &Lyrics) {
        let list = self.custom.entry(track_key.to_string()).or_default();
        if let Some(slot) = list.iter_mut().find(|e| e.name == name) {
            slot.plain.clone_from(&lyrics.plain);
            slot.lines.clone_from(&lyrics.lines);
        } else {
            list.push(CustomLyricsEntry {
                name: name.to_string(),
                plain: lyrics.plain.clone(),
                lines: lyrics.lines.clone(),
            });
        }
    }

    /// Delete one named custom entry; true when something was removed. Does
    /// not write to disk; the caller saves once after its updates.
    pub fn remove_custom(&mut self, track_key: &str, name: &str) -> bool {
        let removed = self.custom.get_mut(track_key).is_some_and(|list| {
            let before = list.len();
            list.retain(|e| e.name != name);
            before != list.len()
        });
        if removed && self.custom.get(track_key).is_some_and(Vec::is_empty) {
            self.custom.remove(track_key);
        }
        removed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn custom_lyrics(text: &str) -> Lyrics {
        Lyrics::from_custom_text(text).unwrap()
    }

    #[test]
    fn migration_drops_fetched_entries_but_keeps_custom() {
        use crate::domain::catalog::ProviderId;
        let mut cache = LyricsCache::default();
        cache.insert("t1", custom_lyrics("la"), DEFAULT_MAX_FETCHED_KEYS);
        cache.insert_custom("t1", "Mine", &custom_lyrics("mine"));
        assert!(cache.get_for("t1", LyricsProvider::Custom).is_some());
        cache.version = 0;
        cache.migrate();
        assert!(cache.get_for("t1", LyricsProvider::Custom).is_none());
        let namespaced = ProviderId::YouTube.cache_key("t1");
        assert_eq!(cache.custom_names(&namespaced), vec!["Mine"]);
        assert_eq!(cache.version, LYRICS_CACHE_VERSION);
    }

    #[test]
    fn migration_is_noop_when_current() {
        let mut cache = LyricsCache::default();
        cache.insert("t1", custom_lyrics("la"), DEFAULT_MAX_FETCHED_KEYS);
        cache.version = LYRICS_CACHE_VERSION;
        cache.migrate();
        assert!(cache.get_for("t1", LyricsProvider::Custom).is_some());
    }

    #[test]
    fn legacy_cache_without_version_parses() {
        let json = r#"{"entries":{},"custom":{}}"#;
        let cache: LyricsCache = serde_json::from_str(json).unwrap();
        assert_eq!(cache.version, 0);
    }

    #[test]
    fn custom_round_trip_per_name_preserves_notes() {
        let mut cache = LyricsCache::default();
        cache.insert_custom("t1", "Studio", &custom_lyrics("la la"));
        cache.insert_custom(
            "t1",
            "Live",
            &custom_lyrics("[00:01.00]la\n# first\n# second\nplain"),
        );
        assert_eq!(cache.custom_names("t1"), vec!["Studio", "Live"]);
        let live = cache.get_custom("t1", "Live").unwrap();
        assert_eq!(live.timed_count(), 1);
        assert_eq!(live.provider, LyricsProvider::Custom);
        assert_eq!(live.lines[0].description, "first\nsecond");
        assert_eq!(live.plain, "la\nplain");
        assert!(cache.get_custom("t1", "Missing").is_none());
        assert!(cache.custom_names("other").is_empty());
    }

    #[test]
    fn custom_upsert_replaces_same_name() {
        let mut cache = LyricsCache::default();
        cache.insert_custom("t1", "Mine", &custom_lyrics("v1"));
        cache.insert_custom("t1", "Mine", &custom_lyrics("v2"));
        assert_eq!(cache.custom_names("t1"), vec!["Mine"]);
        assert_eq!(cache.get_custom("t1", "Mine").unwrap().plain, "v2");
    }

    #[test]
    fn custom_remove_cleans_up() {
        let mut cache = LyricsCache::default();
        cache.insert_custom("t1", "A", &custom_lyrics("a"));
        cache.insert_custom("t1", "B", &custom_lyrics("b"));
        assert!(cache.remove_custom("t1", "A"));
        assert_eq!(cache.custom_names("t1"), vec!["B"]);
        assert!(!cache.remove_custom("t1", "A"));
        assert!(cache.remove_custom("t1", "B"));
        assert!(cache.custom_names("t1").is_empty());
    }

    #[test]
    fn keys_are_provider_namespaced() {
        use crate::domain::catalog::ProviderId;
        assert_eq!(ProviderId::YouTube.cache_key("abc"), "youtube:abc");
        assert_eq!(ProviderId::SoundCloud.cache_key("abc"), "soundcloud:abc");
        assert_ne!(
            ProviderId::YouTube.cache_key("abc"),
            ProviderId::SoundCloud.cache_key("abc")
        );
    }

    #[test]
    fn same_id_on_different_providers_does_not_collide() {
        use crate::domain::catalog::ProviderId;
        let mut cache = LyricsCache::default();
        let yt_key = ProviderId::YouTube.cache_key("abc");
        let sc_key = ProviderId::SoundCloud.cache_key("abc");
        cache.insert_custom(&yt_key, "Mine", &custom_lyrics("yt version"));
        assert_eq!(cache.custom_names(&sc_key), Vec::<String>::new());
        assert!(cache.get_custom(&sc_key, "Mine").is_none());
        assert_eq!(
            cache.get_custom(&yt_key, "Mine").unwrap().plain,
            "yt version"
        );
    }

    #[test]
    fn migration_namespaces_bare_custom_keys_as_youtube() {
        use crate::domain::catalog::ProviderId;
        let mut cache = LyricsCache::default();
        cache.insert_custom("abc", "Mine", &custom_lyrics("legacy"));
        cache.version = 0;
        cache.migrate();
        let namespaced = ProviderId::YouTube.cache_key("abc");
        assert_eq!(cache.custom_names(&namespaced), vec!["Mine"]);
        assert_eq!(
            cache.get_custom(&namespaced, "Mine").unwrap().plain,
            "legacy"
        );
        assert!(!cache.custom.contains_key("abc"));
    }

    #[test]
    fn migration_keeps_colons_in_bare_ids() {
        use crate::domain::catalog::ProviderId;
        let mut cache = LyricsCache::default();
        cache.insert_custom("1:2:a", "Mine", &custom_lyrics("legacy"));
        cache.version = 0;
        cache.migrate();
        let namespaced = ProviderId::YouTube.cache_key("1:2:a");
        assert_eq!(cache.custom_names(&namespaced), vec!["Mine"]);
    }

    #[test]
    fn migration_leaves_namespaced_custom_keys_untouched() {
        use crate::domain::catalog::ProviderId;
        let mut cache = LyricsCache::default();
        let sc_key = ProviderId::SoundCloud.cache_key("abc");
        cache.insert_custom(&sc_key, "Mine", &custom_lyrics("sc version"));
        cache.version = 0;
        cache.migrate();
        assert_eq!(cache.custom_names(&sc_key), vec!["Mine"]);
        assert_eq!(
            cache.get_custom(&sc_key, "Mine").unwrap().plain,
            "sc version"
        );
        assert!(cache
            .custom_names(&ProviderId::YouTube.cache_key("abc"))
            .is_empty());
    }

    #[test]
    fn fetched_entries_are_capped_and_custom_entries_survive() {
        let mut cache = LyricsCache::default();
        cache.insert_custom("keep", "Mine", &custom_lyrics("mine"));
        for i in 0..DEFAULT_MAX_FETCHED_KEYS + 5 {
            cache.insert(
                &format!("t{i}"),
                custom_lyrics("la"),
                DEFAULT_MAX_FETCHED_KEYS,
            );
        }

        assert_eq!(cache.entries.len(), DEFAULT_MAX_FETCHED_KEYS);
        assert!(!cache.entries.contains_key("t0"));
        assert!(cache
            .entries
            .contains_key(&format!("t{}", DEFAULT_MAX_FETCHED_KEYS + 4)));
        assert_eq!(cache.custom_names("keep"), vec!["Mine"]);
        assert_eq!(cache.get_custom("keep", "Mine").unwrap().plain, "mine");
    }

    #[test]
    fn reinserting_a_key_refreshes_it_without_growing_the_cache() {
        let mut cache = LyricsCache::default();
        for i in 0..DEFAULT_MAX_FETCHED_KEYS {
            cache.insert(
                &format!("t{i}"),
                custom_lyrics("la"),
                DEFAULT_MAX_FETCHED_KEYS,
            );
        }
        cache.insert("t0", custom_lyrics("fresh"), DEFAULT_MAX_FETCHED_KEYS);
        cache.insert("new", custom_lyrics("new"), DEFAULT_MAX_FETCHED_KEYS);

        assert_eq!(cache.entries.len(), DEFAULT_MAX_FETCHED_KEYS);
        assert!(cache.entries.contains_key("t0"));
        assert!(!cache.entries.contains_key("t1"));
        assert!(cache.entries.contains_key("new"));
    }

    #[test]
    fn legacy_entries_without_order_are_rebuilt_and_capped() {
        let mut cache = LyricsCache::default();
        for i in 0..DEFAULT_MAX_FETCHED_KEYS + 5 {
            cache
                .entries
                .insert(format!("t{i}"), vec![custom_lyrics("la")]);
        }
        assert!(cache.order.is_empty());
        cache.after_load();
        assert_eq!(cache.entries.len(), DEFAULT_MAX_FETCHED_KEYS + 5);
        assert!(cache.trim_to(DEFAULT_MAX_FETCHED_KEYS));
        assert!(!cache.trim_to(DEFAULT_MAX_FETCHED_KEYS));
        assert_eq!(cache.entries.len(), DEFAULT_MAX_FETCHED_KEYS);
        assert_eq!(cache.order.len(), DEFAULT_MAX_FETCHED_KEYS);
    }

    #[test]
    fn custom_cap_keeps_only_the_newest_entries() {
        let mut cache = LyricsCache::default();
        for i in 0..5 {
            cache.insert(&format!("t{i}"), custom_lyrics("la"), 2);
        }

        assert_eq!(cache.fetched_count(), 2);
        assert!(!cache.entries.contains_key("t0"));
        assert!(!cache.entries.contains_key("t1"));
        assert!(!cache.entries.contains_key("t2"));
        assert!(cache.entries.contains_key("t3"));
        assert!(cache.entries.contains_key("t4"));
    }
}
