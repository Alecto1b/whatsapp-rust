//! Draws content part of the way through an entrance. Iced has no opacity for arbitrary
//! widgets, so entrances that WhatsApp Web fades are expressed as growth, slides and scaling.

use crate::state::Message;
use iced::advanced::Renderer as _;
use iced::advanced::widget::{Operation, Tree, Widget};
use iced::advanced::{Clipboard, Layout, Shell, layout, overlay, renderer};
use iced::mouse;
use iced::{
    Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Transformation, Vector,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Effect {
    /// Scales up from `origin`, given as fractions of the content's width and height.
    Scale { origin: (f32, f32) },
    /// The height opens from zero while the content rises `rise` pixels into place.
    GrowY { rise: f32 },
    /// The width opens from zero.
    GrowX,
    /// Slides in from the right edge of its own bounds.
    SlideFromRight,
}

impl Effect {
    pub const POP: Self = Self::Scale { origin: (0.5, 0.5) };

    fn size(self, full: Size, progress: f32) -> Size {
        match self {
            Self::GrowY { .. } => Size::new(full.width, full.height * progress),
            Self::GrowX => Size::new(full.width * progress, full.height),
            Self::Scale { .. } | Self::SlideFromRight => full,
        }
    }

    fn offset(self, full: Size, progress: f32) -> Vector {
        let remaining = 1.0 - progress;
        match self {
            Self::GrowY { rise } => Vector::new(0.0, rise * remaining),
            Self::SlideFromRight => Vector::new(full.width * remaining, 0.0),
            Self::Scale { .. } | Self::GrowX => Vector::ZERO,
        }
    }
}

/// Scales by `scale` while `origin` stays where it is.
pub fn scale_about(origin: Point, scale: f32) -> Transformation {
    Transformation::translate(origin.x, origin.y)
        * Transformation::scale(scale)
        * Transformation::translate(-origin.x, -origin.y)
}

pub struct Reveal<'a> {
    content: Element<'a, Message>,
    effect: Effect,
    progress: f32,
}

/// Keep the wrapper in the tree at full progress too, so finishing does not rebuild state.
pub fn reveal<'a>(
    content: impl Into<Element<'a, Message>>,
    effect: Effect,
    progress: f32,
) -> Reveal<'a> {
    Reveal {
        content: content.into(),
        effect,
        progress: progress.clamp(0.0, 1.0),
    }
}

impl Reveal<'_> {
    fn done(&self) -> bool {
        self.progress >= 1.0
    }
}

impl Widget<Message, Theme, Renderer> for Reveal<'_> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let child = self
            .content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        let size = self.effect.size(child.size(), self.progress);
        layout::Node::with_children(size, vec![child])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(child) = layout.children().next() {
            self.content
                .as_widget_mut()
                .operate(&mut tree.children[0], child, renderer, operation);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if let Some(child) = layout.children().next() {
            self.content.as_widget_mut().update(
                &mut tree.children[0],
                event,
                child,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let Some(child) = layout.children().next() else {
            return;
        };
        let draw = |renderer: &mut Renderer| {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                child,
                cursor,
                viewport,
            );
        };
        if self.done() {
            return draw(renderer);
        }
        if self.progress <= 0.0 {
            return;
        }
        let bounds = layout.bounds();
        match self.effect {
            Effect::Scale { origin: (x, y) } => {
                let origin = Point::new(bounds.x + bounds.width * x, bounds.y + bounds.height * y);
                renderer.with_transformation(scale_about(origin, self.progress), draw);
            }
            Effect::GrowY { .. } | Effect::GrowX | Effect::SlideFromRight => {
                let offset = self.effect.offset(child.bounds().size(), self.progress);
                renderer.with_layer(bounds, |renderer| {
                    renderer.with_translation(offset, draw);
                });
            }
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        layout
            .children()
            .next()
            .map_or(mouse::Interaction::None, |child| {
                self.content.as_widget().mouse_interaction(
                    &tree.children[0],
                    child,
                    cursor,
                    viewport,
                    renderer,
                )
            })
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let child = layout.children().next()?;
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            child,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a> From<Reveal<'a>> for Element<'a, Message> {
    fn from(reveal: Reveal<'a>) -> Self {
        Element::new(reveal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: Size = Size::new(200.0, 24.0);

    #[test]
    fn growing_effects_take_only_their_share_of_the_layout() {
        let rising = Effect::GrowY { rise: 24.0 };
        assert_eq!(rising.size(FULL, 0.0), Size::new(200.0, 0.0));
        assert_eq!(rising.size(FULL, 0.5), Size::new(200.0, 12.0));
        assert_eq!(rising.offset(FULL, 0.25), Vector::new(0.0, 18.0));
        assert_eq!(Effect::GrowX.size(FULL, 0.5), Size::new(100.0, 24.0));
        assert_eq!(Effect::POP.size(FULL, 0.1), FULL);
        assert_eq!(
            Effect::SlideFromRight.offset(FULL, 0.75),
            Vector::new(50.0, 0.0)
        );
    }

    #[test]
    fn scaling_keeps_its_origin_fixed() {
        let origin = Point::new(300.0, 40.0);
        let half = scale_about(origin, 0.5);
        assert_eq!(origin * half, origin);
        assert_eq!(Point::new(400.0, 40.0) * half, Point::new(350.0, 40.0));
    }
}
