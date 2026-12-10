use super::AppState;
use crate::model::{ChatId, QuotedMessage, StatusItem};
use std::sync::Arc;

const STATUS_CHAT: &str = "status@broadcast";

impl AppState {
    pub fn can_reply_to_status(&self, status: &StatusItem) -> bool {
        status.author_jid != self.self_sender().0
    }

    /// The reply goes to the author's chat quoting the status, the way the
    /// phone files it, and the viewer stays on the status.
    pub(super) fn send_status_reply(&mut self) {
        let text = self.status_reply.trim().to_string();
        let Some(status) = self.active_status().cloned() else {
            return;
        };
        if text.is_empty() || !self.can_reply_to_status(&status) {
            return;
        }
        self.status_reply.clear();
        let chat_id = self.chat_of_person(ChatId::new(Arc::clone(&status.author_jid)));
        let quoted = QuotedMessage {
            message_id: Arc::clone(&status.id),
            sender_name: Arc::clone(&status.author_name),
            sender_color_idx: status.avatar_color_idx,
            preview: status.text_preview.clone(),
            media_badge: None,
            sender_jid: Some(Arc::clone(&status.author_jid)),
            origin_chat: Some(ChatId::from(STATUS_CHAT)),
        };
        self.send_text_message(chat_id, text, Some(quoted));
    }
}

#[cfg(test)]
mod tests {
    use crate::backend::BackendHandle;
    use crate::backend::test_support::temp_dir;
    use crate::model::{BackendCommand, ChatId, ThemeMode};
    use crate::state::Message;
    use crate::views::test_support::demo_state_with;
    use std::sync::Arc;

    #[test]
    fn a_reply_to_a_status_goes_to_its_author_quoting_it_and_holds_the_status() {
        let mut state = demo_state_with("status-reply", ThemeMode::Dark, false);
        let status = state.statuses.first().cloned().expect("demo status");
        let dir = temp_dir("status-reply-backend");
        let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
        state.backend = Some(backend);
        state.demo_store = None;

        let _ = state.update(Message::SelectStatus(Arc::clone(&status.id)));
        let _ = state.update(Message::StatusReplyChanged("Nice one".to_string()));
        let _ = state.update(Message::StatusTick);
        assert_eq!(state.status_elapsed_ms, 0);
        let _ = state.update(Message::SendStatusReply);

        let sent = std::iter::from_fn(|| commands.try_recv().ok())
            .find_map(|command| match command {
                BackendCommand::SendText {
                    chat_id,
                    text,
                    reply_to,
                    ..
                } => Some((chat_id, text, reply_to)),
                _ => None,
            })
            .expect("reply sent");
        let (chat_id, text, reply_to) = sent;
        let quoted = reply_to.expect("quotes the status");
        assert_eq!(chat_id, ChatId::new(Arc::clone(&status.author_jid)));
        assert_eq!(text, "Nice one");
        assert_eq!(quoted.message_id, status.id);
        assert_eq!(quoted.sender_jid, Some(Arc::clone(&status.author_jid)));
        assert_eq!(quoted.origin_chat, Some(ChatId::from("status@broadcast")));
        assert!(state.status_reply.is_empty());
        assert_eq!(state.active_status_id, Some(status.id));
    }
}
