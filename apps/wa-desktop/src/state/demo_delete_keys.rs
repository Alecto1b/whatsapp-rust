//! App-local keyboard fallback for the visible offline demo Undo footer.
//!
//! Iced 0.14's stock Button is pointer-operated. Do not claim that this
//! supplies Tab traversal or accessibility-tree support to that widget.
use super::{AppState, Message};
use iced::keyboard::{self, Key, key::Named};
use iced::{Event, Subscription, event, window};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

#[derive(Clone)]
struct KeyLease(Arc<()>);

impl Hash for KeyLease {
    fn hash<H: Hasher>(&self, hasher: &mut H) {
        // Arc<()> hashes the empty value by default. The subscription must
        // instead be replaced per visible Undo, not silently keep old context.
        std::ptr::hash(Arc::as_ptr(&self.0), hasher);
    }
}

impl KeyLease {
    fn visible(state: &AppState) -> Option<Self> {
        match state.demo_delete_undo_action()? {
            Message::UndoDemoDelete(ticket) => Some(Self(ticket)),
            _ => None,
        }
    }

    fn activate(self) -> Message {
        // The normal reducer validates this exact ticket and the absolute
        // deadline again: queued input can outlive the visible footer.
        Message::UndoDemoDelete(self.0)
    }
}

pub(super) fn subscription(state: &AppState) -> Subscription<Message> {
    let Some(lease) = KeyLease::visible(state) else {
        return Subscription::none();
    };
    event::listen_with(ignored_f8)
        .with(lease)
        .map(|(lease, ())| lease.activate())
}

fn ignored_f8(event: Event, status: event::Status, _window: window::Id) -> Option<()> {
    if status != event::Status::Ignored {
        return None;
    }
    match event {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(Named::F8),
            modifiers,
            repeat: false,
            ..
        }) if modifiers.is_empty() => Some(()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::MessageContent;
    use crate::state::demo_delete::tests::{BODY, click_delete, row, seed, tick};
    use crate::state::{COMPOSER_ID, shortcuts};
    use crate::views::test_support::{demo_state, press, shows_label};
    use iced::keyboard::Modifiers;

    fn key(named: Named, modifiers: Modifiers) -> Event {
        let [event] = press(named, modifiers);
        event
    }

    #[test]
    fn demo_delete_key_respects_capture_modifiers_and_repeat_without_hijacking_text() {
        let window = window::Id::unique();
        let f8 = key(Named::F8, Modifiers::empty());
        let Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            physical_key,
            modifiers,
            ..
        }) = &f8
        else {
            panic!("fixture key event");
        };
        assert!(shortcuts::shortcut_for(key, *physical_key, *modifiers).is_none());
        assert_eq!(
            ignored_f8(f8.clone(), event::Status::Ignored, window),
            Some(())
        );
        assert_eq!(
            ignored_f8(f8.clone(), event::Status::Captured, window),
            None
        );
        let mut repeated = f8;
        if let Event::Keyboard(keyboard::Event::KeyPressed { repeat, .. }) = &mut repeated {
            *repeat = true;
        }
        assert_eq!(ignored_f8(repeated, event::Status::Ignored, window), None);

        for modifier in [
            Modifiers::SHIFT,
            Modifiers::CTRL,
            Modifiers::ALT,
            Modifiers::LOGO,
        ] {
            assert_eq!(
                ignored_f8(
                    self::key(Named::F8, modifier),
                    event::Status::Ignored,
                    window
                ),
                None
            );
        }
        for formerly_unrelated in [Named::Enter, Named::Tab, Named::Space, Named::Escape] {
            assert_eq!(
                ignored_f8(
                    self::key(formerly_unrelated, Modifiers::empty()),
                    event::Status::Ignored,
                    window
                ),
                None,
            );
        }
    }

    #[test]
    fn demo_delete_key_is_discoverable_and_leaves_the_focused_composer_editable() {
        let mut state = demo_state("demo_undo_access_1931_editor");
        let (chat, id) = seed(&mut state);
        assert!(KeyLease::visible(&state).is_none());
        let count = state.messages.len();
        let _ = click_delete(&mut state, &id);
        assert!(shows_label(&state, "Undo"));
        assert!(shows_label(&state, "deletion"));
        assert!(shows_label(&state, "F8"));
        assert!(shows_label(
            &state,
            "Message hidden for you. Undo within 5 seconds."
        ));
        let capture = KeyLease::visible(&state).expect("visible keyboard Undo");
        let (status, messages) = {
            let mut ui = iced_test::Simulator::with_size(
                iced::Settings::default(),
                (1200.0, 800.0),
                crate::views::root(&state),
            );
            assert!(ui.click(iced::widget::Id::new(COMPOSER_ID)).is_ok());
            assert_eq!(ui.typewrite("a"), event::Status::Captured);
            let f8 = ui.simulate([key(Named::F8, Modifiers::empty())]);
            assert_eq!(f8, vec![event::Status::Ignored]);
            assert_eq!(ui.typewrite("b"), event::Status::Captured);
            (f8[0], ui.into_messages().collect::<Vec<_>>())
        };
        for message in messages {
            let _ = state.update(message);
        }
        assert_eq!(state.composer.text().trim(), "ab");
        assert_eq!(
            ignored_f8(
                key(Named::F8, Modifiers::empty()),
                status,
                window::Id::unique()
            ),
            Some(()),
        );
        let _ = state.update(capture.activate());
        assert_eq!(state.composer.text().trim(), "ab");
        assert_eq!(state.messages.len(), count);
        assert_eq!(
            row(&state, &chat, &id),
            Some(&MessageContent::Text(BODY.into()))
        );
        assert!(KeyLease::visible(&state).is_none());
        assert!(!shows_label(&state, "F8"));
    }

    #[test]
    fn demo_delete_key_is_absent_at_deadline_and_cannot_use_an_old_ticket() {
        let mut state = demo_state("demo_undo_access_1931_deadline");
        let (chat, id) = seed(&mut state);
        let old_timer = click_delete(&mut state, &id);
        let old = KeyLease::visible(&state).expect("old keyboard binding");
        let _ = state.update(old.clone().activate());
        let fresh_timer = click_delete(&mut state, &id);
        let fresh = KeyLease::visible(&state).expect("new keyboard binding");
        assert!(!Arc::ptr_eq(&old.0, &fresh.0));
        let _ = state.update(old.activate());
        assert!(KeyLease::visible(&state).is_some());

        tick(&mut state, &old_timer, 5_000);
        assert!(KeyLease::visible(&state).is_none());
        assert!(!shows_label(&state, "F8"));
        assert!(row(&state, &chat, &id).is_some());
        let _ = state.update(fresh.activate());
        tick(&mut state, &fresh_timer, 5_001);
        assert!(row(&state, &chat, &id).is_none());
    }
    #[test]
    fn demo_delete_narrow_footer_keeps_both_controls_usable() {
        let mut state = demo_state("demo_undo_access_1931_narrow");
        let (chat, id) = seed(&mut state);
        let _ = click_delete(&mut state, &id);
        let _ = state.update(Message::WindowResized(480.0, 720.0));
        let messages = {
            let mut ui = iced_test::Simulator::with_size(
                iced::Settings::default(),
                (480.0, 720.0),
                crate::views::root(&state),
            );
            assert!(ui.find("F8").is_ok());
            assert!(ui.click("Undo").is_ok());
            ui.into_messages().collect::<Vec<_>>()
        };
        for message in messages {
            let _ = state.update(message);
        }
        assert!(KeyLease::visible(&state).is_none());
        assert_eq!(
            row(&state, &chat, &id),
            Some(&MessageContent::Text(BODY.into()))
        );
    }
}
