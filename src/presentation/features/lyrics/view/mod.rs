mod body;
mod editor;

use iced::{
    alignment,
    widget::{container, opaque, Column, Container, MouseArea, Stack},
    Border, Color, Element, Length,
};

use self::{
    body::{view_bottom_controls, view_displayed_lines, view_translation_row},
    editor::{view_custom_editor, view_select_editor},
};
use crate::{
    infrastructure::{lyrics::LyricsProvider, support::load_state::LoadState},
    presentation::{
        i18n::Direction,
        icons,
        model::{pane::PaneId, ListSearchTarget, LyricsData, LyricsViewMode, Message, MusicPlayer},
        theme::{self, AppTheme},
        ui::{
            styles::{bg_secondary, icon_style_fg},
            widgets::{
                corner_radius, dialog_button, empty_state, failed_state, icon_button,
                loading_state, or_space, view_list_search,
            },
        },
    },
};

pub(crate) fn view_lyrics<'a>(
    player: &'a MusicPlayer,
    pane: PaneId,
    data: &'a LyricsData,
) -> Element<'a, Message, AppTheme> {
    if data.state.editing {
        return view_custom_editor(player, pane, data);
    }

    let tr = player.strings;

    if player.session.queue.current().is_none() {
        return empty_state(tr.play_a_track_for_lyrics);
    }

    let displayed = data.state.displayed_lyrics();
    let lyrics_ready = displayed.is_some();

    let body: Element<'a, Message, AppTheme> =
        if data.mode == LyricsViewMode::Selectable && lyrics_ready {
            view_select_editor(pane, &data.state.editor)
        } else {
            let scrolled = data.state.scrolled_to;
            let picked = data.state.picked_line;
            let hovered = player
                .drag
                .hovered_lyrics()
                .filter(|pos| pos.pane == pane)
                .map(|pos| pos.index);
            match &data.state.lyrics {
                LoadState::Ready(_) => view_displayed_lines(
                    player,
                    pane,
                    player.lyric_displayed_lines(pane),
                    scrolled,
                    picked,
                    hovered,
                ),
                LoadState::Loading => loading_state(tr.looking_up_lyrics),
                LoadState::Failed(e) => failed_state(
                    (tr.couldnt_load_lyrics)(e),
                    Some(Message::RefreshLyrics(pane)),
                    tr,
                ),
            }
        };

    let body: Element<'a, Message, AppTheme> = MouseArea::new(body)
        .on_right_press(Message::CopyLyrics(pane))
        .into();

    let note_idx = data.state.note_target(data.mode);
    let note_visible = displayed.zip(note_idx).is_some_and(|(lyrics, idx)| {
        lyrics.lines.get(idx).is_some_and(|line| {
            !line.description.is_empty()
                || (data.state.note_line == Some(idx)
                    && data.state.note_editor.text().trim_end() != line.description)
        })
    });
    let corner_btn_data = if let Some(name) = data.selected_custom.as_deref() {
        Some((
            tr.edit_lyrics,
            Message::EditCustomLyrics(pane, name.to_string()),
        ))
    } else if data.provider != LyricsProvider::Custom && !data.state.lyrics.is_loading() {
        Some((tr.refresh_lyrics, Message::RefreshLyrics(pane)))
    } else {
        None
    };

    let search_open = player.is_list_search_open(pane, ListSearchTarget::Lyrics);
    let search_btn =
        (lyrics_ready && player.lyric_search_supported(pane) && !search_open).then(|| {
            icon_button(icons::SEARCH_ICON, theme::ICON_SIZE_LG, icon_style_fg())
                .padding(theme::SPACING_SM)
                .on_press(Message::OpenLyricsSearch(pane))
                .into()
        });
    let body: Element<'a, Message, AppTheme> = if search_btn.is_some() || corner_btn_data.is_some()
    {
        let corner_buttons = search_btn
            .into_iter()
            .chain(corner_btn_data.map(|(label, msg)| dialog_button(label).on_press(msg).into()));
        Stack::with_children([body, view_corner_buttons(tr.direction, corner_buttons)])
            .height(Length::Fill)
            .into()
    } else {
        Container::new(body).height(Length::Fill).into()
    };

    Column::with_children([
        or_space(view_list_search(
            player,
            ListSearchTarget::Lyrics,
            |owner| owner == pane,
        )),
        body,
        or_space(note_visible.then(|| view_note_block(pane, data))),
        or_space(
            view_translation_row(player, pane, data)
                .map(|row| Container::new(row).style(bg_secondary()).into()),
        ),
        Container::new(view_bottom_controls(player, pane, data))
            .style(bg_secondary())
            .into(),
    ])
    .into()
}

fn view_note_block(pane: PaneId, data: &LyricsData) -> Element<'_, Message, AppTheme> {
    iced::widget::text_editor(&data.state.note_editor)
        .on_action(move |a| Message::LyricNoteAction(pane, a))
        .style(|theme: &AppTheme, _| {
            let p = &theme.palette;
            iced::widget::text_editor::Style {
                background: p.bg_secondary.into(),
                border: iced::Border::default(),
                placeholder: Color::TRANSPARENT,
                value: p.fg_secondary,
                selection: p.accent.scale_alpha(0.4),
            }
        })
        .padding([theme::SPACING_MD, theme::SPACING_LG])
        .height(Length::Shrink)
        .into()
}

fn view_corner_buttons<'a>(
    dir: Direction,
    buttons: impl DoubleEndedIterator<Item = Element<'a, Message, AppTheme>>,
) -> Element<'a, Message, AppTheme> {
    Container::new(opaque(
        Container::new(dir.row(buttons).spacing(theme::SPACING_SM))
            .width(Length::Shrink)
            .style(|theme| container::Style {
                background: Some(theme.palette.bg_secondary.into()),
                border: Border {
                    width: 0.0,
                    color: Color::TRANSPARENT,
                    radius: corner_radius(0.0, theme::RADIUS_MD, 0.0, 0.0),
                },
                ..Default::default()
            })
            .padding(theme::SPACING_SM),
    ))
    .width(Length::Fill)
    .height(Length::Fill)
    .align_x(alignment::Horizontal::Left)
    .align_y(alignment::Vertical::Bottom)
    .into()
}
