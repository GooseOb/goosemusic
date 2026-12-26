use iced::{
    advanced::{
        layout, mouse, overlay, renderer, text,
        text::{
            paragraph::{Paragraph as _, Plain},
            Renderer as _,
        },
        widget::{tree, Tree},
        Clipboard, Layout, Shell, Widget,
    },
    alignment,
    widget::{container, text::Style as TextStyle},
    Element, Event, Font, Length, Pixels, Point, Rectangle, Size, Vector,
};

use crate::presentation::{
    model::Message,
    theme::{self, AppTheme},
    ui::styles::bg_popup,
};

type Paragraph = <iced::Renderer as text::Renderer>::Paragraph;

const TOOLTIP_PAD_X: f32 = theme::SPACING_SM;
const TOOLTIP_PAD_Y: f32 = theme::SPACING_XS;
const TOOLTIP_GAP: f32 = theme::SPACING_XS;
const TOOLTIP_MARGIN: f32 = theme::SPACING_XS;
const TOOLTIP_MAX_TEXT_WIDTH: f32 = 400.0;

pub struct TruncatedText<'a> {
    content: text::Fragment<'a>,
    size: Option<Pixels>,
    align_x: text::Alignment,
    class: Box<dyn Fn(&AppTheme) -> TextStyle + 'a>,
    force_tooltip: bool,
}

impl<'a> TruncatedText<'a> {
    pub fn new(content: impl text::IntoFragment<'a>) -> Self {
        Self {
            content: content.into_fragment(),
            size: None,
            align_x: text::Alignment::Default,
            class: Box::new(|_| TextStyle::default()),
            force_tooltip: false,
        }
    }

    pub fn size(mut self, size: impl Into<Pixels>) -> Self {
        self.size = Some(size.into());
        self
    }

    pub fn align_x(mut self, align: impl Into<text::Alignment>) -> Self {
        self.align_x = align.into();
        self
    }

    pub fn style(mut self, style: impl Fn(&AppTheme) -> TextStyle + 'a) -> Self {
        self.class = Box::new(style);
        self
    }

    pub fn force_tooltip(mut self, force: bool) -> Self {
        self.force_tooltip = force;
        self
    }
}

#[derive(Default)]
struct State {
    pointer_over: bool,
    truncated: bool,
    cached: Option<Cached>,
    display: String,
    paragraph: Plain<Paragraph>,
    tooltip: Plain<Paragraph>,
}

struct Cached {
    source: String,
    max_width: f32,
    size: Pixels,
    font: Font,
}

struct TooltipOverlay<'a> {
    content: &'a str,
    align_x: text::Alignment,
    position: Point,
    content_bounds: Rectangle,
    paragraph: &'a mut Plain<Paragraph>,
}

impl TruncatedText<'_> {
    fn measure(content: &str, max_width: f32, size: Pixels, font: Font) -> f32 {
        let line_height = text::LineHeight::default();
        let paragraph = Paragraph::with_text(text::Text {
            content,
            bounds: Size::new(max_width, line_height.to_absolute(size).0.max(1.0)),
            size,
            line_height,
            font,
            align_x: text::Alignment::Default,
            align_y: alignment::Vertical::Top,
            shaping: text::Shaping::default(),
            wrapping: text::Wrapping::None,
        });
        paragraph.min_width()
    }

    fn ellipsize(content: &str, max_width: f32, measure: impl Fn(&str) -> f32) -> (String, bool) {
        if !max_width.is_finite() || measure(content) <= max_width {
            return (content.to_owned(), false);
        }

        let boundaries: Vec<usize> = content
            .char_indices()
            .map(|(index, _)| index)
            .chain(std::iter::once(content.len()))
            .collect();
        let mut candidate = String::with_capacity(content.len() + '…'.len_utf8());
        let mut low = 0usize;
        let mut high = boundaries.len() - 1;

        while low < high {
            let mid = (low + high).div_ceil(2);
            candidate.clear();
            candidate.push_str(&content[..boundaries[mid]]);
            candidate.push('…');
            if measure(&candidate) <= max_width {
                low = mid;
            } else {
                high = mid - 1;
            }
        }

        candidate.clear();
        candidate.push_str(&content[..boundaries[low]]);
        candidate.push('…');
        (candidate, true)
    }
}

impl Widget<Message, AppTheme, iced::Renderer> for TruncatedText<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        let size = self.size.unwrap_or_else(|| renderer.default_size());
        let font = renderer.default_font();
        let align_x = self.align_x;
        let content = self.content.as_ref();

        layout::sized(limits, Length::Fill, Length::Shrink, |limits| {
            let max_width = limits.max().width;
            let cached = state.cached.as_ref().is_some_and(|cached| {
                cached.source == content
                    && cached.max_width.to_bits() == max_width.to_bits()
                    && cached.size == size
                    && cached.font == font
            });
            if !cached {
                let (display, truncated) = if max_width > 0.0 {
                    Self::ellipsize(content, max_width, |candidate| {
                        Self::measure(candidate, max_width, size, font)
                    })
                } else {
                    (String::new(), false)
                };
                state.display = display;
                state.truncated = truncated;
                state.cached = Some(Cached {
                    source: content.to_owned(),
                    max_width,
                    size,
                    font,
                });
            }

            let bounds = limits.max();
            let paragraph = &mut state.paragraph;
            paragraph.update(text::Text {
                content: &state.display,
                bounds: Size::new(
                    if bounds.width.is_finite() {
                        bounds.width
                    } else {
                        1_000_000.0
                    },
                    if bounds.height.is_finite() {
                        bounds.height
                    } else {
                        1_000_000.0
                    },
                ),
                size,
                line_height: text::LineHeight::default(),
                font,
                align_x,
                align_y: alignment::Vertical::Top,
                shaping: text::Shaping::default(),
                wrapping: text::Wrapping::None,
            });
            paragraph.min_bounds()
        })
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if matches!(
            event,
            Event::Mouse(_) | Event::Window(iced::window::Event::RedrawRequested(_))
        ) {
            let state = tree.state.downcast_mut::<State>();
            let pointer_over = layout
                .bounds()
                .intersection(viewport)
                .is_some_and(|visible| cursor.is_over(visible));
            if state.pointer_over != pointer_over {
                state.pointer_over = pointer_over;
                shell.invalidate_layout();
                shell.request_redraw();
            }
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &AppTheme,
        defaults: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        let Some(clip) = viewport.intersection(&bounds) else {
            return;
        };
        let paragraph = &state.paragraph;
        let anchor = bounds.anchor(
            paragraph.min_bounds(),
            paragraph.align_x(),
            paragraph.align_y(),
        );
        let color = (self.class)(theme).color.unwrap_or(defaults.text_color);
        renderer.fill_paragraph(paragraph.raw(), anchor, color, clip);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        _renderer: &iced::Renderer,
        _viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, AppTheme, iced::Renderer>> {
        let state = tree.state.downcast_mut::<State>();
        if !(state.pointer_over || self.force_tooltip)
            || !state.truncated
            || self.content.is_empty()
        {
            return None;
        }

        Some(overlay::Element::new(Box::new(TooltipOverlay {
            content: self.content.as_ref(),
            align_x: self.align_x,
            position: layout.position() + translation,
            content_bounds: layout.bounds(),
            paragraph: &mut state.tooltip,
        })))
    }
}

impl overlay::Overlay<Message, AppTheme, iced::Renderer> for TooltipOverlay<'_> {
    fn layout(&mut self, renderer: &iced::Renderer, bounds: Size) -> layout::Node {
        let viewport = Rectangle::with_size(bounds);
        let max_text_width = (bounds.width - 2.0 * (TOOLTIP_MARGIN + TOOLTIP_PAD_X))
            .clamp(1.0, TOOLTIP_MAX_TEXT_WIDTH);
        let max_text_height = (bounds.height - 2.0 * (TOOLTIP_MARGIN + TOOLTIP_PAD_Y)).max(1.0);
        let paragraph = &mut *self.paragraph;
        paragraph.update(text::Text {
            content: self.content,
            bounds: Size::new(max_text_width, max_text_height),
            size: Pixels::from(theme::TEXT_SIZE_SM),
            line_height: text::LineHeight::default(),
            font: renderer.default_font(),
            align_x: self.align_x,
            align_y: alignment::Vertical::Top,
            shaping: text::Shaping::default(),
            wrapping: text::Wrapping::WordOrGlyph,
        });
        let content_size = paragraph.min_bounds();
        let box_size = Size::new(
            content_size.width + 2.0 * TOOLTIP_PAD_X,
            content_size.height + 2.0 * TOOLTIP_PAD_Y,
        );
        let min_x = viewport.x + TOOLTIP_MARGIN;
        let max_x = (viewport.x + viewport.width - box_size.width - TOOLTIP_MARGIN).max(min_x);
        let min_y = viewport.y + TOOLTIP_MARGIN;
        let max_y = (viewport.y + viewport.height - box_size.height - TOOLTIP_MARGIN).max(min_y);
        let mut y = self.position.y - box_size.height - TOOLTIP_GAP;
        if y < min_y {
            y = self.position.y + self.content_bounds.height + TOOLTIP_GAP;
        }
        let x = (self.position.x + (self.content_bounds.width - box_size.width) / 2.0)
            .clamp(min_x, max_x);
        let y = y.clamp(min_y, max_y);

        layout::Node::with_children(
            box_size,
            vec![layout::Node::new(content_size).move_to(Point::new(TOOLTIP_PAD_X, TOOLTIP_PAD_Y))],
        )
        .translate(Vector::new(x, y))
    }

    fn draw(
        &self,
        renderer: &mut iced::Renderer,
        theme: &AppTheme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
    ) {
        let bounds = layout.bounds();
        container::draw_background(renderer, &bg_popup()(theme), bounds);

        let paragraph = &self.paragraph;
        let content_bounds = layout.child(0).bounds();
        let anchor = content_bounds.anchor(
            paragraph.min_bounds(),
            paragraph.align_x(),
            paragraph.align_y(),
        );
        renderer.fill_paragraph(
            paragraph.raw(),
            anchor,
            theme.palette.fg,
            Rectangle::with_size(Size::INFINITE),
        );
    }
}

impl<'a> From<TruncatedText<'a>> for Element<'a, Message, AppTheme> {
    fn from(widget: TruncatedText<'a>) -> Self {
        Element::new(widget)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed_width(text: &str) -> f32 {
        text.chars().count() as f32 * 10.0
    }

    #[test]
    fn leaves_text_that_fits_untouched() {
        let (display, truncated) = TruncatedText::ellipsize("abc", 30.0, fixed_width);
        assert_eq!(display, "abc");
        assert!(!truncated);
    }

    #[test]
    fn truncates_at_a_char_boundary_with_an_ellipsis() {
        let (display, truncated) = TruncatedText::ellipsize("áéíóú", 35.0, fixed_width);
        assert_eq!(display, "áé…");
        assert!(truncated);
    }

    #[test]
    fn accepts_a_prefix_that_fills_the_width_exactly() {
        let (display, truncated) = TruncatedText::ellipsize("abcd", 30.0, fixed_width);
        assert_eq!(display, "ab…");
        assert!(truncated);
    }

    #[test]
    fn falls_back_to_only_the_ellipsis_when_no_prefix_fits() {
        let (display, truncated) = TruncatedText::ellipsize("abcd", 5.0, fixed_width);
        assert_eq!(display, "…");
        assert!(truncated);
    }

    #[test]
    fn leaves_text_untouched_when_width_is_unbounded() {
        let (display, truncated) = TruncatedText::ellipsize("abcd", f32::INFINITY, fixed_width);
        assert_eq!(display, "abcd");
        assert!(!truncated);
    }
}
