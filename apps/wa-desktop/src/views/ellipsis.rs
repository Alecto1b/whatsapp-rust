//! Single-line text cut with an ellipsis at the width the layout actually gives it.

use crate::state::Message;
use crate::theme::UI_FONT;
use iced::advanced::text::{Paragraph, Renderer as _};
use iced::advanced::widget::{Operation, Tree, Widget, tree};
use iced::advanced::{Layout, layout, renderer, text};
use iced::{Color, Element, Font, Length, Pixels, Rectangle, Renderer, Size, Theme, mouse};
use std::borrow::Cow;
use unicode_segmentation::UnicodeSegmentation;

const MAX_GRAPHEMES: usize = 512;
const LINE_HEIGHT: f32 = 1.3;

type ShapedLine = <Renderer as text::Renderer>::Paragraph;

pub struct Ellipsis {
    content: String,
    size: f32,
    font: Font,
    color: Color,
}

pub fn ellipsis(content: &str, size: f32, color: Color) -> Ellipsis {
    Ellipsis {
        content: super::single_line(content)
            .graphemes(true)
            .take(MAX_GRAPHEMES)
            .collect(),
        size,
        font: UI_FONT,
        color,
    }
}

impl Ellipsis {
    /// The width the whole text needs on one line.
    pub fn natural_width(&self) -> f32 {
        self.shape(&self.content).min_width()
    }

    pub fn font(self, font: Font) -> Self {
        Self { font, ..self }
    }

    fn shape(&self, content: &str) -> ShapedLine {
        ShapedLine::with_text(text::Text {
            content,
            bounds: Size::new(f32::INFINITY, self.size * LINE_HEIGHT),
            size: Pixels(self.size),
            line_height: text::LineHeight::Relative(LINE_HEIGHT),
            font: self.font,
            align_x: text::Alignment::Default,
            align_y: iced::alignment::Vertical::Top,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::None,
        })
    }
}

fn fit(content: &str, width: f32, measure: impl Fn(&str) -> f32) -> Cow<'_, str> {
    if measure(content) <= width {
        return Cow::Borrowed(content);
    }
    let cuts: Vec<usize> = content
        .grapheme_indices(true)
        .map(|(index, _)| index)
        .collect();
    let cut_at = |end: usize| format!("{}…", content[..end].trim_end());
    let fitting = cuts.partition_point(|&end| measure(&cut_at(end)) <= width);
    let longest = fitting.checked_sub(1).map_or(0, |index| cuts[index]);
    Cow::Owned(cut_at(longest))
}

#[derive(PartialEq)]
struct Key {
    content: String,
    width: f32,
    size: f32,
    font: Font,
}

#[derive(Default)]
struct State {
    key: Option<Key>,
    line: ShapedLine,
}

impl Widget<Message, Theme, Renderer> for Ellipsis {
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
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = limits.resolve(Length::Fill, self.size * LINE_HEIGHT, Size::ZERO);
        let key = Key {
            content: self.content.clone(),
            width: size.width,
            size: self.size,
            font: self.font,
        };
        let state = tree.state.downcast_mut::<State>();
        if state.key.as_ref() != Some(&key) {
            let shown = fit(&self.content, size.width, |candidate| {
                self.shape(candidate).min_width()
            });
            state.line = self.shape(&shown);
            state.key = Some(key);
        }
        layout::Node::new(size)
    }

    fn operate(
        &mut self,
        _tree: &mut Tree,
        layout: Layout<'_>,
        _renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.text(None, layout.bounds(), &self.content);
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let Some(clip) = layout.bounds().intersection(viewport) else {
            return;
        };
        renderer.fill_paragraph(
            &tree.state.downcast_ref::<State>().line,
            layout.position(),
            self.color,
            clip,
        );
    }
}

impl From<Ellipsis> for Element<'_, Message> {
    fn from(ellipsis: Ellipsis) -> Self {
        Element::new(ellipsis)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ten_per_grapheme(candidate: &str) -> f32 {
        candidate.graphemes(true).count() as f32 * 10.0
    }

    #[test]
    fn text_is_cut_only_when_it_exceeds_the_available_width() {
        assert_eq!(fit("short", 50.0, ten_per_grapheme), "short");
        assert_eq!(fit("a longer line", 60.0, ten_per_grapheme), "a lon…");
        assert_eq!(
            fit("a longer line", 400.0, ten_per_grapheme),
            "a longer line"
        );
    }

    #[test]
    fn cuts_keep_graphemes_whole_and_survive_no_room() {
        assert_eq!(fit("👩‍👩‍👧👩‍👩‍👧👩‍👩‍👧", 20.0, ten_per_grapheme), "👩‍👩‍👧…");
        assert_eq!(fit("anything", 0.0, ten_per_grapheme), "…");
    }
}
