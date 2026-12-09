use super::text_buffer::TextBuffer;
use super::{AppState, COMPOSER_ID, Message};
use crate::backend::api::EDIT_WINDOW_SECS;
use crate::model::{ChatId, MessageContent, Popup, ReceiptStatus, UiMessage};
use iced::Task;
use iced::widget::text_editor;
use std::sync::Arc;

pub const EDIT_INPUT_ID: &str = "edit-message";

pub struct EditDraft {
    pub chat_id: ChatId,
    pub message_id: Arc<str>,
    pub original: String,
    pub input: TextBuffer,
}

impl EditDraft {
    pub fn can_save(&self) -> bool {
        let text = self.input.text().trim();
        !text.is_empty() && text != self.original
    }
}

#[derive(Debug, Clone)]
pub enum EditAction {
    Open(Arc<str>),
    OpenLast,
    Input(text_editor::Action),
    Save,
    Cancel,
}

pub fn is_editable(message: &UiMessage, now_secs: i64) -> bool {
    message.from_me
        && matches!(
            message.content,
            MessageContent::Text(_) | MessageContent::Link { .. }
        )
        && !matches!(
            message.receipt,
            ReceiptStatus::Pending | ReceiptStatus::Failed
        )
        && now_secs.saturating_sub(message.timestamp) <= EDIT_WINDOW_SECS
}

impl AppState {
    pub(super) fn handle_edit(&mut self, action: EditAction) -> Task<Message> {
        match action {
            EditAction::Open(message_id) => return self.open_edit(&message_id),
            EditAction::OpenLast => {
                let now = wacore::time::now_secs();
                let last = self
                    .messages
                    .iter()
                    .rev()
                    .find(|m| m.from_me)
                    .filter(|m| is_editable(m, now))
                    .map(|m| Arc::clone(&m.id));
                if let Some(message_id) = last {
                    return self.open_edit(&message_id);
                }
            }
            EditAction::Input(action) => {
                if let Some(draft) = &mut self.edit_draft {
                    draft.input.perform(action);
                }
            }
            EditAction::Save => {
                self.save_edit();
                if self.edit_draft.is_none() {
                    return iced::widget::operation::focus(COMPOSER_ID);
                }
            }
            EditAction::Cancel => {
                self.edit_draft = None;
                return iced::widget::operation::focus(COMPOSER_ID);
            }
        }
        Task::none()
    }

    fn open_edit(&mut self, message_id: &str) -> Task<Message> {
        let now = wacore::time::now_secs();
        let Some(message) = self
            .messages
            .iter()
            .find(|m| m.id.as_ref() == message_id)
            .filter(|m| is_editable(m, now))
        else {
            return Task::none();
        };
        let (MessageContent::Text(body) | MessageContent::Link { text: body, .. }) =
            &message.content
        else {
            return Task::none();
        };
        self.popup = Popup::None;
        self.edit_draft = Some(EditDraft {
            chat_id: message.chat_id.clone(),
            message_id: Arc::clone(&message.id),
            original: body.clone(),
            input: TextBuffer::new(body),
        });
        iced::widget::operation::focus(EDIT_INPUT_ID)
    }

    fn save_edit(&mut self) {
        let Some(draft) = self.edit_draft.take_if(|draft| draft.can_save()) else {
            return;
        };
        let now = wacore::time::now_secs();
        let still_editable = self
            .messages
            .iter()
            .any(|m| m.id == draft.message_id && is_editable(m, now));
        if !still_editable {
            self.toast_error = Some("This message can no longer be edited".to_string());
            return;
        }
        let text = draft.input.text().trim().to_string();
        self.apply_edit(draft.chat_id, draft.message_id, text);
    }
}
