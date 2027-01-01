//! Messages produced by the UI and its event handlers.

use iced::{Point, Rectangle};

use super::BackendResult;
use crate::{
    domain::{catalog::ProviderId, playback::QueueTab},
    infrastructure::{
        data::{custom_providers::CustomProviderKind, library},
        support::{deps::DepKind, media_controls::MediaControlEvent},
    },
    presentation::{
        features::operation::CaptureBounds,
        model::{
            custom_provider::CustomProviderField,
            interaction,
            interaction::{ContextMenuFocus, DefaultCtxAction, ListPos},
            pane::{is_main_pane, PaneId},
            shortcut::Shortcut,
            CsvPreset, ImportCsvField, ImportMethod, ViewData, ViewKind,
        },
        ui::scroll::ScrollTarget,
    },
};

#[derive(Debug, Clone)]
pub enum Message {
    Tick,
    WindowClose,
    WindowResized(iced::Size),
    /// A window was opened; carries its id so the Windows HWND can be resolved.
    WindowOpened(iced::window::Id),
    /// The OS window handle (HWND on Windows) resolved for media controls.
    MediaHwnd(Option<u64>),
    /// An OS media-control event (media keys, MPRIS/SMTC), bridged from the
    /// controls thread as it arrives — no tick polling involved.
    MediaEvent(MediaControlEvent),
    /// A result from a background backend thread, bridged from `result_rx` as
    /// it arrives — no tick polling involved.
    BackendResult(BackendResult),
    CursorMoved(Point),
    LeftButtonReleased,
    ListBoundsCaptured(Box<CaptureBounds>),
    SearchHistoryBoundsCaptured(
        PaneId,
        crate::presentation::features::operation::ListGeometry,
    ),
    ContextMenuBoundsCaptured {
        panel: Rectangle,
        row_offsets: Vec<f32>,
    },
    /// A scrollable moved. Reported live because the capture pass only runs on
    /// navigation, results and resize (see [`CaptureBounds`]), so an offset
    /// that changes in between has to arrive here to stay fresh.
    Scrolled(crate::presentation::ui::scroll::ScrollTarget, iced::Vector),
    LyricsScrolled {
        pane: PaneId,
        translation_y: f32,
        viewport_h: f32,
        content_h: f32,
    },
    Shortcut(Shortcut),

    SearchInputChanged(PaneId, String),
    SearchInputClicked(PaneId),
    SearchExecute(PaneId),
    SearchScopeChanged(PaneId, crate::domain::catalog::SearchScope),
    SearchProviderChanged(PaneId, ProviderId),
    SearchLoadMore(PaneId),
    SearchHistorySelected(ListPos),
    DeleteSearchHistory(ListPos),
    Browse(PaneId, ViewKind, ProviderId),
    /// Re-run the Home feed's provider fetches (cache still paints first).
    HomeRefresh(PaneId),
    /// Play a track from a home rail (recent, downloads or a provider row).
    PlayHomeTrack {
        pane: PaneId,
        source: crate::presentation::model::HomeTrackSource,
        index: usize,
    },
    OpenArtist {
        pane: PaneId,
        id: String,
        name: String,
        source: ProviderId,
        /// Public page for the artist, empty when the provider advertises none.
        url: String,
    },
    ArtistSectionProviderChanged(
        PaneId,
        crate::infrastructure::providers::ArtistSectionKind,
        ProviderId,
    ),
    ArtistHeaderProviderChanged(PaneId, ProviderId),
    DragPress(interaction::Pressed),
    HoverStart(interaction::HoverTarget),
    HoverEnd(interaction::HoverTarget),
    ToggleLibrarySave(library::Card),
    ToggleLibraryExpanded,

    TrackRightClicked(ListPos, Point),
    PlayTrackAt(ListPos),
    TogglePlayPause,
    NextTrack,
    PreviousTrack,
    SetVolume(f32),
    Seek(f32),

    CreatePlaylist,
    ToggleCurrentTrackLike,
    ToggleTrackLike(ListPos),
    SaveBrowseAsPlaylist(PaneId),
    OpenPalette,
    PaletteInput(String),
    PaletteRun(usize),
    PaletteHover(usize),
    PaletteRunPlay(usize),
    /// The palette list's viewport height, reported by the scrollable.
    PaletteViewport(f32),
    NewPlaylistNameChanged(String),
    /// The inline name input of a local playlist page (`usize`: which
    /// playlist); the sync of every open view happens at once.
    RenamePlaylist(usize, String),
    AddLocalMusic,
    OpenPlaylistAdd(Vec<usize>),
    ShowDeleteConfirm(usize),
    ConfirmDeletePlaylist,
    OpenAndPlayPlaylist(usize),

    /// Reload one server's playlist index (`None`: every configured server).
    RefreshServerPlaylists(Option<ProviderId>),
    /// Open a playlist that lives on a server; the contents are fetched.
    OpenServerPlaylist(
        crate::infrastructure::data::server_playlists::ServerPlaylistId,
        String,
    ),
    /// Same, and start playing once the fetched tracks arrive.
    OpenAndPlayServerPlaylist(
        crate::infrastructure::data::server_playlists::ServerPlaylistId,
        String,
    ),
    /// Refetch the server playlist the pane is showing.
    RefreshServerPlaylistView(PaneId),
    /// Open the create-playlist dialog for one server.
    OpenNewServerPlaylist(ProviderId),
    /// The inline name input of a server-playlist page (`PaneId`: which pane
    /// shows it); the write to the server is debounced.
    RenameServerPlaylist(PaneId, String),
    ServerPlaylistNameChanged(String),
    SubmitServerPlaylistName,
    ShowDeleteServerPlaylist(
        crate::infrastructure::data::server_playlists::ServerPlaylistId,
        String,
    ),
    ConfirmDeleteServerPlaylist,

    OpenImportPlaylist,
    ImportMethodChanged(ImportMethod),
    ImportCsvColChanged(ImportCsvField, String),
    ImportCsvPresetChanged(CsvPreset),
    ImportPlaylistNameChanged(String),
    ImportPatternChanged(usize, String),
    ImportAddPattern,
    ImportRemovePattern(usize),
    ImportSelectFiles,

    /// Open the in-list search for a specific list. The keyboard shortcut
    /// infers the list from the hovered row; buttons (which own no hovered
    /// row) name it directly.
    OpenTrackListSearch(PaneId),
    OpenLyricsSearch(PaneId),
    ListSearchInput(String),
    ListSearchNext,
    ListSearchPrev,
    ListSearchClose,

    ToggleQueue,
    SwitchQueueTab(QueueTab),
    RevealNowPlaying,
    ToggleRepeat,
    ShuffleQueue,
    ShowLyrics(PaneId),
    SetLyricsViewMode(PaneId, crate::presentation::model::LyricsViewMode),
    LyricsLineClicked(PaneId, f32),
    SelectLyricsProvider(PaneId, crate::infrastructure::lyrics::LyricsProvider),
    RefreshLyrics(PaneId),
    SelectLyricsTranslation(PaneId, Option<String>),
    LyricsEditorAction(PaneId, iced::widget::text_editor::Action),
    CopyLyrics(PaneId),
    PrimarySelectionChanged(String),
    SelectLyricLine(ListPos),
    LyricNoteAction(PaneId, iced::widget::text_editor::Action),
    StartCustomLyricsEdit(PaneId),
    EditCustomLyrics(PaneId, String),
    SelectCustomLyrics(PaneId, String),
    CustomLyricsNameChanged(PaneId, String),
    CustomLyricsEditorAction(PaneId, iced::widget::text_editor::Action),
    SaveCustomLyrics(PaneId),
    CancelCustomLyricsEdit(PaneId),
    DeleteCustomLyrics(PaneId),
    OpenTranslateDialog(PaneId),
    TranslateLanguageChanged(String),
    TranslateLanguageSubmit,
    TranslatePromptAction(iced::widget::text_editor::Action),
    TranslateResetPrompt,
    TranslateSubmit,
    TranslateCancel,
    TranslateHide,
    RequestTranslationModels,
    TranslationModelsFilterChanged(String),

    NavigateTo(PaneId, ViewData),
    NavigateBack(PaneId),
    NavigateForward(PaneId),
    NavigateToHistory(PaneId, usize),
    SplitHorizontal(PaneId),
    SplitVertical(PaneId),
    ClosePane(PaneId),
    FocusPane(PaneId),

    SettingsChanged(crate::presentation::features::settings::SettingsChange),
    SettingsResetDefaults,
    StatsAction(PaneId, crate::presentation::model::StatsAction),
    CustomProviderAdd,
    CustomProviderEdit(u64),
    CustomProviderField(CustomProviderField, String),
    CustomProviderKindChanged(CustomProviderKind),
    CustomProviderPathStyle(bool),
    CustomProviderPublicBucket(bool),
    CustomProviderTest,
    CustomProviderSave,
    CustomProviderCancel,
    CustomProviderDelete(u64),

    ContextMenuPlayTrack(ListPos),
    ContextMenuHover(Option<ContextMenuFocus>),
    ContextMenuGoToArtist,
    ContextMenuGoToArtistProvider(ProviderId),
    ContextMenuDefault(DefaultCtxAction),
    ContextMenuPlayViaProvider(ProviderId, ListPos),
    ContextMenuDownloadViaProvider(ProviderId),
    ContextMenuSongRadioProvider(ProviderId),
    ContextMenuArtistRadioProvider(ProviderId),
    ContextMenuClearCache,
    ContextMenuClearCacheProvider(ProviderId),
    ContextMenuAddToQueue(PaneId, Vec<usize>),
    ContextMenuAddToTrashbin(PaneId, Vec<usize>),
    ContextMenuRemoveFromTrashbin(PaneId, Vec<usize>),
    ContextMenuRemoveFromList(PaneId, Vec<usize>),
    ContextMenuEditTrack,
    ContextMenuOpenInBrowser,
    CardRightClicked {
        /// The scrollable the card sits in, whose offset shifted `point`.
        host: ScrollTarget,
        pane: PaneId,
        /// The card's identity, from which the menu's "Open" rebuilds the
        /// exact view the click opens.
        target: crate::presentation::model::view_data::CardMenuTarget,
        /// The card shelf the card sits in, when it has one (artist-page
        /// section or Home rail — that one scrolls sideways).
        rail: Option<crate::presentation::ui::scroll::RailKey>,
        point: Point,
    },
    CardMenuOpen,
    CardMenuOpenInBrowser,
    CardMenuSaveAsPlaylist,
    CardMenuToggleLibrary,
    /// Open a page in the desktop's default browser (the browse-page header
    /// button); the card and track menus resolve their own page instead.
    OpenInBrowser(String),
    EditTrackField(EditTrackField, String),
    EditTrackSelectProvider(ProviderId),
    EditTrackFindProvider(ProviderId),
    /// Open the Edit Track popup's "Manual search" step for one provider.
    EditTrackManualSearch(ProviderId),
    EditTrackManualQuery(String),
    EditTrackManualScope(crate::domain::catalog::SearchScope),
    EditTrackManualRun,
    EditTrackManualConfirm,
    EditTrackManualCancel,
    SaveEditTrack,
    CloseContextMenu,
    CloseDialog,

    DepToggle(DepKind),
    DepInstall,
    DepDismiss,
    DepSettingsInstall(DepKind),
    DepSettingsDelete(DepKind),
    DepSettingsUpdate(DepKind),

    /// Trigger a background version check (GitHub releases API).
    CheckForUpdates,
    /// Download and stage the available update, then restart.
    UpdateApp,
}

impl Message {
    /// The pane this message targets, if any. The dispatcher drops messages
    /// for panes that no longer exist (e.g. an action sent before a close was
    /// processed). `Queue`/`Recent` positions live in the global panel and
    /// carry no pane.
    pub fn pane(&self) -> Option<PaneId> {
        match self {
            Message::SearchInputChanged(pane, _)
            | Message::SearchInputClicked(pane)
            | Message::SearchExecute(pane)
            | Message::SearchScopeChanged(pane, _)
            | Message::SearchProviderChanged(pane, _)
            | Message::SearchLoadMore(pane)
            | Message::Browse(pane, _, _)
            | Message::ArtistSectionProviderChanged(pane, _, _)
            | Message::ArtistHeaderProviderChanged(pane, _)
            | Message::ShowLyrics(pane)
            | Message::SetLyricsViewMode(pane, _)
            | Message::SelectLyricsProvider(pane, _)
            | Message::RefreshLyrics(pane)
            | Message::SelectLyricsTranslation(pane, _)
            | Message::LyricsEditorAction(pane, _)
            | Message::CopyLyrics(pane)
            | Message::LyricNoteAction(pane, _)
            | Message::StartCustomLyricsEdit(pane)
            | Message::EditCustomLyrics(pane, _)
            | Message::SelectCustomLyrics(pane, _)
            | Message::CustomLyricsNameChanged(pane, _)
            | Message::CustomLyricsEditorAction(pane, _)
            | Message::SaveCustomLyrics(pane)
            | Message::CancelCustomLyricsEdit(pane)
            | Message::DeleteCustomLyrics(pane)
            | Message::OpenTranslateDialog(pane)
            | Message::NavigateTo(pane, _)
            | Message::HomeRefresh(pane)
            | Message::PlayHomeTrack { pane, .. }
            | Message::SaveBrowseAsPlaylist(pane)
            | Message::NavigateBack(pane)
            | Message::NavigateForward(pane)
            | Message::StatsAction(pane, _)
            | Message::SplitHorizontal(pane)
            | Message::SplitVertical(pane)
            | Message::ClosePane(pane)
            | Message::FocusPane(pane)
            | Message::OpenArtist { pane, .. }
            | Message::CardRightClicked { pane, .. }
            | Message::SearchHistoryBoundsCaptured(pane, _)
            | Message::LyricsScrolled { pane, .. }
            | Message::OpenLyricsSearch(pane)
            | Message::Scrolled(ScrollTarget::Cards(pane) | ScrollTarget::CardRow(pane, _), _) => {
                Some(*pane)
            }
            Message::RefreshServerPlaylistView(pane)
            | Message::RenameServerPlaylist(pane, _)
            | Message::LyricsLineClicked(pane, _)
            | Message::DragPress(interaction::Pressed::Card(_, Some(pane))) => Some(*pane),
            Message::ContextMenuAddToQueue(pane, _)
            | Message::ContextMenuAddToTrashbin(pane, _)
            | Message::ContextMenuRemoveFromTrashbin(pane, _)
            | Message::ContextMenuRemoveFromList(pane, _)
            | Message::Scrolled(ScrollTarget::Tracks(pane), _)
            | Message::OpenTrackListSearch(pane) => is_main_pane(*pane).then_some(*pane),
            Message::DragPress(interaction::Pressed::Track(pos))
            | Message::TrackRightClicked(pos, _)
            | Message::PlayTrackAt(pos)
            | Message::ToggleTrackLike(pos)
            | Message::ContextMenuPlayTrack(pos)
            | Message::HoverStart(interaction::HoverTarget::Track(pos))
            | Message::HoverEnd(interaction::HoverTarget::Track(pos))
            | Message::ContextMenuPlayViaProvider(_, pos) => {
                is_main_pane(pos.pane).then_some(pos.pane)
            }
            Message::HoverStart(
                interaction::HoverTarget::SearchCard(pos) | interaction::HoverTarget::Lyrics(pos),
            )
            | Message::HoverEnd(
                interaction::HoverTarget::SearchCard(pos) | interaction::HoverTarget::Lyrics(pos),
            )
            | Message::SearchHistorySelected(pos)
            | Message::DeleteSearchHistory(pos)
            | Message::SelectLyricLine(pos) => Some(pos.pane),
            _ => None,
        }
    }
}

/// Editable text fields of a [`Track`](crate::domain::library::Track) in the track
/// editing popup. `source` is excluded: it is changed only via the provider
/// "select" buttons, never a text input.
#[derive(Debug, Clone, Copy)]
pub enum EditTrackField {
    Title,
    Artist,
    Genres,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        domain::catalog::SearchScope,
        infrastructure::providers::ArtistSectionKind,
        presentation::model::{
            interaction::{HoverTarget, Pressed},
            pane::{QUEUE_PANE_ID, RECENT_PANE_ID},
        },
    };

    fn library_item() -> crate::infrastructure::data::library::LibraryItem {
        crate::infrastructure::data::library::LibraryItem {
            kind: crate::infrastructure::data::library::LibraryKind::Playlist,
            id: String::new(),
            title: String::new(),
            thumbnail: String::new(),
            provider: ProviderId::YouTube,
            url: String::new(),
        }
    }

    fn card_target() -> crate::presentation::model::view_data::CardMenuTarget {
        crate::presentation::model::view_data::CardMenuTarget::new(std::sync::Arc::new(
            library_item(),
        ))
    }

    fn card() -> crate::infrastructure::data::library::Card {
        crate::infrastructure::data::library::Card::new(library_item())
    }

    /// Every pane-scoped message must report its pane so the dispatcher can
    /// drop actions for closed panes. Extend this list when adding a
    /// `PaneId`-carrying variant.
    #[test]
    #[allow(clippy::too_many_lines)]
    fn pane_scoped_messages_report_their_pane() {
        let pane = 7;
        let pos = ListPos::new(0, pane);
        let editor = || iced::widget::text_editor::Action::SelectAll;
        let scrolled = |target| Message::Scrolled(target, iced::Vector::ZERO);
        let messages = vec![
            Message::SearchInputChanged(pane, String::new()),
            Message::SearchInputClicked(pane),
            Message::SearchExecute(pane),
            Message::SearchScopeChanged(pane, SearchScope::Songs),
            Message::SearchProviderChanged(pane, ProviderId::YouTube),
            Message::SearchLoadMore(pane),
            Message::SearchHistorySelected(pos),
            Message::DeleteSearchHistory(pos),
            Message::Browse(
                pane,
                ViewKind::Downloads(
                    crate::presentation::model::view_data::DownloadsData::default(),
                ),
                ProviderId::YouTube,
            ),
            Message::ArtistSectionProviderChanged(
                pane,
                ArtistSectionKind::Popular,
                ProviderId::YouTube,
            ),
            Message::ArtistHeaderProviderChanged(pane, ProviderId::YouTube),
            Message::ShowLyrics(pane),
            Message::SetLyricsViewMode(pane, crate::presentation::model::LyricsViewMode::Synced),
            Message::SelectLyricsProvider(
                pane,
                crate::infrastructure::lyrics::LyricsProvider::LrcLib,
            ),
            Message::RefreshLyrics(pane),
            Message::LyricsEditorAction(pane, editor()),
            Message::CopyLyrics(pane),
            Message::SelectLyricLine(pos),
            Message::LyricNoteAction(pane, editor()),
            Message::StartCustomLyricsEdit(pane),
            Message::EditCustomLyrics(pane, String::new()),
            Message::SelectCustomLyrics(pane, String::new()),
            Message::CustomLyricsNameChanged(pane, String::new()),
            Message::CustomLyricsEditorAction(pane, editor()),
            Message::SaveCustomLyrics(pane),
            Message::CancelCustomLyricsEdit(pane),
            Message::DeleteCustomLyrics(pane),
            Message::OpenTranslateDialog(pane),
            Message::NavigateTo(pane, ViewData::default()),
            Message::SaveBrowseAsPlaylist(pane),
            Message::OpenTrackListSearch(pane),
            Message::OpenLyricsSearch(pane),
            Message::NavigateBack(pane),
            Message::NavigateForward(pane),
            Message::SplitHorizontal(pane),
            Message::SplitVertical(pane),
            Message::ClosePane(pane),
            Message::FocusPane(pane),
            Message::OpenArtist {
                pane,
                id: String::new(),
                name: String::new(),
                source: ProviderId::YouTube,
                url: String::new(),
            },
            scrolled(ScrollTarget::Tracks(pane)),
            scrolled(ScrollTarget::Cards(pane)),
            scrolled(ScrollTarget::CardRow(
                pane,
                crate::presentation::ui::scroll::RailKey::Artist(ArtistSectionKind::Albums),
            )),
            Message::LyricsScrolled {
                pane,
                translation_y: 0.0,
                viewport_h: 0.0,
                content_h: 0.0,
            },
            Message::SearchHistoryBoundsCaptured(
                pane,
                crate::presentation::features::operation::ListGeometry::default(),
            ),
            Message::RefreshServerPlaylistView(pane),
            Message::RenameServerPlaylist(pane, String::new()),
            Message::LyricsLineClicked(pane, 0.0),
            Message::ContextMenuAddToQueue(pane, vec![0]),
            Message::ContextMenuAddToTrashbin(pane, vec![0]),
            Message::ContextMenuRemoveFromTrashbin(pane, vec![0]),
            Message::ContextMenuRemoveFromList(pane, vec![0]),
            Message::DragPress(Pressed::Card(card(), Some(pane))),
            Message::DragPress(Pressed::Track(pos)),
            Message::TrackRightClicked(pos, Point::ORIGIN),
            Message::PlayTrackAt(pos),
            Message::ToggleTrackLike(pos),
            Message::ContextMenuPlayTrack(pos),
            Message::HoverStart(HoverTarget::Track(pos)),
            Message::HoverEnd(HoverTarget::Track(pos)),
            Message::HoverStart(HoverTarget::SearchCard(pos)),
            Message::HoverEnd(HoverTarget::SearchCard(pos)),
            Message::ContextMenuPlayViaProvider(ProviderId::YouTube, pos),
            Message::CardRightClicked {
                host: ScrollTarget::Cards(pane),
                pane,
                target: card_target(),
                rail: None,
                point: Point::ORIGIN,
            },
        ];
        assert!(!messages.is_empty());
        for msg in messages {
            assert_eq!(msg.pane(), Some(pane), "{msg:?}");
        }
    }

    #[test]
    fn global_messages_report_no_pane() {
        let scrolled = |target| Message::Scrolled(target, iced::Vector::ZERO);
        // Queue/recent rows live in the global panel and carry no real pane.
        assert_eq!(
            Message::PlayTrackAt(ListPos::new(0, QUEUE_PANE_ID)).pane(),
            None
        );
        assert_eq!(
            Message::PlayTrackAt(ListPos::new(0, RECENT_PANE_ID)).pane(),
            None
        );
        assert_eq!(scrolled(ScrollTarget::Tracks(QUEUE_PANE_ID)).pane(), None);
        assert_eq!(Message::OpenTrackListSearch(QUEUE_PANE_ID).pane(), None);
        assert_eq!(Message::Tick.pane(), None);
        // The sidebar's library list is not pane-scoped either.
        assert_eq!(scrolled(ScrollTarget::Library).pane(), None);
        for virtual_pane in [QUEUE_PANE_ID, RECENT_PANE_ID] {
            assert_eq!(
                Message::ContextMenuAddToQueue(virtual_pane, vec![0]).pane(),
                None
            );
            assert_eq!(
                Message::ContextMenuAddToTrashbin(virtual_pane, vec![0]).pane(),
                None
            );
            assert_eq!(
                Message::ContextMenuRemoveFromTrashbin(virtual_pane, vec![0]).pane(),
                None
            );
            assert_eq!(
                Message::ContextMenuRemoveFromList(virtual_pane, vec![0]).pane(),
                None
            );
        }
        // A sidebar card press has no pane of its own.
        assert_eq!(Message::DragPress(Pressed::Card(card(), None)).pane(), None);
    }
}
