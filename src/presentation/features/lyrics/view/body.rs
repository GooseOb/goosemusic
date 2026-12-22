use std::borrow::Cow;

use iced::{
    alignment,
    widget::{scrollable, text, Button, Column, Container, MouseArea, Row},
    Element, Length,
};

use crate::{
    infrastructure::support::load_state::LoadState,
    presentation::{
        model::{
            interaction::{HoverTarget, LyricsPos},
            pane::PaneId,
            LyricsData, LyricsViewMode, Message, MusicPlayer,
        },
        theme,
        theme::AppTheme,
        ui::{
            ids::lyrics_scroll_id,
            styles::{button_style_panel_item, fg_secondary},
            widgets::scope_tab_row_h_scroll,
        },
    },
};

pub(super) fn view_translation_row<'a>(
    player: &'a MusicPlayer,
    pane: PaneId,
    data: &'a LyricsData,
) -> Option<Element<'a, Message, AppTheme>> {
    let LoadState::Ready(lyrics) = &data.state.lyrics else {
        return None;
    };
    if lyrics.translations.is_empty() {
        return None;
    }
    let selected = data.state.selected_translation.as_deref();
    let loading = data.state.loading_translation.as_deref();
    let original = (
        Cow::Borrowed(player.strings.lyrics_original),
        selected.is_none(),
        Some(Message::SelectLyricsTranslation(pane, None)),
    );
    let languages = lyrics.translations.iter().map(|translation| {
        let language = translation.language.clone();
        let busy = loading == Some(language.as_str());
        (
            crate::infrastructure::lyrics::language_name(&translation.language),
            selected == Some(language.as_str()) && translation.is_loaded(),
            (!busy).then_some(Message::SelectLyricsTranslation(pane, Some(language))),
        )
    });
    let row = scope_tab_row_h_scroll(std::iter::once(original).chain(languages));
    let dir = player.strings.direction;
    Some(
        dir.row(
            [
                text(player.strings.lyrics_translations)
                    .size(theme::TEXT_SIZE_SM)
                    .style(fg_secondary())
                    .into(),
                dir.trailing(row),
            ]
            .into_iter(),
        )
        .spacing(theme::SPACING_SM)
        .padding([0.0, theme::SPACING_SM])
        .align_y(alignment::Vertical::Center)
        .into(),
    )
}

pub(super) fn view_bottom_controls<'a>(
    player: &'a MusicPlayer,
    pane: PaneId,
    data: &'a LyricsData,
) -> Row<'a, Message, AppTheme> {
    const MODES: [LyricsViewMode; 3] = [
        LyricsViewMode::Selectable,
        LyricsViewMode::Synced,
        LyricsViewMode::Plain,
    ];
    let tr = player.strings;
    let labels = [tr.lyrics_selectable, tr.lyrics_synced, tr.lyrics_plain];

    let picker = scope_tab_row_h_scroll(MODES.iter().zip(labels).map(|(&mode, label)| {
        (
            label,
            data.mode == mode,
            data.state
                .mode_available(mode)
                .then_some(Message::SetLyricsViewMode(pane, mode)),
        )
    }));

    let selected_provider = data.provider;
    let selected_custom = data.selected_custom.as_deref();
    let provider_row = scope_tab_row_h_scroll(
        player
            .config
            .enabled_lyrics_providers()
            .into_iter()
            .map(|provider| {
                (
                    Cow::Borrowed(provider.name()),
                    selected_custom.is_none() && provider == selected_provider,
                    Some(Message::SelectLyricsProvider(pane, provider)),
                )
            })
            .chain(data.state.custom_names.iter().map(|name| {
                (
                    Cow::Owned(name.clone()),
                    selected_custom == Some(name.as_str()),
                    Some(Message::SelectCustomLyrics(pane, name.clone())),
                )
            }))
            .chain([
                (
                    Cow::Borrowed(tr.translate_with_ai),
                    false,
                    Some(Message::OpenTranslateDialog(pane)),
                ),
                (
                    Cow::Borrowed(tr.add_custom),
                    false,
                    Some(Message::StartCustomLyricsEdit(pane)),
                ),
            ]),
    );

    let dir = tr.direction;
    dir.row([dir.leading(provider_row), dir.trailing(picker)].into_iter())
        .spacing(theme::SPACING_SM)
        .padding(theme::SPACING_SM)
        .align_y(alignment::Vertical::Center)
}

fn lyric_row<'a>(
    pos: LyricsPos,
    content: impl Into<Element<'a, Message, AppTheme>>,
    active: bool,
    hovered: bool,
    on_press: Message,
) -> Element<'a, Message, AppTheme> {
    MouseArea::new(
        Button::new(content)
            .padding([theme::SPACING_SM, theme::SPACING_LG])
            .style(button_style_panel_item(active, Some(hovered)))
            .on_press(on_press),
    )
    .on_enter(Message::HoverStart(HoverTarget::Lyrics(pos)))
    .on_exit(Message::HoverEnd(HoverTarget::Lyrics(pos)))
    .into()
}

fn lyrics_scrollable<'a>(
    pane: PaneId,
    rows: impl IntoIterator<Item = Element<'a, Message, AppTheme>>,
) -> Element<'a, Message, AppTheme> {
    scrollable(
        Column::with_children(rows)
            .spacing(theme::SPACING_SM)
            .padding(theme::SPACING_LG),
    )
    .id(lyrics_scroll_id(pane))
    .on_scroll(move |vp| Message::LyricsScrolled {
        pane,
        translation_y: vp.absolute_offset().y,
        viewport_h: vp.bounds().height,
        content_h: vp.content_bounds().height,
    })
    .into()
}

pub(super) fn view_plain_notes(
    pane: PaneId,
    lines: &[String],
    picked: Option<usize>,
    hovered: Option<usize>,
) -> Element<'_, Message, AppTheme> {
    let rows = lines.iter().enumerate().map(|(i, line)| {
        let centered = Container::new(text(line).size(theme::TEXT_SIZE_LG).style(fg_secondary()))
            .center(Length::Fill);
        lyric_row(
            LyricsPos::new(i, pane),
            centered,
            picked == Some(i),
            hovered == Some(i),
            Message::SelectLyricLine(pane, i),
        )
    });

    lyrics_scrollable(pane, rows)
}

pub(super) fn view_synced(
    pane: PaneId,
    lyrics: &crate::infrastructure::lyrics::Lyrics,
    scrolled: Option<usize>,
    hovered: Option<usize>,
) -> Element<'_, Message, AppTheme> {
    let lines = lyrics.lines.iter().enumerate().filter_map(|(i, line)| {
        let secs = line.time?;
        let centered =
            Container::new(text(&line.text).size(theme::TEXT_SIZE_XL)).center(Length::Fill);
        Some(lyric_row(
            LyricsPos::new(i, pane),
            centered,
            scrolled == Some(i),
            hovered == Some(i),
            Message::LyricsLineClicked(pane, secs),
        ))
    });

    lyrics_scrollable(pane, lines)
}
