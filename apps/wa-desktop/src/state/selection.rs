use super::{AppState, COMPOSER_ID, Message};
use crate::backend::api::{FeatureCommand, MAX_FORWARD_TARGETS};
use crate::backend::outbound::can_forward;
use crate::model::{ChatId, ChatSummary, MessageContent, UiMessage};
use crate::timefmt;
use iced::Task;
use std::sync::Arc;

#[cfg(test)]
mod forward_limit_tests;

pub const FORWARD_SEARCH_ID: &str = "forward-search";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub chat_id: ChatId,
    pub ids: Vec<Arc<str>>,
    pub confirm_delete: bool,
}

impl Selection {
    pub fn contains(&self, message_id: &str) -> bool {
        self.ids.iter().any(|id| id.as_ref() == message_id)
    }
}

#[derive(Debug, Clone)]
pub enum SelectionAction {
    Start(Option<Arc<str>>),
    Toggle(Arc<str>),
    Cancel,
    RequestDelete,
    CancelDelete,
    Delete,
    Star,
    Copy,
    Forward,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardDraft {
    pub sources: Vec<UiMessage>,
    pub targets: Vec<ChatId>,
    pub query: String,
}

// A batch containing any source already marked forwarded must fit that
// source's group limit. False does not distinguish original from missing
// provenance, and the current model cannot identify frequent forwards.
fn forward_target_error(
    draft: &ForwardDraft,
    chats: &[ChatSummary],
    added: Option<&ChatId>,
) -> Option<String> {
    if draft.targets.len() + usize::from(added.is_some()) > MAX_FORWARD_TARGETS {
        return Some(format!(
            "You can only share with up to {MAX_FORWARD_TARGETS} chats"
        ));
    }
    if !draft.sources.iter().any(|source| source.is_forwarded) {
        return None;
    }
    let mut groups = 0;
    let mut unknown = false;
    for target in draft.targets.iter().chain(added) {
        let summary = chats.iter().find(|chat| &chat.id == target);
        if target.is_group() || summary.is_some_and(|chat| chat.is_group) {
            groups += 1;
            if groups > 1 {
                return Some(
                    "You can choose only one group when forwarding an already-forwarded message"
                        .to_string(),
                );
            }
        } else if summary.is_none() {
            unknown = true;
        }
    }
    unknown.then(|| {
        "A recipient is no longer in the chat list. Remove it or reopen the forward picker"
            .to_string()
    })
}

#[derive(Debug, Clone)]
pub enum ForwardAction {
    Open(Vec<Arc<str>>),
    ToggleTarget(ChatId),
    QueryChanged(String),
    Send,
    Cancel,
}

/// One text message copies as-is. Several are prefixed with time and author, as
/// WhatsApp Web does.
fn copy_text(messages: &[&UiMessage]) -> String {
    let body = |message: &UiMessage| match &message.content {
        MessageContent::Text(text) | MessageContent::Link { text, .. } => Some(text.clone()),
        MessageContent::Media { caption, .. } => caption.clone(),
        MessageContent::Poll { question, .. } => Some(question.clone()),
        _ => None,
    };
    if let [only] = messages {
        return body(only).unwrap_or_default();
    }
    messages
        .iter()
        .filter_map(|message| {
            let at = timefmt::wall_clock(message.timestamp);
            Some(format!(
                "[{}] {}: {}",
                at.format("%H:%M, %d/%m/%Y"),
                message.sender_name,
                body(message)?
            ))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl AppState {
    /// The selected messages in timeline order.
    pub fn selected_messages(&self) -> Vec<&UiMessage> {
        let Some(selection) = &self.selection else {
            return Vec::new();
        };
        self.messages
            .iter()
            .filter(|m| selection.contains(&m.id))
            .collect()
    }

    pub fn selection_all_starred(&self) -> bool {
        let selected = self.selected_messages();
        !selected.is_empty() && selected.iter().all(|m| m.is_starred)
    }

    pub fn selection_can_forward(&self) -> bool {
        let selected = self.selected_messages();
        !selected.is_empty() && selected.iter().all(|m| can_forward(&m.content))
    }

    /// Chats offered as forward targets, narrowed by the dialog's search box.
    pub fn forward_candidates(&self) -> Vec<&ChatSummary> {
        let query = self
            .forward
            .as_ref()
            .map(|draft| draft.query.trim().to_lowercase())
            .unwrap_or_default();
        self.chats
            .iter()
            .filter(|chat| chat.title.to_lowercase().contains(&query))
            .collect()
    }

    pub(super) fn handle_selection(&mut self, action: SelectionAction) -> Task<Message> {
        match action {
            SelectionAction::Start(first) => {
                if let Some(chat_id) = self.active_chat_id.clone() {
                    self.popup = crate::model::Popup::None;
                    self.selection = Some(Selection {
                        chat_id,
                        ids: first.into_iter().collect(),
                        confirm_delete: false,
                    });
                }
            }
            SelectionAction::Toggle(message_id) => {
                if let Some(selection) = &mut self.selection {
                    if selection.contains(&message_id) {
                        selection.ids.retain(|id| *id != message_id);
                    } else {
                        selection.ids.push(message_id);
                    }
                    selection.confirm_delete = false;
                }
            }
            SelectionAction::Cancel => {
                self.selection = None;
                return iced::widget::operation::focus(COMPOSER_ID);
            }
            SelectionAction::RequestDelete => {
                if let Some(selection) = &mut self.selection {
                    selection.confirm_delete = !selection.ids.is_empty();
                }
            }
            SelectionAction::CancelDelete => {
                if let Some(selection) = &mut self.selection {
                    selection.confirm_delete = false;
                }
            }
            SelectionAction::Delete => {
                for message_id in self.take_selected_ids() {
                    self.handle_delete_message_for_me(message_id);
                }
                return iced::widget::operation::focus(COMPOSER_ID);
            }
            SelectionAction::Star => {
                let star = !self.selection_all_starred();
                let changing: Vec<Arc<str>> = self
                    .selected_messages()
                    .into_iter()
                    .filter(|m| m.is_starred != star)
                    .map(|m| Arc::clone(&m.id))
                    .collect();
                for message_id in changing {
                    self.handle_toggle_star_message(message_id);
                }
                self.selection = None;
                return iced::widget::operation::focus(COMPOSER_ID);
            }
            SelectionAction::Copy => {
                let text = copy_text(&self.selected_messages());
                if !text.is_empty() {
                    self.selection = None;
                    return Task::batch([
                        iced::clipboard::write(text),
                        iced::widget::operation::focus(COMPOSER_ID),
                    ]);
                }
            }
            SelectionAction::Forward => {
                let ids = self
                    .selection
                    .as_ref()
                    .map(|s| s.ids.clone())
                    .unwrap_or_default();
                return self.open_forward(&ids);
            }
        }
        Task::none()
    }

    fn take_selected_ids(&mut self) -> Vec<Arc<str>> {
        self.selection
            .take()
            .map(|selection| selection.ids)
            .unwrap_or_default()
    }

    fn open_forward(&mut self, message_ids: &[Arc<str>]) -> Task<Message> {
        let sources: Vec<UiMessage> = self
            .messages
            .iter()
            .filter(|m| message_ids.contains(&m.id))
            .cloned()
            .collect();
        if sources.is_empty() {
            return Task::none();
        }
        if !sources.iter().all(|m| can_forward(&m.content)) {
            self.toast_error = Some("Some of these messages can't be forwarded".to_string());
            return Task::none();
        }
        self.popup = crate::model::Popup::None;
        self.forward = Some(ForwardDraft {
            sources,
            targets: Vec::new(),
            query: String::new(),
        });
        iced::widget::operation::focus(FORWARD_SEARCH_ID)
    }

    pub(super) fn handle_forward(&mut self, action: ForwardAction) -> Task<Message> {
        match action {
            ForwardAction::Open(ids) => return self.open_forward(&ids),
            ForwardAction::ToggleTarget(chat_id) => {
                let Some(draft) = &mut self.forward else {
                    return Task::none();
                };
                if draft.targets.contains(&chat_id) {
                    draft.targets.retain(|target| *target != chat_id);
                } else if let Some(error) = forward_target_error(draft, &self.chats, Some(&chat_id))
                {
                    self.toast_error = Some(error);
                } else {
                    draft.targets.push(chat_id);
                }
            }
            ForwardAction::QueryChanged(query) => {
                if let Some(draft) = &mut self.forward {
                    draft.query = query;
                }
            }
            ForwardAction::Send => {
                self.send_forward();
                if self.forward.is_none() {
                    return iced::widget::operation::focus(COMPOSER_ID);
                }
            }
            ForwardAction::Cancel => {
                self.forward = None;
                return iced::widget::operation::focus(COMPOSER_ID);
            }
        }
        Task::none()
    }

    fn send_forward(&mut self) {
        let Some(draft) = self.forward.take_if(|draft| {
            if draft.targets.is_empty() {
                return false;
            }
            if let Some(error) = forward_target_error(draft, &self.chats, None) {
                self.toast_error = Some(error);
                return false;
            }
            true
        }) else {
            return;
        };
        self.selection = None;
        if !self.is_demo_mode() {
            self.send_feature(FeatureCommand::Forward {
                sources: draft.sources,
                targets: draft.targets,
            });
            return;
        }
        for target in &draft.targets {
            for source in &draft.sources {
                self.deliver_demo(target.clone(), source.content.clone(), true);
            }
        }
    }
}
