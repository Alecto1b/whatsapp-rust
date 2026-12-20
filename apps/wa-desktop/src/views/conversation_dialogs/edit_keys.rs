//! Focus traversal stays inside the edit dialog, including at either end of the tab order.

use crate::state::Message;
use crate::state::edit_draft::{EDIT_INPUT_ID, EditAction};
use iced::advanced::Renderer as _;
use iced::advanced::widget::operation::{Focusable, focusable};
use iced::advanced::widget::{Operation, Tree, Widget, tree};
use iced::advanced::{Clipboard, Layout, Shell, layout, overlay, renderer};
use iced::keyboard::{self, Key, key::Named};
use iced::widget::Id;
use iced::{Color, Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector, mouse};

const CLOSE_ID: &str = "edit-message-close";
pub(super) const SAVE_ID: &str = "edit-message-save";
pub(super) const COPY_ID: &str = "edit-message-copy";

enum Role {
    Scope {
        trailing: Option<&'static str>,
    },
    Button {
        id: Id,
        action: Option<EditAction>,
        ring: Color,
    },
}

struct EditKeys<'a> {
    content: Element<'a, Message>,
    role: Role,
}

pub(super) fn edit_scope<'a>(
    content: impl Into<Element<'a, Message>>,
    trailing: Option<&'static str>,
) -> Element<'a, Message> {
    Element::new(EditKeys {
        content: content.into(),
        role: Role::Scope { trailing },
    })
}

pub(super) fn close_key(content: Element<'_, Message>, ring: Color) -> Element<'_, Message> {
    key_button(content, CLOSE_ID, Some(EditAction::Cancel), ring)
}

pub(super) fn save_key(
    content: Element<'_, Message>,
    enabled: bool,
    ring: Color,
) -> Element<'_, Message> {
    key_button(content, SAVE_ID, enabled.then_some(EditAction::Save), ring)
}

pub(super) fn copy_key(
    content: Element<'_, Message>,
    action: EditAction,
    ring: Color,
) -> Element<'_, Message> {
    key_button(content, COPY_ID, Some(action), ring)
}

fn key_button<'a>(
    content: Element<'a, Message>,
    id: &'static str,
    action: Option<EditAction>,
    ring: Color,
) -> Element<'a, Message> {
    Element::new(EditKeys {
        content,
        role: Role::Button {
            id: Id::new(id),
            action,
            ring,
        },
    })
}

// The trailing slot changes from Save to Copy on expiry. Give Copy a fresh
// subtree so neither keyboard focus nor an in-progress Save click carries over.
struct CopyKeyTag;

#[derive(Default)]
struct KeyFocus(bool);

impl Focusable for KeyFocus {
    fn is_focused(&self) -> bool {
        self.0
    }
    fn focus(&mut self) {
        self.0 = true;
    }
    fn unfocus(&mut self) {
        self.0 = false;
    }
}

#[derive(Default)]
struct FocusedEdit(Option<&'static str>);

impl Operation for FocusedEdit {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn focusable(&mut self, id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Focusable) {
        if state.is_focused() {
            self.0 = [CLOSE_ID, EDIT_INPUT_ID, SAVE_ID, COPY_ID]
                .into_iter()
                .find(|candidate| id == Some(&Id::new(candidate)));
        }
    }
}

struct ClearButtonFocus;

impl Operation for ClearButtonFocus {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn focusable(&mut self, id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Focusable) {
        if [CLOSE_ID, SAVE_ID, COPY_ID]
            .into_iter()
            .any(|button| id == Some(&Id::new(button)))
        {
            state.unfocus();
        }
    }
}

fn step(
    active: Option<&'static str>,
    backwards: bool,
    trailing: Option<&'static str>,
) -> &'static str {
    match (active, backwards, trailing) {
        (Some(CLOSE_ID), true, Some(button)) | (Some(EDIT_INPUT_ID), false, Some(button)) => button,
        (Some(EDIT_INPUT_ID), true, _) | (Some(EDIT_INPUT_ID | SAVE_ID | COPY_ID), false, _) => {
            CLOSE_ID
        }
        _ => EDIT_INPUT_ID,
    }
}

impl Widget<Message, Theme, Renderer> for EditKeys<'_> {
    fn tag(&self) -> tree::Tag {
        if matches!(&self.role, Role::Button { id, .. } if id == &Id::new(COPY_ID)) {
            tree::Tag::of::<CopyKeyTag>()
        } else {
            tree::Tag::of::<KeyFocus>()
        }
    }

    fn state(&self) -> tree::State {
        tree::State::new(KeyFocus::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        if matches!(&self.role, Role::Button { action: None, .. }) {
            tree.state.downcast_mut::<KeyFocus>().unfocus();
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
        if let Role::Button {
            id,
            action: Some(_),
            ..
        } = &self.role
        {
            operation.focusable(
                Some(id),
                layout.bounds(),
                tree.state.downcast_mut::<KeyFocus>(),
            );
        }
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
        if matches!(self.role, Role::Scope { .. })
            && matches!(
                event,
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                    | Event::Touch(iced::touch::Event::FingerPressed { .. })
            )
        {
            self.content.as_widget_mut().operate(
                &mut tree.children[0],
                layout,
                renderer,
                &mut ClearButtonFocus,
            );
            shell.request_redraw();
        }
        if let Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(key),
            modifiers,
            repeat,
            ..
        }) = event
            && !modifiers.control()
            && !modifiers.alt()
            && !modifiers.logo()
        {
            match &self.role {
                Role::Scope { trailing } if *key == Named::Tab => {
                    let mut active = FocusedEdit::default();
                    self.content.as_widget_mut().operate(
                        &mut tree.children[0],
                        layout,
                        renderer,
                        &mut active,
                    );
                    let next = step(active.0, modifiers.shift(), *trailing);
                    self.content.as_widget_mut().operate(
                        &mut tree.children[0],
                        layout,
                        renderer,
                        &mut focusable::focus(Id::new(next)),
                    );
                    shell.capture_event();
                    shell.request_redraw();
                    return;
                }
                Role::Button {
                    action: Some(action),
                    ..
                } if !modifiers.shift()
                    && matches!(key, Named::Enter | Named::Space)
                    && tree.state.downcast_ref::<KeyFocus>().is_focused() =>
                {
                    if !repeat {
                        shell.publish(Message::Edit(action.clone()));
                    }
                    shell.capture_event();
                    return;
                }
                _ => {}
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
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        if let Role::Button {
            action: Some(_),
            ring,
            ..
        } = &self.role
            && tree.state.downcast_ref::<KeyFocus>().is_focused()
        {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: layout.bounds(),
                    border: iced::Border {
                        color: *ring,
                        width: 2.0,
                        radius: crate::theme::radius::PILL.into(),
                    },
                    ..renderer::Quad::default()
                },
                Color::TRANSPARENT,
            );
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
