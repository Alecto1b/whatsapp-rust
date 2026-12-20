use crate::state::Message;
use crate::state::playback::PlaybackRateClaim;
use iced::advanced::widget::{Operation, Tree, Widget, tree};
use iced::advanced::{Clipboard, Layout, Shell, layout, renderer};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, mouse};
use std::sync::Arc;

/// Keep Iced's button state across normal view updates, but never across
/// playback claims: the press and release must belong to the same claim.
pub(super) fn scope<'a>(
    claim: &Arc<PlaybackRateClaim>,
    button: Element<'a, Message>,
) -> Element<'a, Message> {
    Element::new(ScopedButton {
        claim: Arc::clone(claim),
        button,
    })
}

struct ScopedButton<'a> {
    claim: Arc<PlaybackRateClaim>,
    button: Element<'a, Message>,
}

struct State(Arc<PlaybackRateClaim>);

impl Widget<Message, Theme, Renderer> for ScopedButton<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State(Arc::clone(&self.claim)))
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.button)]
    }

    fn diff(&self, tree: &mut Tree) {
        let previous = &mut tree.state.downcast_mut::<State>().0;
        if !Arc::ptr_eq(previous, &self.claim) {
            previous.clone_from(&self.claim);
            tree.children[0] = Tree::new(&self.button);
        } else {
            tree.children[0].diff(&self.button);
        }
    }

    fn size(&self) -> Size<Length> {
        self.button.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.button
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.button
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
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
        self.button.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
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
        self.button.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.button.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }
}
