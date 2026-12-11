//! Member tags, shown in the member list, and this account's own, with WhatsApp Web's rules.

use super::AppState;
use super::groups::GroupConfirm;
use crate::backend::api::{
    FeatureCommand, GroupCommand, ParticipantLabels, capped_member_label, is_valid_member_label,
    visible_member_label,
};
use crate::model::{BackendCommand, ChatId};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelDraft {
    pub chat_id: ChatId,
    pub text: String,
}

const fn failure(deleted: bool) -> &'static str {
    if deleted {
        "Couldn't delete member tag. Please try again."
    } else {
        "Couldn't save member tag. Please try again."
    }
}

impl AppState {
    pub fn member_label(&self, chat_id: &ChatId, member: &str) -> Option<&str> {
        self.groups
            .labels
            .get(chat_id)?
            .get(member)
            .map(AsRef::as_ref)
    }

    /// This account's entry in the open group, which only a participant has.
    fn tagging_as(&self) -> Option<(ChatId, Arc<str>)> {
        let details = self.active_group_details()?;
        let me = self.group_controls(details).me?;
        Some((details.chat_id.clone(), me))
    }

    pub(super) fn edit_member_label(&mut self) {
        let Some((chat_id, me)) = self.tagging_as() else {
            return;
        };
        let text = self.member_label(&chat_id, &me).unwrap_or("").to_string();
        self.groups.label_draft = Some(LabelDraft { chat_id, text });
    }

    /// Whether Save would change anything for the better.
    pub fn member_label_savable(&self, draft: &LabelDraft) -> bool {
        let text = draft.text.trim();
        is_valid_member_label(text)
            && self
                .tagging_as()
                .is_some_and(|(chat_id, me)| self.member_label(&chat_id, &me) != Some(text))
    }

    pub(super) fn save_member_label(&mut self) {
        let Some(draft) = self.groups.label_draft.clone() else {
            return;
        };
        if self.member_label_savable(&draft) {
            self.groups.label_draft = None;
            self.write_member_label(draft.chat_id, draft.text.trim().to_string());
        }
    }

    pub(super) fn ask_delete_member_label(&mut self) {
        if let Some(draft) = self.groups.label_draft.take() {
            self.groups.confirm = Some(GroupConfirm::DeleteLabel {
                chat_id: draft.chat_id,
            });
        }
    }

    pub(super) fn write_member_label(&mut self, chat_id: ChatId, label: String) {
        let Some((_, me)) = self.tagging_as().filter(|(open, _)| open == &chat_id) else {
            return;
        };
        if self.demo_store.is_some() {
            let labels = self.groups.labels.entry(chat_id).or_default();
            if label.is_empty() {
                labels.remove(&me);
            } else {
                labels.insert(me, label.into());
            }
            return;
        }
        let deleted = label.is_empty();
        let command = BackendCommand::Feature(Box::new(FeatureCommand::Group(
            GroupCommand::SetMemberLabel {
                chat_id,
                member: ChatId::new(me.as_ref()),
                label,
            },
        )));
        if !self
            .backend
            .as_ref()
            .is_some_and(|backend| backend.try_send(command))
        {
            self.toast_error = Some(failure(deleted).to_string());
        }
    }

    pub(super) fn type_member_label(&mut self, text: &str) {
        if let Some(draft) = &mut self.groups.label_draft {
            draft.text = capped_member_label(text);
        }
    }

    pub(super) fn member_labels_loaded(&mut self, chat_id: ChatId, labels: ParticipantLabels) {
        let visible = labels
            .into_iter()
            .filter_map(|(member, label)| Some((member, visible_member_label(&label)?.into())))
            .collect();
        self.groups.labels.insert(chat_id, visible);
    }

    pub(super) fn member_label_answered(&mut self, deleted: bool, applied: bool) {
        if !applied {
            self.toast_error = Some(failure(deleted).to_string());
        }
    }
}

#[cfg(test)]
#[path = "member_labels_tests.rs"]
mod tests;
