use super::{InfoState, LOAD_FAILED, group_sections};
use crate::backend::BackendHandle;
use crate::backend::api::{FeatureCommand, FeatureEvent, MessageInfo};
use crate::backend::test_support::temp_dir;
use crate::model::{
    BackendCommand, BackendEvent, ChatId, ReceiptStatus, RecipientReceipt, RightDrawerMode,
    ThemeMode,
};
use crate::state::demo_seed::CHAT_OWEN;
use crate::state::{AppState, Message};
use crate::views::test_support::demo_state_with;
use async_channel::Receiver;
use std::sync::Arc;

struct Live {
    state: AppState,
    commands: Receiver<BackendCommand>,
    message_id: Arc<str>,
}

fn live(label: &str) -> Live {
    let mut state = demo_state_with(label, ThemeMode::Dark, false);
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_OWEN)));
    let message_id = state
        .messages
        .iter()
        .rev()
        .find(|message| super::can_open_info(message))
        .map(|message| Arc::clone(&message.id))
        .expect("a sent message in the demo chat");
    let (backend, commands) =
        BackendHandle::with_command_receiver(&temp_dir(label)).expect("backend");
    state.backend = Some(backend);
    state.demo_store = None;
    Live {
        state,
        commands,
        message_id,
    }
}

fn info_requests(commands: &Receiver<BackendCommand>) -> usize {
    std::iter::from_fn(|| commands.try_recv().ok())
        .filter(|command| {
            matches!(command, BackendCommand::Feature(feature)
                if matches!(**feature, FeatureCommand::LoadMessageInfo { .. }))
        })
        .count()
}

fn feature(event: FeatureEvent) -> Message {
    Message::BackendEvent(Box::new(BackendEvent::Feature(Box::new(event))))
}

fn read_by(recipient: &str, at: i64) -> RecipientReceipt {
    RecipientReceipt {
        recipient: ChatId::from(recipient),
        delivered_at: Some(at - 10),
        read_at: Some(at),
        played_at: None,
    }
}

#[test]
fn opening_message_info_asks_for_it_and_shows_what_arrives() {
    let Live {
        mut state,
        commands,
        message_id,
    } = live("message-info-open");
    let _ = state.update(Message::OpenMessageInfo(Arc::clone(&message_id)));
    assert_eq!(state.right_drawer, RightDrawerMode::MessageInfo);
    assert_eq!(info_requests(&commands), 1);
    assert!(matches!(
        state.open_message_info(),
        Some((open, Some(_))) if open.info == InfoState::Loading
    ));

    let info = MessageInfo {
        receipts: vec![read_by(CHAT_OWEN, 1_000)],
        members: None,
    };
    let _ = state.update(feature(FeatureEvent::MessageInfoLoaded {
        chat_id: ChatId::from(CHAT_OWEN),
        message_id: Arc::clone(&message_id),
        info: Ok(info.clone()),
    }));
    assert!(matches!(
        state.open_message_info(),
        Some((open, _)) if open.info == InfoState::Ready(info.clone())
    ));

    let _ = state.update(feature(FeatureEvent::ReceiptRecorded {
        chat_id: ChatId::from(CHAT_OWEN),
        message_id: Arc::from("some-other-message"),
    }));
    assert_eq!(info_requests(&commands), 0);
    let _ = state.update(feature(FeatureEvent::ReceiptRecorded {
        chat_id: ChatId::from(CHAT_OWEN),
        message_id,
    }));
    assert_eq!(info_requests(&commands), 1);
}

#[test]
fn info_that_cannot_be_loaded_says_so_once() {
    let Live {
        mut state,
        message_id,
        ..
    } = live("message-info-failed");
    let _ = state.update(Message::OpenMessageInfo(Arc::clone(&message_id)));
    let _ = state.update(feature(FeatureEvent::MessageInfoLoaded {
        chat_id: ChatId::from(CHAT_OWEN),
        message_id,
        info: Err("store closed".to_string()),
    }));
    assert_eq!(state.toast_error.as_deref(), Some(LOAD_FAILED));
    assert!(matches!(
        state.open_message_info(),
        Some((open, _)) if open.info == InfoState::Failed
    ));
}

#[test]
fn switching_chats_hides_the_info_of_the_previous_one() {
    let Live {
        mut state,
        message_id,
        ..
    } = live("message-info-switch");
    let _ = state.update(Message::OpenMessageInfo(message_id));
    let _ = state.update(Message::SelectChat(ChatId::from(
        crate::state::demo_seed::CHAT_MAYA,
    )));
    assert!(state.open_message_info().is_none());
}

#[test]
fn a_late_info_failure_is_not_shown_after_leaving_the_drawer() {
    use crate::model::Popup;
    use crate::state::demo_seed::CHAT_MAYA;
    use crate::views::test_support::{click_label, shows_label};

    for leave in [
        Message::SelectChat(ChatId::from(CHAT_MAYA)),
        Message::ToggleRightDrawer(RightDrawerMode::Closed),
    ] {
        let Live {
            mut state,
            commands,
            message_id,
        } = live("message-info-late-failure");
        let _ = state.update(Message::TogglePopup(Popup::MessageMenu(Arc::clone(
            &message_id,
        ))));
        click_label(&mut state, "Message info");
        assert_eq!(info_requests(&commands), 1);
        assert!(shows_label(&state, "Message info"));

        let _ = state.update(leave);
        assert!(state.open_message_info().is_none());
        let _ = state.update(feature(FeatureEvent::MessageInfoLoaded {
            chat_id: ChatId::from(CHAT_OWEN),
            message_id,
            info: Err("store closed".to_string()),
        }));
        assert!(!shows_label(&state, LOAD_FAILED));
        assert!(state.toast_error.is_none());
    }
}

#[test]
fn group_members_sit_in_the_furthest_step_with_the_rest_counted() {
    let info = MessageInfo {
        receipts: vec![
            read_by("15550100201@s.whatsapp.net", 2_000),
            RecipientReceipt {
                recipient: ChatId::from("15550100202@s.whatsapp.net"),
                delivered_at: Some(1_500),
                read_at: None,
                played_at: None,
            },
        ],
        members: Some(4),
    };
    let sections = group_sections(&info, false);
    let summary: Vec<(ReceiptStatus, Vec<&str>, u32)> = sections
        .iter()
        .map(|section| {
            (
                section.step,
                section
                    .people
                    .iter()
                    .map(|(person, _)| person.as_str())
                    .collect(),
                section.remaining,
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            (ReceiptStatus::Read, vec!["15550100201@s.whatsapp.net"], 3),
            (
                ReceiptStatus::Delivered,
                vec!["15550100202@s.whatsapp.net"],
                2
            ),
        ]
    );
}
