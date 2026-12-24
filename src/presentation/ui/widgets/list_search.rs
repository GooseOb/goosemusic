use iced::{
    alignment,
    widget::{text, text_input, Container},
    Element,
};

use super::{button::icon_button, primary_selection::selectable_input};
use crate::presentation::{
    icons,
    model::{interaction::ListSearchTarget, pane::PaneId, Message, MusicPlayer},
    theme,
    theme::AppTheme,
    ui::{
        ids::LIST_SEARCH_ID,
        styles::{fg_secondary, icon_style_fg},
    },
};

pub(crate) fn view_list_search(
    player: &MusicPlayer,
    target: ListSearchTarget,
    belongs: impl Fn(PaneId) -> bool,
) -> Option<Element<'_, Message, AppTheme>> {
    let search = player
        .list_search
        .as_ref()
        .filter(|search| search.target == target && belongs(search.pane))?;
    let current = player.list_search_current_index(search.pane, target);
    let placeholder = match target {
        ListSearchTarget::Tracks => player.strings.find_in_list,
        ListSearchTarget::Lyrics => player.strings.find_in_lyrics,
    };
    let count = (player.strings.list_match_pos)(
        search.match_position(current).unwrap_or(0),
        search.matches.len(),
    );
    let dir = player.strings.direction;
    let input = selectable_input(
        &search.query,
        text_input(placeholder, &search.query)
            .id(LIST_SEARCH_ID)
            .on_input(Message::ListSearchInput)
            .align_x(dir.align())
            .padding([theme::SPACING_XS, theme::SPACING_SM]),
    );

    let prev = icon_button(icons::CHEVRON_UP_ICON, theme::ICON_SIZE_MD, icon_style_fg())
        .on_press(Message::ListSearchPrev);
    let next = icon_button(
        icons::CHEVRON_DOWN_ICON,
        theme::ICON_SIZE_MD,
        icon_style_fg(),
    )
    .on_press(Message::ListSearchNext);
    let close = icon_button(icons::CLOSE_ICON, theme::ICON_SIZE_MD, icon_style_fg())
        .on_press(Message::ListSearchClose);

    let row = dir
        .row(
            [
                close.into(),
                input,
                text(count).style(fg_secondary()).into(),
                prev.into(),
                next.into(),
            ]
            .into_iter(),
        )
        .spacing(theme::SPACING_SM)
        .align_y(alignment::Vertical::Center);

    Some(
        Container::new(row)
            .padding([theme::SPACING_SM, theme::SPACING_MD])
            .into(),
    )
}
