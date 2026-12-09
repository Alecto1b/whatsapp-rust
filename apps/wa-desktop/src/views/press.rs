//! WhatsApp Web's button press: `transform: scale(.97)` with
//! `transition: transform .15s cubic-bezier(.31, .94, .34, 1)` while the pointer is held.

use super::motion::scale_about;
use crate::state::Message;
use crate::theme::motion::cubic_bezier;
use iced::advanced::Renderer as _;
use iced::advanced::widget::{Operation, Tree, Widget, tree};
use iced::advanced::{Clipboard, Layout, Shell, layout, overlay, renderer};
use iced::time::{Duration, Instant};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector, mouse, window};

const PRESSED_SCALE: f32 = 0.97;
const DURATION: Duration = Duration::from_millis(150);

/// Where the scale is heading and how far it got.
#[derive(Debug, Clone, Copy, PartialEq)]
struct PressState {
    from: f32,
    target: f32,
    current: f32,
    started: Option<Instant>,
}

impl Default for PressState {
    fn default() -> Self {
        Self {
            from: 1.0,
            target: 1.0,
            current: 1.0,
            started: None,
        }
    }
}

impl PressState {
    fn head_to(self, target: f32) -> Self {
        Self {
            from: self.current,
            target,
            started: None,
            ..self
        }
    }

    fn settled(&self) -> bool {
        self.current == self.target
    }

    fn at(self, now: Instant) -> Self {
        if self.settled() {
            return self;
        }
        let started = self.started.unwrap_or(now);
        let t = (now.saturating_duration_since(started).as_secs_f32() / DURATION.as_secs_f32())
            .clamp(0.0, 1.0);
        let current = if t >= 1.0 {
            self.target
        } else {
            self.from + (self.target - self.from) * cubic_bezier((0.31, 0.94), (0.34, 1.0), t)
        };
        Self {
            current,
            started: Some(started),
            ..self
        }
    }
}

pub struct Press<'a> {
    content: Element<'a, Message>,
    enabled: bool,
}

/// `enabled` is false under reduced motion, where the content never scales.
pub fn press<'a>(content: impl Into<Element<'a, Message>>, enabled: bool) -> Press<'a> {
    Press {
        content: content.into(),
        enabled,
    }
}

impl Widget<Message, Theme, Renderer> for Press<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<PressState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(PressState::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        if !self.enabled {
            *tree.state.downcast_mut::<PressState>() = PressState::default();
        }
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
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if self.enabled {
            let state = tree.state.downcast_mut::<PressState>();
            let next = match event {
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                    if cursor.is_over(layout.bounds()) =>
                {
                    Some(state.head_to(PRESSED_SCALE))
                }
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                    if state.target < 1.0 =>
                {
                    Some(state.head_to(1.0))
                }
                Event::Window(window::Event::RedrawRequested(now)) if !state.settled() => {
                    Some(state.at(*now))
                }
                _ => None,
            };
            if let Some(next) = next {
                *state = next;
                if !next.settled() {
                    shell.request_redraw();
                }
            }
        }
        self.content.as_widget_mut().update(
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
        let draw = |renderer: &mut Renderer| {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                layout,
                cursor,
                viewport,
            );
        };
        if !self.enabled {
            return draw(renderer);
        }
        let scale = tree.state.downcast_ref::<PressState>().current;
        if scale >= 1.0 {
            return draw(renderer);
        }
        renderer.with_transformation(scale_about(layout.bounds().center(), scale), draw);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a> From<Press<'a>> for Element<'a, Message> {
    fn from(press: Press<'a>) -> Self {
        Element::new(press)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[expect(
        clippy::disallowed_methods,
        reason = "iced redraws carry std instants, and a test needs one to start from"
    )]
    fn origin() -> Instant {
        Instant::now()
    }

    fn after(state: PressState, start: Instant, millis: u64) -> PressState {
        state.at(start).at(start + Duration::from_millis(millis))
    }

    #[test]
    fn holding_the_pointer_shrinks_to_97_percent_in_150_ms_and_letting_go_springs_back() {
        let start = origin();
        let pressed = PressState::default().head_to(PRESSED_SCALE);
        let early = after(pressed, start, 30).current;
        assert!(early < 1.0 && early > PRESSED_SCALE, "{early}");
        let halfway = after(pressed, start, 75).current;
        assert!(
            1.0 - halfway > 0.8 * (1.0 - PRESSED_SCALE),
            "the curve front-loads its motion: {halfway}"
        );
        let held = after(pressed, start, 150);
        assert_eq!(held.current, PRESSED_SCALE);
        assert!(held.settled());

        let released = held.head_to(1.0);
        assert_eq!(after(released, start, 150).current, 1.0);
    }

    #[test]
    fn a_pressed_button_still_gets_its_click() {
        for enabled in [true, false] {
            let mut ui = iced_test::simulator(press(
                iced::widget::button("Chats").on_press(Message::ClosePopup),
                enabled,
            ));
            let _ = ui.click("Chats").expect("button");
            let messages: Vec<Message> = ui.into_messages().collect();
            assert!(
                matches!(messages.as_slice(), [Message::ClosePopup]),
                "{messages:?}"
            );
        }
    }

    #[test]
    fn toggling_reduced_motion_clears_a_held_press_without_restoring_it() {
        let enabled: Element<'_, Message> = press(iced::widget::button("Chats"), true).into();
        let disabled: Element<'_, Message> = press(iced::widget::button("Chats"), false).into();
        let mut tree = Tree::new(enabled.as_widget());
        let held = after(PressState::default().head_to(PRESSED_SCALE), origin(), 150);
        *tree.state.downcast_mut::<PressState>() = held;
        assert_eq!(
            tree.state.downcast_ref::<PressState>().current,
            PRESSED_SCALE
        );

        tree.diff(disabled.as_widget());
        assert_eq!(
            tree.state.downcast_ref::<PressState>(),
            &PressState::default()
        );

        tree.diff(enabled.as_widget());
        assert_eq!(
            tree.state.downcast_ref::<PressState>(),
            &PressState::default()
        );
    }

    #[test]
    fn letting_go_midway_returns_from_where_the_press_got_to() {
        let start = origin();
        let partway = after(PressState::default().head_to(PRESSED_SCALE), start, 20);
        let released = partway.head_to(1.0);
        assert_eq!(released.at(start).current, partway.current);
        assert!(after(released, start, 10).current > partway.current);
    }
}
