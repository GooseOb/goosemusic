//! Selection state and track-list access.
//!
//! Selection is held per list: `Active` in `ViewData`, `Queue` and `Recent`
//! in `MusicPlayer`.

use crate::{
    domain::{catalog::CardData, library::Track},
    infrastructure::support::load_state::LoadState,
    presentation::{
        model::{
            dialog::Dialog,
            interaction::{ListPos, ListSearch, ListSearchTarget},
            pane::{is_main_pane, PaneId, MANUAL_SEARCH_PANE_ID},
            EditManualSearch, ViewData, ViewKind,
        },
        update::{MusicPlayer, QUEUE_PANE_ID, RECENT_PANE_ID},
    },
};

impl MusicPlayer {
    pub fn selection_in(&self, pane: PaneId) -> &[usize] {
        match pane {
            QUEUE_PANE_ID => &self.queue_selected_indices,
            RECENT_PANE_ID => &self.recent_selected_indices,
            MANUAL_SEARCH_PANE_ID => self
                .edit_manual()
                .map_or(&[], |manual| manual.selection.as_slice()),
            _ => &self.pane(pane).view_data().selection,
        }
    }

    /// Whether `index` is selected in the list addressed by `pane`. Selection
    /// vecs are kept sorted (see [`Self::toggle_selection`]), so this is a
    /// binary search.
    pub fn is_selected_in(&self, pane: PaneId, index: usize) -> bool {
        self.selection_in(pane).binary_search(&index).is_ok()
    }

    /// The selection vector of a list, or `None` when the list is gone (a
    /// virtual pane whose popup closed under a stale row message).
    fn selection_mut_in(&mut self, pane: PaneId) -> Option<&mut Vec<usize>> {
        match pane {
            QUEUE_PANE_ID => Some(&mut self.queue_selected_indices),
            RECENT_PANE_ID => Some(&mut self.recent_selected_indices),
            MANUAL_SEARCH_PANE_ID => self.edit_manual_mut().map(|m| &mut m.selection),
            _ => Some(&mut self.pane_mut(pane).view_data_mut().selection),
        }
    }

    /// The Edit popup's manual-search list, addressed by
    /// [`MANUAL_SEARCH_PANE_ID`] so its rows are ordinary track rows.
    pub fn view_tracks_in(&self, pane: PaneId) -> &[Track] {
        if pane == MANUAL_SEARCH_PANE_ID {
            return self.edit_manual().map_or(&[], EditManualSearch::tracks);
        }
        self.tracks_for_view(self.view_data_in(pane))
    }

    /// The tracks a view resolves to: store-backed views read their store.
    pub(crate) fn tracks_for_view<'a>(&'a self, view: &'a ViewData) -> &'a [Track] {
        match &view.kind {
            ViewKind::Playlist(entry) => self
                .playlists
                .playlists
                .get(entry.index)
                .map_or(&[], |p| &p.tracks),
            ViewKind::Trashbin => &self.trashbin.tracks,
            _ => view.tracks(),
        }
    }

    pub fn is_trashed(&self, track: &Track) -> bool {
        self.trashbin.contains(track)
    }

    pub fn select_range_in(&mut self, pane: PaneId, from: usize, to: usize) {
        let Some(sel) = self.selection_mut_in(pane) else {
            return;
        };
        sel.clear();
        sel.extend(from.min(to)..=from.max(to));
    }

    pub fn toggle_selection(&mut self, pos: ListPos) {
        // The popup picks one result, so a pick replaces the previous one
        // instead of extending a selection.
        if pos.pane == MANUAL_SEARCH_PANE_ID {
            if let Some(manual) = self.edit_manual_mut() {
                manual.selection.clear();
                manual.selection.push(pos.index);
            }
            return;
        }
        let Some(sel) = self.selection_mut_in(pos.pane) else {
            return;
        };
        match sel.binary_search(&pos.index) {
            Ok(at) => {
                sel.remove(at);
            }
            Err(at) => {
                sel.insert(at, pos.index);
            }
        }
    }

    pub fn clear_selection(&mut self) {
        let panes: Vec<PaneId> = self.session.panes.keys().copied().collect();
        for pane in panes {
            self.clear_selection_in(pane);
        }
        self.clear_selection_in(QUEUE_PANE_ID);
        self.clear_selection_in(RECENT_PANE_ID);
        if self.edit_manual_open() {
            self.clear_selection_in(MANUAL_SEARCH_PANE_ID);
        }
    }

    pub fn clear_selection_in(&mut self, pane: PaneId) {
        if let Some(sel) = self.selection_mut_in(pane) {
            sel.clear();
        }
    }

    pub fn has_selection(&self) -> bool {
        !self.selection_in(QUEUE_PANE_ID).is_empty()
            || !self.selection_in(RECENT_PANE_ID).is_empty()
            || self
                .session
                .panes
                .keys()
                .any(|p| !self.selection_in(*p).is_empty())
    }

    /// Visit every view snapshot that matches `matches_kind`: every pane's
    /// navigation history plus the now-playing origin snapshot.
    pub(crate) fn for_each_view_mut(
        &mut self,
        mut matches_kind: impl FnMut(&ViewKind) -> bool,
        mut visit: impl FnMut(&mut ViewData),
    ) {
        for pane in self.session.panes.values_mut() {
            for entry in &mut pane.nav_history {
                if matches_kind(&entry.kind) {
                    let view = std::sync::Arc::make_mut(entry);
                    visit(view);
                }
            }
        }
        if let Some(entry) = self.session.now_playing_from.as_mut() {
            if matches_kind(&entry.kind) {
                let view = std::sync::Arc::make_mut(entry);
                visit(view);
            }
        }
    }

    /// Remap the selection of every open and historical view of a local
    /// playlist.
    pub(crate) fn remap_local_playlist_selections(
        &mut self,
        playlist_idx: usize,
        mut remap: impl FnMut(&mut Vec<usize>),
    ) {
        self.for_each_view_mut(
            |kind| matches!(kind, ViewKind::Playlist(entry) if entry.index == playlist_idx),
            |view| remap(&mut view.selection),
        );
    }

    pub(crate) fn handle_select_all(&mut self) {
        let pane = self
            .drag
            .hovered_track()
            .map_or(self.session.focused, |h| h.pane);
        let count = self.track_count_in(pane);
        let Some(sel) = self.selection_mut_in(pane) else {
            return;
        };
        sel.clear();
        sel.extend(crate::presentation::update::pane_first_index(pane)..count);
    }

    pub fn get_track_ref_at(&self, pos: ListPos) -> Option<&Track> {
        let ListPos { index, pane } = pos;
        match pane {
            QUEUE_PANE_ID => self.session.queue.tracks.get(index),
            RECENT_PANE_ID => self.session.queue.recently_played.get(index),
            _ => self.view_tracks_in(pane).get(index),
        }
    }

    pub fn get_track_at(&self, pos: ListPos) -> Option<Track> {
        self.get_track_ref_at(pos).cloned()
    }

    /// Collect the tracks at `indices` in the list addressed by `source`,
    /// skipping any out-of-range entries.
    pub fn get_tracks_at(&self, indices: &[usize], source: PaneId) -> Vec<Track> {
        indices
            .iter()
            .filter_map(|&i| self.get_track_at(ListPos::new(i, source)))
            .collect()
    }

    /// The card rows a pane's search card tab lists; empty for every other
    /// view and for track tabs.
    pub fn search_cards_in(&self, pane: PaneId) -> &[CardData] {
        match &self.view_data_in(pane).kind {
            ViewKind::Search(search) => match &search.tab {
                LoadState::Ready(tab) => tab.cards(),
                _ => &[],
            },
            _ => &[],
        }
    }

    pub fn get_search_card_at(&self, pos: ListPos) -> Option<&CardData> {
        self.search_cards_in(pos.pane).get(pos.index)
    }

    /// The menu/open target for the card at `pos`, exactly as clicking its
    /// row would build it.
    pub(crate) fn search_card_target_at(
        &self,
        pos: ListPos,
    ) -> Option<crate::presentation::model::view_data::CardMenuTarget> {
        let card = self.get_search_card_at(pos)?.card.clone();
        Some(crate::presentation::model::view_data::CardMenuTarget::new(
            card,
        ))
    }

    /// The hovered search card when it belongs to the focused pane, mirroring
    /// `focused_hovered_track`.
    pub fn focused_hovered_search_card(&self) -> Option<ListPos> {
        let pos = self.drag.hovered_search_card()?;
        (pos.pane == self.session.focused).then_some(pos)
    }

    /// The hovered track when it belongs to the focused pane. Keyboard
    /// navigation always acts on the focused pane; a hover in another pane is
    /// ignored. Queue/Recent rows live in the global panel and always count.
    pub fn focused_hovered_track(&self) -> Option<ListPos> {
        let pos = self.drag.hovered_track()?;
        (!is_main_pane(pos.pane) || pos.pane == self.session.focused).then_some(pos)
    }

    /// The active in-list search for `pane` and `target`, if any.
    pub fn list_search_in(&self, pane: PaneId, target: ListSearchTarget) -> Option<&ListSearch> {
        self.list_search
            .as_ref()
            .filter(|s| s.pane == pane && s.target == target)
    }

    /// The hovered row of `pane`'s list for `target`, if any.
    pub fn list_search_current_index(
        &self,
        pane: PaneId,
        target: ListSearchTarget,
    ) -> Option<usize> {
        match target {
            ListSearchTarget::Tracks => self.drag.hovered_track(),
            ListSearchTarget::Lyrics => self.drag.hovered_lyrics(),
        }
        .filter(|pos| pos.pane == pane)
        .map(|pos| pos.index)
    }

    /// Whether `pos` is a match in the active search for its list kind.
    pub fn is_list_search_match(&self, pos: ListPos, target: ListSearchTarget) -> bool {
        self.list_search_in(pos.pane, target)
            .is_some_and(|s| s.matches.binary_search(&pos.index).is_ok())
    }

    /// Whether `pane` has an active search for `target`.
    pub fn is_list_search_open(&self, pane: PaneId, target: ListSearchTarget) -> bool {
        self.list_search_in(pane, target).is_some()
    }

    /// Counts the queue's now-playing entry at index 0, which the queue's
    /// first index skips.
    pub fn track_count_in(&self, pane: PaneId) -> usize {
        match pane {
            QUEUE_PANE_ID => self.session.queue.tracks.len(),
            RECENT_PANE_ID => self.session.queue.recently_played.len(),
            _ => self.view_tracks_in(pane).len(),
        }
    }

    /// The Edit popup's manual-search step, if it is open.
    pub fn edit_manual(&self) -> Option<&EditManualSearch> {
        match &self.dialog {
            Some(Dialog::Edit(edit)) => edit.manual.as_ref(),
            _ => None,
        }
    }

    /// The manual-search step mutably. Panes are never missing (only the
    /// virtual ids are, and this is a real dialog state), so a missing step
    /// means the popup was closed under a stale row message — treat it as
    /// nothing to do rather than panicking.
    pub fn edit_manual_mut(&mut self) -> Option<&mut EditManualSearch> {
        match &mut self.dialog {
            Some(Dialog::Edit(edit)) => edit.manual.as_mut(),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{infrastructure::data::config, presentation::test_support::track};

    fn player() -> MusicPlayer {
        // Same headless construction as the navigation tests: media controls no-op
        // without D-Bus, and nav history is reset to a deterministic Search
        // view (so `view_tracks` reads `view_data.tracks`).
        let mut p = MusicPlayer::new_with(config::Config::default());
        p.reset_test_pane(vec![ViewData::new_search(
            String::new(),
            crate::domain::catalog::ProviderId::YouTube,
            crate::domain::catalog::SearchScope::Songs,
        )]);
        p
    }

    #[test]
    fn recent_selection_toggles_like_other_lists() {
        let mut p = player();
        p.session.queue.recently_played.push_back(track("1"));
        p.session.queue.recently_played.push_back(track("2"));
        let pos0 = ListPos::new(0, RECENT_PANE_ID);
        let pos1 = ListPos::new(1, RECENT_PANE_ID);

        assert!(p.selection_in(RECENT_PANE_ID).is_empty());
        p.toggle_selection(pos0);
        assert_eq!(p.selection_in(RECENT_PANE_ID), &[0]);
        p.toggle_selection(pos1);
        assert_eq!(p.selection_in(RECENT_PANE_ID), &[0, 1]);
        p.toggle_selection(pos0);
        assert_eq!(p.selection_in(RECENT_PANE_ID), &[1]);
        p.clear_selection_in(RECENT_PANE_ID);
        assert!(p.selection_in(RECENT_PANE_ID).is_empty());
        p.clear_selection();
        assert!(p.selection_in(RECENT_PANE_ID).is_empty());
    }

    #[test]
    fn toggle_adds_then_removes_per_list() {
        let mut p = player();
        p.session.queue.tracks = vec![track("1"), track("2")];
        p.view_data_mut().set_tracks(vec![track("1")]);

        let q = ListPos::new(0, QUEUE_PANE_ID);
        let a = ListPos::new(0, p.session.focused);
        p.toggle_selection(q);
        p.toggle_selection(a);
        assert_eq!(p.selection_in(QUEUE_PANE_ID), &[0]);
        assert_eq!(p.selection_in(p.session.focused), &[0]);

        // Selections are scoped per list.
        assert_eq!(p.get_track_at(q).map(|t| t.title), Some("Track 1".into()));
        assert_eq!(p.get_track_at(a).map(|t| t.title), Some("Track 1".into()));

        p.toggle_selection(q);
        assert!(p.selection_in(QUEUE_PANE_ID).is_empty());
        assert_eq!(p.selection_in(p.session.focused), &[0]);

        p.clear_selection();
        assert!(p.selection_in(p.session.focused).is_empty());
    }
}
