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
    copy_only: bool,
    copy_scope: Arc<()>,
}

impl EditDraft {
    pub(super) fn new(chat_id: ChatId, message_id: Arc<str>, original: String) -> Self {
        let input = TextBuffer::new(&original);
        Self {
            chat_id,
            message_id,
            original,
            input,
            copy_only: false,
            copy_scope: Arc::new(()),
        }
    }

    pub fn is_copy_only(&self) -> bool {
        self.copy_only
    }

    pub(crate) fn copy_action(&self) -> EditAction {
        EditAction::CopyChanges(Arc::clone(&self.copy_scope))
    }

    pub(crate) fn copy_text_for(&self, scope: &Arc<()>) -> Option<&str> {
        (self.copy_only && Arc::ptr_eq(&self.copy_scope, scope)).then(|| self.input.text())
    }

    pub fn can_save(&self) -> bool {
        let text = self.input.text().trim();
        !self.copy_only && !text.is_empty() && text != self.original
    }
}

#[derive(Debug, Clone)]
pub enum EditAction {
    Open(Arc<str>),
    OpenLast,
    Input(text_editor::Action),
    CopyChanges(Arc<()>),
    Save,
    Cancel,
}

pub fn is_editable(message: &UiMessage, now_secs: i64) -> bool {
    can_edit_content(message) && !edit_window_expired(message, now_secs)
}

fn can_edit_content(message: &UiMessage) -> bool {
    message.from_me
        && matches!(
            message.content,
            MessageContent::Text(_) | MessageContent::Link { .. }
        )
        && !matches!(
            message.receipt,
            ReceiptStatus::Pending | ReceiptStatus::Failed
        )
}

fn edit_window_expired(message: &UiMessage, now_secs: i64) -> bool {
    now_secs.saturating_sub(message.timestamp) > EDIT_WINDOW_SECS
}

impl AppState {
    pub(super) fn handle_edit(&mut self, action: EditAction) -> Task<Message> {
        self.handle_edit_with_clock(action, wacore::time::now_secs)
    }

    #[cfg(test)]
    pub(crate) fn handle_edit_at(&mut self, action: EditAction, now_secs: i64) -> Task<Message> {
        self.handle_edit_with_clock(action, || now_secs)
    }

    #[cfg(test)]
    pub(crate) fn attach_edit_test_backend(&mut self, backend: crate::backend::BackendHandle) {
        self.backend = Some(backend);
        self.demo_store = None;
    }

    fn handle_edit_with_clock(
        &mut self,
        action: EditAction,
        now_secs: impl FnOnce() -> i64,
    ) -> Task<Message> {
        if matches!(&action, EditAction::Open(_) | EditAction::OpenLast)
            && self
                .edit_draft
                .as_ref()
                .is_some_and(EditDraft::is_copy_only)
        {
            return Task::none();
        }
        match action {
            EditAction::Open(message_id) => return self.open_edit(&message_id, now_secs()),
            EditAction::OpenLast => {
                let now = now_secs();
                let last = self
                    .messages
                    .iter()
                    .rev()
                    .find(|m| m.from_me)
                    .filter(|m| is_editable(m, now))
                    .map(|m| Arc::clone(&m.id));
                if let Some(message_id) = last {
                    return self.open_edit(&message_id, now);
                }
            }
            EditAction::Input(action) => {
                if let Some(draft) = &mut self.edit_draft
                    && (!draft.is_copy_only() || !action.is_edit())
                {
                    draft.input.perform(action);
                }
            }
            EditAction::CopyChanges(scope) => {
                let text = self
                    .edit_draft
                    .as_ref()
                    .filter(|draft| self.active_chat_id.as_ref() == Some(&draft.chat_id))
                    .and_then(|draft| draft.copy_text_for(&scope))
                    .map(str::to_owned);
                if let Some(text) = text {
                    return self.update(Message::CopyText(text));
                }
            }
            EditAction::Save => {
                if self.save_edit(now_secs()) {
                    return iced::widget::operation::focus(EDIT_INPUT_ID);
                }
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

    fn open_edit(&mut self, message_id: &str, now_secs: i64) -> Task<Message> {
        let Some(message) = self
            .messages
            .iter()
            .find(|m| m.id.as_ref() == message_id)
            .filter(|m| is_editable(m, now_secs))
        else {
            return Task::none();
        };
        let (MessageContent::Text(body) | MessageContent::Link { text: body, .. }) =
            &message.content
        else {
            return Task::none();
        };
        self.popup = Popup::None;
        self.edit_draft = Some(EditDraft::new(
            message.chat_id.clone(),
            Arc::clone(&message.id),
            body.clone(),
        ));
        iced::widget::operation::focus(EDIT_INPUT_ID)
    }

    /// Returns whether the existing editor just became copy-only.
    fn save_edit(&mut self, now_secs: i64) -> bool {
        let Some(draft) = self.edit_draft.as_mut().filter(|draft| draft.can_save()) else {
            return false;
        };
        let target = self
            .messages
            .iter()
            .find(|m| m.chat_id == draft.chat_id && m.id == draft.message_id);
        if target.is_some_and(|m| can_edit_content(m) && edit_window_expired(m, now_secs)) {
            // Keep exactly the existing buffer and selection, never the trimmed send value.
            draft.copy_only = true;
            return true;
        }
        let still_editable = target.is_some_and(|m| is_editable(m, now_secs));
        let draft = self.edit_draft.take().expect("changed edit draft");
        if !still_editable {
            self.toast_error = Some("This message can no longer be edited".to_string());
            return false;
        }
        let text = draft.input.text().trim().to_string();
        self.apply_edit(draft.chat_id, draft.message_id, text);
        false
    }
}
