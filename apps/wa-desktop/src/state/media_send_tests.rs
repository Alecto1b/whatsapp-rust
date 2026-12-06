use super::can_retry_media;
use crate::backend::BackendHandle;
use crate::backend::test_support::temp_dir;
use crate::model::{
    AppConfig, BackendCommand, BackendEvent, ChatId, DemoMode, MediaKind, MessageContent,
    ReceiptStatus, SendAs, ThemeMode, UiMessage,
};
use crate::state::attach_preview::{PreviewAction, read_items};
use crate::state::compose::ComposeAction;
use crate::state::demo_seed::CHAT_MAYA;
use crate::state::{AppState, Message};
use std::path::PathBuf;
use std::sync::Arc;

struct Live {
    state: AppState,
    commands: async_channel::Receiver<BackendCommand>,
    dir: PathBuf,
}

fn live_chat(label: &str) -> Live {
    let dir = temp_dir(label);
    let (mut state, _) = AppState::boot(AppConfig {
        data_dir: dir.join("data"),
        cache_dir: dir.join("cache"),
        demo_mode: DemoMode::DemoChats,
        initial_theme: ThemeMode::Dark,
        phone_pair: None,
    });
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
    let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
    state.backend = Some(backend);
    state.demo_store = None;
    Live {
        state,
        commands,
        dir,
    }
}

impl Live {
    fn pick(&mut self, name: &str) -> (PathBuf, Arc<str>) {
        let path = self.dir.join(name);
        std::fs::write(&path, b"photo").expect("file");
        let items = read_items(vec![path.clone()], SendAs::Detect);
        let _ = self
            .state
            .update(Message::AttachPreview(PreviewAction::Loaded {
                chat_id: ChatId::from(CHAT_MAYA),
                send_as: SendAs::Detect,
                items,
            }));
        let _ = self
            .state
            .update(Message::AttachPreview(PreviewAction::Send));
        let temp_id = self.next_send().expect("send command");
        (path, temp_id)
    }

    fn next_send(&self) -> Option<Arc<str>> {
        std::iter::from_fn(|| self.commands.try_recv().ok()).find_map(|cmd| match cmd {
            BackendCommand::SendMediaFile { temp_id, .. } => Some(temp_id),
            _ => None,
        })
    }

    fn message(&self, id: &str) -> &UiMessage {
        self.state
            .messages
            .iter()
            .find(|m| m.id.as_ref() == id)
            .expect("message in the open chat")
    }

    fn event(&mut self, event: BackendEvent) {
        let _ = self.state.update(Message::BackendEvent(Box::new(event)));
    }

    fn fail(&mut self, temp_id: &Arc<str>) {
        self.event(BackendEvent::MessageSendFailed {
            chat_id: ChatId::from(CHAT_MAYA),
            temp_id: Arc::clone(temp_id),
            error: "upload failed: network".to_string(),
        });
    }

    fn confirm(&mut self, temp_id: &Arc<str>, server_id: &str) {
        self.event(BackendEvent::MessageSentConfirmed {
            chat_id: ChatId::from(CHAT_MAYA),
            temp_id: Arc::clone(temp_id),
            server_id: Arc::from(server_id),
            receipt: ReceiptStatus::Sent,
        });
    }
}

#[test]
fn picking_a_photo_shows_a_pending_bubble_at_once() {
    let mut live = live_chat("media_pending");

    let (path, temp_id) = live.pick("beach.jpg");

    let bubble = live.message(&temp_id);
    assert!(bubble.from_me);
    assert_eq!(bubble.receipt, ReceiptStatus::Pending);
    assert!(matches!(
        &bubble.content,
        MessageContent::Media { attachment, .. }
            if attachment.kind == MediaKind::Image
                && attachment.local_path.as_deref() == Some(path.as_path())
    ));
}

#[test]
fn a_failed_upload_keeps_the_bubble_and_retry_resends_it() {
    let mut live = live_chat("media_retry");
    let (path, temp_id) = live.pick("beach.jpg");

    live.fail(&temp_id);
    assert_eq!(live.message(&temp_id).receipt, ReceiptStatus::Failed);
    assert!(can_retry_media(live.message(&temp_id)));

    let _ = live
        .state
        .update(Message::Compose(ComposeAction::RetryMediaSend(Arc::clone(
            &temp_id,
        ))));

    assert_eq!(live.message(&temp_id).receipt, ReceiptStatus::Pending);
    let resent = std::iter::from_fn(|| live.commands.try_recv().ok()).find_map(|cmd| match cmd {
        BackendCommand::SendMediaFile { temp_id, path, .. } => Some((temp_id, path)),
        _ => None,
    });
    assert_eq!(resent, Some((temp_id, path)));
}

#[test]
fn uploads_confirmed_out_of_order_each_keep_their_own_bubble() {
    let mut live = live_chat("media_order");
    let (_, first) = live.pick("first.jpg");
    let (_, second) = live.pick("second.jpg");

    live.confirm(&second, "srv-second");
    live.confirm(&first, "srv-first");

    let path_of = |id: &str| match &live.message(id).content {
        MessageContent::Media { attachment, .. } => attachment.local_path.clone(),
        _ => None,
    };
    assert_eq!(path_of("srv-first"), Some(live.dir.join("first.jpg")));
    assert_eq!(path_of("srv-second"), Some(live.dir.join("second.jpg")));
    assert_eq!(live.message("srv-first").receipt, ReceiptStatus::Sent);
}

#[test]
fn a_sent_photo_offers_no_retry() {
    let mut live = live_chat("media_no_retry");
    let (_, temp_id) = live.pick("beach.jpg");

    assert!(!can_retry_media(live.message(&temp_id)));
    live.confirm(&temp_id, "srv-beach");
    assert!(!can_retry_media(live.message("srv-beach")));
}
