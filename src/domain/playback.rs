//! Playback context: the queue and the recently-played history.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use super::library::Track;
use crate::util::{shuffle, sorted_targets};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum QueueTab {
    #[default]
    Queue,
    RecentlyPlayed,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PlayQueue {
    pub tracks: Vec<Track>,
    pub recently_played: VecDeque<Track>,
    pub queue_tab: QueueTab,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecentRecorded {
    existing: Option<usize>,
    max_len: usize,
}

impl RecentRecorded {
    pub fn remap_index(&self, index: usize) -> Option<usize> {
        let next = match self.existing {
            Some(pos) if index == pos => 0,
            Some(pos) if index < pos => index + 1,
            Some(_) => index,
            None => index + 1,
        };
        (next < self.max_len).then_some(next)
    }
}

/// Volume and seek fractions are always fractions, never percentages.
pub fn clamp_fraction(value: f32) -> f32 {
    value.clamp(0.0, 1.0)
}

impl PlayQueue {
    pub const fn new() -> Self {
        Self {
            tracks: Vec::new(),
            recently_played: VecDeque::new(),
            queue_tab: QueueTab::Queue,
        }
    }

    pub fn current(&self) -> Option<&Track> {
        self.tracks.first()
    }

    /// Pop the current (first) track off the front of the queue after it has
    /// finished playing, making the next track the new current.
    pub fn advance(&mut self) -> bool {
        if self.tracks.is_empty() {
            false
        } else {
            self.tracks.remove(0);
            true
        }
    }

    /// Drop leading tracks matching `skip` (e.g. trashed ones) without
    /// recording them as played, so the next eligible track becomes current.
    pub fn skip_while(&mut self, skip: impl Fn(&Track) -> bool) {
        while self.current().is_some_and(&skip) {
            self.advance();
        }
    }

    /// Finish the current track: record it as played, then make the next one
    /// current. Returns the history change when there was a current track.
    pub fn advance_after_play(&mut self, max_recent: usize) -> Option<RecentRecorded> {
        let current = self.current()?.clone();
        let recorded = self.record_played(&current, max_recent);
        self.advance();
        Some(recorded)
    }

    /// Shuffle the tracks after the current one, leaving the current track at
    /// the front so shuffling the queue never interrupts playback. `seed`
    /// keeps the result reproducible for tests. Returns the old-to-new index
    /// permutation for the whole queue.
    pub fn shuffle_upcoming(&mut self, seed: u64) -> Vec<usize> {
        if self.tracks.is_empty() {
            return Vec::new();
        }
        let mut permutation = vec![0];
        if let Some(upcoming) = self.tracks.get_mut(1..) {
            let relative = shuffle(upcoming, seed);
            permutation.extend(relative.into_iter().map(|index| index + 1));
        }
        permutation
    }

    /// Record a track as just-played and push it onto `recently_played`.
    /// Deduplicates by dedup key, keeping most-recent-first. Trims to `max_len`.
    /// Returns the change needed to remap a selection of the history.
    pub fn record_played(&mut self, track: &Track, max_len: usize) -> RecentRecorded {
        let key = track.dedup_key();
        let mut existing = None;
        let mut index = 0;
        self.recently_played.retain(|t| {
            let matched = t.dedup_key() == key;
            if matched && existing.is_none() {
                existing = Some(index);
            }
            index += 1;
            !matched
        });
        self.recently_played.push_front(track.clone());
        while self.recently_played.len() > max_len {
            self.recently_played.pop_back();
        }
        RecentRecorded { existing, max_len }
    }

    pub fn previous_pos_filtered(&self, filter: impl Fn(&Track) -> bool) -> Option<usize> {
        self.recently_played.iter().position(filter)
    }

    /// Restore the track at `pos` in `recently_played` to the front of the
    /// queue (becomes the new current track), dropping everything before it.
    /// `pos` comes from [`Self::previous_pos_filtered`] and must be in bounds.
    /// Returns how many leading history rows were drained.
    pub fn restore_previous(&mut self, pos: usize) -> usize {
        debug_assert!(pos < self.recently_played.len());
        let before = self.recently_played.len();
        if let Some(track) = self.recently_played.drain(..=pos).next_back() {
            self.tracks.insert(0, track);
        }
        before - self.recently_played.len()
    }

    pub fn remove_recent_at(&mut self, indices: &[usize]) -> usize {
        if indices.is_empty() {
            return 0;
        }
        let mut targets = sorted_targets(indices);
        let original = self.recently_played.len();
        let mut i = 0usize;
        self.recently_played.retain(|_| {
            let drop_it = matches!(targets.peek(), Some(&r) if r == i);
            if drop_it {
                targets.next();
            }
            i += 1;
            !drop_it
        });
        original - self.recently_played.len()
    }

    pub fn set_queue(&mut self, tracks: Vec<Track>, max_len: usize) -> Option<RecentRecorded> {
        let recorded = self
            .current()
            .cloned()
            .filter(|old| tracks.first().is_some_and(|new| !old.same_identity(new)));
        let change = recorded.map(|old| self.record_played(&old, max_len));
        self.tracks = tracks;
        change
    }
}
