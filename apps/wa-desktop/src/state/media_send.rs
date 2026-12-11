use super::AppState;
use crate::backend::client_bridge::local_attachment;
use crate::model::{
    BackendCommand, ChatId, MediaAttachment, MediaKind, MediaQuality, MessageContent, QueuedMedia,
    ReceiptStatus, SendAs, UiMessage, avatar_color_index_for,
};
use std::path::PathBuf;
use std::sync::Arc;

/// How a picked file is sent, as chosen in the send preview.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct SendChoice {
    pub quality: MediaQuality,
    pub view_once: bool,
}

impl AppState {
    pub(super) fn handle_send_attachment(
        &mut self,
        chat_id: ChatId,
        path: PathBuf,
        caption: Option<String>,
        send_as: SendAs,
        choice: SendChoice,
    ) {
        self.send_media_files(chat_id, send_as, vec![(path, caption, choice)]);
    }

    /// Several files picked together go to the backend in one command, which
    /// decides whether they make an album.
    pub(super) fn send_media_files(
        &mut self,
        chat_id: ChatId,
        send_as: SendAs,
        files: Vec<(PathBuf, Option<String>, SendChoice)>,
    ) {
        let queued: Vec<QueuedMedia> = files
            .into_iter()
            .filter_map(|(path, caption, choice)| {
                self.queue_media(&chat_id, path, caption, send_as, choice)
            })
            .collect();
        let command = match <[QueuedMedia; 1]>::try_from(queued) {
            Ok([file]) => BackendCommand::SendMediaFile {
                chat_id,
                path: file.path,
                caption: file.caption,
                send_as,
                quality: file.quality,
                view_once: file.view_once,
                temp_id: file.temp_id,
            },
            Err(queued) if queued.is_empty() => return,
            Err(files) => BackendCommand::SendMediaFiles {
                chat_id,
                send_as,
                files,
            },
        };
        self.send_backend(command);
    }

    /// Shows the file as a pending bubble, or delivers it at once in the demo,
    /// where nothing is left to send.
    fn queue_media(
        &mut self,
        chat_id: &ChatId,
        path: PathBuf,
        caption: Option<String>,
        send_as: SendAs,
        choice: SendChoice,
    ) -> Option<QueuedMedia> {
        self.list_unlisted_chat(chat_id);
        let demo = self.demo_store.is_some();
        let size = demo
            .then(|| std::fs::metadata(&path).ok().map(|meta| meta.len()))
            .flatten();
        let content = MessageContent::Media {
            attachment: Box::new(MediaAttachment {
                view_once: choice.view_once,
                ..local_attachment(&path, send_as, size)
            }),
            caption: caption.clone(),
        };
        if demo {
            self.deliver_demo(chat_id.clone(), content, false);
            return None;
        }

        let temp_id = self.next_optimistic_id();
        let (sender_jid, sender_name) = self.self_sender();
        let pending = UiMessage {
            id: Arc::clone(&temp_id),
            chat_id: chat_id.clone(),
            sender_color_idx: avatar_color_index_for(&sender_jid),
            sender_jid,
            sender_name,
            from_me: true,
            timestamp: wacore::time::now_secs(),
            content,
            receipt: ReceiptStatus::Pending,
            is_edited: false,
            is_starred: false,
            is_forwarded: false,
            quoted: None,
            reactions: Vec::new(),
        };
        if self.active_chat_id.as_ref() == Some(chat_id) {
            self.with_chat_window(|win| win.upsert_message(pending));
        }
        Some(QueuedMedia {
            path,
            caption,
            quality: choice.quality,
            view_once: choice.view_once,
            temp_id,
        })
    }

    pub(super) fn retry_media_send(&mut self, message_id: &Arc<str>) {
        let Some(command) = self
            .messages
            .iter()
            .find(|m| &m.id == message_id)
            .and_then(resend_command)
        else {
            return;
        };
        self.with_chat_window(|win| {
            win.mark_resending(message_id);
        });
        self.send_backend(command);
    }

    pub(super) fn has_media_upload_in_flight(&self) -> bool {
        self.messages.iter().any(|m| {
            m.from_me
                && m.receipt == ReceiptStatus::Pending
                && matches!(m.content, MessageContent::Media { .. })
        })
    }
}

/// Voice notes and stickers have their own send paths, so only files picked
/// from the attach menu are resent from here.
pub(crate) fn can_retry_media(message: &UiMessage) -> bool {
    resend_command(message).is_some()
}

fn resend_command(message: &UiMessage) -> Option<BackendCommand> {
    let MessageContent::Media {
        attachment,
        caption,
    } = &message.content
    else {
        return None;
    };
    if !message.from_me || message.receipt != ReceiptStatus::Failed {
        return None;
    }
    let send_as = match attachment.kind {
        MediaKind::Document => SendAs::Document,
        MediaKind::Image | MediaKind::Video | MediaKind::Audio => SendAs::Detect,
        MediaKind::VoiceNote | MediaKind::Sticker => return None,
    };
    Some(BackendCommand::SendMediaFile {
        chat_id: message.chat_id.clone(),
        path: attachment.local_path.clone()?,
        caption: caption.clone(),
        send_as,
        quality: MediaQuality::Standard,
        view_once: attachment.view_once,
        temp_id: Arc::clone(&message.id),
    })
}

#[cfg(test)]
#[path = "media_send_tests.rs"]
mod tests;
