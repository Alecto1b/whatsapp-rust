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
