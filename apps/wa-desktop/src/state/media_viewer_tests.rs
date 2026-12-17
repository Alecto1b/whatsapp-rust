use super::{ViewerAction, ViewerSource};
use crate::backend::client_bridge::local_attachment;
use crate::backend::test_support::temp_dir;
use crate::model::{BackendEvent, ChatId, MessageContent, SendAs, ThemeMode, UiMessage};
use crate::state::shortcuts::Shortcut;
use crate::state::{AppState, Message};
use crate::views::test_support::demo_state_with;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn photo(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    image::RgbImage::new(8, 6).save(&path).expect("write photo");
    path
}

fn photo_message(template: &UiMessage, id: &str, path: &Path) -> UiMessage {
    UiMessage {
        id: Arc::from(id),
        content: MessageContent::Media {
            attachment: Box::new(local_attachment(path, SendAs::Detect, None)),
            caption: None,
        },
        ..template.clone()
    }
}

/// Maya's chat with three photos on disk between her text messages.
fn chat_with_photos(label: &str) -> AppState {
    let dir = temp_dir(label);
    let mut state = demo_state_with(label, ThemeMode::Dark, true);
    let template = state.messages[0].clone();
    let photos = ["one", "two", "three"].map(|id| {
        let path = photo(&dir, &format!("{id}.png"));
        photo_message(&template, id, &path)
    });
    state.messages.extend(photos);
    state
}

fn act(state: &mut AppState, action: ViewerAction) {
    let _ = state.update(Message::MediaViewer(action));
}

fn shown(state: &AppState) -> Option<&str> {
    let viewer = state.media_viewer.as_ref()?;
    viewer.current()?.message.as_ref().map(|m| m.id.as_ref())
}

fn open(state: &mut AppState, id: &str) {
    act(
        state,
        ViewerAction::Open {
            message_id: Arc::from(id),
            source: ViewerSource::Chat,
        },
    );
}

#[test]
fn the_viewer_steps_through_the_chats_photos_and_stops_at_the_ends() {
    let mut state = chat_with_photos("viewer-steps");
    open(&mut state, "two");
    assert_eq!(shown(&state), Some("two"));

    let _ = state.update(Message::Shortcut(Shortcut::MediaNext));
    assert_eq!(shown(&state), Some("three"));
    let _ = state.update(Message::Shortcut(Shortcut::MediaNext));
    assert_eq!(shown(&state), Some("three"));

    act(&mut state, ViewerAction::Step(-1));
    act(&mut state, ViewerAction::Step(-1));
    let _ = state.update(Message::Shortcut(Shortcut::MediaPrevious));
    assert_eq!(shown(&state), Some("one"));
    assert_eq!(state.media_viewer.as_ref().map(|v| v.items.len()), Some(3));
}

fn gone(state: &mut AppState, message_id: &str) {
    let chat_id = state.messages[0].chat_id.clone();
    let message_id = Arc::from(message_id);
    let _ = state.update(Message::BackendEvent(Box::new(
        BackendEvent::MessageRemoved {
            chat_id,
            message_id,
        },
    )));
}

#[test]
fn a_photo_the_store_dropped_leaves_the_viewer() {
    let mut state = chat_with_photos("viewer-removed");
    open(&mut state, "two");

    gone(&mut state, "one");
    assert_eq!(shown(&state), Some("two"));
    assert_eq!(state.media_viewer.as_ref().map(|v| v.items.len()), Some(2));
    assert_eq!(state.media_viewer.as_ref().map(|v| v.index), Some(0));

    gone(&mut state, "two");
    assert!(state.media_viewer.is_none());
}

#[test]
fn clearing_the_chat_closes_the_viewer_on_one_of_its_photos() {
    let mut state = chat_with_photos("viewer-cleared");
    open(&mut state, "two");

    let _ = state.update(Message::ClearChat(state.messages[0].chat_id.clone()));

    assert!(state.media_viewer.is_none());
}

#[test]
fn escape_undoes_a_zoom_before_it_closes_the_viewer() {
    let mut state = chat_with_photos("viewer-escape");
    open(&mut state, "one");
    act(&mut state, ViewerAction::ToggleZoom);

    let _ = state.update(Message::Shortcut(Shortcut::Escape));
    assert_eq!(shown(&state), Some("one"));
    assert!(state.media_viewer.as_ref().is_some_and(|v| !v.zoomed));

    let _ = state.update(Message::Shortcut(Shortcut::Escape));
    assert!(state.media_viewer.is_none());
}

#[test]
fn moving_to_another_photo_shows_it_unzoomed() {
    let mut state = chat_with_photos("viewer-zoom-reset");
    open(&mut state, "one");
    act(&mut state, ViewerAction::ToggleZoom);
    act(&mut state, ViewerAction::Show(2));
    assert_eq!(shown(&state), Some("three"));
    assert!(state.media_viewer.as_ref().is_some_and(|v| !v.zoomed));
}

#[test]
fn replying_from_the_viewer_closes_it_and_quotes_the_photo() {
    let mut state = chat_with_photos("viewer-reply");
    open(&mut state, "two");
    let quoted = crate::model::QuotedMessage {
        message_id: Arc::from("two"),
        sender_name: Arc::from("Maya"),
        sender_color_idx: 0,
        preview: "Photo".to_string(),
        media_badge: None,
        sender_jid: None,
        origin_chat: None,
    };
    act(
        &mut state,
        ViewerAction::Then(Box::new(Message::StartReply(quoted))),
    );
    assert!(state.media_viewer.is_none());
    assert!(matches!(
        &state.composer_mode,
        crate::model::ComposerMode::ReplyingTo(q) if q.message_id.as_ref() == "two"
    ));
}

#[test]
fn a_photo_whose_file_is_gone_is_left_out_of_the_viewer() {
    let mut state = chat_with_photos("viewer-missing");
    let gone = state
        .messages
        .iter()
        .find(|m| m.id.as_ref() == "two")
        .and_then(|m| match &m.content {
            MessageContent::Media { attachment, .. } => attachment.local_path.clone(),
            _ => None,
        })
        .expect("photo two");
    std::fs::remove_file(gone).expect("remove photo");

    open(&mut state, "one");
    let _ = state.update(Message::Shortcut(Shortcut::MediaNext));
    assert_eq!(shown(&state), Some("three"));
}

#[test]
fn switching_chats_closes_the_viewer() {
    let mut state = chat_with_photos("viewer-switch");
    open(&mut state, "one");
    let _ = state.update(Message::SelectChat(ChatId::from(
        crate::state::demo_seed::CHAT_OWEN,
    )));
    assert!(state.media_viewer.is_none());
}

#[test]
fn manual_download_can_retry_when_command_receiver_is_closed() {
    use crate::backend::BackendHandle;
    use crate::model::{BackendCommand, MediaDownloadState};

    let mut state = chat_with_photos("viewer-download-closed");
    let dir = temp_dir("viewer-download-closed-files");
    let mut cold = photo_message(&state.messages[0], "cold-queue", &dir.join("cold.png"));
    let MessageContent::Media { attachment, .. } = &mut cold.content else {
        panic!("a photo message");
    };
    attachment.local_path = None;
    attachment.thumb_path = None;
    attachment.download_state = MediaDownloadState::RemoteAvailable;
    let id = Arc::clone(&cold.id);
    state.messages.push(cold);
    act(
        &mut state,
        ViewerAction::Open {
            message_id: Arc::clone(&id),
            source: ViewerSource::Chat,
        },
    );
    let (backend, rx) = BackendHandle::with_command_receiver(&dir).expect("backend");
    state.demo_store = None;
    state.backend = Some(backend);
    assert!(rx.close());

    let status = |state: &AppState| {
        let Some(MessageContent::Media { attachment, .. }) = state
            .messages
            .iter()
            .find(|message| message.id == id)
            .map(|message| &message.content)
        else {
            panic!("message missing");
        };
        attachment.download_state.clone()
    };

    let _ = state.update(Message::DownloadMedia(Arc::clone(&id)));
    assert_ne!(status(&state), MediaDownloadState::Downloading);

    let (replacement, rx) = BackendHandle::with_command_receiver(&dir).expect("retry backend");
    state.backend = Some(replacement);
    let _ = state.update(Message::DownloadMedia(Arc::clone(&id)));
    assert_eq!(status(&state), MediaDownloadState::Downloading);
    assert!(
        matches!(rx.try_recv(), Ok(BackendCommand::DownloadMedia { message_id, .. }) if message_id == id)
    );
}
