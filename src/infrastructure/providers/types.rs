//! Provider identities, capabilities and the result types shared by backends.

use serde::{Deserialize, Serialize};

pub use crate::domain::catalog::{
    AlbumMeta, CardData, PlaylistWrite, ProviderId, SearchScope, ServerPlaylist,
};
use crate::domain::library::{LibraryKind, Track};

/// Progress events from the player-client race that precedes streaming or
/// downloading. Emitted on the caller's channel and surfaced as toasts.
#[derive(Debug, Clone)]
pub enum ClientEvent {
    Resolving,
    Resolved(String),
    Unavailable,
}

/// Provider-agnostic search result: one page of results for the active scope.
/// `Songs`/`Videos` carry playable tracks; the card scopes carry `CardData`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum SearchTab {
    Songs(Vec<Track>),
    Videos(Vec<Track>),
    Artists(Vec<CardData>),
    Albums(Vec<CardData>),
    Playlists(Vec<CardData>),
}

impl<'de> Deserialize<'de> for SearchTab {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Wire {
            Current(Current),
            LegacyTrackTab(LegacyTrackTab),
        }

        #[derive(Deserialize)]
        enum Current {
            Songs(Vec<Track>),
            Videos(Vec<Track>),
            Artists(Vec<CardData>),
            Albums(Vec<CardData>),
            Playlists(Vec<CardData>),
        }

        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        enum LegacyTrackTab {
            Songs,
            Videos,
        }

        Ok(match Wire::deserialize(deserializer)? {
            Wire::Current(Current::Songs(v)) => Self::Songs(v),
            Wire::Current(Current::Videos(v)) => Self::Videos(v),
            Wire::Current(Current::Artists(v)) => Self::Artists(v),
            Wire::Current(Current::Albums(v)) => Self::Albums(v),
            Wire::Current(Current::Playlists(v)) => Self::Playlists(v),
            Wire::LegacyTrackTab(LegacyTrackTab::Songs) => Self::Songs(Vec::new()),
            Wire::LegacyTrackTab(LegacyTrackTab::Videos) => Self::Videos(Vec::new()),
        })
    }
}

impl Default for SearchTab {
    fn default() -> Self {
        Self::Songs(Vec::new())
    }
}

impl From<SearchScope> for SearchTab {
    fn from(scope: SearchScope) -> Self {
        match scope {
            SearchScope::Songs => SearchTab::Songs(Vec::new()),
            SearchScope::Videos => SearchTab::Videos(Vec::new()),
            SearchScope::Artists => SearchTab::Artists(Vec::new()),
            SearchScope::Albums => SearchTab::Albums(Vec::new()),
            SearchScope::Playlists => SearchTab::Playlists(Vec::new()),
        }
    }
}

impl From<&SearchTab> for SearchScope {
    fn from(tab: &SearchTab) -> Self {
        match tab {
            SearchTab::Songs(_) => SearchScope::Songs,
            SearchTab::Videos(_) => SearchScope::Videos,
            SearchTab::Artists(_) => SearchScope::Artists,
            SearchTab::Albums(_) => SearchScope::Albums,
            SearchTab::Playlists(_) => SearchScope::Playlists,
        }
    }
}

impl SearchTab {
    /// The card results this tab lists along with their library kind; `None`
    /// for the track tabs (`Songs`/`Videos`).
    pub fn cards_mut_with_kind(&mut self) -> Option<(&mut [CardData], LibraryKind)> {
        match self {
            SearchTab::Artists(items) => Some((items, LibraryKind::Artist)),
            SearchTab::Albums(items) => Some((items, LibraryKind::Album)),
            SearchTab::Playlists(items) => Some((items, LibraryKind::Playlist)),
            _ => None,
        }
    }

    /// The card results this tab lists; empty for the track tabs
    /// (`Songs`/`Videos`).
    pub fn cards(&self) -> &[CardData] {
        match self {
            SearchTab::Artists(items) | SearchTab::Albums(items) | SearchTab::Playlists(items) => {
                items
            }
            _ => &[],
        }
    }

    /// The playable tracks this tab lists; empty for the card tabs.
    pub fn tracks(&self) -> &[Track] {
        match self {
            SearchTab::Songs(tracks) | SearchTab::Videos(tracks) => tracks,
            _ => &[],
        }
    }

    /// Number of rows this tab lists (tracks or cards).
    pub fn count(&self) -> usize {
        match self {
            SearchTab::Songs(tracks) | SearchTab::Videos(tracks) => tracks.len(),
            SearchTab::Artists(items) | SearchTab::Albums(items) | SearchTab::Playlists(items) => {
                items.len()
            }
        }
    }

    /// Append the next page of results. A page of a different kind (e.g. a
    /// provider that answered a card query with tracks) is dropped, so the
    /// visible tab always stays a single coherent list.
    pub fn append_page(&mut self, page: Self) {
        match (self, page) {
            (SearchTab::Songs(items), SearchTab::Songs(more))
            | (SearchTab::Videos(items), SearchTab::Videos(more)) => items.extend(more),
            (SearchTab::Artists(items), SearchTab::Artists(more))
            | (SearchTab::Albums(items), SearchTab::Albums(more))
            | (SearchTab::Playlists(items), SearchTab::Playlists(more)) => items.extend(more),
            _ => {}
        }
    }
}
