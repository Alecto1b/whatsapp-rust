use super::super::test_support::{demo_state, interact, press, send_text};
use crate::model::{ChatId, MessageContent};
use crate::state::compose::ComposeAction;
use crate::state::demo_seed::CHAT_OWEN;
use crate::state::edit_draft::{EDIT_INPUT_ID, EditAction};
use crate::state::selection::{ForwardAction, SelectionAction};
use crate::state::{AppState, Message};
use iced::Element;
use iced::keyboard::Modifiers;
use iced::keyboard::key::Named;

fn dialog(state: &AppState) -> Element<'_, Message> {
    super::view(state).expect("an open dialog")
}

#[test]
fn enter_in_the_edit_dialog_saves_the_message() {
    let mut state = demo_state("dialog_edit");
    let id = send_text(&mut state, "tpyo");
    let _ = state.update(Message::Edit(EditAction::Open(id.clone())));
    state.type_edit("typo");

    interact(&mut state, dialog, |ui| {
        ui.click(iced::widget::Id::new(EDIT_INPUT_ID))
            .expect("input");
        let _ = ui.simulate(press(Named::Enter, Modifiers::empty()));
    });

    let edited = state.messages.iter().find(|m| m.id == id).expect("message");
    assert_eq!(edited.content, MessageContent::Text("typo".into()));
    assert!(state.edit_draft.is_none());
}

struct PreparedEdit {
    state: AppState,
    commands: async_channel::Receiver<crate::model::BackendCommand>,
    original: crate::model::UiMessage,
    newer: std::sync::Arc<str>,
    deadline: i64,
}

fn prepare_edit(label: &str) -> PreparedEdit {
    use crate::backend::{BackendHandle, api::EDIT_WINDOW_SECS, test_support::temp_dir};

    let mut state = demo_state(label);
    state.account.chats.enter_is_send = true;
    let id = send_text(&mut state, "Original message");
    let newer = send_text(&mut state, "Another message");
    let original = state.messages.iter().find(|m| m.id == id).unwrap().clone();
    // The second message is still eligible when the first one expires.
    state
        .messages
        .iter_mut()
        .find(|m| m.id == newer)
        .expect("newer message")
        .timestamp = original.timestamp + 2;
    state.type_draft("Untouched composer");
    let (backend, commands) = BackendHandle::with_command_receiver(&temp_dir(label)).unwrap();
    state.attach_edit_test_backend(backend);
    let deadline = original.timestamp + EDIT_WINDOW_SECS;
    let _ = state.handle_edit_at(EditAction::Open(id), deadline - 1);
    assert!(
        state.edit_draft.is_some(),
        "original editor opened before expiry"
    );
    state.type_edit("  First changed line\r\nSecond changed line  ");
    PreparedEdit {
        state,
        commands,
        original,
        newer,
        deadline,
    }
}

#[test]
fn expired_edit_retains_exact_text_and_rejects_save_from_keyboard_or_pointer() {
    use crate::state::shortcuts::Shortcut;
    use futures::{StreamExt, executor::block_on};
    use iced::widget::text_editor::{Action, Edit};
    use iced_test::Simulator;
    use iced_test::core::clipboard::Kind;
    use iced_test::runtime::{Action as Effect, clipboard, task};

    for (via_keyboard, label) in [
        (true, "expired-edit-keyboard"),
        (false, "expired-edit-confirm"),
    ] {
        let PreparedEdit {
            mut state,
            commands,
            original,
            newer,
            deadline,
        } = prepare_edit(label);
        let raw = state.edit_draft.as_ref().unwrap().input.text().to_string();
        assert_eq!(raw, "  First changed line\r\nSecond changed line  ");
        let copy_while_editing = state.edit_draft.as_ref().unwrap().copy_action();
        assert_eq!(
            state
                .handle_edit_at(copy_while_editing, deadline - 1)
                .units(),
            0
        );

        let messages: Vec<_> = {
            let mut ui =
                Simulator::with_size(iced::Settings::default(), (1200.0, 800.0), dialog(&state));
            if via_keyboard {
                ui.click(iced::widget::Id::new(EDIT_INPUT_ID))
                    .expect("edit input");
                let _ = ui.simulate(press(Named::Enter, Modifiers::empty()));
            } else {
                ui.click(iced::widget::Id::new(super::edit_keys::SAVE_ID))
                    .expect("pointer Save");
            }
            ui.into_messages().collect()
        };
        let mut save_count = 0;
        for message in messages {
            if let Message::Edit(action) = message {
                if matches!(&action, EditAction::Save) {
                    save_count += 1;
                }
                let saving = matches!(&action, EditAction::Save);
                let effect = state.handle_edit_at(action, deadline + 1);
                if saving {
                    let effects: Vec<_> =
                        block_on(task::into_stream(effect).expect("editor refocus").collect());
                    assert!(matches!(effects.as_slice(), [Effect::Widget(_)]));
                }
            }
        }
        assert_eq!(save_count, 1, "must hit the scoped Save action");

        let copy = {
            let mut ui =
                Simulator::with_size(iced::Settings::default(), (1200.0, 800.0), dialog(&state));
            assert!(ui.find(super::edit::COPY_ONLY_HINT).is_ok());
            assert!(
                ui.find(iced::widget::Id::new(super::edit_keys::SAVE_ID))
                    .is_err()
            );
            ui.click(iced::widget::Id::new(EDIT_INPUT_ID))
                .expect("copy-only input is still focusable");
            let _ = ui.simulate(press(Named::Enter, Modifiers::empty()));
            if via_keyboard {
                let _ = ui.simulate(press(Named::Tab, Modifiers::empty()));
                let _ = ui.simulate(press(Named::Space, Modifiers::empty()));
            } else {
                ui.click(iced::widget::Id::new(super::edit_keys::COPY_ID))
                    .expect("explicit Copy button");
            }
            let mut copy = None;
            for message in ui.into_messages() {
                match message {
                    Message::Edit(action @ EditAction::CopyChanges(_)) => {
                        assert!(copy.replace(action).is_none());
                    }
                    Message::Edit(EditAction::Save) => panic!("terminal editor cannot Save"),
                    _ => {}
                }
            }
            copy.expect("exactly one explicit Copy action")
        };

        let _ = state.handle_edit_at(EditAction::Save, deadline - 1);
        let _ = state.handle_edit_at(EditAction::OpenLast, deadline + 1);
        let _ = state.handle_edit_at(EditAction::Open(newer.clone()), deadline + 1);
        let _ = state.update(Message::Shortcut(Shortcut::EditLastMessage));
        let _ = state.update(Message::Edit(EditAction::Input(Action::SelectAll)));
        for edit in [
            Edit::Delete,
            Edit::Insert('!'),
            Edit::Paste(std::sync::Arc::new("IME commit".to_owned())),
        ] {
            let _ = state.update(Message::Edit(EditAction::Input(Action::Edit(edit))));
        }

        let draft = state.edit_draft.as_ref().expect("terminal original editor");
        assert!(draft.is_copy_only());
        assert!(!draft.can_save());
        assert_eq!(draft.message_id, original.id);
        assert_eq!(draft.input.text(), raw);
        // Native selection uses Iced's documented clipboard path; the
        // explicit Copy changes button preserves the raw TextBuffer instead.
        assert_eq!(
            draft.input.content().selection().as_deref(),
            Some(raw.replace("\r\n", "\n").as_str())
        );
        let effects: Vec<_> = block_on(
            task::into_stream(state.handle_edit_at(copy.clone(), deadline + 1))
                .expect("explicit clipboard task")
                .collect(),
        );
        assert!(matches!(
            effects.as_slice(),
            [Effect::Clipboard(clipboard::Action::Write {
                target: Kind::Standard,
                contents,
            })] if contents == &raw
        ));
        assert_eq!(
            state.messages.iter().find(|m| m.id == original.id),
            Some(&original)
        );
        assert_eq!(state.composer.text(), "Untouched composer");
        assert!(commands.is_empty(), "expiration must send no command");

        assert!(state.update(Message::EscapePressed).units() > 0);
        assert!(state.edit_draft.is_none());
        assert_eq!(state.composer.text(), "Untouched composer");
        let _ = state.handle_edit_at(EditAction::Open(newer), deadline + 1);
        state.type_edit("Different draft");
        let _ = state.handle_edit_at(EditAction::Save, deadline + 3);
        assert!(state.edit_draft.as_ref().unwrap().is_copy_only());
        assert_eq!(state.handle_edit_at(copy, deadline + 3).units(), 0);
        assert!(commands.is_empty());
    }
}

#[test]
fn expired_edit_rebuild_cannot_copy_with_stale_save_focus() {
    use crate::state::COMPOSER_ID;
    use futures::{StreamExt, executor::block_on};
    use iced::advanced::widget::Operation;
    use iced::advanced::widget::operation::{Focusable, focusable};
    use iced::widget::Id;
    use iced::{Rectangle, Renderer, Settings, Size, Task, Theme, mouse};
    use iced_test::core::{clipboard, renderer::Headless};
    use iced_test::runtime::{Action as Effect, UserInterface, task, user_interface};

    use super::edit_keys::{COPY_ID, SAVE_ID};

    fn focused(
        ui: &mut UserInterface<'_, Message, Theme, Renderer>,
        renderer: &Renderer,
        target: &'static str,
    ) -> Option<bool> {
        struct Probe {
            target: Id,
            focused: Option<bool>,
        }

        impl Operation for Probe {
            fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
                operate(self);
            }

            fn focusable(&mut self, id: Option<&Id>, _: Rectangle, state: &mut dyn Focusable) {
                if id == Some(&self.target) {
                    self.focused = Some(state.is_focused());
                }
            }
        }

        let mut probe = Probe {
            target: Id::new(target),
            focused: None,
        };
        ui.operate(renderer, &mut probe);
        probe.focused
    }

    fn apply_focus(
        action: Task<Message>,
        ui: &mut UserInterface<'_, Message, Theme, Renderer>,
        renderer: &Renderer,
    ) {
        let mut effects: Vec<_> =
            block_on(task::into_stream(action).expect("focus task").collect());
        let [Effect::Widget(operation)] = effects.as_mut_slice() else {
            panic!("expected only a widget focus action");
        };
        ui.operate(renderer, operation.as_mut());
    }

    let PreparedEdit {
        mut state,
        commands,
        deadline,
        ..
    } = prepare_edit("expired-edit-reused-tree");
    let size = Size::new(1200.0, 800.0);
    let settings = Settings::default();
    let backend = std::env::var("ICED_TEST_BACKEND").ok();
    let mut renderer = block_on(<Renderer as Headless>::new(
        settings.default_font,
        settings.default_text_size,
        backend.as_deref(),
    ))
    .expect("headless renderer");
    let mut messages = Vec::new();

    let mut ui = UserInterface::build(
        super::super::root(&state),
        size,
        user_interface::Cache::default(),
        &mut renderer,
    );
    ui.operate(&renderer, &mut focusable::focus(Id::new(SAVE_ID)));
    assert_eq!(focused(&mut ui, &renderer, SAVE_ID), Some(true));
    assert_eq!(focused(&mut ui, &renderer, EDIT_INPUT_ID), Some(false));
    let _ = ui.update(
        &press(Named::Enter, Modifiers::empty()),
        mouse::Cursor::Unavailable,
        &mut renderer,
        &mut clipboard::Null,
        &mut messages,
    );
    assert!(matches!(
        messages.as_slice(),
        [Message::Edit(EditAction::Save)]
    ));
    let cache = ui.into_cache();
    let Some(Message::Edit(save @ EditAction::Save)) = messages.pop() else {
        unreachable!("Save was confirmed");
    };
    let refocus = state.handle_edit_at(save, deadline + 1);
    assert!(state.edit_draft.as_ref().unwrap().is_copy_only());

    let mut ui = UserInterface::build(super::super::root(&state), size, cache, &mut renderer);
    // Check before running the refocus task: rebuilding alone must revoke Save focus.
    assert_eq!(focused(&mut ui, &renderer, SAVE_ID), None);
    let copy_focused_before_refocus = focused(&mut ui, &renderer, COPY_ID);
    for key in [Named::Enter, Named::Space] {
        let _ = ui.update(
            &press(key, Modifiers::empty()),
            mouse::Cursor::Unavailable,
            &mut renderer,
            &mut clipboard::Null,
            &mut messages,
        );
    }
    assert!(
        messages.is_empty(),
        "stale Save focus must not publish Copy"
    );
    assert_eq!(copy_focused_before_refocus, Some(false));

    apply_focus(refocus, &mut ui, &renderer);
    assert_eq!(focused(&mut ui, &renderer, EDIT_INPUT_ID), Some(true));
    assert_eq!(focused(&mut ui, &renderer, COMPOSER_ID), Some(false));
    for key in [Named::Tab, Named::Space] {
        let _ = ui.update(
            &press(key, Modifiers::empty()),
            mouse::Cursor::Unavailable,
            &mut renderer,
            &mut clipboard::Null,
            &mut messages,
        );
    }
    assert_eq!(focused(&mut ui, &renderer, COPY_ID), Some(true));
    assert!(matches!(
        messages.as_slice(),
        [Message::Edit(EditAction::CopyChanges(_))]
    ));
    // Inspect only the dispatched action; this test never writes the clipboard.
    let cache = ui.into_cache();
    let restore_composer = state.handle_edit_at(EditAction::Cancel, deadline + 1);
    assert!(state.edit_draft.is_none());
    let mut ui = UserInterface::build(super::super::root(&state), size, cache, &mut renderer);
    apply_focus(restore_composer, &mut ui, &renderer);
    assert_eq!(focused(&mut ui, &renderer, EDIT_INPUT_ID), None);
    assert_eq!(focused(&mut ui, &renderer, COMPOSER_ID), Some(true));
    assert_eq!(state.composer.text(), "Untouched composer");
    assert!(commands.is_empty());
}

#[test]
fn edit_at_the_existing_deadline_still_sends_exactly_one_command() {
    use crate::model::BackendCommand;

    let PreparedEdit {
        mut state,
        commands,
        original,
        deadline,
        ..
    } = prepare_edit("edit-existing-deadline");
    let _ = state.handle_edit_at(EditAction::Save, deadline);

    assert!(matches!(
        commands.try_recv(),
        Ok(BackendCommand::EditMessage {
            ref chat_id,
            ref message_id,
            ref new_text,
        }) if chat_id == &original.chat_id
            && message_id == &original.id
            && new_text == "First changed line\r\nSecond changed line"
    ));
    assert!(commands.is_empty());
    assert!(state.edit_draft.is_none());
    assert_eq!(state.composer.text(), "Untouched composer");
}

#[test]
fn clicking_a_chat_in_the_forward_dialog_targets_it() {
    let mut state = demo_state("dialog_forward");
    let id = send_text(&mut state, "pass it on");
    let owen = ChatId::from(CHAT_OWEN);
    let title = state
        .chats
        .iter()
        .find(|chat| chat.id == owen)
        .map(|chat| chat.title.to_string())
        .expect("chat");
    let _ = state.update(Message::Forward(ForwardAction::Open(vec![id])));
    let _ = state.update(Message::Forward(ForwardAction::QueryChanged(
        title.to_lowercase(),
    )));

    interact(&mut state, dialog, |ui| {
        ui.click(title.as_str()).expect("target");
    });

    assert_eq!(state.forward.map(|draft| draft.targets), Some(vec![owen]));
}

#[test]
fn deleting_a_selection_asks_first() {
    let mut state = demo_state("dialog_delete");
    let id = send_text(&mut state, "remove me");
    let _ = state.update(Message::Selection(SelectionAction::Start(Some(id.clone()))));
    assert!(super::view(&state).is_none());
    let _ = state.update(Message::Selection(SelectionAction::RequestDelete));
    assert!(state.messages.iter().any(|m| m.id == id));

    interact(&mut state, dialog, |ui| {
        ui.click("Delete for me").expect("confirm");
    });

    assert!(!state.messages.iter().any(|m| m.id == id));
    assert!(state.selection.is_none());
}

#[test]
fn poll_character_limits_preserve_overlong_fields_until_corrected_and_explicitly_sent() {
    use crate::state::compose::{POLL_QUESTION_ID, poll_option_id};
    let mut state = demo_state("poll-character-limits");
    let initial = state.messages.len();
    let edit = |state: &mut AppState, action| {
        let _ = state.update(Message::Compose(action));
    };
    edit(&mut state, ComposeAction::OpenPoll);
    // A complete new field value is delivered on edit (including paste); never truncate it.
    edit(
        &mut state,
        ComposeAction::PollQuestionChanged("q".repeat(256)),
    );
    edit(&mut state, ComposeAction::PollOptionChanged(0, "a".into()));
    edit(
        &mut state,
        ComposeAction::PollOptionChanged(1, "b".repeat(101)),
    );
    interact(&mut state, dialog, |ui| {
        ui.find("Shorten the question to 255 characters or fewer.")
            .expect("question hint");
        ui.click("Send").expect("send button");
        ui.click(iced::widget::Id::new(POLL_QUESTION_ID))
            .expect("question");
        let _ = ui.simulate(press(Named::Enter, Modifiers::empty()));
    });
    let draft = state
        .drafts
        .poll
        .as_ref()
        .expect("invalid draft remains open");
    assert!(!draft.can_submit());
    assert_eq!(draft.question, "q".repeat(256));
    assert_eq!(draft.options, ["a".to_owned(), "b".repeat(101)]);
    assert_eq!(state.messages.len(), initial);

    edit(
        &mut state,
        ComposeAction::PollQuestionChanged("q".repeat(255)),
    );
    interact(&mut state, dialog, |ui| {
        ui.find("Shorten option 2 to 100 characters or fewer.")
            .expect("option hint");
        ui.click(poll_option_id(1)).expect("option field");
        let _ = ui.simulate(press(Named::Enter, Modifiers::empty()));
    });
    assert_eq!(state.messages.len(), initial);
    assert!(state.drafts.poll.is_some());
    edit(
        &mut state,
        ComposeAction::PollOptionChanged(1, "b".repeat(100)),
    );
    assert!(state.drafts.poll.as_ref().unwrap().can_submit());
    assert_eq!(state.messages.len(), initial, "correction must not send");
    interact(&mut state, dialog, |ui| {
        assert!(
            ui.find("Shorten option 2 to 100 characters or fewer.")
                .is_err()
        );
        ui.click("Send").expect("explicit submit");
    });
    assert!(state.drafts.poll.is_none());
    assert_eq!(state.messages.len(), initial + 1);
    let MessageContent::Poll {
        question, options, ..
    } = &state.messages.last().unwrap().content
    else {
        panic!("expected demo poll")
    };
    assert_eq!(question, &"q".repeat(255));
    assert_eq!(options[0].name, "a");
    assert_eq!(options[1].name, "b".repeat(100));
}

#[test]
fn the_poll_dialog_adds_options_and_closes_on_cancel() {
    let mut state = demo_state("dialog_poll");
    let _ = state.update(Message::Compose(ComposeAction::OpenPoll));

    interact(&mut state, dialog, |ui| {
        ui.click("Add option").expect("add");
    });
    assert_eq!(
        state.drafts.poll.as_ref().map(|poll| poll.options.len()),
        Some(3)
    );

    interact(&mut state, dialog, |ui| {
        ui.click("Cancel").expect("cancel");
    });
    assert!(state.drafts.poll.is_none());
}

#[test]
fn shift_tab_then_enter_in_edit_dialog_activates_close_instead_of_saving() {
    let mut state = demo_state("dialog_edit_keyboard_close");
    let id = send_text(&mut state, "original");
    let _ = state.update(Message::Edit(EditAction::Open(id.clone())));
    state.type_edit("unsaved");

    interact(&mut state, dialog, |ui| {
        ui.click(iced::widget::Id::new(EDIT_INPUT_ID))
            .expect("input");
        let _ = ui.simulate(press(Named::Tab, Modifiers::SHIFT));
        let _ = ui.simulate(press(Named::Enter, Modifiers::empty()));
    });

    let message = state.messages.iter().find(|m| m.id == id).expect("message");
    assert_eq!(
        message.content,
        MessageContent::Text("original".into()),
        "Shift+Tab must move focus to Close before Enter"
    );
    assert!(
        state.edit_draft.is_none(),
        "Close should dismiss the dialog"
    );
}

#[test]
fn tab_then_space_in_edit_dialog_activates_save() {
    let mut state = demo_state("dialog_edit_keyboard_save");
    let id = send_text(&mut state, "original");
    let _ = state.update(Message::Edit(EditAction::Open(id.clone())));
    state.type_edit("updated");

    interact(&mut state, dialog, |ui| {
        ui.click(iced::widget::Id::new(EDIT_INPUT_ID))
            .expect("input");
        let _ = ui.simulate(press(Named::Tab, Modifiers::empty()));
        let _ = ui.simulate(press(Named::Space, Modifiers::empty()));
    });

    let message = state.messages.iter().find(|m| m.id == id).expect("message");
    assert_eq!(
        message.content,
        MessageContent::Text("updated".into()),
        "Tab must move focus to Save before Space"
    );
    assert!(state.edit_draft.is_none(), "Save should dismiss the dialog");
}

#[test]
fn tab_skips_disabled_save_and_wraps_to_close() {
    let mut state = demo_state("dialog_edit_keyboard_skip_disabled");
    let id = send_text(&mut state, "original");
    let _ = state.update(Message::Edit(EditAction::Open(id)));
    interact(&mut state, dialog, |ui| {
        ui.click(iced::widget::Id::new(EDIT_INPUT_ID))
            .expect("input");
        let _ = ui.simulate(press(Named::Tab, Modifiers::empty()));
        let _ = ui.simulate(press(Named::Space, Modifiers::empty()));
    });
    assert!(state.edit_draft.is_none(), "Tab should wrap to Close");
}

#[test]
fn clicking_editor_after_keyboard_focus_on_close_restores_editor_action() {
    let mut state = demo_state("dialog_edit_keyboard_to_mouse");
    let id = send_text(&mut state, "original");
    let _ = state.update(Message::Edit(EditAction::Open(id.clone())));
    state.type_edit("updated");
    interact(&mut state, dialog, |ui| {
        let editor = iced::widget::Id::new(EDIT_INPUT_ID);
        ui.click(editor.clone()).expect("input");
        let _ = ui.simulate(press(Named::Tab, Modifiers::SHIFT));
        ui.click(editor).expect("refocus input");
        let _ = ui.simulate(press(Named::Enter, Modifiers::empty()));
    });
    let message = state.messages.iter().find(|m| m.id == id).expect("message");
    assert_eq!(message.content, MessageContent::Text("updated".into()));
}

#[test]
fn a_poll_option_can_move_twice_without_sending_or_changing_other_fields() {
    use crate::state::compose::{POLL_QUESTION_ID, poll_option_id};

    let mut state = demo_state("dialog_poll_reorder");
    let initial = state.messages.len();
    let _ = state.update(Message::Compose(ComposeAction::OpenPoll));
    let _ = state.update(Message::Compose(ComposeAction::AddPollOption));
    for (i, option) in ["Monday", "Tuesday", "Friday"].iter().enumerate() {
        let _ = state.update(Message::Compose(ComposeAction::PollOptionChanged(
            i,
            (*option).into(),
        )));
    }
    let _ = state.update(Message::Compose(ComposeAction::PollQuestionChanged(
        "Day?".into(),
    )));
    let _ = state.update(Message::Compose(ComposeAction::TogglePollMultiple));
    // The last field can be reached from the question without a pointer.
    interact(&mut state, dialog, |ui| {
        ui.click(iced::widget::Id::new(POLL_QUESTION_ID))
            .expect("question");
        let _ = ui.simulate(press(Named::Tab, Modifiers::SHIFT));
        let _ = ui.simulate(press(Named::ArrowUp, Modifiers::ALT));
    });
    assert_eq!(
        state.drafts.poll.as_ref().unwrap().options,
        ["Monday", "Friday", "Tuesday"]
    );
    interact(&mut state, dialog, |ui| {
        ui.click(poll_option_id(1)).expect("moved option");
        let _ = ui.simulate(press(Named::ArrowUp, Modifiers::ALT));
    });
    let draft = state.drafts.poll.as_ref().unwrap();
    assert_eq!(draft.request().options, ["Friday", "Monday", "Tuesday"]);
    assert_eq!(draft.question, "Day?");
    assert!(!draft.allow_multiple);
    assert_eq!(state.messages.len(), initial);
    interact(&mut state, dialog, |ui| {
        ui.click("Send").expect("submit");
    });
    assert!(state.drafts.poll.is_none());
    assert_eq!(state.messages.len(), initial + 1);
    let MessageContent::Poll {
        question, options, ..
    } = &state.messages.last().unwrap().content
    else {
        panic!("expected poll");
    };
    assert_eq!(question, "Day?");
    assert_eq!(
        options
            .iter()
            .map(|option| option.name.as_str())
            .collect::<Vec<_>>(),
        ["Friday", "Monday", "Tuesday"]
    );
}

#[test]
fn reordering_by_pointer_and_cancelling_sends_nothing() {
    let mut state = demo_state("dialog_poll_reorder_cancel");
    let initial = state.messages.len();
    let _ = state.update(Message::Compose(ComposeAction::OpenPoll));
    for (i, v) in ["A", "B"].iter().enumerate() {
        let _ = state.update(Message::Compose(ComposeAction::PollOptionChanged(
            i,
            (*v).into(),
        )));
    }
    interact(&mut state, dialog, |ui| {
        ui.click("Down").expect("move first down");
    });
    assert_eq!(state.drafts.poll.as_ref().unwrap().options, ["B", "A"]);
    interact(&mut state, dialog, |ui| {
        ui.click("Cancel").expect("cancel");
    });
    assert!(state.drafts.poll.is_none());
    assert_eq!(state.messages.len(), initial);
}

#[test]
fn tab_to_the_last_poll_option_reveals_it_without_scrolling_the_timeline() {
    use crate::state::compose::{POLL_QUESTION_ID, poll_option_id};
    let mut state = demo_state("poll-field-scroll");
    state.window_height = 460.0;
    let _ = state.update(Message::Compose(ComposeAction::OpenPoll));
    for _ in 2..crate::backend::api::MAX_POLL_OPTIONS {
        let _ = state.update(Message::Compose(ComposeAction::AddPollOption));
    }
    interact(&mut state, dialog, |ui| {
        let question = iced::widget::Id::new(POLL_QUESTION_ID);
        let last = poll_option_id(crate::backend::api::MAX_POLL_OPTIONS - 1);
        ui.click(question.clone()).expect("question visible");
        assert!(
            ui.find(last.clone())
                .expect("last")
                .visible_bounds()
                .is_none()
        );
        let _ = ui.simulate(press(Named::Tab, Modifiers::SHIFT));
        let target = ui.find(last).expect("last");
        assert!(
            target
                .visible_bounds()
                .is_some_and(|v| v.height >= target.bounds().height - 0.5)
        );
        let _ = ui.simulate(press(Named::Tab, Modifiers::empty()));
        let back = ui.find(question).expect("question");
        assert!(
            back.visible_bounds()
                .is_some_and(|v| v.height >= back.bounds().height - 0.5)
        );
    });
}

#[derive(Clone, Copy)]
enum PollFocusTreeAfterMove {
    Closed,
    Reopened,
    TargetRemoved,
}

#[test]
fn a_queued_poll_move_focus_cannot_blur_the_composer_after_escape() {
    assert_orphaned_poll_focus(PollFocusTreeAfterMove::Closed);
}

#[test]
fn a_poll_move_cannot_focus_or_reorder_a_reopened_draft() {
    assert_orphaned_poll_focus(PollFocusTreeAfterMove::Reopened);
}

#[test]
fn a_queued_poll_move_without_its_target_keeps_the_question_focused() {
    assert_orphaned_poll_focus(PollFocusTreeAfterMove::TargetRemoved);
}

fn assert_orphaned_poll_focus(tree: PollFocusTreeAfterMove) {
    use crate::state::COMPOSER_ID;
    use crate::state::compose::{POLL_QUESTION_ID, PollMove};
    use crate::theme::UI_FONT;
    use futures::{StreamExt, executor::block_on};
    use iced::advanced::renderer::Headless;
    use iced::widget::Id;
    use iced::{Pixels, Renderer, Size, Theme};
    use iced_test::core::widget::operation::{self, Operation, Outcome, focusable};
    use iced_test::runtime::{Action, UserInterface, task, user_interface};

    let mut state = demo_state("poll-queued-focus-owner");
    let size = Size::new(1440.0, 900.0);
    let _ = state.update(Message::WindowResized(size.width, size.height));
    let chat = state.active_chat_id.clone();
    let initial = state.messages.len();
    state.type_draft("Unsent composer fixture");
    let seed_poll = |state: &mut AppState, question: &str, options: [&str; 3]| {
        let _ = state.update(Message::Compose(ComposeAction::OpenPoll));
        let _ = state.update(Message::Compose(ComposeAction::AddPollOption));
        let _ = state.update(Message::Compose(ComposeAction::PollQuestionChanged(
            question.into(),
        )));
        for (index, option) in options.into_iter().enumerate() {
            let _ = state.update(Message::Compose(ComposeAction::PollOptionChanged(
                index,
                option.into(),
            )));
        }
        state.drafts.poll.as_ref().unwrap().focus_viewport.clone()
    };
    let owner = seed_poll(&mut state, "Original?", ["A", "B", "C"]);
    let movement = Message::Compose(ComposeAction::MovePollOption {
        viewport: owner.clone(),
        index: 1,
        direction: PollMove::Down,
    });

    // Model a batch whose state updates finish before their deferred widget effects.
    let move_focus = state.update(movement.clone());
    assert_eq!(state.drafts.poll.as_ref().unwrap().options, ["A", "C", "B"]);
    let (focused_id, question, options): (&str, &str, &[&str]) = match tree {
        PollFocusTreeAfterMove::Closed => {
            let _ = state.update(Message::EscapePressed);
            (COMPOSER_ID, "", &[])
        }
        PollFocusTreeAfterMove::Reopened => {
            let _ = state.update(Message::EscapePressed);
            let replacement = seed_poll(&mut state, "Fresh?", ["New A", "New B", "New C"]);
            assert_ne!(replacement, owner, "a new poll must have a new identity");
            let stale = state.update(movement);
            assert_eq!(
                stale.units(),
                0,
                "an old unreduced move must queue no effect"
            );
            (POLL_QUESTION_ID, "Fresh?", &["New A", "New B", "New C"])
        }
        PollFocusTreeAfterMove::TargetRemoved => {
            let _ = state.update(Message::Compose(ComposeAction::RemovePollOption(2)));
            assert_eq!(state.drafts.poll.as_ref().unwrap().focus_viewport, owner);
            (POLL_QUESTION_ID, "Original?", &["A", "C"])
        }
    };

    let mut renderer = block_on(Renderer::new(UI_FONT, Pixels(16.0), Some("tiny-skia")))
        .expect("headless renderer");
    let mut ui = UserInterface::build(
        crate::views::root(&state),
        size,
        user_interface::Cache::default(),
        &mut renderer,
    );
    // Establish unrelated current focus; this isn't a test of initial focus.
    ui.operate(&renderer, &mut focusable::focus(Id::new(focused_id)));
    let focused = |ui: &mut UserInterface<'_, Message, Theme, Renderer>| {
        let mut query = focusable::find_focused();
        ui.operate(&renderer, &mut operation::black_box(&mut query));
        matches!(query.finish(), Outcome::Some(id) if id == Id::new(focused_id))
    };
    assert!(focused(&mut ui), "current focus precondition");
    let mut actions = task::into_stream(move_focus).expect("queued poll focus");
    let mut applied = 0;
    block_on(async {
        while let Some(action) = actions.next().await {
            let Action::Widget(mut op) = action else {
                panic!("poll move must not dispatch a message or a submit");
            };
            loop {
                ui.operate(&renderer, op.as_mut());
                applied += 1;
                let Outcome::Chain(next) = op.finish() else {
                    break;
                };
                op = next;
            }
        }
    });
    assert_eq!(applied, 1, "only the non-mutating focus probe may run");
    assert!(
        focused(&mut ui),
        "an orphaned poll move altered current focus"
    );
    drop(ui);

    if options.is_empty() {
        assert!(state.drafts.poll.is_none());
    } else {
        let current = state.drafts.poll.as_ref().unwrap();
        assert_eq!(current.question, question);
        assert_eq!(current.options, options);
    }
    assert_eq!(state.active_chat_id, chat);
    assert_eq!(state.messages.len(), initial, "no demo poll submitted");
    assert_eq!(state.composer.text(), "Unsent composer fixture");
}

fn pick_contact_widget(state: &mut AppState, jid: &str) {
    use crate::state::compose::{CONTACT_SEARCH_ID, DemoContactStage};
    use iced_test::Simulator;
    let name = state
        .library
        .contacts
        .iter()
        .find(|c| c.jid.as_str() == jid)
        .unwrap()
        .name
        .clone();
    // The contact list is scrollable, so a matching row can exist below
    // the viewport. Use the real search field to bring this row into view
    // at the same window size, rather than synthesizing a reducer action.
    let query = name
        .split_whitespace()
        .next()
        .expect("fictional first name");
    assert_ne!(query, name.as_ref(), "search field and row labels differ");
    assert!(state.drafts.contacts.as_ref().unwrap().query.is_empty());
    interact(state, dialog, |ui| {
        ui.click(iced::widget::Id::new(CONTACT_SEARCH_ID))
            .expect("contact search");
        let _ = ui.typewrite(query);
    });
    assert_eq!(state.drafts.contacts.as_ref().unwrap().query, query);
    assert!(
        matches!(state.contact_candidates().as_slice(), [contact] if contact.jid.as_str() == jid)
    );
    let ticket = match state
        .drafts
        .contacts
        .as_ref()
        .and_then(|p| p.demo_stage.as_ref())
    {
        Some(DemoContactStage::Pick(ticket)) => ticket.clone(),
        _ => panic!("current fictional Pick visit"),
    };
    let mut picker =
        Simulator::with_size(iced::Settings::default(), (1200.0, 800.0), dialog(state));
    picker
        .click(name.as_ref())
        .expect("actual visible contact row");
    let actions: Vec<_> = picker.into_messages().collect();
    assert!(
        matches!(actions.as_slice(),
            [Message::Compose(ComposeAction::ToggleDemoContact { ticket: current, jid: selected })]
                if current == &ticket && selected.as_str() == jid
        ),
        "the actual row emits one ticketed toggle, not a search interaction"
    );
    for action in actions {
        let _ = state.update(action);
    }
    assert!(
        state
            .drafts
            .contacts
            .as_ref()
            .unwrap()
            .selected
            .contains(&ChatId::from(jid))
    );

    // Restore the empty search for the next distinct contact and the
    // existing Enter/focus acceptance checks, using real keyboard input.
    interact(state, dialog, |ui| {
        ui.click(iced::widget::Id::new(CONTACT_SEARCH_ID))
            .expect("contact search");
        let _ = ui.simulate(press(Named::End, Modifiers::empty()));
        for _ in query.chars() {
            let _ = ui.simulate(press(Named::Backspace, Modifiers::empty()));
        }
    });
    assert!(state.drafts.contacts.as_ref().unwrap().query.is_empty());
}

#[test]
fn first_contact_picker_enter_reviews_without_sending_the_demo_card() {
    use crate::state::compose::CONTACT_SEARCH_ID;
    use iced_test::Simulator;

    let mut state = demo_state("contact-picker-first-enter");
    let _ = state.update(Message::Compose(ComposeAction::OpenContactPicker));
    pick_contact_widget(&mut state, CHAT_OWEN);
    let name = state
        .library
        .contacts
        .iter()
        .find(|contact| contact.jid.as_str() == CHAT_OWEN)
        .expect("selected demo contact")
        .name
        .clone();
    let before = state.messages.len();

    interact(&mut state, dialog, |ui| {
        ui.click(iced::widget::Id::new(CONTACT_SEARCH_ID))
            .expect("contact search");
        let _ = ui.simulate(press(Named::Enter, Modifiers::empty()));
    });

    assert_eq!(state.messages.len(), before, "first Enter sent a demo card");
    let size = (1200.0, 800.0);
    let mut ui = Simulator::with_size(iced::Settings::default(), size, dialog(&state));
    let review_name: &str = name.as_ref();
    assert!(ui.find(review_name).is_ok(), "review the selected card");
    assert!(ui.find(iced::widget::Id::new(CONTACT_SEARCH_ID)).is_err());
}

#[test]
fn contact_review_keeps_enter_away_from_the_retained_root_composer() {
    use crate::state::COMPOSER_ID;
    use crate::state::compose::{CONTACT_SEARCH_ID, DemoContactStage};
    use crate::theme::UI_FONT;
    use futures::{StreamExt, executor::block_on};
    use iced::advanced::renderer::Headless;
    use iced::widget::Id;
    use iced::{Pixels, Renderer, Size, Theme, mouse};
    use iced_test::core::{
        clipboard,
        widget::operation::{self, Operation, Outcome, focusable},
    };
    use iced_test::runtime::{Action, UserInterface, task, user_interface};

    type Ui<'a> = UserInterface<'a, Message, Theme, Renderer>;
    fn enter(ui: &mut Ui<'_>, renderer: &mut Renderer) -> Vec<Message> {
        let mut out = Vec::new();
        let _ = ui.update(
            &press(Named::Enter, Modifiers::empty()),
            mouse::Cursor::Unavailable,
            renderer,
            &mut clipboard::Null,
            &mut out,
        );
        out
    }
    // None: not mounted; Some(false): still in the root but blurred.
    fn focus(ui: &mut Ui<'_>, renderer: &Renderer, id: &'static str) -> Option<bool> {
        let mut query = focusable::is_focused(Id::new(id));
        ui.operate(renderer, &mut operation::black_box(&mut query));
        match query.finish() {
            Outcome::Some(value) => Some(value),
            Outcome::None => None,
            Outcome::Chain(_) => panic!("a per-widget focus query must finish immediately"),
        }
    }

    let mut state = demo_state("root-contact-enter");
    let size = Size::new(1200.0, 800.0);
    let _ = state.update(Message::WindowResized(size.width, size.height));
    state.account.chats.enter_is_send = true;
    let draft = "Unsent draft in the chat";
    state.type_draft(draft);
    let before = state.messages.len();
    let mut renderer = block_on(Renderer::new(UI_FONT, Pixels(16.0), Some("tiny-skia"))).unwrap();
    let mut ui = UserInterface::build(
        crate::views::root(&state),
        size,
        user_interface::Cache::default(),
        &mut renderer,
    );
    ui.operate(&renderer, &mut focusable::focus(Id::new(COMPOSER_ID)));
    assert_eq!(focus(&mut ui, &renderer, COMPOSER_ID), Some(true));
    assert!(matches!(
        enter(&mut ui, &mut renderer).as_slice(),
        [Message::SendComposerMessage]
    ));
    // Do not reduce the positive control. Carry the *same* tree cache into the modal.
    let cache = ui.into_cache();

    let opening = state.update(Message::Compose(ComposeAction::OpenContactPicker));
    pick_contact_widget(&mut state, CHAT_OWEN);
    let mut ui = UserInterface::build(crate::views::root(&state), size, cache, &mut renderer);
    let mut effects = task::into_stream(opening).expect("search focus");
    block_on(async {
        while let Some(action) = effects.next().await {
            let Action::Widget(mut op) = action else {
                panic!("unexpected opener action");
            };
            loop {
                ui.operate(&renderer, op.as_mut());
                let Outcome::Chain(next) = op.finish() else {
                    break;
                };
                op = next;
            }
        }
    });
    assert_eq!(focus(&mut ui, &renderer, CONTACT_SEARCH_ID), Some(true));
    assert_eq!(focus(&mut ui, &renderer, COMPOSER_ID), Some(false));
    let mut out = enter(&mut ui, &mut renderer);
    assert!(matches!(
        out.as_slice(),
        [Message::Compose(ComposeAction::ReviewDemoContacts(_))]
    ));
    let cache = ui.into_cache();
    let _ = state.update(out.pop().unwrap());
    assert!(
        matches!(state.drafts.contacts.as_ref().and_then(|p| p.demo_stage.as_ref()),
        Some(DemoContactStage::Review { cards, .. }) if cards.len() == 1 && cards[0].0.as_str() == CHAT_OWEN)
    );

    let mut ui = UserInterface::build(crate::views::root(&state), size, cache, &mut renderer);
    assert_eq!(focus(&mut ui, &renderer, CONTACT_SEARCH_ID), None);
    assert_eq!(focus(&mut ui, &renderer, COMPOSER_ID), Some(false));
    for _ in 0..2 {
        assert!(
            enter(&mut ui, &mut renderer).is_empty(),
            "review Enter emitted an action"
        );
    }
    drop(ui);
    assert_eq!(state.messages.len(), before);
    assert_eq!(state.composer.text(), draft);
}

#[test]
fn demo_contact_pointer_requires_a_separate_confirm_after_review() {
    use crate::state::demo_seed::CHAT_PRIYA;
    use iced_test::Simulator;

    let mut state = demo_state("contact-pointer-review-confirm");
    let before = state.messages.len();
    let destination = state.active_chat().expect("demo destination").title.clone();
    let _ = state.update(Message::Compose(ComposeAction::OpenContactPicker));
    let names = [CHAT_OWEN, CHAT_PRIYA].map(|jid| {
        state
            .library
            .contacts
            .iter()
            .find(|contact| contact.jid.as_str() == jid)
            .expect("seeded demo contact")
            .name
            .clone()
    });
    let settings = iced::Settings::default;
    let size = (1200.0, 800.0);
    let mut empty_picker = Simulator::with_size(settings(), size, dialog(&state));
    empty_picker
        .click("Review")
        .expect("visible disabled Review");
    assert!(empty_picker.into_messages().next().is_none());
    for jid in [CHAT_OWEN, CHAT_PRIYA] {
        pick_contact_widget(&mut state, jid);
    }

    {
        // The old mixed-mode snapshot must not expose cached names/numbers.
        let mut live_picker = state.drafts.contacts.clone().expect("fixture picker");
        live_picker.demo_stage = None;
        let mut mixed = Simulator::with_size(
            settings(),
            size,
            super::picker::contacts(&state, &live_picker),
        );
        assert!(mixed.find("Contact picker unavailable").is_ok());
        assert!(mixed.find("Send contacts").is_err());
        for name in &names {
            assert!(mixed.find(name.as_ref()).is_err());
        }

        // Coherent no-store fake live receiver: legacy view remains unchanged.
        let (mut live_state, commands) = crate::state::chat_search::fixture_with_backend();
        live_state.config.demo_mode = crate::model::DemoMode::Live;
        live_state.library.contacts = state.library.contacts.clone();
        live_state.drafts.contacts = Some(live_picker.clone());
        let mut live = Simulator::with_size(
            settings(),
            size,
            super::picker::contacts(&live_state, &live_picker),
        );
        assert!(live.find("Send contacts").is_ok());
        assert!(live.find("Review").is_err());
        assert!(commands.try_recv().is_err());
    }

    let mut picker = Simulator::with_size(settings(), size, dialog(&state));
    assert!(picker.find("Confirm demo share").is_err());
    picker.click("Review").expect("visible enabled Review");
    let review: Vec<_> = picker.into_messages().collect();
    assert!(matches!(
        review.as_slice(),
        [Message::Compose(ComposeAction::ReviewDemoContacts(_))]
    ));
    for message in review {
        let _ = state.update(message);
    }
    assert_eq!(state.messages.len(), before, "Review must not send");

    let mut confirmation = Simulator::with_size(settings(), size, dialog(&state));
    assert!(confirmation.find("Review contacts").is_ok());
    assert!(
        confirmation
            .find("Fictional demo · local simulation only")
            .is_ok()
    );
    assert!(confirmation.find(destination.as_ref()).is_ok());
    for name in &names {
        assert!(confirmation.find(name.as_ref()).is_ok());
    }
    confirmation
        .click("Confirm demo share")
        .expect("distinct confirm button");
    let send: Vec<_> = confirmation.into_messages().collect();
    assert!(matches!(
        send.as_slice(),
        [Message::Compose(ComposeAction::ConfirmDemoContacts(_))]
    ));
    for message in send {
        let _ = state.update(message);
    }
    assert_eq!(state.messages.len(), before + 1);
    assert_eq!(
        state.messages.last().expect("sent demo card").content,
        MessageContent::Unsupported("2 contacts".into())
    );
    assert!(state.drafts.contacts.is_none());
}

#[test]
fn demo_contact_review_widget_hides_changed_identity_before_delayed_confirm() {
    use iced_test::Simulator;
    use std::sync::Arc;
    let mut state = demo_state("contact-demo-widget-stale-identity");
    let before = state.messages.len();
    let _ = state.update(Message::Compose(ComposeAction::OpenContactPicker));
    let row = state
        .library
        .contacts
        .iter()
        .find(|c| c.jid.as_str() == CHAT_OWEN)
        .unwrap();
    let name = row.name.clone();
    let mut picker =
        Simulator::with_size(iced::Settings::default(), (1200.0, 800.0), dialog(&state));
    picker.click(name.as_ref()).unwrap();
    for action in picker.into_messages() {
        let _ = state.update(action);
    }
    let mut picker =
        Simulator::with_size(iced::Settings::default(), (1200.0, 800.0), dialog(&state));
    picker.click("Review").unwrap();
    for action in picker.into_messages() {
        let _ = state.update(action);
    }
    let mut review =
        Simulator::with_size(iced::Settings::default(), (1200.0, 800.0), dialog(&state));
    review.click("Confirm demo share").unwrap();
    let callbacks: Vec<_> = review.into_messages().collect();
    assert!(matches!(
        callbacks.as_slice(),
        [Message::Compose(ComposeAction::ConfirmDemoContacts(_))]
    ));

    // A cached contact identity changes before dispatch of the captured click.
    // Even direct rendering of the old picker must no longer show its snapshot.
    state
        .library
        .contacts
        .iter_mut()
        .find(|c| c.jid.as_str() == CHAT_OWEN)
        .unwrap()
        .name = Arc::from("Other fictional identity");
    let mut blocked =
        Simulator::with_size(iced::Settings::default(), (1200.0, 800.0), dialog(&state));
    assert!(blocked.find("Demo contact unavailable").is_ok());
    assert!(blocked.find(name.as_ref()).is_err());
    blocked.click("Confirm demo share").unwrap();
    assert!(
        blocked.into_messages().next().is_none(),
        "disabled old review cannot dispatch"
    );
    for action in callbacks {
        let _ = state.update(action);
    }
    assert_eq!(state.messages.len(), before);
    assert!(state.drafts.contacts.is_none());
}

#[test]
fn actual_demo_contact_cancel_is_ticketed_and_keeps_newer_review_or_poll() {
    use iced_test::Simulator;
    let mut state = demo_state("contact-demo-cancel-real-widget");
    let before = state.messages.len();
    let open_review = |state: &mut AppState| {
        let _ = state.update(Message::Compose(ComposeAction::OpenContactPicker));
        pick_contact_widget(state, CHAT_OWEN);
        let mut picker =
            Simulator::with_size(iced::Settings::default(), (1200.0, 800.0), dialog(state));
        picker.click("Review").unwrap();
        for message in picker.into_messages() {
            let _ = state.update(message);
        }
    };
    open_review(&mut state);
    let mut review =
        Simulator::with_size(iced::Settings::default(), (1200.0, 800.0), dialog(&state));
    review.click("Cancel").unwrap();
    let cancelled: Vec<_> = review.into_messages().collect();
    assert!(matches!(
        cancelled.as_slice(),
        [Message::Compose(ComposeAction::CancelDemoContacts(_))]
    ));
    let stale = cancelled.into_iter().next().unwrap();
    let _ = state.update(stale.clone());
    assert!(state.drafts.contacts.is_none());
    open_review(&mut state);
    let _ = state.update(stale.clone());
    let mut fresh =
        Simulator::with_size(iced::Settings::default(), (1200.0, 800.0), dialog(&state));
    assert!(fresh.find("Review contacts").is_ok());
    assert!(fresh.find("Confirm demo share").is_ok());
    drop(fresh);
    let _ = state.update(Message::Compose(ComposeAction::OpenPoll));
    let _ = state.update(stale);
    assert!(state.drafts.contacts.is_none());
    assert!(state.drafts.poll.is_some());
    assert_eq!(state.messages.len(), before);
}

// Capture real widget actions, but delay the update until the test has
// deliberately replaced the originating Pick visit.
fn contact_picker_callbacks(state: &AppState, name: &str) -> (Message, Message) {
    use crate::state::compose::CONTACT_SEARCH_ID;
    use iced_test::Simulator;

    let mut row = Simulator::with_size(iced::Settings::default(), (1200.0, 800.0), dialog(state));
    row.click(name).expect("actual contact row");
    let mut row_messages = row.into_messages();
    let toggle = row_messages.next().expect("contact toggle");
    assert!(row_messages.next().is_none());

    let mut search =
        Simulator::with_size(iced::Settings::default(), (1200.0, 800.0), dialog(state));
    search
        .click(iced::widget::Id::new(CONTACT_SEARCH_ID))
        .expect("contact search");
    let _ = search.typewrite("x");
    let mut query_messages = search.into_messages();
    let query = query_messages.next().expect("contact query changed");
    assert!(query_messages.next().is_none());
    (toggle, query)
}

#[test]
fn stale_demo_picker_rows_and_query_cannot_modify_new_pick_or_review_back() {
    use crate::state::compose::DemoContactStage;
    let mut state = demo_state("contact-demo-picker-widget-replay");
    let before = state.messages.len();
    state.type_draft("Unsent contact search fixture");
    let _ = state.update(Message::Compose(ComposeAction::OpenContactPicker));
    let name = state
        .library
        .contacts
        .iter()
        .find(|c| c.jid.as_str() == CHAT_OWEN)
        .unwrap()
        .name
        .clone();
    let (old_toggle, old_query) = contact_picker_callbacks(&state, name.as_ref());
    let old_ticket = match state
        .drafts
        .contacts
        .as_ref()
        .and_then(|p| p.demo_stage.clone())
    {
        Some(DemoContactStage::Pick(ticket)) => ticket,
        _ => panic!("current demo Pick required"),
    };
    assert!(
        matches!(&old_toggle, Message::Compose(ComposeAction::ToggleDemoContact {ticket, jid})
        if ticket == &old_ticket && jid.as_str() == CHAT_OWEN)
    );
    assert!(
        matches!(&old_query, Message::Compose(ComposeAction::DemoContactQueryChanged {ticket, query})
        if ticket == &old_ticket && query == "x")
    );

    let _ = state.update(Message::Compose(ComposeAction::CancelDemoContacts(
        old_ticket,
    )));
    let _ = state.update(Message::Compose(ComposeAction::OpenContactPicker));
    let fresh = state.drafts.contacts.clone().unwrap();
    let _ = state.update(old_toggle.clone());
    let _ = state.update(old_query.clone());
    let _ = state.update(Message::Compose(ComposeAction::ToggleContact(
        ChatId::from(CHAT_OWEN),
    )));
    let _ = state.update(Message::Compose(ComposeAction::ContactQueryChanged(
        "legacy".into(),
    )));
    assert_eq!(state.drafts.contacts.as_ref(), Some(&fresh));

    let (new_toggle, new_query) = contact_picker_callbacks(&state, name.as_ref());
    let _ = state.update(new_toggle.clone());
    let _ = state.update(new_query.clone());
    let picker = state.drafts.contacts.as_ref().unwrap();
    assert_eq!(picker.selected, vec![ChatId::from(CHAT_OWEN)]);
    assert_eq!(picker.query, "x");
    let Some(DemoContactStage::Pick(ticket)) = picker.demo_stage.clone() else {
        panic!("Pick")
    };
    let _ = state.update(Message::Compose(ComposeAction::ReviewDemoContacts(ticket)));
    let review = state.drafts.contacts.clone().unwrap();
    let _ = state.update(new_toggle.clone());
    let _ = state.update(new_query.clone());
    assert_eq!(state.drafts.contacts.as_ref(), Some(&review));
    let Some(DemoContactStage::Review { ticket, .. }) = review.demo_stage else {
        panic!("Review")
    };
    let _ = state.update(Message::Compose(ComposeAction::BackFromDemoContactReview(
        ticket,
    )));
    let replacement = state.drafts.contacts.clone().unwrap();
    let _ = state.update(new_toggle);
    let _ = state.update(new_query);
    assert_eq!(state.drafts.contacts.as_ref(), Some(&replacement));

    assert_eq!(state.messages.len(), before);
    assert_eq!(state.composer.text(), "Unsent contact search fixture");
    assert!(state.backend.is_none());
}

#[test]
fn demo_picker_callbacks_cannot_modify_coherent_mock_live_picker() {
    use crate::model::DemoMode;
    let mut state = demo_state("contact-demo-to-fake-live-replay");
    let _ = state.update(Message::Compose(ComposeAction::OpenContactPicker));
    let name = state
        .library
        .contacts
        .iter()
        .find(|c| c.jid.as_str() == CHAT_OWEN)
        .unwrap()
        .name
        .clone();
    let (old_toggle, old_query) = contact_picker_callbacks(&state, name.as_ref());

    // A disconnected test state with only an inert command receiver; no
    // actual account, connection, contact send or backend worker involved.
    let (mut live_state, commands) = crate::state::chat_search::fixture_with_backend();
    live_state.config.demo_mode = DemoMode::Live;
    live_state.library.contacts = state.library.contacts.clone();
    let before = live_state.messages.len();
    let _ = live_state.update(Message::Compose(ComposeAction::OpenContactPicker));
    while commands.try_recv().is_ok() {}
    let live = live_state.drafts.contacts.clone().unwrap();
    assert!(live.demo_stage.is_none());
    let _ = live_state.update(old_toggle);
    let _ = live_state.update(old_query);
    assert_eq!(live_state.drafts.contacts.as_ref(), Some(&live));
    assert!(commands.try_recv().is_err());

    let (toggle, query) = contact_picker_callbacks(&live_state, name.as_ref());
    assert!(
        matches!(&toggle, Message::Compose(ComposeAction::ToggleContact(jid)) if jid.as_str() == CHAT_OWEN)
    );
    assert!(matches!(&query, Message::Compose(ComposeAction::ContactQueryChanged(q)) if q == "x"));
    let _ = live_state.update(toggle);
    let _ = live_state.update(query);
    assert_eq!(
        live_state.drafts.contacts.as_ref().unwrap().selected,
        vec![ChatId::from(CHAT_OWEN)]
    );
    assert_eq!(live_state.drafts.contacts.as_ref().unwrap().query, "x");
    assert_eq!(live_state.messages.len(), before);
    assert!(
        commands.try_recv().is_err(),
        "picker edits do not dispatch sends"
    );
}
