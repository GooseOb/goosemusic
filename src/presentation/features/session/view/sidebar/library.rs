use iced::{
    alignment,
    widget::{text, Container, MouseArea},
    Element, Length,
};

use super::shared_row;
use crate::{
    infrastructure::data::library::Card,
    presentation::{
        model::{
            interaction::{CardTarget, HoverTarget, Pressed, PressedDrag},
            Message, MusicPlayer, ViewKind,
        },
        theme,
        theme::AppTheme,
        ui::{
            scroll::ScrollTarget,
            styles::{fg_or_secondary, fg_secondary, sidebar_row_style, RowTone},
            widgets::{thumbnail, toggle_bookmark_button},
        },
    },
};

pub(super) fn library_row<'a>(
    player: &'a MusicPlayer,
    item: &'a Card,
    index: usize,
) -> Element<'a, Message, AppTheme> {
    let is_active = match &player.view_data().kind {
        ViewKind::Artist(entry) => entry.id == item.id,
        ViewKind::Album(r) => r.id == item.id,
        ViewKind::PlaylistView(r) => r.id == item.id,
        _ => false,
    };
    let is_dragging_this = matches!(
        player.drag.pressed,
        Some(PressedDrag { what: Pressed::Card(ref c, _), .. }) if c == item
    );
    let thumb = player.thumbnail_index.get(item.provider, &item.id);
    let thumb = thumbnail(theme::ICON_SIZE_LG + 4.0, thumb);
    let is_hovered = player.drag.is_hovered_card(item);
    let dir = player.strings.direction;
    let label_style = fg_or_secondary(is_active || is_dragging_this);
    let label = dir.leading(
        dir.row([thumb, text(&item.title).style(label_style).into()].into_iter())
            .spacing(theme::SPACING_MD)
            .align_y(alignment::Vertical::Center),
    );
    let toggle_btn = toggle_bookmark_button(true)
        .padding(theme::SPACING_XS)
        .on_press(Message::ToggleLibrarySave(item.clone()));

    let tone = if is_dragging_this {
        Some(RowTone::DropTarget)
    } else if is_active {
        Some(RowTone::Active)
    } else if is_hovered {
        Some(RowTone::Hover)
    } else {
        None
    };
    let area = MouseArea::new(
        shared_row(
            dir,
            [label, toggle_btn.into()].into_iter(),
            sidebar_row_style(tone, is_dragging_this),
        )
        .id(iced::widget::Id::from(format!("library:{index}"))),
    )
    .interaction(player.drag.clickable_cursor_interaction())
    .on_press(Message::DragPress(Pressed::Card(item.clone(), None)))
    .on_enter(Message::HoverStart(HoverTarget::Card(item.clone())))
    .on_exit(Message::HoverEnd(HoverTarget::Card(item.clone())));
    // A sidebar row belongs to no pane: its menu opens in the focused one.
    crate::presentation::ui::widgets::RightClickArea::new(
        area,
        CardTarget {
            host: ScrollTarget::Library,
            pane: player.session.focused,
            target: crate::presentation::model::view_data::CardMenuTarget::new(item.clone()),
            rail: None,
        },
        CardTarget::into_message,
    )
    .into()
}

pub(super) fn library_collapsed<'a>(
    dir: crate::presentation::i18n::Direction,
    msg: impl text::IntoFragment<'a>,
) -> Element<'a, Message, AppTheme> {
    Container::new(text(msg).style(fg_secondary()).size(theme::TEXT_SIZE_SM))
        .padding([theme::SPACING_XS, theme::SPACING_MD])
        .width(Length::Fill)
        .align_x(dir.align())
        .into()
}
