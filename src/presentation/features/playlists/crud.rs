//! Local playlist navigation, likes and track add/remove.
use std::path::PathBuf;

use crate::{
    domain::library::Track,
    infrastructure::{data::JsonFileStore, providers},
    presentation::{
        model::{pane::PaneId, Pane, ViewKind},
        update::{ListPos, Message, MusicPlayer, Task, ViewData, PREPEND},
    },
};

impl MusicPlayer {
    pub(crate) fn navigate_to_playlist(&mut self, index: usize) -> Task<Message> {
        let pane = self.session.focused;
        self.clear_selection_in(pane);
        self.drag.cleanup();
        let playlist_name = self.playlists.playlists[index].name.clone();
        let task = self.push_new_view(pane, ViewData::new_playlist(index, playlist_name));
        self.seed_active_view_thumbnails(pane);
        self.save_session();
        task
    }

    pub(super) fn finish_import(&mut self, name: &str, tracks: &[Track]) -> (bool, Task<Message>) {
        if tracks.is_empty() {
            self.notify(self.strings.import_no_tracks);
            return (false, Task::none());
        }
        let idx = self.playlists.create_with_tracks_at(
            name,
            self.playlists.playlists.len(),
            tracks.to_vec(),
        );
        let label = &self.playlists.playlists[idx].name;
        self.notify((self.strings.import_imported_into)(tracks.len(), label));
        let task = self.open_imported_playlist(idx);
        (true, task)
    }

    pub fn handle_create_playlist(&mut self) {
        if self.playlist_create_name.trim().is_empty() {
            return;
        }
        let name = self.playlist_create_name.trim();
        self.playlists.create(name);
        let msg = (self.strings.playlist_created)(name);
        self.playlist_create_name.clear();
        self.notify(msg);
    }

    pub fn is_track_liked(&self, track: &Track) -> bool {
        self.playlists.playlists.first().is_some_and(|playlist| {
            playlist
                .tracks
                .iter()
                .any(|t| t.source == track.source && t.primary_id() == track.primary_id())
        })
    }

    pub fn is_current_track_liked(&self) -> bool {
        self.session
            .queue
            .current()
            .is_some_and(|track| self.is_track_liked(track))
    }

    pub fn toggle_like_current_track(&mut self) {
        if let Some(track) = self.session.queue.current().cloned() {
            self.toggle_track_like(track);
        }
    }

    pub fn toggle_track_like_at(&mut self, pos: ListPos) {
        if let Some(track) = self.get_track_at(pos) {
            self.toggle_track_like(track);
        }
    }

    pub(crate) fn insert_local_playlist_tracks(
        &mut self,
        playlist_idx: usize,
        tracks: &[Track],
        pos: usize,
    ) -> usize {
        let (at, inserted) = self
            .playlists
            .insert_tracks_at(playlist_idx, tracks.iter(), pos);
        if inserted > 0 {
            self.remap_local_playlist_selections(playlist_idx, |selection| {
                crate::util::remap_inserted_indices(selection, at, inserted);
            });
        }
        inserted
    }

    pub(crate) fn remove_local_playlist_tracks(
        &mut self,
        playlist_idx: usize,
        indices: &[usize],
    ) -> usize {
        let removed = self.playlists.remove_tracks_at(playlist_idx, indices);
        if removed > 0 {
            self.remap_local_playlist_selections(playlist_idx, |selection| {
                crate::util::remap_removed_indices(selection, indices);
            });
        }
        removed
    }

    pub fn toggle_track_like(&mut self, track: Track) {
        let (format_message, count) = if self.playlists.playlists.is_empty() {
            self.playlists
                .create_with_tracks_at(self.strings.liked_songs, 0, vec![track]);
            (self.strings.added_to, 1)
        } else if let Some(pos) = self.playlists.playlists[0]
            .tracks
            .iter()
            .position(|t| t.source == track.source && t.primary_id() == track.primary_id())
        {
            self.remove_local_playlist_tracks(0, &[pos]);
            (self.strings.removed_from, 1)
        } else {
            let count = self.insert_local_playlist_tracks(0, std::slice::from_ref(&track), PREPEND);
            (self.strings.added_to, count)
        };
        self.notify(format_message(count, &self.playlists.playlists[0].name));
    }

    pub fn save_browse_as_playlist(&mut self, pane: PaneId) -> Task<Message> {
        let name = match &self.view_data_in(pane).kind {
            ViewKind::Album(r) => r.name.clone(),
            ViewKind::PlaylistView(r) => r.name.clone(),
            ViewKind::SongRadio(data) | ViewKind::ArtistRadio(data) => data.title.clone(),
            _ => return Task::none(),
        };
        let tracks = self.view_data_in(pane).tracks().to_vec();
        if tracks.is_empty() {
            return Task::none();
        }
        let count = tracks.len();
        let idx =
            self.playlists
                .create_with_tracks_at(&name, self.playlists.playlists.len(), tracks);
        let label = &self.playlists.playlists[idx].name;
        self.notify((self.strings.added_to)(count, label));
        Task::none()
    }

    pub fn cycle_playlist(&mut self, dir: isize) -> Task<Message> {
        if self.playlists.playlists.is_empty() {
            self.notify(self.strings.nothing_here);
            return Task::none();
        }
        let len = self.playlists.playlists.len().cast_signed();
        let cur = match &self.view_data().kind {
            ViewKind::Playlist(p) => p.index.cast_signed(),
            _ => {
                if dir < 0 {
                    0
                } else {
                    -1
                }
            }
        };
        let next = ((cur + dir).rem_euclid(len)) as usize;
        self.handle_select_playlist(next)
    }

    pub fn handle_select_playlist(&mut self, index: usize) -> Task<Message> {
        let already_selected =
            matches!(&self.view_data().kind, ViewKind::Playlist(p) if p.index == index);
        if index < self.playlists.playlists.len() && !already_selected {
            self.dialog = None;
            return self.navigate_to_playlist(index);
        }
        Task::none()
    }

    pub fn handle_open_and_play_playlist(&mut self, index: usize) -> Task<Message> {
        let task = self.handle_select_playlist(index);
        if let Some(playlist) = self.playlists.playlists.get(index) {
            if playlist.tracks.is_empty() {
                return task;
            }
            let tracks = playlist.tracks.clone();
            self.set_queue(tracks);
            self.record_now_playing_origin();
        }
        task
    }

    pub fn handle_rename_playlist(&mut self, index: usize, new_name: &str) {
        let new_name = new_name.trim();
        if new_name.is_empty() || index >= self.playlists.playlists.len() {
            return;
        }
        self.playlists.playlists[index].name = new_name.to_string();
        self.playlists.save();
        self.for_each_view_mut(
            |kind| matches!(kind, ViewKind::Playlist(entry) if entry.index == index),
            |view| {
                if let ViewKind::Playlist(entry) = &mut view.kind {
                    entry.name.clear();
                    entry.name.push_str(new_name);
                }
            },
        );
    }

    pub fn handle_delete_playlist(&mut self, index: usize) -> Task<Message> {
        if !self.playlists.delete(index) {
            return Task::none();
        }

        let remaining = self.playlists.playlists.len();
        let prev_focus = self.session.focused;
        let mut nav_task = Task::none();
        if remaining == 0 {
            let panes: Vec<PaneId> = self
                .pane_ids()
                .into_iter()
                .filter(|pane| {
                    matches!(
                        &self.view_data_in(*pane).kind,
                        ViewKind::Playlist(entry) if entry.index == index
                    )
                })
                .collect();
            for pane in panes {
                let &Pane {
                    search_scope: scope,
                    search_provider: provider,
                    ..
                } = self.pane(pane);
                // let provider = self.pane(pane).search_provider;
                // let scope = self.pane(pane).search_scope;
                nav_task = nav_task.chain(
                    self.push_new_view(pane, ViewData::new_search(String::new(), provider, scope)),
                );
            }
            if self.session.panes.contains_key(&prev_focus) {
                self.session.focused = prev_focus;
            }
        }

        let target = if remaining > 0 {
            let new_idx = index.min(remaining - 1);
            Some((new_idx, self.playlists.playlists[new_idx].name.clone()))
        } else {
            None
        };
        let mut saw_playlist = false;
        self.for_each_view_mut(
            |kind| matches!(kind, ViewKind::Playlist(_)),
            |view| {
                saw_playlist = true;
                let ViewKind::Playlist(entry) = &mut view.kind else {
                    return;
                };
                if entry.index > index {
                    entry.index -= 1;
                } else if entry.index == index {
                    view.selection.clear();
                    if let Some((new_idx, new_name)) = &target {
                        entry.index = *new_idx;
                        entry.name.clone_from(new_name);
                    }
                }
            },
        );
        if remaining > 0 && saw_playlist {
            nav_task = nav_task.chain(self.capture_bounds_task());
        }

        self.dialog = None;
        nav_task
    }

    pub fn handle_add_local_music(&mut self, paths: &[PathBuf]) {
        let mut new_tracks = Vec::new();

        for path in paths {
            let path_str = path.to_string_lossy().to_string();
            if let Some(filename) = path.file_stem().and_then(|s| s.to_str()) {
                let duration = crate::infrastructure::audio::probe_duration(&path_str).unwrap_or(0);
                let mut providers = std::collections::HashMap::new();
                providers.insert(
                    crate::domain::catalog::ProviderId::Local,
                    crate::domain::catalog::ProviderTrack {
                        id: filename.to_string(),
                        url: path_str,
                        artist_ids: Vec::new(),
                        duration,
                        thumbnail: String::new(),
                        album: None,
                        play_count: 0,
                        genres: Vec::new(),
                    },
                );
                new_tracks.push(Track {
                    title: filename.to_string(),
                    artists: vec!["Unknown Artist".to_string()],
                    genres: Vec::new(),
                    source: crate::domain::catalog::ProviderId::Local,
                    providers,
                });
            }
        }

        let active = match &self.view_data().kind {
            ViewKind::Playlist(p) => Some(p.index),
            _ => None,
        };
        let Some(idx) = active else {
            self.notify((self.strings.added_local)(new_tracks.len()));
            return;
        };

        let count = self.insert_local_playlist_tracks(idx, &new_tracks, PREPEND);
        self.notify((self.strings.added)(count));
    }

    pub fn handle_add_to_playlist(&mut self, pane: PaneId, playlist_idx: usize, indices: &[usize]) {
        if playlist_idx >= self.playlists.playlists.len() {
            return;
        }

        let tracks = self.get_tracks_at(indices, pane);
        let count = self.insert_local_playlist_tracks(playlist_idx, &tracks, PREPEND);
        self.dialog = None;
        let name = &self.playlists.playlists[playlist_idx].name;
        self.notify((self.strings.added_to)(count, name));
    }

    pub fn handle_remove_from_playlist_batch(&mut self, pane: PaneId, indices: &[usize]) {
        match &self.view_data_in(pane).kind {
            ViewKind::Playlist(p) => {
                let removed = self.remove_local_playlist_tracks(p.index, indices);
                self.notify((self.strings.removed_n)(removed));
            }
            // A server playlist is written on the server, and its rows leave
            // every open page right away; a failed write puts them back.
            ViewKind::PlaylistView(reference)
                if providers::capabilities(reference.provider).server_playlists =>
            {
                self.remove_from_server_playlist(pane, indices);
            }
            _ => {}
        }
    }

    pub fn handle_add_to_trashbin(&mut self, pane: PaneId, indices: &[usize]) {
        let tracks = self.get_tracks_at(indices, pane);
        if tracks.is_empty() {
            return;
        }
        let count = self.trashbin.add_tracks(tracks.iter());
        self.notify((self.strings.added_to)(count, self.strings.trashbin));
    }

    /// Un-trash the target tracks by identity, so it works from any view
    /// showing them — not just the trashbin view.
    pub fn handle_remove_from_trashbin(&mut self, pane: PaneId, indices: &[usize]) {
        let keys: std::collections::HashSet<String> = indices
            .iter()
            .filter_map(|&i| self.get_track_at(ListPos::new(i, pane)))
            .map(|t| t.cache_key())
            .collect();
        let removed_indices = self.trashbin.remove_keys(&keys);
        if !removed_indices.is_empty() {
            self.for_each_view_mut(
                |kind| matches!(kind, ViewKind::Trashbin),
                |view| {
                    crate::util::remap_removed_indices(&mut view.selection, &removed_indices);
                },
            );
        }
        self.notify((self.strings.removed_from)(
            removed_indices.len(),
            self.strings.trashbin,
        ));
    }
}
