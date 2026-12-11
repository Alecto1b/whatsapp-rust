use crate::state::Message;
use iced::advanced::widget::{Operation, Tree, Widget, tree};
use iced::advanced::{Clipboard, Layout, Shell, layout, renderer};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, mouse};

/// Publishes the cursor's x offset inside `content` when it is pressed, and
/// again where a drag is released, so a drag restarts decoding once.
pub(super) struct SeekArea<'a> {
    content: Element<'a, Message>,
    on_seek: Box<dyn Fn(f32) -> Message + 'a>,
}

impl<'a> SeekArea<'a> {
    pub(super) fn new(
        content: impl Into<Element<'a, Message>>,
        on_seek: impl Fn(f32) -> Message + 'a,
    ) -> Self {
        Self {
            content: content.into(),
            on_seek: Box::new(on_seek),
        }
    }
}

#[derive(Debug, Default)]
struct State {
    dragging: bool,
    moved: bool,
}

impl Widget<Message, Theme, Renderer> for SeekArea<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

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
        self.content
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
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_mut::<State>();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(at) = cursor.position_over(bounds) {
                    *state = State {
                        dragging: true,
                        moved: false,
                    };
                    shell.publish((self.on_seek)(at.x - bounds.x));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) if state.dragging => {
                state.moved = true;
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if state.dragging => {
                if state.moved
                    && let Some(at) = cursor.position()
                {
                    shell.publish((self.on_seek)(at.x - bounds.x));
                }
                *state = State::default();
                shell.capture_event();
            }
            _ => {}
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
        self.content.as_widget().draw(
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
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }
}

impl<'a> From<SeekArea<'a>> for Element<'a, Message> {
    fn from(area: SeekArea<'a>) -> Self {
        Element::new(area)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::recording::CaptureAction;
    use iced::widget::{container, space};
    use iced::{Padding, Point};

    fn seeks(drive: impl FnOnce(&mut iced_test::Simulator<'_, Message>)) -> Vec<f32> {
        let area = SeekArea::new(space().width(100.0).height(20.0), |x| {
            Message::Capture(CaptureAction::SeekDraft(x))
        });
        let mut ui = iced_test::simulator(container(area).padding(Padding::ZERO.left(50.0)));
        drive(&mut ui);
        ui.into_messages()
            .filter_map(|message| match message {
                Message::Capture(CaptureAction::SeekDraft(x)) => Some(x),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_press_publishes_the_offset_inside_the_area_and_a_drag_its_release_point() {
        let pressed = seeks(|ui| {
            ui.point_at(Point::new(80.0, 10.0));
            let _ = ui.simulate(iced_test::simulator::click());
        });
        assert_eq!(pressed, [30.0]);

        let dragged = seeks(|ui| {
            ui.point_at(Point::new(60.0, 10.0));
            let _ = ui.simulate([Event::Mouse(mouse::Event::ButtonPressed(
                mouse::Button::Left,
            ))]);
            ui.point_at(Point::new(120.0, 10.0));
            let _ = ui.simulate([
                Event::Mouse(mouse::Event::CursorMoved {
                    position: Point::new(120.0, 10.0),
                }),
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            ]);
        });
        assert_eq!(dragged, [10.0, 70.0]);

        let outside = seeks(|ui| {
            ui.point_at(Point::new(20.0, 10.0));
            let _ = ui.simulate(iced_test::simulator::click());
        });
        assert!(outside.is_empty());
    }
}
