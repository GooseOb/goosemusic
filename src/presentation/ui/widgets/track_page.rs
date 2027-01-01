use iced::{
    alignment,
    widget::{text, text_input, Button, Column},
    Element, Length,
};

use super::{
    button::{open_in_browser_button, text_button},
    primary_selection::selectable_input,
    thumbnail::{thumbnail, thumbnail_mosaic},
    track_list::view_track_list,
};
use crate::{
    infrastructure::{providers, support::load_state::LoadState},
    presentation::{
        icons,
        model::{pane::PaneId, ListSearchTarget, Message, MusicPlayer, ViewKind},
        theme::{self, AppTheme},
        ui::{
            styles::{fg_secondary, icon_style_fg},
            widgets::{failed_state, loading_state},
        },
    },
};

/// "Badge · date" line for album views; empty when both are empty.
/// Borrows when only one side is present, allocating just for the joined
/// pair.
pub(crate) fn browse_meta<'a>(badge: &'a str, date: &'a str) -> std::borrow::Cow<'a, str> {
    match (badge.trim(), date.trim()) {
        ("", "") => "".into(),
        (badge, "") => badge.into(),
        ("", date) => date.into(),
        (badge, date) => format!("{badge} \u{00b7} {date}").into(),
    }
}

/// The heading of one of these pages: a plain label (album, radio), or the
/// inline name input that playlist pages use for renames — local and server
/// pages alike, each carrying its own rename message.
pub(crate) enum PageTitle<'a> {
    Label(&'a str),
    Rename {
        placeholder: &'a str,
        value: &'a str,
        on_input: Box<dyn Fn(String) -> Message + 'a>,
    },
}

/// The artwork slot of a track page: most pages paint one image, a local
/// playlist builds its cover out of the first four tracks'.
pub(crate) enum PageThumbnail<'a> {
    Single(Option<&'a std::path::PathBuf>),
    Mosaic([Option<&'a std::path::PathBuf>; 4]),
}

pub(crate) struct TrackPage<'a> {
    pub(crate) thumbnail: PageThumbnail<'a>,
    pub(crate) title: PageTitle<'a>,
    pub(crate) meta: std::borrow::Cow<'a, str>,
}

/// The save-as-playlist button of a page whose tracks are already loaded —
/// the copy the page can become in the local store. Rendered only when it
/// does something: no button while the page is loading or failed.
fn save_as_playlist_button<'a>(
    player: &MusicPlayer,
    pane: PaneId,
) -> Option<Element<'a, Message, AppTheme>> {
    matches!(
        player.view_data_in(pane).load_state(),
        Some(LoadState::Ready(tracks)) if !tracks.is_empty()
    )
    .then(|| {
        text_button(player.strings.save_as_playlist)
            .on_press(Message::SaveBrowseAsPlaylist(pane))
            .into()
    })
}

/// Shared artwork/title/meta header for album/playlist browse pages, radio
/// pages and playlist pages: layout over the button iterator the caller
/// hands in, plus an "open in browser" button when `browser_url` names a
/// page for what is being viewed. Pages usually arrive through
/// [`view_track_page`]; the local playlist page builds the header itself,
/// because its body reads the store instead of the pane's `LoadState`.
pub(crate) fn track_page_header<'a>(
    player: &'a MusicPlayer,
    pane: PaneId,
    spec: TrackPage<'a>,
    browser_url: Option<&str>,
    leading_buttons: impl DoubleEndedIterator<Item = Element<'a, Message, AppTheme>>,
) -> Element<'a, Message, AppTheme> {
    let search_open = player.is_list_search_open(pane, ListSearchTarget::Tracks);
    let dir = player.strings.direction;

    let find = (player.track_count_in(pane) > 0 && !search_open).then(|| {
        Button::new(
            dir.row(
                [
                    icons::icon(icons::SEARCH_ICON, theme::ICON_SIZE_MD)
                        .style(icon_style_fg())
                        .into(),
                    text(player.strings.find_in_list_button)
                        .align_y(alignment::Vertical::Center)
                        .into(),
                ]
                .into_iter(),
            )
            .spacing(theme::SPACING_SM)
            .align_y(alignment::Vertical::Center),
        )
        .padding([theme::SPACING_XS, theme::SPACING_SM])
        .on_press(Message::OpenTrackListSearch(pane))
        .into()
    });
    let buttons = leading_buttons
        .chain(find)
        .chain(browser_url.map(|url| open_in_browser_button(player.strings, url)));

    let align = dir.align();
    let heading: Element<'a, Message, AppTheme> = match spec.title {
        PageTitle::Label(label) => text(label).size(theme::TEXT_SIZE_LG).into(),
        PageTitle::Rename {
            placeholder,
            value,
            on_input,
        } => selectable_input(
            value,
            text_input(placeholder, value)
                .on_input(on_input)
                .align_x(align)
                .size(theme::TEXT_SIZE_LG)
                .padding([theme::SPACING_XS, theme::SPACING_SM])
                .width(Length::Fill),
        ),
    };
    let art: Element<'a, Message, AppTheme> = match spec.thumbnail {
        PageThumbnail::Single(thumb) => thumbnail(theme::PAGE_THUMBNAIL_SIZE, thumb),
        PageThumbnail::Mosaic(tiles) => thumbnail_mosaic(theme::PAGE_THUMBNAIL_SIZE, tiles),
    };
    dir.row(
        [
            art,
            Column::with_children([
                heading,
                text(spec.meta)
                    .size(theme::TEXT_SIZE_SM)
                    .style(fg_secondary())
                    .into(),
                dir.row(buttons).spacing(theme::SPACING_SM).into(),
            ])
            .spacing(theme::SPACING_MD)
            .align_x(align)
            .into(),
        ]
        .into_iter(),
    )
    .align_y(alignment::Vertical::Center)
    .spacing(theme::SPACING_MD)
    .padding([theme::SPACING_SM, theme::SPACING_XL])
    .into()
}

/// The whole page: the shared header plus a track list for the page's
/// `LoadState` content, with the save-as-playlist button riding along
/// ([`save_as_playlist_button`] — every page routed through here is a
/// `LoadState`-backed one, so the offer applies to all of it).
pub(crate) fn view_track_page<'a>(
    player: &'a MusicPlayer,
    pane: PaneId,
    spec: TrackPage<'a>,
    browser_url: Option<&str>,
    loading: &'a str,
    leading_buttons: impl DoubleEndedIterator<Item = Element<'a, Message, AppTheme>>,
) -> Element<'a, Message, AppTheme> {
    let header = track_page_header(
        player,
        pane,
        spec,
        browser_url,
        leading_buttons
            .into_iter()
            .chain(save_as_playlist_button(player, pane)),
    );

    let content = player
        .view_data_in(pane)
        .load_state()
        .expect("view_track_page requires a track-list view");

    let kind = &player.view_data_in(pane).kind;
    let retry = match kind {
        ViewKind::Album(album) => Some(Message::Browse(pane, kind.clone(), album.provider)),
        ViewKind::PlaylistView(playlist) => {
            if providers::capabilities(playlist.provider).server_playlists {
                Some(Message::RefreshServerPlaylistView(pane))
            } else {
                Some(Message::Browse(pane, kind.clone(), playlist.provider))
            }
        }
        _ => None,
    };
    let track_list = match content {
        LoadState::Ready(tracks) => view_track_list(tracks, player, pane, 0),
        LoadState::Loading => loading_state(loading),
        LoadState::Failed(e) => {
            failed_state((player.strings.couldnt_load)(e), retry, player.strings)
        }
    };

    Column::with_children([player.strings.direction.leading(header), track_list]).into()
}
