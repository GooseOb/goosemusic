use std::{
    collections::HashMap,
    path::PathBuf,
    time::{Duration, Instant},
};

use crate::{
    domain::{catalog::ProviderId, library::Track},
    infrastructure::support::{load_state::LoadState, net},
    util::file_segment,
};

const FAILURE_BACKOFF: Duration = Duration::from_mins(10);

fn thumbnails_dir() -> PathBuf {
    super::cache_path("thumbnails")
}

fn provider_dir(provider: ProviderId) -> PathBuf {
    thumbnails_dir().join(provider.slug().as_ref())
}

fn decode_segment(name: &str) -> Option<String> {
    let bytes = name.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = name.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn ext_for_bytes(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("png")
    } else if bytes.starts_with(b"GIF8") {
        Some("gif")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP".as_slice()) {
        Some("webp")
    } else if bytes.starts_with(b"BM") {
        Some("bmp")
    } else {
        None
    }
}

fn ext_matches_bytes(path: &std::path::Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let bytes = std::fs::read(path).unwrap_or_default();
    match ext_for_bytes(&bytes) {
        Some("jpg") => ext == "jpg" || ext == "jpeg",
        Some(kind) => ext == kind,
        None => false,
    }
}

const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "bmp"];

fn has_image_ext(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGE_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

pub(crate) fn thumbnail_path(provider: ProviderId, id: &str) -> PathBuf {
    let dir = provider_dir(provider);
    let stem = file_segment(id);
    if let Ok(read) = std::fs::read_dir(&dir) {
        for entry in read.flatten() {
            let path = entry.path();
            if path.file_stem().and_then(|s| s.to_str()) == Some(stem.as_str())
                && has_image_ext(&path)
            {
                return path;
            }
        }
    }
    dir.join(format!("{stem}.jpg"))
}

pub(crate) fn thumbnail_url(video_id: &str) -> String {
    format!("https://i.ytimg.com/vi/{video_id}/mqdefault.jpg")
}

pub fn download(provider: ProviderId, id: &str, url: &str) {
    let _ = std::fs::create_dir_all(provider_dir(provider));
    let path = thumbnail_path(provider, id);
    if path.exists() {
        if ext_matches_bytes(&path) {
            return;
        }
        let _ = std::fs::remove_file(&path);
    }
    let url = if url.is_empty() {
        &thumbnail_url(id)
    } else {
        url
    };
    match net::agent().get(url).call() {
        Ok(resp) => {
            let mut bytes = Vec::new();
            if std::io::copy(&mut resp.into_body().as_reader(), &mut bytes).is_err() {
                return;
            }
            let Some(ext) = ext_for_bytes(&bytes) else {
                tracing::warn!("Thumbnail for {id} is not an image, skipping");
                return;
            };
            let path = provider_dir(provider).join(format!("{}.{ext}", file_segment(id)));
            if std::fs::write(&path, &bytes).is_err() {
                let _ = std::fs::remove_file(&path);
            }
        }
        Err(e) => {
            tracing::warn!("Failed to download {id}: {e}");
        }
    }
}

type ThumbnailEntries = HashMap<ProviderId, HashMap<String, LoadState<PathBuf, Instant>>>;

#[derive(Default)]
pub struct ThumbnailIndex {
    entries: ThumbnailEntries,
    pending: Vec<(ProviderId, String, String)>,
}

impl ThumbnailIndex {
    /// Build the index from the per-provider thumbnail directories. Every
    /// existing `.jpg` becomes an entry. Flat files at the cache root are
    /// removed (regenerable cache).
    pub fn load() -> Self {
        let mut entries = ThumbnailEntries::new();
        let dir = thumbnails_dir();
        if let Ok(read) = std::fs::read_dir(&dir) {
            for entry in read.flatten() {
                let path = entry.path();
                if path.is_file() {
                    if has_image_ext(&path) {
                        let _ = std::fs::remove_file(&path);
                    }
                    continue;
                }
                let Some(provider) = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .and_then(ProviderId::from_slug)
                else {
                    continue;
                };
                if let Ok(read) = std::fs::read_dir(&path) {
                    for entry in read.flatten() {
                        let path = entry.path();
                        if !has_image_ext(&path) {
                            continue;
                        }
                        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                            if !ext_matches_bytes(&path) {
                                let _ = std::fs::remove_file(&path);
                                continue;
                            }
                            if let Some(id) = decode_segment(stem) {
                                entries
                                    .entry(provider)
                                    .or_default()
                                    .insert(id, LoadState::Ready(path));
                            }
                        }
                    }
                }
            }
        }
        Self {
            entries,
            ..Self::default()
        }
    }

    pub fn get(&self, provider: ProviderId, id: &str) -> Option<&PathBuf> {
        match self.entries.get(&provider)?.get(id)? {
            LoadState::Ready(path) => Some(path),
            LoadState::Loading | LoadState::Failed(_) => None,
        }
    }

    pub fn ensure(&mut self, provider: ProviderId, id: &str, url: &str) {
        self.ensure_at(provider, id, url, Instant::now());
    }

    fn ensure_at(&mut self, provider: ProviderId, id: &str, url: &str, now: Instant) {
        if url.is_empty() {
            return;
        }
        match self.entries.get(&provider).and_then(|map| map.get(id)) {
            Some(LoadState::Ready(_) | LoadState::Loading) => return,
            Some(LoadState::Failed(failed_at))
                if now.saturating_duration_since(*failed_at) < FAILURE_BACKOFF =>
            {
                return;
            }
            Some(LoadState::Failed(_)) | None => {}
        }
        self.entries
            .entry(provider)
            .or_default()
            .insert(id.to_string(), LoadState::Loading);
        self.pending
            .push((provider, id.to_string(), url.to_string()));
    }

    /// Queue each track's artwork for download. Tracks without an image URL
    /// are ignored by `ensure` and need no special case here.
    pub fn seed_tracks<'a>(&mut self, tracks: impl IntoIterator<Item = &'a Track>) {
        for track in tracks {
            self.ensure(track.source, track.primary_id(), track.thumbnail());
        }
    }

    pub fn mark_downloaded(&mut self, provider: ProviderId, id: &str) {
        let path = thumbnail_path(provider, id);
        if path.exists() {
            self.entries
                .entry(provider)
                .or_default()
                .insert(id.to_string(), LoadState::Ready(path));
            return;
        }
        if matches!(
            self.entries.get(&provider).and_then(|map| map.get(id)),
            Some(LoadState::Loading | LoadState::Ready(_))
        ) {
            self.mark_failed_at(provider, id, Instant::now());
        }
    }

    fn mark_failed_at(&mut self, provider: ProviderId, id: &str, at: Instant) {
        if let Some(entry) = self
            .entries
            .get_mut(&provider)
            .and_then(|map| map.get_mut(id))
        {
            *entry = LoadState::Failed(at);
        }
    }

    pub fn drain_pending(&mut self) -> Option<Vec<(ProviderId, String, String)>> {
        (!self.pending.is_empty()).then(|| std::mem::take(&mut self.pending))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_round_trip() {
        for id in ["abc123", "Cher\x1fBelieve", "https://x/y?a=b", "100%"] {
            assert_eq!(decode_segment(&file_segment(id)).as_deref(), Some(id));
        }
        assert_eq!(file_segment("abc-_.9"), "abc-_.9");
    }

    #[test]
    fn paths_are_namespaced() {
        let a = thumbnail_path(ProviderId::Bandcamp, "123");
        let b = thumbnail_path(ProviderId::SoundCloud, "123");
        assert_ne!(a, b);
        assert!(a.to_string_lossy().contains("bandcamp"));
    }

    #[test]
    fn ext_sniffing_matches_common_formats() {
        assert_eq!(ext_for_bytes(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00]), Some("jpg"));
        assert_eq!(
            ext_for_bytes(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A]),
            Some("png")
        );
        assert_eq!(ext_for_bytes(b"GIF89a..."), Some("gif"));
        assert_eq!(ext_for_bytes(b"RIFF\x00\x00\x00\x00WEBPVP8 "), Some("webp"));
        assert_eq!(ext_for_bytes(b"<html>nope</html>"), None);
        assert_eq!(ext_for_bytes(&[]), None);
    }

    #[test]
    fn provider_namespaced_lookup() {
        let mut index = ThumbnailIndex::default();
        let youtube_path = PathBuf::from("youtube.jpg");
        let soundcloud_path = PathBuf::from("soundcloud.jpg");
        index
            .entries
            .entry(ProviderId::YouTube)
            .or_default()
            .insert("same".into(), LoadState::Ready(youtube_path.clone()));
        index
            .entries
            .entry(ProviderId::SoundCloud)
            .or_default()
            .insert("same".into(), LoadState::Ready(soundcloud_path.clone()));
        assert_eq!(index.get(ProviderId::YouTube, "same"), Some(&youtube_path));
        assert_eq!(
            index.get(ProviderId::SoundCloud, "same"),
            Some(&soundcloud_path)
        );
        assert_eq!(index.get(ProviderId::Bandcamp, "same"), None);
    }

    #[test]
    fn failed_download_is_backed_off_then_retried() {
        let mut index = ThumbnailIndex::default();
        let provider = ProviderId::YouTube;
        let id = "failed-thumbnail-backoff";
        let url = "https://example.invalid/x.jpg";
        index.ensure(provider, id, url);
        assert_eq!(index.drain_pending().map(|v| v.len()), Some(1));
        let failed_at = Instant::now();
        index.mark_failed_at(provider, id, failed_at);
        assert!(index.get(provider, id).is_none());
        index.ensure_at(provider, id, url, failed_at);
        assert!(index.drain_pending().is_none());
        let before_expiry = (failed_at + FAILURE_BACKOFF)
            .checked_sub(Duration::from_secs(1))
            .expect("instant subtraction");
        index.ensure_at(provider, id, url, before_expiry);
        assert!(index.drain_pending().is_none());
        index.ensure_at(provider, id, url, failed_at + FAILURE_BACKOFF);
        assert_eq!(index.drain_pending().map(|v| v.len()), Some(1));
    }
}
