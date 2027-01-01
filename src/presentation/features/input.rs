use iced::widget::operation;

use crate::{
    domain::{library::Track, playback::QueueTab},
    infrastructure::data::cache::StreamCache,
    presentation::{
        features::lyrics::DisplayedLine,
        model::{
            interaction::{ContextMenuFocus, HoverTarget, ListPos},
            pane::PaneId,
            CardMenuState, ContextMenuState, Dialog, ListSearch, ListSearchTarget, LyricsViewMode,
            ViewKind,
        },
        ui::ids::LIST_SEARCH_ID,
        update::{
            is_main_pane, pane_first_index, Message, MusicPlayer, Task, MANUAL_SEARCH_PANE_ID,
            QUEUE_PANE_ID, RECENT_PANE_ID,
        },
    },
    util::FuzzyQuery,
};

struct RebuiltListSearch {
    pane: PaneId,
    target: ListSearchTarget,
    anchor: usize,
    closest: Option<usize>,
}

fn matching_indices<'a, T: ?Sized + 'a>(
    items: impl Iterator<Item = (usize, &'a T)>,
    matches: impl Fn(&T) -> bool,
) -> Vec<usize> {
    items
        .filter_map(|(index, item)| matches(item).then_some(index))
        .collect()
}

/// The matched index nearest to `from` (by absolute distance, ties resolved
/// to the smaller index), or `None` when there are no matches.
fn closest_match(matches: &[usize], from: usize) -> Option<usize> {
    matches
        .iter()
        .copied()
        .min_by_key(|&m| (m.abs_diff(from), m))
}

/// The match after (`dir = 1`) or before (`dir = -1`) `from`, wrapping around
/// the match list. A single match (or no matches) stays put.
fn step_match(matches: &[usize], from: usize, dir: isize) -> Option<usize> {
    if matches.len() <= 1 {
        return None;
    }
    if dir < 0 {
        let lo = matches.partition_point(|&m| m < from);
        Some(matches[lo.checked_sub(1).unwrap_or(matches.len() - 1)])
    } else {
        let hi = matches.partition_point(|&m| m <= from);
        Some(matches.get(hi).copied().unwrap_or(matches[0]))
    }
}

/// The next index in a menu list of `count` entries, wrapping at both ends;
/// an unfocused list starts at the end nearest the direction. `None` when
/// there is nothing to step through.
fn step(current: Option<usize>, count: usize, dir: isize) -> Option<usize> {
    if count == 0 {
        return None;
    }
    Some(current.map_or(if dir < 0 { count - 1 } else { 0 }, |i| {
        (i.cast_signed() + dir)
            .rem_euclid(count.cast_signed())
            .cast_unsigned()
    }))
}

/// Arrow-key navigation and Enter activation while a context menu is open.
/// Mirrors track-list nav: Up/Down move within the focused pane and wrap at
/// the edges; Left/Right switch between the menu and its submenu. Only menu
/// shortcuts arrive here — the listener gates the rest out.
fn apply_menu_shortcut(
    shortcut: crate::presentation::model::Shortcut,
    menu: &mut ContextMenuState,
    cache: &StreamCache,
) -> Task<Message> {
    use crate::presentation::model::Shortcut as S;
    match shortcut {
        S::MenuUp => {
            let hovered = step_context_menu_focus(menu, cache, -1);
            menu.anchor.hovered = hovered;
            Task::none()
        }
        S::MenuDown => {
            let hovered = step_context_menu_focus(menu, cache, 1);
            menu.anchor.hovered = hovered;
            Task::none()
        }
        S::MenuAcross => {
            context_menu_horizontal(menu, cache);
            Task::none()
        }
        S::MenuActivate => {
            let message = match menu.anchor.hovered {
                Some(ContextMenuFocus::Item(i)) => {
                    menu.actions(cache).get(i).map(|a| a.to_message(menu))
                }
                Some(ContextMenuFocus::Sub(kind, i)) => menu
                    .submenu_providers(kind, cache)
                    .get(i)
                    .map(|p| kind.entry_message(*p, menu)),
                None => None,
            };
            message.map_or_else(Task::none, Task::done)
        }
        _ => Task::none(),
    }
}

/// Up/Down move the card menu's focus and Enter activates it. A card menu
/// has no submenus, so Left/Right do nothing.
fn apply_card_menu_shortcut(
    shortcut: crate::presentation::model::Shortcut,
    menu: &mut CardMenuState,
) -> Task<Message> {
    use crate::presentation::model::Shortcut as S;
    let actions = menu.actions();
    let current = match menu.anchor.hovered {
        Some(ContextMenuFocus::Item(i)) => Some(i),
        _ => None,
    };
    let step = |dir| step(current, actions.len(), dir).map(ContextMenuFocus::Item);
    match shortcut {
        S::MenuUp => {
            menu.anchor.hovered = step(-1);
            Task::none()
        }
        S::MenuDown => {
            menu.anchor.hovered = step(1);
            Task::none()
        }
        S::MenuActivate => match menu.anchor.hovered {
            Some(ContextMenuFocus::Item(i)) => menu
                .actions()
                .get(i)
                .map_or_else(Task::none, |a| Task::done((*a).into())),
            _ => Task::none(),
        },
        _ => Task::none(),
    }
}

fn step_context_menu_focus(
    menu: &ContextMenuState,
    cache: &StreamCache,
    dir: isize,
) -> Option<ContextMenuFocus> {
    // Move within whichever pane focus is currently in; an unfocused menu
    // starts in the main list.
    let (kind, count, current) = match menu.anchor.hovered {
        Some(ContextMenuFocus::Sub(kind, i)) => (
            Some(kind),
            menu.submenu_providers(kind, cache).len(),
            Some(i),
        ),
        other => {
            let i = match other {
                Some(ContextMenuFocus::Item(i)) => Some(i),
                _ => None,
            };
            (None, menu.actions(cache).len(), i)
        }
    };
    let next = step(current, count, dir)?;
    Some(kind.map_or(ContextMenuFocus::Item(next), |kind| {
        ContextMenuFocus::Sub(kind, next)
    }))
}

fn context_menu_horizontal(menu: &mut ContextMenuState, cache: &StreamCache) {
    let focus = match menu.anchor.hovered {
        // Enter the open submenu from its parent row.
        Some(ContextMenuFocus::Item(i)) => {
            let Some(kind) = menu.actions(cache).get(i).and_then(|a| a.submenu()) else {
                return;
            };
            ContextMenuFocus::Sub(kind, 0)
        }
        // Leave the submenu back to its parent row.
        Some(ContextMenuFocus::Sub(kind, _)) => {
            let i = menu
                .actions(cache)
                .iter()
                .position(|a| a.submenu() == Some(kind))
                .unwrap_or(0);
            ContextMenuFocus::Item(i)
        }
        _ => return,
    };
    menu.anchor.hovered = Some(focus);
}

impl MusicPlayer {
    /// Cursor tracking runs only while a press is down (see
    /// `drag_subscription`): every call here is drag work. The first move
    /// after a press re-anchors the threshold origin, which the press-time
    /// cursor can't provide (press messages carry no position).
    pub fn handle_cursor_moved(&mut self, pos: iced::Point) -> Task<Message> {
        self.drag.claim_mouse();
        self.drag.cursor_pos = pos;
        if self.drag.drag_active {
            return self.handle_drag_update();
        }
        if !self.drag.origin_fresh {
            if let Some(pressed) = self.drag.pressed.as_mut() {
                pressed.origin = pos;
            }
            self.drag.origin_fresh = true;
            return Task::none();
        }
        let Some(origin) = self.drag.pressed.as_ref().map(|pd| pd.origin) else {
            return Task::none();
        };
        let dx = (pos.x - origin.x).abs();
        let dy = (pos.y - origin.y).abs();
        if dx > crate::presentation::theme::DRAG_THRESHOLD
            || dy > crate::presentation::theme::DRAG_THRESHOLD
        {
            self.drag.drag_active = true;
            // Reveal the library so it can receive drops.
            if self.drag.is_pressed_card() {
                self.session.library_expanded = true;
            }
            return Task::batch([self.capture_bounds_task(), self.handle_drag_update()]);
        }
        Task::none()
    }

    #[allow(clippy::too_many_lines)]
    pub fn apply_shortcut(
        &mut self,
        shortcut: crate::presentation::model::Shortcut,
    ) -> Task<Message> {
        use crate::presentation::model::Shortcut as S;
        if matches!(shortcut, S::Escape) {
            if let Some(task) = self.palette_escape() {
                return task;
            }
        }
        if let Some(dialog) = self.dialog.as_mut() {
            if matches!(shortcut, S::Escape) {
                if matches!(dialog, Dialog::Edit(_)) && self.edit_manual_open() {
                    return self.handle_edit_manual_cancel();
                }
                self.save_translate_prefs();
                self.dialog = None;
                return Task::none();
            }
            match dialog {
                Dialog::ContextMenu(menu) => {
                    return apply_menu_shortcut(shortcut, menu, &self.stream_cache);
                }
                Dialog::CardMenu(menu) => {
                    return apply_card_menu_shortcut(shortcut, menu);
                }
                Dialog::Palette(_) => {
                    return self.apply_palette_shortcut(shortcut);
                }
                _ => {}
            }
        }
        let task = match shortcut {
            S::OpenListSearch => self.open_list_search(),
            S::OpenPalette => self.open_palette(),
            S::OpenPlaylistPicker => self.open_playlist_picker(),
            S::FocusSearch => {
                let pane = self.session.focused;
                Task::batch([
                    operation::focus::<Message>(crate::presentation::ui::ids::search_input_id(
                        pane,
                    )),
                    self.activate_search_input(pane),
                ])
            }
            S::SplitVertical => {
                let pane = self.session.focused;
                self.split_pane(pane, crate::presentation::model::SplitDir::Vertical)
            }
            S::SplitHorizontal => {
                let pane = self.session.focused;
                self.split_pane(pane, crate::presentation::model::SplitDir::Horizontal)
            }
            S::ClosePane => {
                let pane = self.session.focused;
                self.close_pane(pane)
            }
            S::ToggleSelection => self.toggle_selection_on_focused(),
            S::PlayPause => {
                self.toggle_play_pause();
                Task::none()
            }
            S::OpenMenu => {
                if self.drag.hovered_track().is_some() {
                    self.open_context_menu_for_hovered_track()
                } else {
                    self.open_context_menu_for_hovered_search_card()
                }
            }
            S::ExecuteSearch => {
                let pane = self.session.focused;
                self.run_search(pane)
            }
            S::Escape => {
                let pane = self.session.focused;
                self.selection_anchor = None;
                if self.list_search.is_some() {
                    self.list_search = None;
                } else if self.close_search_history(pane) {
                    self.drag.clear_hovered_search_history();
                } else if let Some(hovered) = self.focused_hovered_track() {
                    self.clear_selection_in(hovered.pane);
                } else if self.has_selection() {
                    self.clear_selection();
                }
                Task::none()
            }
            S::DeleteHovered => {
                self.handle_delete_in_hovered_list();
                Task::none()
            }
            S::FocusNeighbor(dir) => self.focus_neighbor(dir),
            S::NavBack => {
                let pane = self.session.focused;
                self.handle_navigate_back(pane)
            }
            S::NavForward => {
                let pane = self.session.focused;
                self.handle_navigate_forward(pane)
            }
            S::CyclePlaylist(dir) => self.cycle_playlist(dir),
            S::ToggleListFocus => self.toggle_keyboard_list(),
            S::OpenLyrics => {
                let pane = self.session.focused;
                self.handle_show_lyrics(pane)
            }
            S::HoverMove { dir, extend } => {
                if self.list_search.is_some() {
                    return self.handle_list_search_step(dir);
                }
                if let Some(pos) = self.hovered_lyrics_in_focus() {
                    return self.step_hovered_lyric(pos, dir);
                }
                if self.pane(self.session.focused).show_search_history {
                    return self.step_search_history_hover(dir);
                }
                if let Some(pane) = self.search_card_list_pane() {
                    return self.step_hovered_search_card_by(pane, dir, 1, true);
                }
                if extend {
                    self.extend_hovered_selection(dir)
                } else {
                    self.step_hovered_track(dir)
                }
            }
            S::VimG => {
                let now = std::time::Instant::now();
                let is_double = self
                    .pending_vim_g
                    .is_some_and(|t| now.duration_since(t) < std::time::Duration::from_secs(2));
                if is_double {
                    self.pending_vim_g = None;
                    self.edge_hover(true)
                } else {
                    self.pending_vim_g = Some(now);
                    Task::none()
                }
            }
            S::EdgeTo(first) => self.edge_hover(first),
            S::PageStep(dir) => {
                if let Some(pane) = self.search_card_list_pane() {
                    let steps = self.search_card_page_stride(pane);
                    self.step_hovered_search_card_by(pane, dir, steps, false)
                } else {
                    let steps = self.page_stride(self.hovered_pane());
                    self.step_hovered_track_by(dir, steps, false)
                }
            }
            S::HalfPageStep(dir) => {
                if let Some(pane) = self.search_card_list_pane() {
                    let steps = (self.search_card_page_stride(pane) / 2).max(1);
                    self.step_hovered_search_card_by(pane, dir, steps, false)
                } else {
                    let steps = (self.page_stride(self.hovered_pane()) / 2).max(1);
                    self.step_hovered_track_by(dir, steps, false)
                }
            }
            S::CycleProvider(dir) => {
                let pane = self.session.focused;
                self.cycle_search_provider(pane, dir);
                Task::none()
            }
            S::CycleScope(dir) => {
                let pane = self.session.focused;
                self.cycle_search_scope(pane, dir);
                Task::none()
            }
            S::ProviderSlot(index) => {
                let pane = self.session.focused;
                if let Some(&provider) = crate::infrastructure::providers::searchable().get(index) {
                    self.stage_search_provider(pane, provider);
                }
                Task::none()
            }
            S::PaneIndex(index) => self.focus_pane_at(index),
            S::FocusNext(dir) => self.focus_next_pane(dir),
            S::ActivateHovered => {
                if let Some(pos) = self.hovered_lyrics_in_focus() {
                    return self.toggle_active_lyric(pos);
                }
                if let Some(i) = self.drag.hovered_search_history() {
                    return self
                        .handle_search_history_select(ListPos::new(i, self.session.focused));
                }
                if let Some(hovered) = self.focused_hovered_track() {
                    self.handle_play_track(hovered);
                    Task::none()
                } else if let Some(pos) = self.focused_hovered_search_card() {
                    self.open_search_card(pos)
                } else {
                    Task::none()
                }
            }
            S::NextMaybeSearch(backwards) => {
                if self.list_search.is_some() {
                    return self.handle_list_search_step(if backwards { -1 } else { 1 });
                }
                self.next_track();
                Task::none()
            }
            S::PrevTrack => {
                if self.list_search.is_some() {
                    return self.handle_list_search_step(-1);
                }
                self.previous_track();
                Task::none()
            }
            S::CycleQueueTab => self.cycle_queue_tab(),
            S::ToggleMute => {
                self.toggle_mute();
                Task::none()
            }
            S::VolumeDown => {
                self.adjust_volume(-0.05);
                Task::none()
            }
            S::VolumeUp => {
                self.adjust_volume(0.05);
                Task::none()
            }
            S::SeekSecs(secs) => {
                self.seek_by_seconds(secs);
                Task::none()
            }
            S::SelectAll => {
                self.handle_select_all();
                Task::none()
            }
            S::CopySelection => {
                let lyrics = self.hovered_lyrics_in_focus().filter(|pos| {
                    self.session.panes.contains_key(&pos.pane)
                        && self.lyrics_in(pos.pane).is_some_and(|data| {
                            matches!(data.mode, LyricsViewMode::Plain | LyricsViewMode::Synced)
                        })
                });
                if let Some(pos) = lyrics {
                    self.handle_copy_active_lyric(pos.pane)
                } else {
                    self.handle_copy_selected();
                    Task::none()
                }
            }
            S::PasteClipboard => self.handle_paste_clipboard(),
            _ => Task::none(),
        };
        if !matches!(shortcut, S::VimG) {
            self.pending_vim_g = None;
        }
        task
    }

    pub fn apply_palette_shortcut(
        &mut self,
        shortcut: crate::presentation::model::Shortcut,
    ) -> Task<Message> {
        use crate::presentation::model::Shortcut as S;
        match shortcut {
            S::PaletteStep(dir) => self.step_palette(dir),
            S::PaletteEdge(first) => self.move_palette_to(first),
            S::PaletteConfirm { play } => self.confirm_palette(play),
            S::PaletteTab(dir) => self.palette_tab(dir),
            _ => Task::none(),
        }
    }

    fn toggle_selection_on_focused(&mut self) -> Task<Message> {
        if let Some(pos) = self.focused_hovered_track() {
            self.toggle_selection(pos);
        }
        Task::none()
    }

    pub fn switch_queue_tab(&mut self, tab: QueueTab) -> Task<Message> {
        self.session.queue.queue_tab = tab;
        self.drag.clear_hovered_track();
        self.save_session();
        Task::none()
    }

    pub fn cycle_queue_tab(&mut self) -> Task<Message> {
        if !self.session.show_queue {
            self.session.show_queue = true;
        }
        let next = match self.session.queue.queue_tab {
            QueueTab::Queue => QueueTab::RecentlyPlayed,
            QueueTab::RecentlyPlayed => QueueTab::Queue,
        };
        self.switch_queue_tab(next)
    }

    fn page_stride(&self, pane: PaneId) -> usize {
        let height = match pane {
            QUEUE_PANE_ID => self.bounds.queue.as_ref().map(|g| g.bounds.height),
            RECENT_PANE_ID => self.bounds.recent.as_ref().map(|g| g.bounds.height),
            _ => self.bounds.track_geo(pane).map(|g| g.bounds.height),
        };
        Self::stride_for_height(height)
    }

    fn stride_for_height(height: Option<f32>) -> usize {
        height
            .map(|px| (px / crate::presentation::theme::ROW_HEIGHT) as usize)
            .filter(|&n| n > 0)
            .unwrap_or(10)
    }

    fn step_hovered_track_by(&mut self, dir: isize, steps: usize, wrap: bool) -> Task<Message> {
        if self.list_search.is_some() {
            return self.handle_list_search_step(dir);
        }
        let pane = self.session.focused;
        if self.pane(pane).show_search_history {
            let mut task = Task::none();
            for _ in 0..steps.max(1) {
                task = task.chain(self.step_search_history_hover(dir));
            }
            return task;
        }
        let list = self.hovered_pane();
        let count = self.track_count_in(list);
        let first = pane_first_index(list);
        if count <= first {
            return Task::none();
        }
        let cur = match self.focused_hovered_track() {
            Some(pos) if pos.pane == list => pos.index,
            _ => self.drag.recall_focus(list).clamp(first, count - 1),
        };
        let new_idx = if wrap {
            let span = count - first;
            (cur.cast_signed() - first.cast_signed() + dir * steps.max(1).cast_signed())
                .rem_euclid(span.cast_signed()) as usize
                + first
        } else {
            (cur.cast_signed() + dir * steps.max(1).cast_signed())
                .clamp(first.cast_signed(), count.cast_signed() - 1) as usize
        };
        self.selection_anchor = None;
        self.move_hovered(ListPos::new(new_idx, list))
    }

    fn move_hovered_to_edge(&mut self, first: bool) -> Task<Message> {
        if let Some(search) = self.list_search.as_ref() {
            let Some(index) = (if first {
                search.matches.first()
            } else {
                search.matches.last()
            })
            .copied() else {
                return Task::none();
            };
            let (pane, target) = (search.pane, search.target);
            return self.move_search_hover(pane, target, index);
        }
        let pane = self.pane(self.session.focused);
        if pane.show_search_history {
            let count = pane.last_filtered_history.len();
            if count == 0 {
                return Task::none();
            }
            return self.move_search_history_hover_to(if first { 0 } else { count - 1 });
        }
        if let Some(card_pane) = self.search_card_list_pane() {
            let count = self.search_cards_in(card_pane).len();
            let index = if first { 0 } else { count - 1 };
            return self.move_hovered_search_card(ListPos::new(index, card_pane));
        }
        let list = self.hovered_pane();
        let count = self.track_count_in(list);
        let first_index = pane_first_index(list);
        if count <= first_index {
            return Task::none();
        }
        let index = if first { first_index } else { count - 1 };
        self.selection_anchor = None;
        self.move_hovered(ListPos::new(index, list))
    }

    fn extend_hovered_selection(&mut self, dir: isize) -> Task<Message> {
        let list = self.hovered_pane();
        let count = self.track_count_in(list);
        let first = pane_first_index(list);
        if count <= first {
            return Task::none();
        }
        let cur = match self.focused_hovered_track() {
            Some(pos) if pos.pane == list => pos.index,
            _ => self.drag.recall_focus(list).clamp(first, count - 1),
        };
        let anchor = match self.selection_anchor {
            Some(a) if a.pane == list => a,
            _ => {
                let a = ListPos::new(cur, list);
                self.selection_anchor = Some(a);
                a
            }
        };
        let new_idx =
            (cur.cast_signed() + dir).clamp(first.cast_signed(), count.cast_signed() - 1) as usize;
        self.select_range_in(list, anchor.index, new_idx);
        self.move_hovered(ListPos::new(new_idx, list))
    }

    fn toggle_keyboard_list(&mut self) -> Task<Message> {
        if !self.session.show_queue {
            return Task::none();
        }
        let pane = self.session.focused;

        let target = if is_main_pane(self.hovered_pane()) {
            self.session.queue.queue_tab.into()
        } else if self.lyrics_in(pane).is_some() {
            let index = self.lyrics_entry_index(pane);
            return self.move_hovered_lyrics(ListPos::new(index, pane));
        } else {
            pane
        };
        if is_main_pane(target) && !self.search_cards_in(target).is_empty() {
            let count = self.search_cards_in(target).len();
            let index = self.drag.recall_card_focus(target).min(count - 1);
            return self.move_hovered_search_card(ListPos::new(index, target));
        }
        let count = self.track_count_in(target);
        if count <= pane_first_index(target)
            || self.drag.hovered_track().is_some_and(|p| p.pane == target)
        {
            return Task::none();
        }
        let index = self
            .drag
            .recall_focus(target)
            .clamp(pane_first_index(target), count - 1);
        self.move_hovered(ListPos::new(index, target))
    }

    /// Scroll `pos` into view of its list. `center` forces the row to the
    /// middle of the viewport; otherwise the list only scrolls when `pos` is
    /// outside the visible viewport (reveal).
    fn scroll_track_into_view(&self, pos: ListPos) -> Task<Message> {
        let ListPos { index, pane } = pos;

        let Some(bounds) = self.bounds.list_geo(pane).map(|geo| geo.bounds) else {
            return Task::none();
        };

        // The queue's now-playing track renders in its own header, so the
        // scrollable's rows are shifted down by the list's first index.
        let visual_index = index - pane_first_index(pane).min(index);
        let row_y = visual_index as f32 * crate::presentation::theme::ROW_HEIGHT;

        // `scroll_to` with `AbsoluteOffset` sets the scroll position
        // directly, so center the row within the viewport height.
        let absolute =
            (row_y + crate::presentation::theme::ROW_HEIGHT / 2.0 - bounds.height / 2.0).max(0.0);
        let id = crate::presentation::ui::ids::track_list_id(pane);
        operation::scroll_to::<Message>(
            id,
            operation::AbsoluteOffset {
                x: 0.0,
                y: absolute,
            },
        )
    }

    /// Move the hovered track by `dir` (-1 up, +1 down) within its list, looping
    /// at both edges, and center it. Starts from the first row when nothing is
    /// hovered yet. Keyboard navigation always acts on the focused pane; a
    /// hover in another pane is ignored.
    fn step_hovered_track(&mut self, dir: isize) -> Task<Message> {
        let list = self.hovered_pane();
        let count = self.track_count_in(list);
        let first = pane_first_index(list);
        if count <= first {
            return Task::none();
        }
        let new_idx = match self.focused_hovered_track() {
            Some(pos) if pos.pane == list => {
                let span = count - first;
                ((pos.index - first).cast_signed() + dir).rem_euclid(span.cast_signed()) as usize
                    + first
            }
            _ => self.drag.recall_focus(list).clamp(first, count - 1),
        };
        self.move_hovered(ListPos::new(new_idx, list))
    }

    /// Set the hovered track and center it in its list.
    pub(crate) fn move_hovered(&mut self, pos: ListPos) -> Task<Message> {
        self.drag.claim_keyboard_hover();
        self.drag.set_hovered(HoverTarget::Track(pos));
        self.scroll_track_into_view(pos)
    }

    /// The pane whose search card tab owns keyboard navigation, if any: the
    /// focused pane lists cards and no track hover (queue, recent, manual
    /// search) has claimed the keys first.
    fn search_card_list_pane(&self) -> Option<PaneId> {
        if self.edit_manual_open() || self.drag.hovered_track().is_some() {
            return None;
        }
        let pane = self.session.focused;
        (!self.search_cards_in(pane).is_empty()).then_some(pane)
    }

    fn search_card_page_stride(&self, pane: PaneId) -> usize {
        Self::stride_for_height(
            self.bounds
                .cards
                .get(&pane)
                .map(|g| g.bounds.height)
                .filter(|&h| h > 0.0),
        )
    }

    /// Move the hovered search card by `dir * steps`. With `wrap` it loops at
    /// both edges like the track list; otherwise (PageUp/PageDown) it clamps.
    /// Starts from the recalled row when nothing is hovered yet.
    fn step_hovered_search_card_by(
        &mut self,
        pane: PaneId,
        dir: isize,
        steps: usize,
        wrap: bool,
    ) -> Task<Message> {
        let count = self.search_cards_in(pane).len();
        if count == 0 {
            return Task::none();
        }
        let hovered = match self.focused_hovered_search_card() {
            Some(pos) if pos.pane == pane => Some(pos.index),
            _ => None,
        };
        let cur = hovered.unwrap_or_else(|| self.drag.recall_card_focus(pane).min(count - 1));
        let delta = dir * steps.max(1).cast_signed();
        let new_idx = if wrap && hovered.is_none() {
            cur
        } else if wrap {
            (cur.cast_signed() + delta).rem_euclid(count.cast_signed()) as usize
        } else {
            (cur.cast_signed() + delta).clamp(0, count.cast_signed() - 1) as usize
        };
        self.move_hovered_search_card(ListPos::new(new_idx, pane))
    }

    /// Set the hovered search card and center it in its list.
    pub(crate) fn move_hovered_search_card(&mut self, pos: ListPos) -> Task<Message> {
        self.drag.claim_keyboard_hover();
        self.drag.set_hovered(HoverTarget::SearchCard(pos));
        self.scroll_search_card_into_view(pos)
    }

    fn scroll_search_card_into_view(&self, pos: ListPos) -> Task<Message> {
        let Some(bounds) = self
            .bounds
            .cards
            .get(&pos.pane)
            .map(|g| g.bounds)
            .filter(|b| b.height > 0.0)
        else {
            return Task::none();
        };
        let row_y = pos.index as f32 * crate::presentation::theme::ROW_HEIGHT;
        let absolute =
            (row_y + crate::presentation::theme::ROW_HEIGHT / 2.0 - bounds.height / 2.0).max(0.0);
        operation::scroll_to::<Message>(
            crate::presentation::ui::ids::card_list_id(pos.pane),
            operation::AbsoluteOffset {
                x: 0.0,
                y: absolute,
            },
        )
    }

    /// Open the card at `pos`, exactly as clicking its row would.
    fn open_search_card(&mut self, pos: ListPos) -> Task<Message> {
        let Some(target) = self.search_card_target_at(pos) else {
            return Task::none();
        };
        self.open_card(pos.pane, &target.view())
    }

    /// A lyric hover only drives keyboard navigation while it belongs to the
    /// focused pane, mirroring `focused_hovered_track`.
    fn hovered_lyrics_in_focus(&self) -> Option<ListPos> {
        self.drag
            .hovered_lyrics()
            .filter(|pos| pos.pane == self.session.focused)
    }

    fn revalidated_lyric_hover_in_focus(&mut self, pane: PaneId) -> Option<ListPos> {
        self.revalidated_lyric_hover(pane)
            .filter(|pos| pos.pane == self.session.focused)
    }

    /// Send Home/End (and `gg`) to the focused pane's lyric cursor when it owns
    /// the hover, otherwise to its track list.
    fn edge_hover(&mut self, first: bool) -> Task<Message> {
        if self.list_search.is_some() {
            self.move_hovered_to_edge(first)
        } else if let Some(pos) = self.hovered_lyrics_in_focus() {
            self.move_lyric_hover_to_edge(pos, first)
        } else {
            self.move_hovered_to_edge(first)
        }
    }

    /// Step the keyboard hover between lyric lines, wrapping at both ends.
    pub(crate) fn step_hovered_lyric(&mut self, pos: ListPos, dir: isize) -> Task<Message> {
        let Some(pos) = self.revalidated_lyric_hover_in_focus(pos.pane) else {
            return Task::none();
        };
        let indices: Vec<usize> = self
            .lyric_displayed_lines(pos.pane)
            .map(DisplayedLine::index)
            .collect();
        let Some(cur) = indices.iter().position(|&i| i == pos.index) else {
            return Task::none();
        };
        let next = (cur.cast_signed() + dir).rem_euclid(indices.len().cast_signed()) as usize;
        self.move_hovered_lyrics(ListPos::new(indices[next], pos.pane))
    }

    pub(crate) fn move_lyric_hover_to_edge(&mut self, pos: ListPos, first: bool) -> Task<Message> {
        let Some(pos) = self.revalidated_lyric_hover_in_focus(pos.pane) else {
            return Task::none();
        };
        let index = {
            let mut lines = self
                .lyric_displayed_lines(pos.pane)
                .map(DisplayedLine::index);
            if first {
                lines.next()
            } else {
                lines.last()
            }
        };
        let Some(index) = index else {
            return Task::none();
        };
        self.move_hovered_lyrics(ListPos::new(index, pos.pane))
    }

    /// Give the keyboard hover to a lyric line and scroll it into view.
    pub(crate) fn move_hovered_lyrics(&mut self, pos: ListPos) -> Task<Message> {
        self.drag.claim_keyboard_hover();
        self.drag.set_hovered(HoverTarget::Lyrics(pos));
        let total = self.lyric_displayed_lines(pos.pane).count();
        self.lyrics_scroll_task(pos.pane, pos.index, total)
    }

    /// Move the hovered search-history entry by `dir` (-1 up, +1 down),
    /// looping at both edges (last+1 → first, first-1 → last), and center it
    /// in the dropdown viewport — mirroring track-list keyboard nav. Starts
    /// from the first entry when nothing is hovered yet.
    fn step_search_history_hover(&mut self, dir: isize) -> Task<Message> {
        let pane = self.session.focused;
        let count = self.pane(pane).last_filtered_history.len();
        if count == 0 {
            return Task::none();
        }
        let new_idx = match self.drag.hovered_search_history() {
            Some(i) => (i.cast_signed() + dir).rem_euclid(count.cast_signed()) as usize,
            None => 0,
        };
        self.move_search_history_hover_to(new_idx)
    }

    fn move_search_history_hover_to(&mut self, new_idx: usize) -> Task<Message> {
        let pane = self.session.focused;
        self.drag.claim_keyboard_hover();
        self.drag.set_hovered(HoverTarget::SearchHistory(new_idx));
        let y = self
            .bounds
            .search_history
            .get(&pane)
            .and_then(|g| g.rows.get(new_idx).map(|row| (g, row)))
            .map_or(0.0, |(g, row)| {
                // Center the row in the viewport, like `scroll_track_into_view`.
                let row_center = row.y + row.height / 2.0;
                (row_center - g.bounds.y + g.translation_y - g.bounds.height / 2.0).max(0.0)
            });
        operation::scroll_to::<Message>(
            crate::presentation::ui::ids::search_history_list_id(pane),
            iced::widget::operation::AbsoluteOffset { x: 0.0, y },
        )
    }

    fn hovered_pane(&self) -> PaneId {
        // The Edit popup's manual search is the only list a key can reach while
        // its step is open (the panes behind the modal take no input), so it
        // owns navigation until the step closes.
        if self.edit_manual_open() && self.track_count_in(MANUAL_SEARCH_PANE_ID) > 0 {
            return MANUAL_SEARCH_PANE_ID;
        }
        self.drag
            .hovered_track()
            .map_or(self.session.focused, |h| h.pane)
    }

    fn track_search_anchor(&self, pane: PaneId) -> usize {
        self.drag.recall_focus(pane).max(pane_first_index(pane))
    }

    /// Where to anchor the current match when a search opens or its query
    /// changes: the hovered row, or the entry/anchor row when nothing is hovered.
    fn search_anchor(&self, pane: PaneId, target: ListSearchTarget) -> usize {
        self.list_search_current_index(pane, target)
            .unwrap_or_else(|| match target {
                ListSearchTarget::Tracks => self.track_search_anchor(pane),
                ListSearchTarget::Lyrics => self.lyrics_entry_index(pane),
            })
    }

    fn move_search_hover(
        &mut self,
        pane: PaneId,
        target: ListSearchTarget,
        index: usize,
    ) -> Task<Message> {
        let pos = ListPos::new(index, pane);
        match target {
            ListSearchTarget::Tracks => self.move_hovered(pos),
            ListSearchTarget::Lyrics => self.move_hovered_lyrics(pos),
        }
    }

    /// Open the in-list search for the hovered list; with no hover, fall back
    /// to the focused pane's lyrics view.
    pub(crate) fn open_list_search(&mut self) -> Task<Message> {
        if let Some(pos) = self.drag.hovered_lyrics() {
            return self.open_lyrics_search_in(pos.pane);
        }
        if let Some(pos) = self.drag.hovered_track() {
            return self.open_track_list_search_at(pos.pane, pos.index);
        }
        let pane = self.session.focused;
        if matches!(self.pane(pane).view_data().kind, ViewKind::Lyrics(_)) {
            return self.open_lyrics_search_in(pane);
        }
        Task::none()
    }

    /// The button-driven counterpart: a button owns no hovered row, so the
    /// target list is named explicitly and the anchor comes from the list's
    /// recalled focus (its first row when nothing was focused yet).
    pub(crate) fn open_track_list_search_in(&mut self, pane: PaneId) -> Task<Message> {
        let from = self.track_search_anchor(pane);
        self.open_track_list_search_at(pane, from)
    }

    fn list_search_matches(
        &self,
        pane: PaneId,
        target: ListSearchTarget,
        needle: &FuzzyQuery,
    ) -> Vec<usize> {
        match target {
            ListSearchTarget::Tracks => {
                let matches_track = |track: &Track| {
                    needle.matches(&track.title)
                        || track.artists.iter().any(|artist| needle.matches(artist))
                };
                match pane {
                    QUEUE_PANE_ID => matching_indices(
                        self.session.queue.tracks.iter().enumerate(),
                        matches_track,
                    ),
                    RECENT_PANE_ID => matching_indices(
                        self.session.queue.recently_played.iter().enumerate(),
                        matches_track,
                    ),
                    _ => matching_indices(
                        self.view_tracks_in(pane).iter().enumerate(),
                        matches_track,
                    ),
                }
            }
            ListSearchTarget::Lyrics => matching_indices(
                self.lyric_displayed_lines(pane)
                    .map(|line| (line.index(), line.text())),
                |line| needle.matches(line),
            ),
        }
    }

    fn rebuild_list_search(&mut self, query: Option<String>) -> Option<RebuiltListSearch> {
        let search = self.list_search.as_ref()?;
        let (pane, target) = (search.pane, search.target);
        let query = query.unwrap_or_else(|| search.query.clone());
        let needle = FuzzyQuery::new(&query);
        let matches = self.list_search_matches(pane, target, &needle);
        let anchor = self.search_anchor(pane, target);
        let closest = closest_match(&matches, anchor);
        let search = self.list_search.as_mut()?;
        search.query = query;
        search.matches = matches;
        Some(RebuiltListSearch {
            pane,
            target,
            anchor,
            closest,
        })
    }

    fn start_list_search(
        &mut self,
        pane: PaneId,
        target: ListSearchTarget,
        from: usize,
    ) -> Task<Message> {
        let matches = self.list_search_matches(pane, target, &FuzzyQuery::new(""));
        let Some(anchored) = closest_match(&matches, from) else {
            return Task::none();
        };
        self.list_search = Some(ListSearch {
            pane,
            target,
            query: String::new(),
            matches,
        });
        Task::batch([
            self.move_search_hover(pane, target, anchored),
            operation::focus::<Message>(LIST_SEARCH_ID),
        ])
    }

    fn open_track_list_search_at(&mut self, pane: PaneId, from: usize) -> Task<Message> {
        self.start_list_search(pane, ListSearchTarget::Tracks, from)
    }

    pub(crate) fn open_lyrics_search_in(&mut self, pane: PaneId) -> Task<Message> {
        if !self.lyric_search_supported(pane) {
            return Task::none();
        }
        let from = self.search_anchor(pane, ListSearchTarget::Lyrics);
        self.start_list_search(pane, ListSearchTarget::Lyrics, from)
    }

    /// Recompute the match set for the active in-list search against the live
    /// query. The hovered row is re-anchored to the closest match (kept as-is
    /// when it still matches) so the current occurrence follows the query,
    /// and the new current is scrolled into view.
    pub(crate) fn handle_list_search_input(&mut self, query: String) -> Task<Message> {
        let Some(update) = self.rebuild_list_search(Some(query)) else {
            return Task::none();
        };
        self.move_search_hover(
            update.pane,
            update.target,
            update.closest.unwrap_or(update.anchor),
        )
    }

    /// Move the hovered row to the next (`dir = 1`) or previous (`dir = -1`)
    /// match, wrapping around the match list. The hovered row is the current
    /// occurrence, so this is how the user walks between matches; the new
    /// current is scrolled into view.
    pub(crate) fn handle_list_search_step(&mut self, dir: isize) -> Task<Message> {
        let Some(search) = self.list_search.as_ref() else {
            return Task::none();
        };
        let (pane, target) = (search.pane, search.target);
        let from = self.search_anchor(pane, target);
        let Some(index) = step_match(&search.matches, from, dir) else {
            return Task::none();
        };
        self.move_search_hover(pane, target, index)
    }

    /// Drop an in-list search owned by `pane`, if any.
    pub(crate) fn close_list_search_in(&mut self, pane: PaneId) {
        if self.list_search.as_ref().is_some_and(|s| s.pane == pane) {
            self.list_search = None;
        }
    }

    /// Keep a lyrics search consistent with the displayed lines: drop it when
    /// the view can no longer host it, and re-anchor the current match when the
    /// lines change so the counter and hover stay in sync.
    pub(crate) fn reconcile_lyrics_search(&mut self, pane: PaneId) {
        if self
            .list_search_in(pane, ListSearchTarget::Lyrics)
            .is_none()
        {
            return;
        }
        if !self.lyric_search_supported(pane) {
            self.close_list_search_in(pane);
            return;
        }
        let Some(update) = self.rebuild_list_search(None) else {
            return;
        };
        let Some(hovered) = self.drag.hovered_lyrics().filter(|pos| pos.pane == pane) else {
            return;
        };
        let Some(index) = update.closest else {
            return;
        };
        let pos = ListPos::new(index, pane);
        if hovered != pos {
            self.drag.set_hovered(HoverTarget::Lyrics(pos));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        domain::catalog::{ProviderId, SearchScope},
        infrastructure::data::config,
        presentation::{
            features::lyrics::test_support::{open_lyrics, set_plain, track},
            model::ViewData,
        },
    };

    fn player() -> MusicPlayer {
        let mut p = MusicPlayer::new_with(config::Config::default());
        p.reset_test_pane(vec![ViewData::new_search(
            String::new(),
            ProviderId::YouTube,
            SearchScope::Songs,
        )]);
        p.view_data_mut()
            .set_tracks(vec![track("1"), track("2"), track("3")]);
        p
    }

    #[test]
    fn vim_step_wraps_and_page_clamps() {
        let mut p = player();
        let pane = p.session.focused;
        let pos = |i| ListPos::new(i, pane);
        let _ = p.step_hovered_track_by(1, 1, true);
        assert_eq!(p.drag.hovered_track(), Some(pos(1)));
        let _ = p.step_hovered_track_by(-1, 1, true);
        assert_eq!(p.drag.hovered_track(), Some(pos(0)));
        let _ = p.step_hovered_track_by(-1, 1, true);
        assert_eq!(p.drag.hovered_track(), Some(pos(2)));
        let _ = p.step_hovered_track_by(1, 99, false);
        assert_eq!(p.drag.hovered_track(), Some(pos(2)));
        let _ = p.move_hovered_to_edge(true);
        assert_eq!(p.drag.hovered_track(), Some(pos(0)));
        let _ = p.move_hovered_to_edge(false);
        assert_eq!(p.drag.hovered_track(), Some(pos(2)));
    }

    fn card_player() -> MusicPlayer {
        use crate::{
            domain::catalog::CardData,
            infrastructure::{data::library::LibraryKind, providers::SearchTab},
            presentation::model::ViewKind,
        };

        let mut p = MusicPlayer::new_with(config::Config::default());
        p.reset_test_pane(vec![ViewData::new_search(
            "kind of blue".into(),
            ProviderId::YouTube,
            SearchScope::Albums,
        )]);
        let cards = ["a", "b", "c"]
            .iter()
            .map(|id| {
                CardData::new(
                    LibraryKind::Album,
                    ProviderId::YouTube,
                    *id,
                    *id,
                    "",
                    "",
                    "",
                )
            })
            .collect();
        if let ViewKind::Search(search) = &mut p.view_data_mut().kind {
            search.tab = crate::infrastructure::support::load_state::LoadState::Ready(
                SearchTab::Albums(cards),
            );
        }
        p
    }

    #[test]
    fn search_card_keyboard_navigation_wraps_pages_and_edges() {
        use crate::presentation::model::Shortcut;

        let mut p = card_player();
        let pane = p.session.focused;
        let pos = |i| ListPos::new(i, pane);
        let down = || {
            Message::Shortcut(Shortcut::HoverMove {
                dir: 1,
                extend: false,
            })
        };

        // Nothing hovered yet: the first step lands on the first row, then
        // steps wrap at both edges like the track list.
        let _ = p.update(down());
        assert_eq!(p.drag.hovered_search_card(), Some(pos(0)));
        let _ = p.update(down());
        assert_eq!(p.drag.hovered_search_card(), Some(pos(1)));
        let _ = p.update(down());
        let _ = p.update(down());
        assert_eq!(p.drag.hovered_search_card(), Some(pos(0)));
        let _ = p.update(Message::Shortcut(Shortcut::HoverMove {
            dir: -1,
            extend: false,
        }));
        assert_eq!(p.drag.hovered_search_card(), Some(pos(2)));

        // Mouse hover is the same cursor: stepping continues from it, and it
        // is remembered as the pane's card focus.
        p.drag.claim_mouse();
        let _ = p.update(Message::HoverStart(HoverTarget::SearchCard(pos(1))));
        assert_eq!(p.drag.recall_card_focus(pane), 1);
        let _ = p.update(down());
        assert_eq!(p.drag.hovered_search_card(), Some(pos(2)));

        // Page steps clamp instead of wrapping; half-page steps do the same.
        let _ = p.update(Message::Shortcut(Shortcut::PageStep(1)));
        assert_eq!(p.drag.hovered_search_card(), Some(pos(2)));
        let _ = p.update(Message::Shortcut(Shortcut::PageStep(-1)));
        assert_eq!(p.drag.hovered_search_card(), Some(pos(0)));
        let _ = p.update(Message::Shortcut(Shortcut::HalfPageStep(1)));
        assert_eq!(p.drag.hovered_search_card(), Some(pos(2)));
        let _ = p.update(Message::Shortcut(Shortcut::HalfPageStep(-1)));
        assert_eq!(p.drag.hovered_search_card(), Some(pos(0)));
        let _ = p.update(Message::Shortcut(Shortcut::EdgeTo(false)));
        assert_eq!(p.drag.hovered_search_card(), Some(pos(2)));
        let _ = p.update(Message::Shortcut(Shortcut::VimG));
        let _ = p.update(Message::Shortcut(Shortcut::VimG));
        assert_eq!(p.drag.hovered_search_card(), Some(pos(0)));
    }

    #[test]
    fn search_card_enter_opens_it_and_menu_key_opens_its_menu() {
        use crate::presentation::model::{Dialog, Shortcut};

        let mut p = card_player();
        let pane = p.session.focused;
        let _ = p.update(Message::HoverStart(HoverTarget::SearchCard(ListPos::new(
            1, pane,
        ))));

        let _ = p.update(Message::Shortcut(Shortcut::OpenMenu));
        assert!(matches!(p.dialog, Some(Dialog::CardMenu(_))));
        let _ = p.update(Message::Shortcut(Shortcut::Escape));
        assert!(p.dialog.is_none());

        let _ = p.update(Message::Shortcut(Shortcut::ActivateHovered));
        assert!(
            matches!(&p.view_data().kind, ViewKind::Album(album) if album.id == "b"),
            "Enter drills into the focused card"
        );
    }

    #[test]
    fn search_card_keys_yield_to_a_hovered_queue_track() {
        use crate::presentation::model::Shortcut;

        let mut p = card_player();
        let pane = p.session.focused;
        p.session.show_queue = true;
        p.session.queue.tracks = vec![track("q0"), track("q1"), track("q2")];
        p.drag
            .set_hovered(HoverTarget::Track(ListPos::new(1, QUEUE_PANE_ID)));

        let _ = p.update(Message::Shortcut(Shortcut::HoverMove {
            dir: 1,
            extend: false,
        }));

        assert_eq!(p.drag.hovered_track(), Some(ListPos::new(2, QUEUE_PANE_ID)));
        assert_eq!(p.drag.hovered_search_card(), None);

        // Toggling list focus back returns to the card tab's recalled row.
        p.drag
            .set_hovered(HoverTarget::SearchCard(ListPos::new(2, pane)));
        p.drag
            .set_hovered(HoverTarget::Track(ListPos::new(1, QUEUE_PANE_ID)));
        let _ = p.toggle_keyboard_list();
        assert_eq!(p.drag.hovered_search_card(), Some(ListPos::new(2, pane)));
    }

    #[test]
    fn shift_extend_selects_range_and_plain_move_clears_anchor() {
        let mut p = player();
        let pane = p.session.focused;
        let _ = p.extend_hovered_selection(1);
        assert_eq!(p.selection_in(pane), &[0, 1]);
        let _ = p.extend_hovered_selection(1);
        assert_eq!(p.selection_in(pane), &[0, 1, 2]);
        let _ = p.step_hovered_track_by(1, 1, true);
        assert!(p.selection_anchor.is_none());
        assert_eq!(p.drag.hovered_track(), Some(ListPos::new(0, pane)));
    }

    #[test]
    fn t_cycles_queue_tab_and_opens_hidden_panel() {
        use crate::presentation::model::Shortcut;
        let mut p = player();
        p.session.show_queue = true;
        assert_eq!(p.session.queue.queue_tab, QueueTab::Queue);
        let _ = p.update(Message::Shortcut(Shortcut::CycleQueueTab));
        assert_eq!(p.session.queue.queue_tab, QueueTab::RecentlyPlayed);
        let _ = p.update(Message::Shortcut(Shortcut::CycleQueueTab));
        assert_eq!(p.session.queue.queue_tab, QueueTab::Queue);

        p.session.show_queue = false;
        let _ = p.update(Message::Shortcut(Shortcut::CycleQueueTab));
        assert!(p.session.show_queue);
        assert_eq!(p.session.queue.queue_tab, QueueTab::RecentlyPlayed);
    }

    #[test]
    fn focusing_a_one_track_queue_does_not_panic() {
        let mut p = player();
        p.session.show_queue = true;
        p.session.queue.tracks = vec![track("q")];

        let _ = p.toggle_keyboard_list();

        assert!(p.drag.hovered_track().is_none());
    }

    #[test]
    fn toggling_list_focus_moves_between_lyrics_and_queue() {
        use crate::presentation::model::{LyricsData, LyricsViewMode, ViewKind};

        let mut p = player();
        let pane = p.session.focused;
        p.session.show_queue = true;
        p.session.queue.tracks = vec![track("q0"), track("q1")];
        p.view_data_in_mut(pane).kind = ViewKind::Lyrics(LyricsData {
            mode: LyricsViewMode::Plain,
            ..Default::default()
        });
        let _ = p.move_hovered_lyrics(ListPos::new(0, pane));
        assert_eq!(p.drag.hovered_lyrics(), Some(ListPos::new(0, pane)));

        let _ = p.toggle_keyboard_list();
        assert_eq!(p.drag.hovered_track(), Some(ListPos::new(1, QUEUE_PANE_ID)));
        assert_eq!(p.drag.hovered_lyrics(), None);

        let _ = p.toggle_keyboard_list();
        assert_eq!(p.drag.hovered_lyrics(), Some(ListPos::new(0, pane)));
        assert!(p.drag.hovered_track().is_none());
    }

    #[test]
    fn lyric_keys_ignore_a_hover_in_a_nonfocused_pane() {
        use crate::presentation::model::{LyricsData, Shortcut, ViewKind};

        let mut p = player();
        let pane = p.session.focused;
        let _ = p.split_pane(pane, crate::presentation::model::pane::SplitDir::Horizontal);
        let other = *p.session.panes.keys().find(|&&id| id != pane).unwrap();
        p.view_data_in_mut(pane).kind = ViewKind::Lyrics(LyricsData {
            mode: LyricsViewMode::Plain,
            ..Default::default()
        });
        p.view_data_in_mut(other).set_tracks(Vec::new());
        p.drag
            .set_hovered(HoverTarget::Lyrics(ListPos::new(1, pane)));
        p.session.focused = other;

        let _ = p.apply_shortcut(Shortcut::HoverMove {
            dir: 1,
            extend: false,
        });

        assert_eq!(p.drag.hovered_lyrics(), Some(ListPos::new(1, pane)));
    }

    #[test]
    fn arrows_step_the_lyric_hover_without_changing_the_active_line() {
        use crate::presentation::model::{LyricsViewMode, Shortcut};

        let mut p = player();
        let pane = p.session.focused;
        open_lyrics(&mut p, pane, LyricsViewMode::Plain);
        set_plain(&mut p, pane, &["a", "b", "c"]);
        p.lyrics_in_mut(pane).unwrap().state.picked_line = Some(0);
        let _ = p.move_hovered_lyrics(ListPos::new(0, pane));

        let _ = p.apply_shortcut(Shortcut::HoverMove {
            dir: 1,
            extend: false,
        });

        assert_eq!(p.drag.hovered_lyrics(), Some(ListPos::new(1, pane)));
        assert_eq!(p.lyrics_in(pane).unwrap().state.picked_line, Some(0));

        let _ = p.apply_shortcut(Shortcut::HoverMove {
            dir: -1,
            extend: false,
        });
        assert_eq!(p.drag.hovered_lyrics(), Some(ListPos::new(0, pane)));
    }

    #[test]
    fn track_list_search_sees_the_whole_wrapped_recent_deque() {
        use std::collections::VecDeque;

        let mut p = player();
        let named = |title: &str| Track {
            title: title.to_string(),
            artists: Vec::new(),
            ..track(title)
        };
        let mut recent = VecDeque::with_capacity(4);
        for title in [
            "Alpha", "Bravo", "Charlie", "Delta", "Echo", "Foxtrot", "Golf",
        ] {
            recent.push_back(named(title));
        }
        for _ in 0..3 {
            recent.pop_front();
        }
        for title in ["Hotel", "India", "Juliet"] {
            recent.push_back(named(title));
        }
        assert!(!recent.as_slices().1.is_empty());
        p.session.queue.recently_played = recent;
        p.list_search = Some(ListSearch {
            pane: RECENT_PANE_ID,
            target: ListSearchTarget::Tracks,
            query: String::new(),
            matches: Vec::new(),
        });

        let _ = p.handle_list_search_input("India".into());

        assert_eq!(p.list_search.as_ref().unwrap().matches, [5]);
    }

    #[test]
    fn opening_list_search_from_a_button_uses_the_named_pane_and_anchor() {
        let mut p = player();

        let pane = p.session.focused;
        let _ = p.open_track_list_search_in(pane);
        let search = p.list_search.as_ref().unwrap();
        assert_eq!(search.pane, pane);
        assert_eq!(search.target, ListSearchTarget::Tracks);
        assert_eq!(p.drag.hovered_track(), Some(ListPos::new(0, pane)));

        p.session.show_queue = true;
        p.session.queue.tracks = vec![track("q0"), track("q1"), track("q2")];
        let _ = p.open_track_list_search_in(QUEUE_PANE_ID);
        let search = p.list_search.as_ref().unwrap();
        assert_eq!(search.pane, QUEUE_PANE_ID);
        assert_eq!(search.target, ListSearchTarget::Tracks);
        assert_eq!(search.matches, [0, 1, 2]);
        // The now-playing row renders outside the scrollable, so the queue's
        // first searchable row is 1, not 0.
        assert_eq!(p.drag.hovered_track(), Some(ListPos::new(1, QUEUE_PANE_ID)));
    }

    #[test]
    fn stepping_a_shrunk_queue_does_not_panic() {
        let mut p = player();
        p.session.queue.tracks = vec![track("1"), track("2"), track("3")];
        p.drag
            .set_hovered(HoverTarget::Track(ListPos::new(2, QUEUE_PANE_ID)));
        p.session.queue.tracks = vec![track("1")];

        let _ = p.step_hovered_track(1);

        assert_eq!(p.drag.hovered_track(), Some(ListPos::new(2, QUEUE_PANE_ID)));
    }

    #[test]
    fn escape_closes_palette() {
        use crate::presentation::model::{Dialog, Shortcut};
        let mut p = player();
        let _ = p.update(Message::Shortcut(Shortcut::OpenPalette));
        assert!(matches!(p.dialog, Some(Dialog::Palette(_))));
        let _ = p.update(Message::Shortcut(Shortcut::Escape));
        assert!(p.dialog.is_none());

        let _ = p.update(Message::OpenPlaylistAdd(vec![0]));
        assert!(matches!(p.dialog, Some(Dialog::Palette(_))));
        let _ = p.update(Message::Shortcut(Shortcut::Escape));
        assert!(p.dialog.is_none());
    }

    #[test]
    fn escape_closes_context_menu() {
        use crate::presentation::model::{Dialog, Shortcut};
        let mut p = player();
        let pane = p.session.focused;
        let _ = p.move_hovered(ListPos::new(0, pane));
        let _ = p.update(Message::Shortcut(Shortcut::OpenMenu));
        assert!(matches!(p.dialog, Some(Dialog::ContextMenu(_))));
        let _ = p.update(Message::Shortcut(Shortcut::Escape));
        assert!(p.dialog.is_none());
    }

    #[test]
    fn palette_shortcuts_pick_the_mode_and_esc_closes() {
        use crate::presentation::model::{
            palette::{PaletteFilter, PaletteGroup},
            Dialog, PaletteMode, Shortcut,
        };
        let mut p = player();
        p.playlists.create("Chill");

        let _ = p.update(Message::Shortcut(Shortcut::OpenPalette));
        let Some(Dialog::Palette(palette)) = &p.dialog else {
            panic!("expected the palette");
        };
        assert_eq!(palette.mode, PaletteMode::All);
        let _ = p.update(Message::Shortcut(Shortcut::Escape));
        assert!(p.dialog.is_none());

        let _ = p.update(Message::Shortcut(Shortcut::OpenPlaylistPicker));
        let Some(Dialog::Palette(palette)) = &p.dialog else {
            panic!("expected the palette");
        };
        assert_eq!(palette.mode, PaletteMode::All);
        assert_eq!(palette.filter, PaletteFilter::Playlists);
        assert_eq!(palette.query, "#");
        let rows = palette.rows(&p);
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|row| row.group == PaletteGroup::Playlists));
        let _ = p.update(Message::Shortcut(Shortcut::Escape));
        let Some(Dialog::Palette(palette)) = &p.dialog else {
            panic!("the filter backs out before the palette closes");
        };
        assert_eq!(palette.filter, PaletteFilter::All);
        let _ = p.update(Message::Shortcut(Shortcut::Escape));
        assert!(p.dialog.is_none());
    }

    #[test]
    fn double_g_jumps_to_first_row() {
        use crate::presentation::model::Shortcut;
        let mut p = player();
        let pane = p.session.focused;
        let _ = p.move_hovered_to_edge(false);
        assert_eq!(p.drag.hovered_track(), Some(ListPos::new(2, pane)));
        let _ = p.update(Message::Shortcut(Shortcut::VimG));
        assert!(p.pending_vim_g.is_some());
        assert_eq!(p.drag.hovered_track(), Some(ListPos::new(2, pane)));
        let _ = p.update(Message::Shortcut(Shortcut::VimG));
        assert_eq!(p.drag.hovered_track(), Some(ListPos::new(0, pane)));
    }

    #[test]
    fn lyrics_search_matches_lines_and_steps_through_occurrences() {
        use crate::presentation::model::Shortcut;

        let mut p = player();
        let pane = p.session.focused;
        open_lyrics(&mut p, pane, LyricsViewMode::Plain);
        set_plain(
            &mut p,
            pane,
            &[
                "Morning light",
                "Echoes in the rain",
                "Morning again",
                "Night",
            ],
        );

        let _ = p.update(Message::Shortcut(Shortcut::OpenListSearch));
        let search = p.list_search.as_ref().unwrap();
        assert_eq!(search.pane, pane);
        assert_eq!(search.target, ListSearchTarget::Lyrics);
        assert_eq!(search.matches, [0, 1, 2, 3]);
        assert_eq!(p.drag.hovered_lyrics(), Some(ListPos::new(0, pane)));

        let _ = p.update(Message::ListSearchInput("morning".into()));
        let search = p.list_search.as_ref().unwrap();
        assert_eq!(search.query, "morning");
        assert_eq!(search.matches, [0, 2]);
        assert!(p.is_list_search_match(ListPos::new(0, pane), ListSearchTarget::Lyrics));
        assert!(!p.is_list_search_match(ListPos::new(1, pane), ListSearchTarget::Lyrics));
        assert_eq!(search.match_position(Some(0)), Some(1));

        let _ = p.update(Message::ListSearchNext);
        assert_eq!(p.drag.hovered_lyrics(), Some(ListPos::new(2, pane)));
        assert_eq!(
            p.list_search.as_ref().unwrap().match_position(Some(2)),
            Some(2)
        );
        let _ = p.update(Message::ListSearchNext);
        assert_eq!(p.drag.hovered_lyrics(), Some(ListPos::new(0, pane)));
        let _ = p.update(Message::ListSearchPrev);
        assert_eq!(p.drag.hovered_lyrics(), Some(ListPos::new(2, pane)));

        let _ = p.update(Message::Shortcut(Shortcut::Escape));
        assert!(p.list_search.is_none());
    }

    #[test]
    fn lyrics_search_follows_keyboard_navigation_and_edges() {
        use crate::presentation::model::Shortcut;

        let mut p = player();
        let pane = p.session.focused;
        open_lyrics(&mut p, pane, LyricsViewMode::Plain);
        set_plain(
            &mut p,
            pane,
            &["alpha one", "beta", "alpha two", "gamma", "alpha three"],
        );
        let _ = p.open_lyrics_search_in(pane);
        let _ = p.update(Message::ListSearchInput("alpha".into()));
        assert_eq!(p.list_search.as_ref().unwrap().matches, [0, 2, 4]);
        assert_eq!(p.drag.hovered_lyrics(), Some(ListPos::new(0, pane)));

        let _ = p.update(Message::Shortcut(Shortcut::HoverMove {
            dir: 1,
            extend: false,
        }));
        assert_eq!(p.drag.hovered_lyrics(), Some(ListPos::new(2, pane)));
        let _ = p.update(Message::Shortcut(Shortcut::NextMaybeSearch(false)));
        assert_eq!(p.drag.hovered_lyrics(), Some(ListPos::new(4, pane)));
        let _ = p.update(Message::Shortcut(Shortcut::EdgeTo(true)));
        assert_eq!(p.drag.hovered_lyrics(), Some(ListPos::new(0, pane)));
        let _ = p.update(Message::Shortcut(Shortcut::EdgeTo(false)));
        assert_eq!(p.drag.hovered_lyrics(), Some(ListPos::new(4, pane)));
    }

    #[test]
    fn lyrics_search_only_covers_displayed_synced_lines() {
        use crate::{
            infrastructure::lyrics::{LyricLine, Lyrics, LyricsProvider},
            presentation::model::Shortcut,
        };

        let mut p = player();
        let pane = p.session.focused;
        open_lyrics(&mut p, pane, LyricsViewMode::Synced);
        let lyrics = Lyrics {
            lines: vec![
                LyricLine {
                    time: Some(1.0),
                    text: "First line".into(),
                    description: String::new(),
                },
                LyricLine {
                    time: None,
                    text: "Hidden chorus".into(),
                    description: String::new(),
                },
                LyricLine {
                    time: Some(2.0),
                    text: "Second line".into(),
                    description: String::new(),
                },
            ],
            plain: String::new(),
            provider: LyricsProvider::LrcLib,
            translations: Vec::new(),
        };
        p.lyrics_in_mut(pane)
            .unwrap()
            .apply_lyrics("id", lyrics, None, Vec::new());

        let _ = p.update(Message::Shortcut(Shortcut::OpenListSearch));
        assert_eq!(
            p.list_search.as_ref().unwrap().target,
            ListSearchTarget::Lyrics
        );
        let _ = p.update(Message::ListSearchInput("chorus".into()));
        assert!(p.list_search.as_ref().unwrap().matches.is_empty());
        let _ = p.update(Message::ListSearchInput("line".into()));
        assert_eq!(p.list_search.as_ref().unwrap().matches, [0, 2]);
    }

    #[test]
    fn ctrl_f_follows_the_hovered_queue_even_when_the_focused_pane_shows_lyrics() {
        use crate::presentation::model::Shortcut;

        let mut p = player();
        let pane = p.session.focused;
        open_lyrics(&mut p, pane, LyricsViewMode::Plain);
        set_plain(&mut p, pane, &["Alpha", "Beta"]);
        p.session.queue.tracks = vec![track("q0"), track("q1")];
        p.drag
            .set_hovered(HoverTarget::Track(ListPos::new(1, QUEUE_PANE_ID)));

        let _ = p.update(Message::Shortcut(Shortcut::OpenListSearch));

        let search = p.list_search.as_ref().unwrap();
        assert_eq!(search.pane, QUEUE_PANE_ID);
        assert_eq!(search.target, ListSearchTarget::Tracks);
        assert_eq!(search.matches, [0, 1]);
        assert_eq!(p.drag.hovered_track(), Some(ListPos::new(1, QUEUE_PANE_ID)));
    }

    #[test]
    fn lyrics_search_reanchors_when_displayed_lines_change() {
        use crate::presentation::model::Shortcut;

        let mut p = player();
        let pane = p.session.focused;
        open_lyrics(&mut p, pane, LyricsViewMode::Plain);
        set_plain(&mut p, pane, &["Alpha", "Beta", "Alpha again", "Gamma"]);
        let _ = p.update(Message::Shortcut(Shortcut::OpenListSearch));
        let _ = p.update(Message::ListSearchInput("alpha".into()));
        let _ = p.update(Message::ListSearchNext);
        assert_eq!(p.drag.hovered_lyrics(), Some(ListPos::new(2, pane)));

        set_plain(&mut p, pane, &["Beta", "Alpha"]);
        p.drag.claim_mouse();
        p.revalidate_lyrics_view(pane);

        let search = p.list_search.as_ref().unwrap();
        assert_eq!(search.matches, [1]);
        assert_eq!(p.drag.hovered_lyrics(), Some(ListPos::new(1, pane)));
        assert_eq!(search.match_position(Some(1)), Some(1));
        assert!(!p.drag.is_hover_controlled);
        assert!(p.drag.hover_guard_until.is_none());
    }

    #[test]
    fn lyrics_search_reconciliation_preserves_unrelated_hover() {
        use crate::presentation::model::Shortcut;

        let mut p = player();
        let pane = p.session.focused;
        open_lyrics(&mut p, pane, LyricsViewMode::Plain);
        set_plain(&mut p, pane, &["Alpha", "Beta"]);
        let _ = p.update(Message::Shortcut(Shortcut::OpenListSearch));
        let _ = p.update(Message::ListSearchInput("alpha".into()));
        assert_eq!(p.drag.hovered_lyrics(), Some(ListPos::new(0, pane)));

        p.session.queue.tracks = vec![track("q0"), track("q1")];
        let track_pos = ListPos::new(1, QUEUE_PANE_ID);
        p.drag.set_hovered(HoverTarget::Track(track_pos));
        set_plain(&mut p, pane, &["Beta", "Alpha", "Alpha"]);
        p.drag.claim_mouse();
        p.revalidate_lyrics_view(pane);

        let search = p.list_search.as_ref().unwrap();
        assert_eq!(search.matches, [1, 2]);
        assert!(p.drag.hovered_lyrics().is_none());
        assert_eq!(p.drag.hovered_track(), Some(track_pos));

        let other_pos = ListPos::new(0, pane + 1);
        p.drag.set_hovered(HoverTarget::Lyrics(other_pos));
        set_plain(&mut p, pane, &["Alpha", "Beta"]);
        p.drag.claim_mouse();
        p.revalidate_lyrics_view(pane);

        let search = p.list_search.as_ref().unwrap();
        assert_eq!(search.matches, [0]);
        assert_eq!(p.drag.hovered_lyrics(), Some(other_pos));
    }

    #[test]
    fn lyrics_search_closes_when_the_view_no_longer_supports_it() {
        use crate::presentation::model::Shortcut;

        let mut p = player();
        let pane = p.session.focused;
        open_lyrics(&mut p, pane, LyricsViewMode::Plain);
        set_plain(&mut p, pane, &["Alpha", "Beta"]);
        let _ = p.update(Message::Shortcut(Shortcut::OpenListSearch));
        assert_eq!(
            p.list_search.as_ref().unwrap().target,
            ListSearchTarget::Lyrics
        );

        let _ = p.update(Message::SetLyricsViewMode(pane, LyricsViewMode::Selectable));
        assert!(p.list_search.is_none());
    }

    #[test]
    fn lyrics_search_closes_when_custom_editor_opens() {
        let mut p = player();
        let pane = p.session.focused;
        p.session.queue.tracks = vec![track("1")];
        open_lyrics(&mut p, pane, LyricsViewMode::Plain);
        set_plain(&mut p, pane, &["Alpha", "Beta"]);
        let _ = p.open_lyrics_search_in(pane);
        assert!(p.list_search.is_some());

        p.start_custom_lyrics_edit(pane);

        assert!(p.lyrics_in(pane).unwrap().state.editing);
        assert!(p.list_search.is_none());
    }

    #[test]
    fn lyrics_search_closes_when_navigating_to_another_view() {
        let mut p = player();
        let pane = p.session.focused;
        open_lyrics(&mut p, pane, LyricsViewMode::Plain);
        set_plain(&mut p, pane, &["Alpha", "Beta"]);
        let _ = p.open_lyrics_search_in(pane);
        assert!(p.list_search.is_some());

        let _ = p.handle_navigate_to(pane, ViewData::new_playlist(0, "Other".into()));

        assert!(p.list_search.is_none());
    }

    #[test]
    fn lyrics_search_closes_when_navigating_back() {
        let mut p = player();
        let pane = p.session.focused;
        let _ = p.handle_show_lyrics(pane);
        set_plain(&mut p, pane, &["Alpha", "Beta"]);
        let _ = p.open_lyrics_search_in(pane);
        assert!(p.list_search.is_some());

        let _ = p.handle_show_lyrics(pane);

        assert!(p.list_search.is_none());
    }
}
