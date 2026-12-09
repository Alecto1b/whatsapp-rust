//! Creating groups and managing their members and settings, following WhatsApp Web's group drawers.

use super::{AppState, Message};
use crate::backend::api::GroupEvent;
use crate::model::{ChatId, MessageContent, ReceiptStatus, UiMessage};
use iced::Task;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickedMember {
    pub id: ChatId,
    pub name: Arc<str>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemberPicker {
    pub query: String,
    pub picked: Vec<PickedMember>,
}

impl MemberPicker {
    pub fn is_picked(&self, id: &ChatId) -> bool {
        self.picked.iter().any(|member| &member.id == id)
    }

    fn toggle(&mut self, member: PickedMember) {
        if self.is_picked(&member.id) {
            self.picked.retain(|picked| picked.id != member.id);
        } else {
            self.picked.push(member);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewGroupStep {
    Members,
    Subject,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewGroup {
    pub step: NewGroupStep,
    pub picker: MemberPicker,
    pub subject: String,
    pub creating: bool,
}

#[derive(Debug, Default)]
pub struct Groups {
    pub new_group: Option<NewGroup>,
}

#[derive(Debug, Clone)]
pub enum GroupAction {
    StartNewGroup,
    PickerQuery(String),
    TogglePick(ChatId, Arc<str>),
    Next,
    Back,
    SubjectChanged(String),
    Create,
}

impl AppState {
    pub(super) fn handle_group(&mut self, action: GroupAction) -> Task<Message> {
        match action {
            GroupAction::StartNewGroup => self.start_new_group(),
            GroupAction::PickerQuery(query) => {
                if let Some(picker) = self.active_picker() {
                    picker.query = query;
                }
            }
            GroupAction::TogglePick(id, name) => {
                if let Some(picker) = self.active_picker() {
                    picker.toggle(PickedMember { id, name });
                }
            }
            GroupAction::Next => self.new_group_next(),
            GroupAction::Back => self.new_group_back(),
            GroupAction::SubjectChanged(subject) => {
                if let Some(draft) = &mut self.groups.new_group {
                    draft.subject = subject;
                }
            }
            GroupAction::Create => return self.create_group(),
        }
        Task::none()
    }

    pub(super) fn group_event(&mut self, event: GroupEvent) -> Task<Message> {
        match event {
            GroupEvent::Created { chat_id, subject } => self.group_created(chat_id, subject),
            GroupEvent::CreateFailed(error) => {
                if let Some(draft) = &mut self.groups.new_group {
                    draft.creating = false;
                }
                self.toast_error = Some(error);
                Task::none()
            }
        }
    }

    fn active_picker(&mut self) -> Option<&mut MemberPicker> {
        self.groups
            .new_group
            .as_mut()
            .filter(|draft| draft.step == NewGroupStep::Members)
            .map(|draft| &mut draft.picker)
    }

    /// Appends a centred system line such as "You created group" to a demo chat.
    pub(super) fn push_demo_notice(&mut self, chat_id: &ChatId, notice: String) {
        let Some(store) = self.demo_store.as_mut() else {
            return;
        };
        let message = UiMessage {
            id: store.next_message_id(),
            chat_id: chat_id.clone(),
            sender_jid: Arc::from("system"),
            sender_name: Arc::from("System"),
            sender_color_idx: 10,
            from_me: false,
            timestamp: wacore::time::now_secs(),
            content: MessageContent::System(notice),
            receipt: ReceiptStatus::Read,
            is_edited: false,
            is_starred: false,
            is_forwarded: false,
            quoted: None,
            reactions: Vec::new(),
        };
        store
            .messages_by_chat
            .entry(chat_id.clone())
            .or_default()
            .push(message.clone());
        if self.active_chat_id.as_ref() == Some(chat_id) {
            self.with_chat_window(|win| {
                win.upsert_message(message);
            });
        }
        self.sync_demo_chat_summary_from_tail(chat_id);
    }
}

#[cfg(test)]
#[path = "groups_tests.rs"]
mod tests;
