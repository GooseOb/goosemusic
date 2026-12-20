/// Keeps an optional row's slot occupied so iced reconciles the rows below it
/// against the same widget tree when the row appears or disappears.
pub(crate) fn or_space<'a, Message: 'a, Theme: 'a, Renderer: iced_core::Renderer + 'a>(
    element: Option<iced::Element<'a, Message, Theme, Renderer>>,
) -> iced::Element<'a, Message, Theme, Renderer> {
    element.unwrap_or_else(|| iced::widget::Space::new().into())
}
