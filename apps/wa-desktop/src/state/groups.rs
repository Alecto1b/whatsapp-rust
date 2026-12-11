//! Creating groups and managing their members and settings, following WhatsApp Web's group drawers.

use super::demo_seed::DEMO_SELF_JID;
use super::group_info::{InfoEdit, InfoField, InviteLink};
use super::group_requests::RequestRow;
use super::member_labels::LabelDraft;
use super::{AppState, Message};
use crate::backend::api::{GroupControls, GroupEvent, GroupSetting, MemberChange};
use crate::model::{ChatDetails, ChatId, MessageContent, ReceiptStatus, UiMessage};
use iced::Task;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddMembers {
    pub chat_id: ChatId,
    pub picker: MemberPicker,
}

/// A change WhatsApp Web asks about before applying it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupConfirm {
    RemoveIcon {
        chat_id: ChatId,
    },
    DeleteLabel {
        chat_id: ChatId,
    },
    Add {
        chat_id: ChatId,
        members: Vec<PickedMember>,
    },
    Change {
        chat_id: ChatId,
        member: Arc<str>,
        name: Arc<str>,
        change: MemberChange,
    },
    ResetInvite {
        chat_id: ChatId,
    },
}

#[derive(Debug, Default)]
pub struct Groups {
    pub new_group: Option<NewGroup>,
    pub add_members: Option<AddMembers>,
    pub confirm: Option<GroupConfirm>,
    pub editing: Option<InfoEdit>,
    pub invite: Option<InviteLink>,
    pub(super) controls: HashMap<ChatId, GroupControls>,
    pub(super) pending_settings: HashSet<(ChatId, GroupSetting)>,
    pub(super) pending_icons: HashSet<ChatId>,
    pub(super) requests: HashMap<ChatId, Vec<RequestRow>>,
    pub(super) labels: HashMap<ChatId, HashMap<Arc<str>, Arc<str>>>,
    pub label_draft: Option<LabelDraft>,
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
    OpenAddMembers,
    CloseAddMembers,
    SubmitAddMembers,
    ChangeMember(Arc<str>, MemberChange),
    Confirm,
    CancelConfirm,
    EditInfo(InfoField),
    InfoDraft(String),
    SaveInfo,
    CancelInfoEdit,
    OpenInvite,
    CopyInviteLink,
    ResetInviteLink,
    OpenPermissions,
    SetSetting(GroupSetting, bool),
    PickIcon,
    IconPicked(ChatId, Option<PathBuf>),
    RemoveIcon,
    OpenRequests,
    AnswerRequest(ChatId, bool),
    EditMemberLabel,
    MemberLabelDraft(String),
    SaveMemberLabel,
    DeleteMemberLabel,
    CloseMemberLabel,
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
            GroupAction::OpenAddMembers => self.open_add_members(),
            GroupAction::CloseAddMembers => self.groups.add_members = None,
            GroupAction::SubmitAddMembers => self.submit_add_members(),
            GroupAction::ChangeMember(member, change) => self.change_member(member, change),
            GroupAction::Confirm => self.confirm_group_change(),
            GroupAction::CancelConfirm => self.groups.confirm = None,
            GroupAction::EditInfo(field) => return self.edit_group_info(field),
            GroupAction::InfoDraft(draft) => {
                if let Some(edit) = &mut self.groups.editing {
                    edit.draft = draft;
                }
            }
            GroupAction::SaveInfo => self.save_group_info(),
            GroupAction::CancelInfoEdit => self.groups.editing = None,
            GroupAction::OpenInvite => self.open_invite_link(),
            GroupAction::CopyInviteLink => return self.copy_invite_link(),
            GroupAction::ResetInviteLink => self.ask_reset_invite_link(),
            GroupAction::OpenPermissions => self.open_group_permissions(),
            GroupAction::SetSetting(setting, on) => self.set_group_setting(setting, on),
            GroupAction::PickIcon => return self.pick_group_icon(),
            GroupAction::IconPicked(chat_id, path) => self.group_icon_picked(chat_id, path),
            GroupAction::RemoveIcon => self.ask_remove_group_icon(),
            GroupAction::OpenRequests => self.open_join_requests(),
            GroupAction::AnswerRequest(member, approve) => {
                self.answer_join_request(member, approve);
            }
            GroupAction::EditMemberLabel => self.edit_member_label(),
            GroupAction::MemberLabelDraft(text) => {
                if let Some(draft) = &mut self.groups.label_draft {
                    draft.text = text;
                }
            }
            GroupAction::SaveMemberLabel => self.save_member_label(),
            GroupAction::DeleteMemberLabel => self.ask_delete_member_label(),
            GroupAction::CloseMemberLabel => self.groups.label_draft = None,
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
            GroupEvent::Controls { chat_id, controls } => {
                if !controls.i_am_admin {
                    self.forget_join_requests(&chat_id);
                }
                self.groups.controls.insert(chat_id, controls);
                Task::none()
            }
            GroupEvent::IconAnswered {
                chat_id,
                removed,
                result,
            } => {
                self.group_icon_answered(chat_id, removed, result);
                Task::none()
            }
            GroupEvent::MemberLabels { chat_id, labels } => {
                self.member_labels_loaded(chat_id, labels);
                Task::none()
            }
            GroupEvent::MemberLabelAnswered { deleted, applied } => {
                self.member_label_answered(deleted, applied);
                Task::none()
            }
            GroupEvent::JoinRequestsLoaded { chat_id, requests } => {
                self.join_requests_loaded(chat_id, requests);
                Task::none()
            }
            GroupEvent::JoinRequestAnswered {
                chat_id,
                member,
                approve,
                result,
            } => {
                self.join_request_answered(chat_id, member, approve, result);
                Task::none()
            }
            GroupEvent::InviteLink {
                chat_id,
                link,
                reset,
            } => {
                self.invite_link_loaded(&chat_id, link, reset);
                Task::none()
            }
            GroupEvent::SettingAnswered {
                chat_id,
                setting,
                on,
                applied,
            } => {
                self.group_setting_answered(chat_id, setting, on, applied);
                Task::none()
            }
        }
    }

    /// Demo groups have no server, so what this account may do follows its row in the details.
    pub fn group_controls(&self, details: &ChatDetails) -> GroupControls {
        let known = self.groups.controls.get(&details.chat_id).cloned();
        if self.demo_store.is_none() {
            return known.unwrap_or_default();
        }
        GroupControls {
            i_am_admin: details
                .participants
                .iter()
                .any(|member| member.jid.as_ref() == DEMO_SELF_JID && member.is_admin),
            me: Some(Arc::from(DEMO_SELF_JID)),
            ..known.unwrap_or_default()
        }
    }

    /// Escape closes a group confirmation before the Add member list or field edit under it.
    pub(super) fn dismiss_group_layer(&mut self) -> bool {
        self.groups.confirm.take().is_some()
            || self.groups.label_draft.take().is_some()
            || self.groups.add_members.take().is_some()
            || self.groups.editing.take().is_some()
    }

    pub(super) fn close_group_layers(&mut self) {
        self.groups.confirm = None;
        self.groups.add_members = None;
        self.groups.editing = None;
        self.groups.label_draft = None;
    }

    fn active_picker(&mut self) -> Option<&mut MemberPicker> {
        if let Some(adding) = &mut self.groups.add_members {
            return Some(&mut adding.picker);
        }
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
pub(crate) mod tests;
