use serde::{Deserialize, Serialize};

use crate::{
    domain::{
        catalog::{ProviderId, SearchScope},
        library::Track,
    },
    infrastructure::{
        data::library::{CardRef, LibraryItem, LibraryKind},
        lyrics::LyricsProvider,
        providers::SearchTab,
        support::load_state::LoadState,
    },
    presentation::{
        i18n::Strings,
        model::{
            home::HomeData,
            stats::{SnapshotKey, StatsPeriod, StatsSnapshot},
            DatePickerOpen, DateSide, LyricsData, LyricsViewMode,
        },
    },
};

#[derive(Debug, Default)]
pub struct RequestIdGenerator(u64);

impl RequestIdGenerator {
    pub fn next(&mut self) -> u64 {
        self.0 += 1;
        self.0
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(from = "ViewDataWire")]
pub struct ViewData {
    pub kind: ViewKind,
    pub selection: Vec<usize>,
    pub scroll: f32,
    #[serde(skip)]
    pub request_id: u64,
    #[serde(skip)]
    pub thumbnails_seeded: bool,
}

#[derive(Deserialize)]
struct ViewDataWire {
    kind: ViewKind,
    #[serde(default)]
    content: LoadState<Vec<Track>>,
    selection: Vec<usize>,
    scroll: f32,
}

impl From<ViewDataWire> for ViewData {
    fn from(wire: ViewDataWire) -> Self {
        let mut view = Self {
            kind: wire.kind,
            selection: wire.selection,
            scroll: wire.scroll,
            request_id: 0,
            thumbnails_seeded: false,
        };
        let content = wire.content;
        match &mut view.kind {
            ViewKind::Home(home) if !content.is_loading() => home.quick_picks = content,
            ViewKind::SongRadio(radio) | ViewKind::ArtistRadio(radio) if !content.is_loading() => {
                radio.tracks = content;
            }
            ViewKind::Artist(entry) if !content.is_loading() => entry.popular = content,
            ViewKind::Album(album) if !content.is_loading() => album.tracks = content,
            ViewKind::PlaylistView(playlist) if !content.is_loading() => {
                playlist.tracks = content;
            }
            ViewKind::Downloads(data) => {
                if let LoadState::Ready(tracks) = content {
                    data.tracks = tracks;
                }
            }
            ViewKind::Search(search) => {
                if let LoadState::Ready(tab) = &search.tab {
                    search.scope = SearchScope::from(tab);
                }
                match (content, &mut search.tab) {
                    (LoadState::Ready(tracks), LoadState::Ready(tab))
                        if tab.tracks().is_empty() && !tracks.is_empty() =>
                    {
                        *tab = match search.scope {
                            SearchScope::Videos => SearchTab::Videos(tracks),
                            _ => SearchTab::Songs(tracks),
                        };
                    }
                    (LoadState::Failed(msg), tab) if tab.is_loading() => {
                        *tab = LoadState::Failed(msg);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        view
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SearchData {
    pub query: String,
    pub provider: ProviderId,
    #[serde(default)]
    pub scope: SearchScope,
    #[serde(default)]
    pub tab: LoadState<SearchTab>,
    pub exhausted: bool,
    #[serde(skip)]
    pub append_in_flight: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DownloadsData {
    pub tracks: Vec<Track>,
}

/// The Statistics page's own state. The period, its custom-range drafts and
/// the derived snapshot live here rather than in the config: choosing a period
/// is an action on the page, not a setting.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StatsData {
    pub period: StatsPeriod,
    pub date_from: String,
    pub date_to: String,
    #[serde(skip)]
    pub date_picker: Option<DatePickerOpen>,
    #[serde(skip)]
    pub clear_confirm: bool,
    #[serde(skip)]
    pub hover: Option<usize>,
    /// Time span of the activity bar the user focused, if any.
    #[serde(skip)]
    pub bucket_selection: Option<(u64, u64)>,
    #[serde(skip)]
    pub snapshot: Option<StatsSnapshot>,
    #[serde(skip)]
    pub snapshot_key: Option<SnapshotKey>,
}

impl StatsData {
    pub fn date(&self, side: DateSide) -> &str {
        match side {
            DateSide::From => &self.date_from,
            DateSide::To => &self.date_to,
        }
    }

    pub fn date_mut(&mut self, side: DateSide) -> &mut String {
        match side {
            DateSide::From => &mut self.date_from,
            DateSide::To => &mut self.date_to,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AlbumRef {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub provider: ProviderId,
    #[serde(flatten)]
    pub meta: crate::domain::catalog::AlbumMeta,
    /// Public page for the album, empty when the provider advertises none.
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub tracks: LoadState<Vec<Track>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlaylistRef {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub provider: ProviderId,
    #[serde(default)]
    pub thumbnail: String,
    /// Public page for the playlist, empty when the provider advertises none.
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub tracks: LoadState<Vec<Track>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaylistEntry {
    pub index: usize,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArtistEntry {
    pub id: String,
    pub name: String,
    /// The provider that owns `id` (the page's entry point).
    pub source: ProviderId,
    /// Public page for the artist, empty when the provider advertises none.
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub thumbnail: String,
    /// Popular tracks mirror into this list so the usual interactions work on
    /// them; other sections live in `page`.
    #[serde(default)]
    pub popular: LoadState<Vec<Track>>,
    /// Per-section selected providers, loaded content and known
    /// per-provider artist ids — all persisted so Back/Forward restores
    /// the page exactly as it was.
    pub page: Box<crate::infrastructure::providers::ArtistPageState>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "RadioDataCompat")]
pub struct RadioData {
    pub title: String,
    pub thumb_provider: ProviderId,
    pub thumb_id: String,
    #[serde(default)]
    pub tracks: LoadState<Vec<Track>>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum RadioDataCompat {
    Full(RadioFields),
    Legacy(String),
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RadioFields {
    title: String,
    thumb_provider: ProviderId,
    thumb_id: String,
    tracks: LoadState<Vec<Track>>,
}

impl From<RadioDataCompat> for RadioData {
    fn from(data: RadioDataCompat) -> Self {
        match data {
            RadioDataCompat::Full(fields) => Self {
                title: fields.title,
                thumb_provider: fields.thumb_provider,
                thumb_id: fields.thumb_id,
                tracks: fields.tracks,
            },
            RadioDataCompat::Legacy(label) => Self {
                title: label,
                ..Default::default()
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "ViewKindWire")]
pub enum ViewKind {
    Home(HomeData),
    Search(SearchData),
    SongRadio(RadioData),
    ArtistRadio(RadioData),
    Artist(ArtistEntry),
    Album(AlbumRef),
    PlaylistView(PlaylistRef),
    Playlist(PlaylistEntry),
    Downloads(DownloadsData),
    Trashbin,
    Settings,
    Stats(Box<StatsData>),
    Lyrics(LyricsData),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ViewKindWire {
    Current(ViewKindBody),
    DownloadsLegacy(DownloadsLegacy),
}

#[derive(Deserialize)]
enum ViewKindBody {
    Home(HomeData),
    Search(SearchData),
    SongRadio(RadioData),
    ArtistRadio(RadioData),
    Artist(ArtistEntry),
    Album(AlbumRef),
    PlaylistView(PlaylistRef),
    Playlist(PlaylistEntry),
    Downloads(DownloadsData),
    Trashbin,
    Settings,
    Stats(Box<StatsData>),
    Lyrics(LyricsData),
}

#[derive(Deserialize)]
enum DownloadsLegacy {
    Downloads,
}

impl From<ViewKindWire> for ViewKind {
    fn from(wire: ViewKindWire) -> Self {
        match wire {
            ViewKindWire::Current(v) => match v {
                ViewKindBody::Home(v) => Self::Home(v),
                ViewKindBody::Search(v) => Self::Search(v),
                ViewKindBody::SongRadio(v) => Self::SongRadio(v),
                ViewKindBody::ArtistRadio(v) => Self::ArtistRadio(v),
                ViewKindBody::Artist(v) => Self::Artist(v),
                ViewKindBody::Album(v) => Self::Album(v),
                ViewKindBody::PlaylistView(v) => Self::PlaylistView(v),
                ViewKindBody::Playlist(v) => Self::Playlist(v),
                ViewKindBody::Downloads(v) => Self::Downloads(v),
                ViewKindBody::Trashbin => Self::Trashbin,
                ViewKindBody::Settings => Self::Settings,
                ViewKindBody::Stats(v) => Self::Stats(v),
                ViewKindBody::Lyrics(v) => Self::Lyrics(v),
            },
            ViewKindWire::DownloadsLegacy(_) => Self::Downloads(DownloadsData::default()),
        }
    }
}

impl From<&LibraryItem> for ViewKind {
    fn from(item: &LibraryItem) -> Self {
        match item.kind {
            LibraryKind::Artist => {
                // A placeholder, not a fetch state: every path that opens a
                // card rebuilds the page through `open_artist`, so seeding it
                // here would be discarded. Card hosts run this per frame.
                let page = Box::new(crate::infrastructure::providers::ArtistPageState::default());
                ViewKind::Artist(ArtistEntry {
                    url: item.url.clone(),
                    id: item.id.clone(),
                    name: item.title.clone(),
                    source: item.provider,
                    thumbnail: item.thumbnail.clone(),
                    popular: LoadState::Loading,
                    page,
                })
            }
            LibraryKind::Album => ViewKind::Album(AlbumRef {
                url: item.url.clone(),
                id: item.id.clone(),
                name: item.title.clone(),
                provider: item.provider,
                meta: crate::domain::catalog::AlbumMeta {
                    thumbnail: item.thumbnail.clone(),
                    ..Default::default()
                },
                tracks: LoadState::Loading,
            }),
            LibraryKind::Playlist => ViewKind::PlaylistView(PlaylistRef {
                url: item.url.clone(),
                id: item.id.clone(),
                name: item.title.clone(),
                thumbnail: item.thumbnail.clone(),
                provider: item.provider,
                tracks: LoadState::Loading,
            }),
        }
    }
}

impl Default for ViewKind {
    fn default() -> Self {
        ViewKind::Search(SearchData {
            query: String::new(),
            provider: ProviderId::YouTube,
            tab: LoadState::Ready(SearchTab::Songs(Vec::new())),
            ..Default::default()
        })
    }
}

/// The identity a card press or right-click carries. It holds the shared
/// library card (an `Arc`, so cloning is a refcount bump) plus the album
/// badge/date that only an album page header needs; the `ViewKind` a click
/// opens is built from it on demand, not once per redraw.
#[derive(Debug, Clone)]
pub struct CardMenuTarget {
    pub card: crate::infrastructure::data::library::Card,
    pub badge: String,
    pub date: String,
}

impl CardMenuTarget {
    pub fn new(card: crate::infrastructure::data::library::Card) -> Self {
        Self {
            card,
            badge: String::new(),
            date: String::new(),
        }
    }

    pub fn album(
        card: crate::infrastructure::data::library::Card,
        badge: &str,
        date: &str,
    ) -> Self {
        Self {
            card,
            badge: badge.to_string(),
            date: date.to_string(),
        }
    }

    pub fn card_ref(&self) -> crate::infrastructure::data::library::CardRef<'_> {
        self.card.card_ref()
    }

    /// The view a click on this card opens.
    pub fn view(&self) -> ViewKind {
        let mut view = ViewKind::from(self.card.as_ref());
        if let ViewKind::Album(album) = &mut view {
            album.meta.badge.clone_from(&self.badge);
            album.meta.date.clone_from(&self.date);
        }
        view
    }
}

pub struct BrowseParams<'a> {
    pub id: &'a str,
    pub kind: &'static str,
    pub name: &'a str,
}

impl ViewKind {
    /// The borrowed card identity of an artist/album/playlist view; `None` for
    /// views that aren't a card. Every read of "what card is this" (the card
    /// menu, `open_card`, the header bookmark/browser buttons) goes through
    /// here, so a page and the card it came from never disagree.
    pub fn card_ref(&self) -> Option<CardRef<'_>> {
        match self {
            ViewKind::Artist(a) => Some(CardRef {
                kind: LibraryKind::Artist,
                provider: a.source,
                id: &a.id,
                title: &a.name,
                thumbnail: a
                    .thumbnail
                    .is_empty()
                    .then_some(a.page.header.as_ref())
                    .flatten()
                    .map_or(&a.thumbnail, |h| &h.image),
                url: &a.url,
            }),
            ViewKind::Album(r) => Some(CardRef {
                kind: LibraryKind::Album,
                provider: r.provider,
                id: &r.id,
                title: &r.name,
                thumbnail: &r.meta.thumbnail,
                url: &r.url,
            }),
            ViewKind::PlaylistView(r) => Some(CardRef {
                kind: LibraryKind::Playlist,
                provider: r.provider,
                id: &r.id,
                title: &r.name,
                thumbnail: &r.thumbnail,
                url: &r.url,
            }),
            _ => None,
        }
    }

    /// The owned library entry for this view, for saving it to the library or
    /// creating a playlist from it.
    pub fn library_item(&self) -> Option<LibraryItem> {
        self.card_ref().map(LibraryItem::from)
    }

    pub fn browse_params(&self) -> Option<BrowseParams<'_>> {
        match self {
            // Artist pages have their own load path (`open_artist`) and are
            // not served by the generic browse flow.
            ViewKind::Album(r) => Some(BrowseParams {
                id: &r.id,
                kind: "album",
                name: &r.name,
            }),
            ViewKind::PlaylistView(r) => Some(BrowseParams {
                id: &r.id,
                kind: "playlist",
                name: &r.name,
            }),
            _ => None,
        }
    }
}

impl ViewData {
    /// Short title used by pane headers and the palette's history rows.
    pub fn title<'a>(&'a self, strings: &Strings) -> &'a str {
        match &self.kind {
            ViewKind::Home(_) => strings.home,
            ViewKind::Search(s) if s.query.is_empty() => strings.search,
            ViewKind::Search(s) => &s.query,
            ViewKind::SongRadio(data) | ViewKind::ArtistRadio(data) => &data.title,
            ViewKind::Artist(entry) => &entry.name,
            ViewKind::Album(r) => &r.name,
            ViewKind::PlaylistView(r) => &r.name,
            ViewKind::Playlist(entry) => &entry.name,
            ViewKind::Downloads(_) => strings.downloads,
            ViewKind::Trashbin => strings.trashbin,
            ViewKind::Settings => strings.settings,
            ViewKind::Stats(_) => strings.stats,
            ViewKind::Lyrics(_) => strings.lyrics,
        }
    }

    /// True for Search and Radio views (the scrollable text lists).
    pub fn is_search_like(&self) -> bool {
        matches!(
            self.kind,
            ViewKind::Search(_)
                | ViewKind::SongRadio(_)
                | ViewKind::ArtistRadio(_)
                | ViewKind::Artist(_)
                | ViewKind::Album(_)
                | ViewKind::PlaylistView(_)
        )
    }

    /// True if this and `other` are the same view kind. Used by navigation to
    /// detect a no-op self-navigation. Compares variant identity and the
    /// fields that distinguish views. For `Search` the `query` is included so
    /// that re-running a search for the same query is a no-op (and distinct
    /// queries are separate history entries), preventing the nav history from
    /// flooding with duplicate-query `Search` snapshots.
    pub fn same_kind(&self, other: &Self) -> bool {
        match (&self.kind, &other.kind) {
            // Compare identity fields only: results, `exhausted` and
            // `append_in_flight` are transient state, not what distinguishes
            // views.
            (ViewKind::Search(a), ViewKind::Search(b)) => {
                a.query == b.query && a.provider == b.provider && a.scope == b.scope
            }
            // Distinct variants despite identical bodies: a SongRadio and an
            // ArtistRadio with the same label are different views.
            (ViewKind::SongRadio(a), ViewKind::SongRadio(b))
            | (ViewKind::ArtistRadio(a), ViewKind::ArtistRadio(b)) => a == b,
            (ViewKind::Artist(a), ViewKind::Artist(b)) => a.id == b.id && a.source == b.source,
            (ViewKind::Playlist(a), ViewKind::Playlist(b)) => a == b,
            (ViewKind::Album(a), ViewKind::Album(b)) => a.id == b.id && a.provider == b.provider,
            (ViewKind::PlaylistView(a), ViewKind::PlaylistView(b)) => {
                a.id == b.id && a.provider == b.provider
            }
            // The display mode is transient state of one lyrics view, not what
            // distinguishes it from another.
            (ViewKind::Lyrics(a), ViewKind::Lyrics(b)) => a.provider == b.provider,
            (ViewKind::Downloads(_), ViewKind::Downloads(_))
            | (ViewKind::Trashbin, ViewKind::Trashbin)
            | (ViewKind::Settings, ViewKind::Settings)
            | (ViewKind::Stats(_), ViewKind::Stats(_))
            | (ViewKind::Home(_), ViewKind::Home(_)) => true,
            _ => false,
        }
    }

    fn with_kind(kind: ViewKind) -> Self {
        Self {
            kind,
            ..Default::default()
        }
    }

    /// Create a `Home` view. The provider rows and quick picks are filled by
    /// the home fetcher (cache first, then a background refresh).
    pub fn new_home() -> Self {
        Self::with_kind(ViewKind::Home(HomeData {
            quick_picks: LoadState::Loading,
            ..Default::default()
        }))
    }

    /// Create a fresh `Search` view for `query` on `provider` at the given
    /// `scope`.
    pub fn new_search(
        query: String,
        provider: ProviderId,
        scope: crate::domain::catalog::SearchScope,
    ) -> Self {
        Self::with_kind(ViewKind::Search(SearchData {
            query,
            provider,
            scope,
            tab: LoadState::Loading,
            ..Default::default()
        }))
    }

    /// Create a `Radio` view from the given kind (which already holds the
    /// label), initially loading.
    pub fn new_radio(kind: ViewKind) -> Self {
        Self::with_kind(kind)
    }

    pub fn new_playlist(index: usize, name: String) -> Self {
        Self::with_kind(ViewKind::Playlist(PlaylistEntry { index, name }))
    }

    pub fn new_downloads(tracks: Vec<Track>) -> Self {
        Self::with_kind(ViewKind::Downloads(DownloadsData { tracks }))
    }

    /// Create a `Trashbin` view. Tracks are read live from the trash store,
    /// so no content snapshot is needed.
    pub fn new_trashbin() -> Self {
        Self::with_kind(ViewKind::Trashbin)
    }

    pub fn new_settings() -> Self {
        Self::with_kind(ViewKind::Settings)
    }

    pub fn new_stats() -> Self {
        Self::with_kind(ViewKind::Stats(Box::<StatsData>::default()))
    }

    pub fn new_lyrics(provider: LyricsProvider, mode: LyricsViewMode) -> Self {
        Self::with_kind(ViewKind::Lyrics(LyricsData {
            provider,
            mode,
            ..Default::default()
        }))
    }

    pub fn stats(&self) -> Option<&StatsData> {
        match &self.kind {
            ViewKind::Stats(data) => Some(data.as_ref()),
            _ => None,
        }
    }

    pub fn stats_mut(&mut self) -> Option<&mut StatsData> {
        match &mut self.kind {
            ViewKind::Stats(data) => Some(data.as_mut()),
            _ => None,
        }
    }

    pub fn show_album(&self) -> bool {
        !matches!(self.kind, ViewKind::Album(_))
    }

    pub fn show_plays(&self) -> bool {
        matches!(
            self.kind,
            ViewKind::Search(_)
                | ViewKind::SongRadio(_)
                | ViewKind::ArtistRadio(_)
                | ViewKind::Artist(_)
                | ViewKind::Album(_)
                | ViewKind::PlaylistView(_)
        )
    }

    /// The view's own track-list fetch state. `None` for `Search` (whose
    /// `LoadState<SearchTab>` carries both the load state and the results) and
    /// for `Downloads` (synced from the download registry, never fetched).
    pub fn load_state(&self) -> Option<&LoadState<Vec<Track>>> {
        match &self.kind {
            ViewKind::Home(home) => Some(&home.quick_picks),
            ViewKind::SongRadio(radio) | ViewKind::ArtistRadio(radio) => Some(&radio.tracks),
            ViewKind::Artist(entry) => Some(&entry.popular),
            ViewKind::Album(album) => Some(&album.tracks),
            ViewKind::PlaylistView(playlist) => Some(&playlist.tracks),
            _ => None,
        }
    }

    pub fn load_state_mut(&mut self) -> Option<&mut LoadState<Vec<Track>>> {
        match &mut self.kind {
            ViewKind::Home(home) => Some(&mut home.quick_picks),
            ViewKind::SongRadio(radio) | ViewKind::ArtistRadio(radio) => Some(&mut radio.tracks),
            ViewKind::Artist(entry) => Some(&mut entry.popular),
            ViewKind::Album(album) => Some(&mut album.tracks),
            ViewKind::PlaylistView(playlist) => Some(&mut playlist.tracks),
            _ => None,
        }
    }

    /// The view's track list; empty while loading or after a failure.
    pub fn tracks(&self) -> &[Track] {
        match &self.kind {
            ViewKind::Home(home) => ready_tracks(&home.quick_picks),
            ViewKind::Search(search) => match &search.tab {
                LoadState::Ready(tab) => tab.tracks(),
                _ => &[],
            },
            ViewKind::SongRadio(radio) | ViewKind::ArtistRadio(radio) => {
                ready_tracks(&radio.tracks)
            }
            ViewKind::Artist(entry) => ready_tracks(&entry.popular),
            ViewKind::Album(album) => ready_tracks(&album.tracks),
            ViewKind::PlaylistView(playlist) => ready_tracks(&playlist.tracks),
            ViewKind::Downloads(data) => &data.tracks,
            _ => &[],
        }
    }

    pub fn set_tracks(&mut self, tracks: Vec<Track>) {
        match &mut self.kind {
            ViewKind::Home(home) => home.quick_picks = LoadState::Ready(tracks),
            ViewKind::Search(search) => {
                search.tab = LoadState::Ready(SearchTab::Songs(tracks));
            }
            ViewKind::SongRadio(radio) | ViewKind::ArtistRadio(radio) => {
                radio.tracks = LoadState::Ready(tracks);
            }
            ViewKind::Artist(entry) => entry.popular = LoadState::Ready(tracks),
            ViewKind::Album(album) => album.tracks = LoadState::Ready(tracks),
            ViewKind::PlaylistView(playlist) => playlist.tracks = LoadState::Ready(tracks),
            ViewKind::Downloads(data) => data.tracks = tracks,
            _ => return,
        }
        self.thumbnails_seeded = false;
    }

    pub fn set_failed(&mut self, msg: String) {
        match &mut self.kind {
            ViewKind::Search(search) => {
                if search.tab.is_loading() {
                    search.tab = LoadState::Failed(msg);
                }
            }
            ViewKind::SongRadio(radio) | ViewKind::ArtistRadio(radio) => {
                radio.tracks = LoadState::Failed(msg);
            }
            ViewKind::Artist(entry) => {
                if entry.popular.is_loading() {
                    entry.popular = LoadState::Failed(msg);
                }
            }
            ViewKind::Album(album) => album.tracks = LoadState::Failed(msg),
            ViewKind::PlaylistView(playlist) => playlist.tracks = LoadState::Failed(msg),
            _ => {}
        }
    }

    pub fn tracks_mut(&mut self) -> Option<&mut Vec<Track>> {
        match &mut self.kind {
            ViewKind::Home(home) => home.quick_picks.as_ready_mut(),
            ViewKind::Search(search) => match &mut search.tab {
                LoadState::Ready(SearchTab::Songs(tracks) | SearchTab::Videos(tracks)) => {
                    Some(tracks)
                }
                _ => None,
            },
            ViewKind::SongRadio(radio) | ViewKind::ArtistRadio(radio) => {
                radio.tracks.as_ready_mut()
            }
            ViewKind::Artist(entry) => entry.popular.as_ready_mut(),
            ViewKind::Album(album) => album.tracks.as_ready_mut(),
            ViewKind::PlaylistView(playlist) => playlist.tracks.as_ready_mut(),
            ViewKind::Downloads(data) => Some(&mut data.tracks),
            _ => None,
        }
    }

    /// Replace the view's tracks while keeping selected rows aligned by their
    /// provider identity.
    pub fn replace_tracks_keeping_selection(&mut self, tracks: Vec<Track>) {
        if !self.selection.is_empty() {
            let old = self.tracks().to_vec();
            remap_selection_for_tracks(&mut self.selection, &old, &tracks);
        }
        self.set_tracks(tracks);
    }
}

fn ready_tracks(state: &LoadState<Vec<Track>>) -> &[Track] {
    match state {
        LoadState::Ready(tracks) => tracks.as_slice(),
        _ => &[],
    }
}

fn tracks_to_keys(tracks: &[Track]) -> Vec<(ProviderId, &str)> {
    tracks
        .iter()
        .map(|track| (track.source, track.primary_id()))
        .collect()
}

/// Reconcile `selection` after replacing `old_tracks` with `new_tracks`,
/// matching rows by borrowed provider identity (no key allocations per track).
pub(crate) fn remap_selection_for_tracks(
    selection: &mut Vec<usize>,
    old_tracks: &[Track],
    new_tracks: &[Track],
) {
    if !selection.is_empty() {
        crate::util::remap_indices_by_key(
            selection,
            &tracks_to_keys(old_tracks),
            &tracks_to_keys(new_tracks),
        );
    }
}
