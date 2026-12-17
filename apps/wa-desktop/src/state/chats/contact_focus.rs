//! Plain field traversal in the new-contact modal only.

use super::ChatsAction;
use crate::state::{AppState, Message};
use iced::advanced::widget::operation::{Focusable, Outcome, focusable};
use iced::advanced::widget::{Operation, operate};
use iced::event::Status;
use iced::keyboard::{self, Key, key::Named};
use iced::widget::Id;
use iced::{Event, Rectangle, Task, window};

pub(crate) const CONTACT_FIRST_ID: &str = "new-contact-first-name";
pub(crate) const CONTACT_LAST_ID: &str = "new-contact-last-name";
pub(crate) const CONTACT_PHONE_ID: &str = "new-contact-phone-number";
const FIELDS: [&str; 3] = [CONTACT_FIRST_ID, CONTACT_LAST_ID, CONTACT_PHONE_ID];

pub(crate) fn contact_tab_event(
    event: Event,
    status: Status,
    _window: window::Id,
) -> Option<Message> {
    if status != Status::Ignored {
        return None;
    }
    let Event::Keyboard(keyboard::Event::KeyPressed {
        key: Key::Named(Named::Tab),
        modifiers,
        ..
    }) = event
    else {
        return None;
    };
    (!modifiers.control() && !modifiers.alt() && !modifiers.logo()).then_some(Message::Chats(
        ChatsAction::FocusNewContactField {
            backwards: modifiers.shift(),
        },
    ))
}

impl AppState {
    pub(crate) fn new_contact_field_navigation(&self) -> bool {
        self.drafts
            .contact_form
            .as_ref()
            .is_some_and(|form| form.jid.is_none())
            && self.confirm.is_none()
            && self.status_compose.is_none()
    }

    pub(super) fn focus_new_contact_field(&self, backwards: bool) -> Task<Message> {
        if !self.new_contact_field_navigation() {
            return Task::none();
        }
        operate(FocusContactField {
            present: false,
            active: None,
            backwards,
        })
    }
}

struct FocusContactField {
    present: bool,
    active: Option<usize>,
    backwards: bool,
}

impl Operation<Message> for FocusContactField {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<Message>)) {
        operate(self);
    }

    fn focusable(&mut self, id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Focusable) {
        if let Some(active) = FIELDS.iter().position(|field| id == Some(&Id::new(field))) {
            self.present = true;
            if state.is_focused() {
                self.active = Some(active);
            }
        }
    }

    fn finish(&self) -> Outcome<Message> {
        if !self.present {
            return Outcome::None;
        }
        let len = FIELDS.len();
        let target = match (self.active, self.backwards) {
            (None, false) => 0,
            (None, true) => len - 1,
            (Some(active), false) => (active + 1) % len,
            (Some(active), true) => (active + len - 1) % len,
        };
        Outcome::Chain(Box::new(focusable::focus(Id::new(FIELDS[target]))))
    }
}

#[cfg(test)]
#[path = "contact_focus_tests.rs"]
mod tests;
