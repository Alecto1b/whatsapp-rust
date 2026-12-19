//! Editing a group's subject and description and sharing its invite link, as the info drawer does.

use super::groups::GroupConfirm;
use super::{AppState, Message};
use crate::backend::api::{FeatureCommand, GroupCommand, GroupControls};
use crate::model::{ChatId, RightDrawerMode};
use iced::Task;
use std::sync::Arc;
use wacore::iq::groups::GroupSubject;
use wacore::protocol::StringLengthError;

pub const GROUP_INFO_EDIT_ID: &str = "group-info-edit";
const INVITE_PREFIX: &str = "https://chat.whatsapp.com/";
const RESET_NOTICE: &str =
    "The previous invite link is now reset and a new invite link has been created.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InfoField {
    Subject,
    Description,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoEdit {
    pub chat_id: ChatId,
    pub field: InfoField,
    pub draft: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InviteLink {
    pub chat_id: ChatId,
    /// `None` while the link is being fetched.
    pub link: Option<Arc<str>>,
    demo_resets: u32,
}

#[derive(Debug)]
pub(crate) enum GroupSubjectDraftError {
    Empty,
    TooLong(StringLengthError),
}

impl GroupSubjectDraftError {
    pub(crate) fn hint(self) -> String {
        match self {
            Self::Empty => "Group subject can't be empty".into(),
            Self::TooLong(error) => error.to_string(),
        }
    }
}

/// Validate the trimmed value used for submission without changing the draft.
pub(crate) fn checked_group_subject(draft: &str) -> Result<GroupSubject, GroupSubjectDraftError> {
    let subject = draft.trim();
    if subject.is_empty() {
        return Err(GroupSubjectDraftError::Empty);
    }
    GroupSubject::new(subject).map_err(GroupSubjectDraftError::TooLong)
}

pub const fn can_edit_info(controls: &GroupControls) -> bool {
    controls.i_am_admin || !controls.locked
}

impl AppState {
    pub(super) fn edit_group_info(&mut self, field: InfoField) -> Task<Message> {
        let Some(details) = self.active_group_details() else {
            return Task::none();
        };
        if !can_edit_info(&self.group_controls(details)) {
            return Task::none();
        }
        let draft = match field {
            InfoField::Subject => details.title.to_string(),
            InfoField::Description => details.about_or_description.clone().unwrap_or_default(),
        };
        self.groups.editing = Some(InfoEdit {
            chat_id: details.chat_id.clone(),
            field,
            draft,
        });
        iced::widget::operation::focus(GROUP_INFO_EDIT_ID)
    }

    /// Keep invalid subject edits open; an empty description still deletes it.
    pub(super) fn save_group_info(&mut self) {
        let Some(edit) = self.groups.editing.take_if(|edit| {
            edit.field == InfoField::Description || checked_group_subject(&edit.draft).is_ok()
        }) else {
            return;
        };
        let value = edit.draft.trim().to_string();
        let Some(details) = self
            .active_group_details()
            .filter(|details| details.chat_id == edit.chat_id)
        else {
            return;
        };
        let current = match edit.field {
            InfoField::Subject => details.title.as_ref(),
            InfoField::Description => details.about_or_description.as_deref().unwrap_or(""),
        };
        if current.trim() == value {
            return;
        }
        if self.demo_store.is_none() {
            self.send_feature(FeatureCommand::Group(match edit.field {
                InfoField::Subject => GroupCommand::SetSubject {
                    chat_id: edit.chat_id,
                    subject: value,
                },
                InfoField::Description => GroupCommand::SetDescription {
                    chat_id: edit.chat_id,
                    description: (!value.is_empty()).then_some(value),
                },
            }));
            return;
        }
        match edit.field {
            InfoField::Subject => {
                let subject: Arc<str> = Arc::from(value.as_str());
                self.edit_demo_group(&edit.chat_id, |details| {
                    details.title = Arc::clone(&subject);
                });
                if let Some(chat) = self.chats.iter_mut().find(|chat| chat.id == edit.chat_id) {
                    chat.title = subject;
                }
                self.push_demo_notice(
                    &edit.chat_id,
                    format!("You changed the group name to \"{value}\""),
                );
            }
            InfoField::Description => {
                self.edit_demo_group(&edit.chat_id, |details| {
                    details.about_or_description = (!value.is_empty()).then(|| value.clone());
                });
                self.push_demo_notice(&edit.chat_id, "You changed the group description".into());
            }
        }
    }

    pub(super) fn open_invite_link(&mut self) {
        let Some(details) = self.active_group_details() else {
            return;
        };
        if !self.group_controls(details).i_am_admin {
            return;
        }
        let chat_id = details.chat_id.clone();
        self.set_right_drawer(RightDrawerMode::GroupInvite);
        let known = self
            .groups
            .invite
            .as_ref()
            .is_some_and(|invite| invite.chat_id == chat_id);
        if !known {
            self.groups.invite = Some(InviteLink {
                chat_id: chat_id.clone(),
                link: self
                    .demo_store
                    .is_some()
                    .then(|| demo_invite_link(&chat_id, 0)),
                demo_resets: 0,
            });
        }
        if self.demo_store.is_none() {
            self.send_feature(FeatureCommand::Group(GroupCommand::InviteLink {
                chat_id,
                reset: false,
            }));
        }
    }

    pub(super) fn copy_invite_link(&mut self) -> Task<Message> {
        let Some(link) = self.active_invite_link() else {
            return Task::none();
        };
        let link = link.to_string();
        self.toast_error = Some("Link copied to clipboard.".to_string());
        iced::clipboard::write(link)
    }

    pub(super) fn ask_reset_invite_link(&mut self) {
        if let Some(invite) = &self.groups.invite
            && self.active_invite_link().is_some()
        {
            self.groups.confirm = Some(GroupConfirm::ResetInvite {
                chat_id: invite.chat_id.clone(),
            });
        }
    }

    pub(super) fn reset_invite_link(&mut self, chat_id: ChatId) {
        if self.demo_store.is_none() {
            self.send_feature(FeatureCommand::Group(GroupCommand::InviteLink {
                chat_id,
                reset: true,
            }));
            return;
        }
        if let Some(invite) = self
            .groups
            .invite
            .as_mut()
            .filter(|invite| invite.chat_id == chat_id)
        {
            invite.demo_resets += 1;
            invite.link = Some(demo_invite_link(&chat_id, invite.demo_resets));
            self.toast_error = Some(RESET_NOTICE.to_string());
        }
    }

    pub(super) fn invite_link_loaded(&mut self, chat_id: &ChatId, link: Arc<str>, reset: bool) {
        let Some(invite) = self
            .groups
            .invite
            .as_mut()
            .filter(|invite| &invite.chat_id == chat_id)
        else {
            return;
        };
        invite.link = Some(link);
        if reset {
            self.toast_error = Some(RESET_NOTICE.to_string());
        }
    }

    /// The fetched link of the group whose invite drawer is open.
    pub fn active_invite_link(&self) -> Option<&Arc<str>> {
        self.groups
            .invite
            .as_ref()
            .filter(|invite| self.active_chat_id.as_ref() == Some(&invite.chat_id))
            .and_then(|invite| invite.link.as_ref())
    }
}

/// A stable stand-in for the 22-character code the server issues, different after each reset.
fn demo_invite_link(chat_id: &ChatId, resets: u32) -> Arc<str> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let seed = chat_id
        .as_str()
        .bytes()
        .chain(resets.to_le_bytes())
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    let code: String = (0..22_u64)
        .map(|i| {
            let mixed = seed.rotate_left((i * 7) as u32) ^ i.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            char::from(ALPHABET[(mixed % ALPHABET.len() as u64) as usize])
        })
        .collect();
    Arc::from(format!("{INVITE_PREFIX}{code}"))
}

#[cfg(test)]
#[path = "group_info_tests.rs"]
mod tests;
