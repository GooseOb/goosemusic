use std::thread;

pub(crate) mod view;

use crate::{
    domain::{catalog::SearchScope, library::Track},
    infrastructure::{data::library::Card, providers, support::load_state::LoadState},
    presentation::{
        features::operation::CaptureSearchHistoryRows,
        model::{interaction::ListPos, pane::PaneId, view_data::RadioData, ViewKind},
        update::{BackendResult, Message, MusicPlayer, Task, ViewData},
    },
};

impl MusicPlayer {
    pub fn run_search(&mut self, pane_id: PaneId) -> Task<Message> {
        let pane = self.pane(pane_id);
        let query = pane.search_query.clone();
        let scope = pane.search_scope;
        let provider = pane.search_provider;

        // Switch to Search view. `new_search()` returns an empty, loading
        // state; clear the search-history dropdown.
        // Push as a fresh history slot so the outgoing view survives for Back.
        let new_view = ViewData::new_search(query.clone(), provider, scope);
        let nav_task = self.push_new_view(pane_id, new_view);
        let rid = self.request_ids.next();
        self.view_data_in_mut(pane_id).request_id = rid;
        self.sync_search_scope(pane_id);
        self.close_search_history(pane_id);
        self.drag.clear_hovered_track();
        self.drag.clear_hovered_search_card();

        // A blank query is a browse (charts/trending), not a real search, so
        // it doesn't belong in search history.
        if !query.trim().is_empty() {
            self.search_history
                .push(query.clone(), self.config.max_search_history_stored);
        }

        let tx = self.result_tx.clone();
        Self::spawn_backend_thread(
            rid,
            provider,
            move || crate::infrastructure::providers::search(provider, &query, scope, 0),
            move |(tracks, tab)| BackendResult::SearchResults(rid, tracks, tab),
            tx,
        );
        nav_task
    }

    /// Spawn a background thread that runs `run` (or returns an error), maps
    /// the result into a `BackendResult`, and sends it on `tx`. Failures carry
    /// `rid` (to route them to the requesting pane's slot) and `provider`
    /// (which backend served the request), so the failure toast names both.
    /// All search/radio/browse callers share this one thread body.
    pub(super) fn spawn_backend_thread<T, R, M>(
        rid: u64,
        provider: crate::domain::catalog::ProviderId,
        run: R,
        make_result: M,
        tx: tokio::sync::mpsc::UnboundedSender<BackendResult>,
    ) where
        R: FnOnce() -> anyhow::Result<T> + Send + 'static,
        M: FnOnce(T) -> BackendResult + Send + 'static,
    {
        thread::spawn(move || match run() {
            Ok(tracks) => {
                let _ = tx.send(make_result(tracks));
            }
            Err(e) => {
                let _ = tx.send(BackendResult::SearchError(rid, provider, e.into()));
            }
        });
    }

    pub fn handle_search_execute(&mut self, pane: PaneId) -> Task<Message> {
        if self.pane(pane).show_search_history {
            if let Some(i) = self.drag.hovered_search_history() {
                return self.handle_search_history_select(ListPos::new(i, pane));
            }
        }
        self.run_search(pane)
    }

    pub fn handle_search_scope_changed(
        &mut self,
        pane_id: PaneId,
        scope: SearchScope,
    ) -> Task<Message> {
        let pane = self.pane_mut(pane_id);
        if scope == pane.search_scope {
            return Task::none();
        }
        pane.search_scope = scope;
        self.save_session();
        self.run_search(pane_id)
    }

    /// The localized name of a search scope. `&'static` (not tied to the
    /// player) so it can label a scope chip built outside a view's borrow.
    pub fn scope_name(&self, scope: SearchScope) -> &'static str {
        match scope {
            SearchScope::Songs => self.strings.scope_songs,
            SearchScope::Videos => self.strings.scope_videos,
            SearchScope::Artists => self.strings.scope_artists,
            SearchScope::Albums => self.strings.scope_albums,
            SearchScope::Playlists => self.strings.scope_playlists,
        }
    }

    pub fn stage_search_provider(
        &mut self,
        pane_id: PaneId,
        provider: crate::domain::catalog::ProviderId,
    ) {
        let pane = self.pane(pane_id);
        let current_provider = pane.search_provider;
        let current_scope = pane.search_scope;
        if provider == current_provider {
            return;
        }
        if !providers::capabilities(provider).search {
            self.notify(format!(
                "{}: {}",
                self.strings.provider(provider),
                self.strings.deps_not_installed
            ));
            return;
        }
        self.switch_search_provider(pane_id, provider, current_scope);
        self.notify(self.strings.provider(provider));
    }

    fn switch_search_provider(
        &mut self,
        pane_id: PaneId,
        provider: crate::domain::catalog::ProviderId,
        current_scope: SearchScope,
    ) {
        let scopes = provider.supported_scopes();
        let pane = self.pane_mut(pane_id);
        pane.search_provider = provider;
        if !scopes.contains(&current_scope) {
            pane.search_scope = scopes[0];
        }
        self.save_session();
    }

    pub fn cycle_search_provider(&mut self, pane: PaneId, dir: isize) {
        let list = crate::infrastructure::providers::searchable();
        if list.is_empty() {
            return;
        }
        let cur = list
            .iter()
            .position(|&p| p == self.pane(pane).search_provider)
            .unwrap_or(0)
            .cast_signed();
        let next = list[((cur + dir).rem_euclid(list.len().cast_signed())) as usize];
        self.stage_search_provider(pane, next);
    }

    pub fn stage_search_scope(&mut self, pane_id: PaneId, scope: SearchScope) {
        let pane = self.pane_mut(pane_id);
        if scope == pane.search_scope || !pane.search_provider.supported_scopes().contains(&scope) {
            return;
        }
        pane.search_scope = scope;
        self.save_session();
        self.notify(self.scope_name(scope));
    }

    pub fn cycle_search_scope(&mut self, pane_id: PaneId, dir: isize) {
        let pane = self.pane(pane_id);
        let provider = pane.search_provider;
        let scopes = provider.supported_scopes();
        if scopes.is_empty() {
            return;
        }
        let cur = scopes
            .iter()
            .position(|&s| s == pane.search_scope)
            .unwrap_or(0)
            .cast_signed();
        let next = scopes[((cur + dir).rem_euclid(scopes.len().cast_signed())) as usize];
        self.stage_search_scope(pane_id, next);
    }

    pub fn handle_search_provider_changed(
        &mut self,
        pane_id: PaneId,
        provider: crate::domain::catalog::ProviderId,
    ) -> Task<Message> {
        let pane = self.pane(pane_id);
        let current_provider = pane.search_provider;
        let current_scope = pane.search_scope;
        if provider == current_provider {
            return Task::none();
        }
        self.switch_search_provider(pane_id, provider, current_scope);
        self.run_search(pane_id)
    }

    pub fn handle_search_load_more(&mut self, pane: PaneId) {
        let vd = self.view_data_in(pane);
        let ViewKind::Search(search) = &vd.kind else {
            return;
        };
        // Track tabs page by appending to the loaded track list; card tabs page
        // by appending to the tab's own card list.
        let count = if search.tab.is_track_tab() {
            match &vd.content {
                LoadState::Ready(tracks) => tracks.len(),
                _ => return,
            }
        } else {
            search.tab.card_count().unwrap_or(0)
        };
        if search.exhausted || count == 0 || search.append_in_flight {
            return;
        }
        let scope = SearchScope::from(&search.tab);
        let query = search.query.clone();
        let provider = search.provider;

        // Append targets the slot that issued the original search. The id was
        // zeroed when the initial results landed, so mint a fresh one.
        let rid = self.slot_request_id(pane);
        if let ViewKind::Search(s) = &mut self.view_data_in_mut(pane).kind {
            s.append_in_flight = true;
        }

        let offset = count;
        let tx = self.result_tx.clone();

        thread::spawn(move || {
            let (tracks, tab) = match crate::infrastructure::providers::search_more(
                provider, &query, scope, offset,
            ) {
                Ok(results) => results,
                Err(e) => {
                    let _ = tx.send(BackendResult::SearchError(rid, provider, e.into()));
                    return;
                }
            };
            let _ = tx.send(BackendResult::SearchResultsAppend(rid, tracks, tab));
        });
    }

    pub fn handle_search_history_select(&mut self, pos: ListPos) -> Task<Message> {
        let pane = self.pane_mut(pos.pane);
        let Some(query) = pane.last_filtered_history.get(pos.index).cloned() else {
            return Task::none();
        };
        pane.search_query = query;
        pane.show_search_history = false;
        self.drag.clear_hovered_search_history();
        self.run_search(pos.pane)
    }

    pub fn handle_delete_search_history(&mut self, pos: ListPos) {
        let query = self
            .pane(pos.pane)
            .last_filtered_history
            .get(pos.index)
            .cloned();
        if let Some(query) = query {
            self.search_history.remove(&query);
            self.update_search_history(pos.pane);
        }
    }

    pub fn update_search_history(&mut self, pane: PaneId) {
        let query_lower = self.pane(pane).search_query.to_lowercase();
        let mut filtered = self.search_history.filtered(&query_lower);
        if filtered.len() > self.config.max_search_history_visible {
            filtered.truncate(self.config.max_search_history_visible);
        }
        self.pane_mut(pane).last_filtered_history = filtered;
    }

    pub fn activate_search_input(
        &mut self,
        pane: PaneId,
    ) -> iced::Task<crate::presentation::model::message::Message> {
        self.update_search_history(pane);
        self.pane_mut(pane).show_search_history = true;
        CaptureSearchHistoryRows::new(pane).into()
    }

    pub(crate) fn close_search_history(&mut self, pane: PaneId) -> bool {
        std::mem::replace(&mut self.pane_mut(pane).show_search_history, false)
    }

    /// A search input was clicked (reported by the input's own wrapper, so no
    /// cursor hit-testing is needed). Focuses the pane, closes other histories,
    /// and opens this one. Sets `suppress_history_close` so the press-less
    /// release from the same click does not dismiss what was just opened.
    pub fn handle_search_input_clicked(&mut self, pane: PaneId) -> Task<Message> {
        self.session.focused = pane;
        self.drag.stop();
        for other in self.pane_ids() {
            if other != pane {
                self.close_search_history(other);
            }
        }
        self.suppress_history_close = true;
        self.activate_search_input(pane)
    }

    /// Start a song or artist radio seeded by `provider`. When the track
    /// carries no id for the provider, one is resolved by search inside the
    /// spawned thread before querying the radio.
    pub fn start_radio_provider(
        &mut self,
        pane: PaneId,
        provider: crate::domain::catalog::ProviderId,
        track: &Track,
        artist: bool,
    ) -> Task<Message> {
        if !providers::capabilities(provider).radio {
            self.notify((self.strings.provider_no_radio)(
                &self.strings.provider(provider),
            ));
            return Task::none();
        }
        let artist_id = artist.then(|| track.provider_artist_id(provider)).flatten();
        let (thumb_provider, thumb_id) = match artist_id {
            Some(id) => (
                provider,
                crate::presentation::features::artist::view::header_thumb_key(id),
            ),
            None => (track.source, track.primary_id().to_string()),
        };
        let name = if artist {
            track.primary_artist().to_string()
        } else {
            track.title.clone()
        };
        let data = RadioData {
            title: name.clone(),
            thumb_provider,
            thumb_id,
        };
        let (kind, word, id) = if artist {
            (
                ViewKind::ArtistRadio(data),
                self.strings.radio_word_artist,
                track.provider_artist_id(provider),
            )
        } else {
            (
                ViewKind::SongRadio(data),
                self.strings.radio_word_song,
                track.provider_id(provider),
            )
        };
        self.thumbnail_index
            .ensure(track.source, track.primary_id(), track.thumbnail());
        let nav_task = self.push_new_view(pane, ViewData::new_radio(kind));
        let rid = self.request_ids.next();
        self.view_data_in_mut(pane).request_id = rid;
        self.notify((self.strings.generating_radio_for)(word, &name));
        let id = id.unwrap_or_default().to_string();
        let name = name.clone();
        let seed = track.clone();
        let tx = self.result_tx.clone();
        let not_found = self.strings.could_not_find_on;
        let provider_name = self.strings.provider(provider);
        let radio_fn: fn(
            crate::domain::catalog::ProviderId,
            &str,
        ) -> anyhow::Result<Vec<crate::domain::library::Track>> = if artist {
            crate::infrastructure::providers::radio_artist
        } else {
            crate::infrastructure::providers::radio_song
        };
        Self::spawn_backend_thread(
            rid,
            provider,
            move || {
                let id = if id.is_empty() {
                    let resolved = if artist {
                        crate::infrastructure::providers::resolve_artist_id(provider, &name)?
                    } else {
                        crate::infrastructure::providers::resolve_id(provider, &seed)?
                            .and_then(|t| t.provider_id(provider).map(str::to_owned))
                    };
                    match resolved {
                        Some(id) => id,
                        None => anyhow::bail!((not_found)(&name, &provider_name)),
                    }
                } else {
                    id
                };
                radio_fn(provider, &id)
            },
            move |tracks| BackendResult::RadioResults(rid, tracks),
            tx,
        );
        nav_task
    }

    /// Shared drill-down: switch to the given browse view kind (loading),
    /// fetch its tracks via the provider's `browse()`, and send
    /// `BrowseResults`. All browse parameters are derived from `kind` via
    /// `ViewKind::browse_params`; the originating `provider` selects which
    /// backend answers the browse (`YouTube` cards vs. `MusicBrainz` `artist`/
    /// `release` pages).
    pub fn handle_browse(
        &mut self,
        pane: PaneId,
        kind: &ViewKind,
        provider: crate::domain::catalog::ProviderId,
    ) -> Task<Message> {
        let params = kind
            .browse_params()
            .expect("start_browse called with a non-browse ViewKind");
        let (id, kind_str, label) = (params.id, params.kind, params.name);
        let nav_task = self.push_new_view(
            pane,
            ViewData {
                kind: kind.clone(),
                content: crate::infrastructure::support::load_state::LoadState::Loading,
                ..Default::default()
            },
        );
        let rid = self.request_ids.next();
        self.view_data_in_mut(pane).request_id = rid;
        self.notify((self.strings.opening)(label));
        let tx = self.result_tx.clone();
        let id = id.to_string();
        Self::spawn_backend_thread(
            rid,
            provider,
            move || crate::infrastructure::providers::browse(provider, &id, kind_str),
            move |(tracks, meta)| BackendResult::BrowseResults(rid, tracks, meta),
            tx,
        );
        nav_task
    }

    /// The library entry for the pane's current artist/album/playlist page, so
    /// its header bookmark and browser button can act on what the page is
    /// showing.
    pub fn current_library_item(&self, pane: PaneId) -> Option<Card> {
        self.view_data_in(pane).kind.library_item().map(Card::new)
    }

    /// Save/unsave `item` in the library, reporting which happened as a toast.
    pub fn toggle_library_save_with_toast(&mut self, item: Card) -> Task<Message> {
        let saved = self.toggle_library_save(item);
        self.notify(if saved {
            self.strings.saved_to_library
        } else {
            self.strings.removed_from_library
        });
        Task::none()
    }

    pub fn toggle_library_save(&mut self, item: Card) -> bool {
        if self.library.contains(item.kind, item.provider, &item.id) {
            self.library.remove(item.kind, item.provider, &item.id);
            false
        } else {
            self.library.add(item);
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        domain::catalog::{CustomProviderKind, ProviderId, SearchScope},
        infrastructure::data::{config, custom_providers, library::LibraryKind},
    };

    fn player() -> MusicPlayer {
        let mut p = MusicPlayer::new_with(config::Config::default());
        p.reset_test_pane(vec![ViewData::new_search(
            String::new(),
            ProviderId::YouTube,
            SearchScope::Songs,
        )]);
        p
    }

    fn cards(ids: &[&str]) -> crate::infrastructure::providers::SearchTab {
        crate::infrastructure::providers::SearchTab::Artists(
            ids.iter()
                .map(|id| {
                    crate::domain::catalog::CardData::new(
                        LibraryKind::Artist,
                        ProviderId::YouTube,
                        *id,
                        *id,
                        "",
                        "",
                        "",
                    )
                })
                .collect(),
        )
    }

    #[test]
    fn saving_a_card_from_a_second_provider_keeps_the_first_save() {
        let mut p = player();
        p.library = crate::infrastructure::data::library::LibraryStore::default();
        let card = |provider: ProviderId| {
            Card::new(crate::infrastructure::data::library::LibraryItem {
                kind: LibraryKind::Album,
                id: "123".into(),
                title: "Album".into(),
                thumbnail: String::new(),
                provider,
                url: String::new(),
            })
        };

        assert!(p.toggle_library_save(card(ProviderId::YouTube)));
        assert!(p.toggle_library_save(card(ProviderId::SoundCloud)));
        assert_eq!(p.library.items.len(), 2);

        assert!(!p.toggle_library_save(card(ProviderId::SoundCloud)));
        assert_eq!(p.library.items.len(), 1);
        assert_eq!(p.library.items[0].provider, ProviderId::YouTube);
    }

    /// A full page of card results leaves "Load More" available, and the next
    /// page extends the same tab in place (then a short page ends it).
    #[test]
    fn card_results_page_into_the_artist_tab() {
        let mut p = MusicPlayer::new_with(config::Config::default());
        p.reset_test_pane(vec![ViewData::new_search(
            "kind of blue".into(),
            ProviderId::SoundCloud,
            SearchScope::Artists,
        )]);
        let pane = p.session.focused;
        let rid = p.request_ids.next();
        p.view_data_mut().request_id = rid;
        let _ = p.process_result(BackendResult::SearchResults(
            rid,
            Vec::new(),
            cards(&["a0", "a1", "a2", "a3", "a4", "a5", "a6", "a7", "a8", "a9"]),
        ));

        let ViewKind::Search(search) = &p.view_data().kind else {
            panic!("expected a search view");
        };
        assert_eq!(search.tab.card_count(), Some(10));
        assert!(!search.exhausted, "a full card page keeps Load More");

        let rid = p.slot_request_id(pane);
        let _ = p.process_result(BackendResult::SearchResultsAppend(
            rid,
            Vec::new(),
            cards(&["a10"]),
        ));

        let ViewKind::Search(search) = &p.view_data().kind else {
            panic!("expected a search view");
        };
        assert_eq!(search.tab.card_count(), Some(11), "page appended in place");
        assert!(search.exhausted, "a short page ends the search");
        assert!(!search.append_in_flight);
    }

    #[test]
    fn cycling_providers_without_a_searchable_provider_is_a_no_op() {
        let mut p = player();
        let pane = p.session.focused;
        let _registry = custom_providers::test_registry();
        let mut disabled = ProviderId::builtin_all().to_vec();
        disabled.extend(
            custom_providers::all()
                .into_iter()
                .map(|provider| ProviderId::Custom(provider.kind(), provider.id)),
        );
        providers::set_disabled_providers(disabled);
        let provider = p.pane(pane).search_provider;

        p.cycle_search_provider(pane, 1);

        assert_eq!(p.pane(pane).search_provider, provider);
        providers::set_disabled_providers(Vec::new());
    }

    #[test]
    fn cycling_scopes_without_a_supported_scope_is_a_no_op() {
        let mut p = player();
        let pane = p.session.focused;
        p.pane_mut(pane).search_provider = ProviderId::Custom(CustomProviderKind::S3, 1);
        let scope = p.pane(pane).search_scope;

        p.cycle_search_scope(pane, 1);

        assert_eq!(p.pane(pane).search_scope, scope);
    }

    #[test]
    fn provider_cycle_wraps_and_clamps_scope() {
        let mut p = player();
        let pane = p.session.focused;
        let start = p.pane(pane).search_provider;
        for _ in 0..providers::searchable().len() {
            p.cycle_search_provider(pane, 1);
        }
        assert_eq!(p.pane(pane).search_provider, start);
        assert!(p.notification.is_some());

        p.pane_mut(pane).search_scope = SearchScope::Playlists;
        p.stage_search_provider(pane, ProviderId::LastFm);
        assert_eq!(p.pane(pane).search_provider, ProviderId::LastFm);
        assert_eq!(p.pane(pane).search_scope, SearchScope::Songs);

        p.cycle_search_scope(pane, 1);
        assert_eq!(p.pane(pane).search_scope, SearchScope::Artists);
        p.cycle_search_scope(pane, -1);
        assert_eq!(p.pane(pane).search_scope, SearchScope::Songs);
    }
}
