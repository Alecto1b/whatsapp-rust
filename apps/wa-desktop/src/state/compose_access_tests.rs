use super::ComposeBlock;
use crate::backend::api::{FeatureCommand, GroupControls, GroupEvent, VoiceClip};
use crate::backend::test_support::temp_dir;
use crate::model::{BackendCommand, ChatId, SendAs, ThemeMode};
use crate::state::attach_preview::{PreviewAction, read_items};
use crate::state::chats::LibraryDialog;
use crate::state::demo_seed::{CHAT_CLARA, CHAT_CYCLING, CHAT_OWEN, CHAT_RUST_CORE, DEMO_SELF_JID};
use crate::state::groups::tests::{group_event, live, press, shows};
use crate::state::recording::{CameraState, CaptureAction, VoiceState};
use crate::state::{AppState, Message};
use crate::views::test_support::demo_state_with;
use std::sync::Arc;

fn open(label: &str, chat: &str) -> AppState {
    let mut state = demo_state_with(label, ThemeMode::Dark, false);
    let _ = state.update(Message::SelectChat(ChatId::from(chat)));
    state
}

fn admins_only(state: &mut AppState, chat: &str, i_am_admin: bool) {
    group_event(
        state,
        GroupEvent::Controls {
            chat_id: ChatId::from(chat),
            controls: GroupControls {
                i_am_admin,
                me: Some(Arc::from(DEMO_SELF_JID)),
                announce: true,
                ..GroupControls::default()
            },
        },
    );
}

#[test]
fn a_member_who_is_not_an_admin_gets_the_notice_instead_of_the_composer() {
    let mut state = open("admins-only-member", CHAT_CYCLING);
    let _ = live(&mut state, "admins-only-member-live");
    assert!(state.compose_block().is_none());
    assert!(!shows(&state, " can send messages"));

    admins_only(&mut state, CHAT_CYCLING, false);

    assert_eq!(state.compose_block(), Some(ComposeBlock::AdminsOnly));
    assert!(shows(&state, " can send messages"));
}

#[test]
fn an_admin_keeps_the_composer_in_a_group_only_admins_may_write_in() {
    let mut state = open("admins-only-admin", CHAT_RUST_CORE);
    let _ = live(&mut state, "admins-only-admin-live");

    admins_only(&mut state, CHAT_RUST_CORE, true);

    assert!(state.compose_block().is_none());
    assert!(!shows(&state, " can send messages"));
}

#[test]
fn several_admins_are_offered_in_a_picker_and_the_one_picked_opens() {
    let mut state = open("admins-only-picker", CHAT_CYCLING);
    admins_only(&mut state, CHAT_CYCLING, false);

    press(&mut state, "admins");
    assert_eq!(state.library.dialog, Some(LibraryDialog::MessageAdmin));
    let offered: Vec<_> = state
        .group_admins()
        .into_iter()
        .map(|(admin, _)| admin)
        .collect();
    assert_eq!(offered, [ChatId::from(CHAT_OWEN), ChatId::from(CHAT_CLARA)]);

    let _ = state.update(Message::MessageAdminPicked(
        ChatId::from(CHAT_CLARA),
        Arc::from("Clara Reyes"),
    ));
    assert!(state.library.dialog.is_none());
    assert_eq!(state.active_chat_id, Some(ChatId::from(CHAT_CLARA)));
}

#[test]
fn a_lone_admin_opens_straight_away() {
    let mut state = open("admins-only-lone", CHAT_CYCLING);
    admins_only(&mut state, CHAT_CYCLING, false);
    if let Some(details) = &mut state.active_details {
        details
            .participants
            .retain(|member| member.jid.as_ref() != CHAT_CLARA);
    }

    let _ = state.update(Message::MessageAdmin);

    assert!(state.library.dialog.is_none());
    assert_eq!(state.active_chat_id, Some(ChatId::from(CHAT_OWEN)));
}

fn files_loaded(state: &mut AppState, chat: &str, label: &str) {
    let file = temp_dir(label).join("notes.txt");
    std::fs::write(&file, b"notes").expect("file");
    let _ = state.update(Message::AttachPreview(PreviewAction::Loaded {
        chat_id: ChatId::from(chat),
        send_as: SendAs::Document,
        items: read_items(vec![file], SendAs::Document),
    }));
}

fn members_may_write(state: &mut AppState, chat: &str) {
    group_event(
        state,
        GroupEvent::Controls {
            chat_id: ChatId::from(chat),
            controls: GroupControls {
                me: Some(Arc::from(DEMO_SELF_JID)),
                ..GroupControls::default()
            },
        },
    );
}

fn sends(commands: &async_channel::Receiver<BackendCommand>) -> usize {
    std::iter::from_fn(|| commands.try_recv().ok())
        .map(|command| match command {
            BackendCommand::SendMediaFile { .. } => 1,
            BackendCommand::SendMediaFiles { files, .. } => files.len(),
            _ => 0,
        })
        .sum()
}

#[test]
fn files_waiting_to_send_stay_unsent_once_the_group_turns_admins_only() {
    let mut state = open("admins-only-preview", CHAT_CYCLING);
    let commands = live(&mut state, "admins-only-preview-live");
    members_may_write(&mut state, CHAT_CYCLING);
    files_loaded(&mut state, CHAT_CYCLING, "admins-only-preview-file");
    assert!(state.active_attach_preview().is_some());

    admins_only(&mut state, CHAT_CYCLING, false);
    let _ = state.update(Message::AttachPreview(PreviewAction::Send));

    assert!(state.active_attach_preview().is_none());
    assert!(shows(&state, " can send messages"));
    assert_eq!(sends(&commands), 0);

    members_may_write(&mut state, CHAT_CYCLING);
    assert!(state.active_attach_preview().is_some());
    let _ = state.update(Message::AttachPreview(PreviewAction::Send));
    assert_eq!(sends(&commands), 1);
}

#[test]
fn files_that_finish_loading_after_the_group_turned_admins_only_are_dropped() {
    let mut state = open("admins-only-late-files", CHAT_CYCLING);
    let _ = live(&mut state, "admins-only-late-files-live");
    admins_only(&mut state, CHAT_CYCLING, false);

    files_loaded(&mut state, CHAT_CYCLING, "admins-only-late-files-file");
    members_may_write(&mut state, CHAT_CYCLING);

    assert!(state.active_attach_preview().is_none());
}

#[test]
fn a_pending_camera_photo_stays_unsent_until_group_writing_is_allowed_again() {
    let mut state = open("admins-only-camera", CHAT_CYCLING);
    let commands = live(&mut state, "admins-only-camera-live");
    members_may_write(&mut state, CHAT_CYCLING);
    let chat_id = ChatId::from(CHAT_CYCLING);
    let path = temp_dir("admins-only-camera-file").join("photo.png");
    image::RgbImage::new(4, 4).save(&path).expect("photo");
    let pending = CameraState::Pending {
        chat_id,
        path: path.clone(),
        caption: "caption".into(),
    };
    state.camera = pending.clone();
    assert!(shows(&state, "Take photo"));

    admins_only(&mut state, CHAT_CYCLING, false);
    let _ = state.update(Message::Capture(CaptureAction::SendPhoto));
    assert_eq!(sends(&commands), 0);
    assert_eq!(state.camera, pending);
    assert!(path.exists());
    assert!(!shows(&state, "Take photo"));

    members_may_write(&mut state, CHAT_CYCLING);
    assert!(shows(&state, "Take photo"));
    let _ = state.update(Message::Capture(CaptureAction::SendPhoto));
    assert_eq!(sends(&commands), 1);
}

#[test]
fn a_voice_note_finishing_after_the_group_was_restricted_is_not_sent() {
    let mut state = open("admins-only-late-voice", CHAT_CYCLING);
    let commands = live(&mut state, "admins-only-late-voice-live");
    members_may_write(&mut state, CHAT_CYCLING);
    let chat_id = ChatId::from(CHAT_CYCLING);
    state.voice = VoiceState::Encoding {
        chat_id: chat_id.clone(),
    };
    let path = temp_dir("admins-only-late-voice-file").join("voice.ogg");
    std::fs::write(&path, b"test clip").expect("clip");

    admins_only(&mut state, CHAT_CYCLING, false);
    let _ = state.update(Message::Capture(CaptureAction::VoiceEncoded(
        chat_id,
        Ok(VoiceClip {
            path: path.clone(),
            duration_secs: 1,
            waveform: vec![1],
        }),
    )));
    assert!(!std::iter::from_fn(|| commands.try_recv().ok()).any(|command| {
        matches!(command, BackendCommand::Feature(cmd) if matches!(*cmd, FeatureCommand::SendVoiceNote { .. }))
    }));
    assert!(matches!(state.voice, VoiceState::Idle));
    assert!(!path.exists());
    assert!(
        state
            .toast_error
            .as_deref()
            .is_some_and(|text| text.contains("not sent"))
    );
}

#[test]
fn a_group_the_account_left_says_so_and_takes_no_files() {
    let mut state = open("left-group", CHAT_CYCLING);
    let _ = live(&mut state, "left-group-live");

    group_event(
        &mut state,
        GroupEvent::Controls {
            chat_id: ChatId::from(CHAT_CYCLING),
            controls: GroupControls::default(),
        },
    );

    assert_eq!(state.compose_block(), Some(ComposeBlock::NotAMember));
    assert!(shows(
        &state,
        "You can't send messages to this group because you're no longer a member."
    ));
    let _ = state.update(Message::FileDropped(std::path::PathBuf::from(
        "/tmp/photo.jpg",
    )));
    assert!(state.active_attach_preview().is_none());
}
