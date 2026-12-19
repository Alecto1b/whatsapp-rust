//! Keyboard handling is limited to this form's focused fields. It never
//! intercepts text editing, IME, Enter-to-submit, or global shortcuts.
use crate::state::Message;
use crate::state::compose::{
    ComposeAction, POLL_QUESTION_ID, PollFieldFocus, PollMove, poll_option_id,
};
use iced::advanced::widget::operation::{self, Outcome, focusable};
use iced::advanced::widget::{Operation, Tree, Widget, tree};
use iced::advanced::{Clipboard, Layout, Shell, layout, overlay, renderer};
use iced::keyboard::{self, Key, Modifiers, key::Named};
use iced::widget::Id;
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector, mouse};

pub(super) fn scope(
    content: Element<'_, Message>,
    len: usize,
    viewport: Id,
) -> Element<'_, Message> {
    Element::new(PollKeys {
        content,
        len,
        viewport,
    })
}

struct PollKeys<'a> {
    content: Element<'a, Message>,
    len: usize,
    viewport: Id,
}

impl Widget<Message, Theme, Renderer> for PollKeys<'_> {
    fn tag(&self) -> tree::Tag {
        self.content.as_widget().tag()
    }
    fn state(&self) -> tree::State {
        self.content.as_widget().state()
    }
    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }
    fn diff(&self, tree: &mut Tree) {
        self.content.as_widget().diff(tree);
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
        self.content.as_widget_mut().layout(tree, renderer, limits)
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
            .operate(tree, layout, renderer, operation);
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
        if let Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(key),
            modifiers,
            repeat,
            ..
        }) = event
            && let Some(command) = chord(*key, *modifiers)
        {
            let mut query = focusable::find_focused();
            self.content.as_widget_mut().operate(
                tree,
                layout,
                renderer,
                &mut operation::black_box(&mut query),
            );
            if let Outcome::Some(id) = query.finish() {
                let option = (0..self.len).find(|i| id == poll_option_id(*i));
                if let Some(position) = option
                    .map(|i| i + 1)
                    .or_else(|| (id == Id::new(POLL_QUESTION_ID)).then_some(0))
                {
                    match command {
                        Command::Tab(backwards) => {
                            let n = self.len + 1;
                            let next = if backwards {
                                (position + n - 1) % n
                            } else {
                                (position + 1) % n
                            };
                            let id = next
                                .checked_sub(1)
                                .map_or_else(|| Id::new(POLL_QUESTION_ID), poll_option_id);
                            let mut focus = PollFieldFocus::new(self.viewport.clone(), id);
                            self.content
                                .as_widget_mut()
                                .operate(tree, layout, renderer, &mut focus);
                            let mut result = Operation::<()>::finish(&focus);
                            while let Outcome::Chain(mut next) = result {
                                self.content.as_widget_mut().operate(
                                    tree,
                                    layout,
                                    renderer,
                                    next.as_mut(),
                                );
                                result = next.finish();
                            }
                            shell.request_redraw();
                        }
                        Command::Move(direction) => {
                            let Some(index) = option else {
                                return self.content.as_widget_mut().update(
                                    tree, event, layout, cursor, renderer, clipboard, shell,
                                    viewport,
                                );
                            };
                            if !repeat && direction.destination(index, self.len).is_some() {
                                shell.publish(Message::Compose(ComposeAction::MovePollOption {
                                    viewport: self.viewport.clone(),
                                    index,
                                    direction,
                                }));
                            }
                        }
                    }
                    shell.capture_event();
                    return;
                }
            }
        }
        self.content.as_widget_mut().update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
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
        self.content
            .as_widget()
            .draw(tree, renderer, theme, style, layout, cursor, viewport);
    }
    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }
    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(tree, layout, renderer, viewport, translation)
    }
}

enum Command {
    Tab(bool),
    Move(PollMove),
}
fn chord(key: Named, mods: Modifiers) -> Option<Command> {
    match (key, mods) {
        (Named::Tab, Modifiers::NONE) => Some(Command::Tab(false)),
        (Named::Tab, Modifiers::SHIFT) => Some(Command::Tab(true)),
        (Named::ArrowUp, Modifiers::ALT) => Some(Command::Move(PollMove::Up)),
        (Named::ArrowDown, Modifiers::ALT) => Some(Command::Move(PollMove::Down)),
        _ => None,
    }
}
