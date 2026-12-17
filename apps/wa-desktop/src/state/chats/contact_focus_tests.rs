use super::{ChatsAction, contact_tab_event};
use crate::state::{AppState, COMPOSER_ID, Message};
use crate::theme::UI_FONT;
use crate::views::{
    root,
    test_support::{demo_state, press},
};
use futures::{StreamExt, executor::block_on};
use iced::advanced::renderer::Headless;
use iced::event::Status;
use iced::keyboard::Modifiers;
use iced::keyboard::key::Named;
use iced::{Event, Pixels, Renderer, Size, Theme, mouse, window};
use iced_test::core::{
    clipboard, input_method,
    widget::operation::{Outcome, focusable},
};
use iced_test::runtime::{Action, UserInterface, task, user_interface};

type DesktopUi<'a> = UserInterface<'a, Message, Theme, Renderer>;

fn events(
    ui: &mut DesktopUi<'_>,
    renderer: &mut Renderer,
    inputs: &[Event],
) -> (Vec<Status>, Vec<Message>) {
    let mut messages = Vec::new();
    let (_, statuses) = ui.update(
        inputs,
        mouse::Cursor::Unavailable,
        renderer,
        &mut clipboard::Null,
        &mut messages,
    );
    (statuses, messages)
}

fn tab(ui: &mut DesktopUi<'_>, renderer: &mut Renderer, state: &AppState, modifiers: Modifiers) {
    assert!(
        state.new_contact_field_navigation(),
        "new contact subscribes to field navigation"
    );
    let [event] = press(Named::Tab, modifiers);
    let (statuses, messages) = events(ui, renderer, std::slice::from_ref(&event));
    assert!(messages.is_empty(), "Tab must not type or submit");
    let Message::Chats(ChatsAction::FocusNewContactField { backwards }) =
        contact_tab_event(event, statuses[0], window::Id::unique()).expect("ordinary Tab")
    else {
        panic!("expected new-contact field action");
    };
    let mut actions =
        task::into_stream(state.focus_new_contact_field(backwards)).expect("focus task");
    block_on(async {
        while let Some(action) = actions.next().await {
            if let Action::Widget(operation) = action {
                let mut next = Some(operation);
                while let Some(mut operation) = next.take() {
                    ui.operate(renderer, operation.as_mut());
                    if let Outcome::Chain(chain) = operation.finish() {
                        next = Some(chain);
                    }
                }
            }
        }
    });
}

fn commit(ui: &mut DesktopUi<'_>, renderer: &mut Renderer, text: &str) -> Vec<Message> {
    events(
        ui,
        renderer,
        &[
            Event::InputMethod(input_method::Event::Opened),
            Event::InputMethod(input_method::Event::Preedit(text.into(), None)),
            Event::InputMethod(input_method::Event::Preedit(String::new(), None)),
            Event::InputMethod(input_method::Event::Commit(text.into())),
            Event::InputMethod(input_method::Event::Closed),
        ],
    )
    .1
}

#[test]
fn new_contact_tab_and_shift_tab_stay_with_the_three_fields() {
    let mut state = demo_state("new_contact_fields");
    state.type_draft("Leave this draft alone.");
    state.scrolled_from_bottom = 240.0;
    let active = state.active_chat_id.clone();
    let message_count = state.messages.len();
    let _ = state.update(Message::Chats(ChatsAction::OpenContactForm(None)));

    let mut renderer = block_on(Renderer::new(UI_FONT, Pixels(16.0), Some("tiny-skia")))
        .expect("headless renderer");
    let mut ui = DesktopUi::build(
        root(&state),
        Size::new(1440.0, 900.0),
        user_interface::Cache::default(),
        &mut renderer,
    );
    ui.operate(&renderer, &mut focusable::focus(COMPOSER_ID.into()));
    let mut messages = Vec::new();

    // Forward and backward wrap both stay on the three plain fields.
    for (modifiers, text, expected_field) in [
        (Modifiers::empty(), "A", 0),
        (Modifiers::empty(), "候", 1),
        (Modifiers::empty(), "7", 2),
        (Modifiers::SHIFT, "B", 1),
        (Modifiers::SHIFT, "C", 0),
        (Modifiers::SHIFT, "8", 2),
        (Modifiers::empty(), "D", 0),
    ] {
        tab(&mut ui, &mut renderer, &state, modifiers);
        let result = commit(&mut ui, &mut renderer, text);
        let got = result.iter().find_map(|message| match message {
            Message::Chats(ChatsAction::ContactFirstNameChanged(_)) => Some(0),
            Message::Chats(ChatsAction::ContactLastNameChanged(_)) => Some(1),
            Message::Chats(ChatsAction::ContactPhoneChanged(_)) => Some(2),
            _ => None,
        });
        assert_eq!(got, Some(expected_field), "{result:?}");
        assert!(!result.iter().any(|message| matches!(
            message,
            Message::Chats(ChatsAction::SubmitContactForm) | Message::SendComposerMessage
        )));
        messages.extend(result);
    }
    drop(ui);
    for message in messages {
        let _ = state.update(message);
    }
    assert!(state.drafts.contact_form.is_some());
    assert_eq!(state.composer.text(), "Leave this draft alone.");
    assert_eq!(state.active_chat_id, active);
    assert!((state.scrolled_from_bottom - 240.0).abs() < f32::EPSILON);
    assert_eq!(state.messages.len(), message_count);
}

#[test]
fn outside_new_contact_plain_tab_remains_unhandled() {
    let mut state = demo_state("non_contact_tab");
    assert!(!state.new_contact_field_navigation());
    assert!(task::into_stream(state.focus_new_contact_field(false)).is_none());
    let active = state.active_chat_id.clone().expect("chat");
    let _ = state.update(Message::Chats(ChatsAction::OpenContactForm(Some(active))));
    assert!(!state.new_contact_field_navigation());
    let _ = state.update(Message::Chats(ChatsAction::CancelContactForm));

    let [ordinary] = press(Named::Tab, Modifiers::empty());
    let [switch_chat] = press(Named::Tab, Modifiers::CTRL | Modifiers::ALT);
    assert!(contact_tab_event(ordinary, Status::Captured, window::Id::unique()).is_none());
    assert!(contact_tab_event(switch_chat, Status::Ignored, window::Id::unique()).is_none());
    let [ordinary] = press(Named::Tab, Modifiers::empty());
    assert!(
        crate::state::shortcuts::from_event(ordinary, Status::Ignored, window::Id::unique())
            .is_none()
    );
}
