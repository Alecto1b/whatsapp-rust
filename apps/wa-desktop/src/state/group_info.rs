//! Editing a group's subject and description and sharing its invite link, as the info drawer does.

use super::groups::GroupConfirm;
use super::{AppState, Message};
use crate::backend::api::{FeatureCommand, GroupCommand, GroupControls};
use crate::model::{AuthState, ChatId, NavTab, RightDrawerMode};
use iced::Task;
use std::sync::Arc;
use wacore::iq::groups::GroupSubject;
use wacore::protocol::StringLengthError;

pub const GROUP_INFO_EDIT_ID: &str = "group-info-edit";
const DEMO_INVITE_PREFIX: &str = "https://invite.example.invalid/demo/";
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
pub(super) struct DemoInviteQr {
    chat_id: ChatId,
    link: Arc<str>,
    revision: u32,
    ticket: Arc<()>,
    visible: bool,
}

impl DemoInviteQr {
    fn matches(&self, invite: &InviteLink) -> bool {
        self.chat_id == invite.chat_id
            && self.revision == invite.demo_resets
            && invite
                .link
                .as_ref()
                .is_some_and(|link| Arc::ptr_eq(&self.link, link))
    }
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

    fn demo_invite_revision(&self, chat_id: &ChatId) -> Option<u32> {
        self.demo_store.as_ref().map(|store| {
            store
                .invite_revisions
                .get(chat_id)
                .copied()
                .unwrap_or_default()
        })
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
        let demo_revision = self.demo_invite_revision(&chat_id);
        let demo_link = demo_revision.map(|revision| demo_invite_link(&chat_id, revision));
        let known = self.groups.invite.as_ref().is_some_and(|invite| {
            invite.chat_id == chat_id
                && demo_revision.is_none_or(|revision| {
                    invite.demo_resets == revision && invite.link == demo_link
                })
        });
        if !known {
            self.groups.invite = Some(InviteLink {
                chat_id: chat_id.clone(),
                link: demo_link,
                demo_resets: demo_revision.unwrap_or_default(),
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
        let Some(store) = self.demo_store.as_mut() else {
            self.send_feature(FeatureCommand::Group(GroupCommand::InviteLink {
                chat_id,
                reset: true,
            }));
            return;
        };
        if let Some(invite) = self
            .groups
            .invite
            .as_mut()
            .filter(|invite| invite.chat_id == chat_id)
        {
            let revision = store.invite_revisions.entry(chat_id.clone()).or_default();
            let Some(next) = revision.checked_add(1) else {
                return;
            };
            *revision = next;
            invite.demo_resets = next;
            invite.link = Some(demo_invite_link(&chat_id, next));
            self.toast_error = Some(RESET_NOTICE.to_string());
        }
    }

    pub(super) fn invite_link_loaded(&mut self, chat_id: &ChatId, link: Arc<str>, reset: bool) {
        // The offline demo generates all of its invite revisions locally.
        // A queued backend response must never replace that authority.
        if self.demo_store.is_some() {
            return;
        }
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

    /// Synthetic links from an offline demo drawer only. Never inspect a live QR payload.
    fn demo_invite_for_qr(&self) -> Option<&InviteLink> {
        if self.demo_store.is_none()
            || self.backend.is_some()
            || !self.is_demo_mode()
            || !matches!(
                &self.auth,
                AuthState::Connected { self_jid, .. }
                    if self_jid.as_ref() == super::demo_seed::DEMO_SELF_JID
            )
            || !matches!(self.nav_tab, NavTab::Chats | NavTab::Archived)
            || self.right_drawer != RightDrawerMode::GroupInvite
            || self.has_modal()
            || self.groups.confirm.is_some()
            || self.groups.add_members.is_some()
            || self.groups.editing.is_some()
            || self
                .active_attach_preview()
                .is_some_and(|preview| preview.prompt.is_some())
        {
            return None;
        }
        let details = self.active_group_details()?;
        if !self.group_controls(details).i_am_admin {
            return None;
        }
        let invite = self
            .groups
            .invite
            .as_ref()
            .filter(|invite| invite.chat_id == details.chat_id)?;
        let code = invite.link.as_deref()?.strip_prefix(DEMO_INVITE_PREFIX)?;
        if code.len() != 22 || !code.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return None;
        }
        // A valid-looking inert payload must also belong to this local revision.
        let revision = self.demo_invite_revision(&invite.chat_id)?;
        let expected = demo_invite_link(&invite.chat_id, revision);
        (invite.demo_resets == revision && invite.link.as_deref() == Some(expected.as_ref()))
            .then_some(invite)
    }

    pub(super) fn reconcile_demo_invite_qr(&mut self) {
        let Some(invite) = self.demo_invite_for_qr() else {
            self.groups.demo_invite_qr = None;
            return;
        };
        if self
            .groups
            .demo_invite_qr
            .as_ref()
            .is_some_and(|qr| qr.matches(invite))
        {
            return;
        }
        self.groups.demo_invite_qr = invite.link.as_ref().map(|link| DemoInviteQr {
            chat_id: invite.chat_id.clone(),
            link: Arc::clone(link),
            revision: invite.demo_resets,
            ticket: Arc::new(()),
            visible: false,
        });
    }

    pub(crate) fn demo_invite_qr_view(&self) -> Option<(&Arc<()>, Option<&str>)> {
        let invite = self.demo_invite_for_qr()?;
        let qr = self.groups.demo_invite_qr.as_ref()?;
        qr.matches(invite)
            .then_some((&qr.ticket, qr.visible.then_some(qr.link.as_ref())))
    }

    pub(super) fn set_demo_invite_qr(&mut self, ticket: Arc<()>, visible: bool) -> bool {
        if !self
            .demo_invite_qr_view()
            .is_some_and(|(current, payload)| {
                Arc::ptr_eq(current, &ticket) && payload.is_some() != visible
            })
        {
            return false;
        }
        let Some(qr) = &mut self.groups.demo_invite_qr else {
            return false;
        };
        qr.visible = visible;
        // Reject delayed or duplicate clicks from the previous frame.
        qr.ticket = Arc::new(());
        true
    }

    /// Escape hides the synthetic preview before closing the original drawer.
    pub(super) fn dismiss_demo_invite_qr(&mut self) -> bool {
        let Some((ticket, Some(_))) = self.demo_invite_qr_view() else {
            return false;
        };
        self.set_demo_invite_qr(Arc::clone(ticket), false)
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
    Arc::from(format!("{DEMO_INVITE_PREFIX}{code}"))
}

#[cfg(test)]
#[path = "group_info_tests.rs"]
mod tests;
