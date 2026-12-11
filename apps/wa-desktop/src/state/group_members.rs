use super::AppState;
use super::groups::{AddMembers, GroupConfirm, MemberPicker, PickedMember};
use crate::backend::api::{FeatureCommand, GroupCommand, MemberChange};
use crate::model::{
    ChatDetails, ChatId, ChatSummary, GroupParticipantInfo, avatar_color_index_for,
};
use std::borrow::Cow;
use std::sync::Arc;

impl AppState {
    pub(super) fn open_add_members(&mut self) {
        let Some(details) = self.active_group_details() else {
            return;
        };
        if !can_add_members(&self.group_controls(details)) {
            return;
        }
        self.groups.add_members = Some(AddMembers {
            chat_id: details.chat_id.clone(),
            picker: MemberPicker::default(),
        });
        self.load_contacts();
    }

    pub(super) fn submit_add_members(&mut self) {
        let Some(adding) = self
            .groups
            .add_members
            .take_if(|adding| !adding.picker.picked.is_empty())
        else {
            return;
        };
        self.groups.confirm = Some(GroupConfirm::Add {
            chat_id: adding.chat_id,
            members: adding.picker.picked,
        });
    }

    /// Dismissing an admin applies at once; making one or removing someone is confirmed first.
    pub(super) fn change_member(&mut self, member: Arc<str>, change: MemberChange) {
        let Some(details) = self.active_group_details() else {
            return;
        };
        let Some(participant) = details
            .participants
            .iter()
            .find(|participant| participant.jid == member)
        else {
            return;
        };
        if !member_change_allowed(&self.group_controls(details), participant, change) {
            return;
        }
        let confirm = GroupConfirm::Change {
            chat_id: details.chat_id.clone(),
            member,
            name: Arc::clone(&participant.display_name),
            change,
        };
        match change {
            MemberChange::Demote => self.apply_group_confirm(confirm),
            MemberChange::Promote | MemberChange::Remove => self.groups.confirm = Some(confirm),
        }
    }

    pub(super) fn confirm_group_change(&mut self) {
        if let Some(confirm) = self.groups.confirm.take() {
            self.apply_group_confirm(confirm);
        }
    }

    pub fn active_group_details(&self) -> Option<&ChatDetails> {
        self.active_details.as_ref().filter(|details| {
            details.is_group && self.active_chat_id.as_ref() == Some(&details.chat_id)
        })
    }

    /// People the Add member list offers: matches for its query who are not in the group yet.
    pub fn add_member_candidates(&self) -> Vec<Cow<'_, ChatSummary>> {
        let (Some(adding), Some(details)) = (&self.groups.add_members, self.active_group_details())
        else {
            return Vec::new();
        };
        self.people_matching(&adding.picker.query)
            .into_iter()
            .filter(|chat| {
                !details
                    .participants
                    .iter()
                    .any(|member| member.jid.as_ref() == chat.id.as_str())
            })
            .collect()
    }

    fn apply_group_confirm(&mut self, confirm: GroupConfirm) {
        match confirm {
            GroupConfirm::Add { chat_id, members } => self.add_group_members(chat_id, members),
            GroupConfirm::Change {
                chat_id,
                member,
                name,
                change,
            } => self.apply_member_change(chat_id, member, &name, change),
            GroupConfirm::ResetInvite { chat_id } => self.reset_invite_link(chat_id),
            GroupConfirm::RemoveIcon { chat_id } => self.remove_group_icon(chat_id),
            GroupConfirm::DeleteLabel { chat_id } => {
                self.write_member_label(chat_id, String::new());
            }
        }
    }

    fn add_group_members(&mut self, chat_id: ChatId, members: Vec<PickedMember>) {
        if self.demo_store.is_none() {
            self.send_feature(FeatureCommand::Group(GroupCommand::AddMembers {
                chat_id,
                members: members.into_iter().map(|member| member.id).collect(),
            }));
            return;
        }
        let names = members
            .iter()
            .map(|member| member.name.as_ref())
            .collect::<Vec<_>>()
            .join(", ");
        self.edit_demo_group(&chat_id, |details| {
            details
                .participants
                .extend(members.iter().map(new_participant));
        });
        self.push_demo_notice(&chat_id, format!("You added {names}"));
    }

    fn apply_member_change(
        &mut self,
        chat_id: ChatId,
        member: Arc<str>,
        name: &str,
        change: MemberChange,
    ) {
        if self.demo_store.is_none() {
            self.send_feature(FeatureCommand::Group(GroupCommand::ChangeMember {
                chat_id,
                member: ChatId::new(member.to_string()),
                change,
            }));
            return;
        }
        self.edit_demo_group(&chat_id, |details| match change {
            MemberChange::Remove => {
                details
                    .participants
                    .retain(|participant| participant.jid != member);
            }
            MemberChange::Promote | MemberChange::Demote => {
                if let Some(participant) = details
                    .participants
                    .iter_mut()
                    .find(|participant| participant.jid == member)
                {
                    participant.is_admin = change == MemberChange::Promote;
                }
            }
        });
        if change == MemberChange::Remove {
            self.push_demo_notice(&chat_id, format!("You removed {name}"));
        }
    }

    /// Applies an edit to a demo group's stored details and to the open info drawer.
    pub(super) fn edit_demo_group(&mut self, chat_id: &ChatId, edit: impl Fn(&mut ChatDetails)) {
        let apply = |details: &mut ChatDetails| {
            edit(details);
            details.subtitle = format!("Group · {} participants", details.participants.len());
        };
        if let Some(store) = &mut self.demo_store
            && let Some(details) = store.details_by_chat.get_mut(chat_id)
        {
            apply(details);
        }
        if let Some(details) = &mut self.active_details
            && &details.chat_id == chat_id
        {
            apply(details);
        }
    }
}

fn new_participant(member: &PickedMember) -> GroupParticipantInfo {
    GroupParticipantInfo {
        avatar_color_idx: avatar_color_index_for(member.id.as_str()),
        jid: Arc::from(member.id.as_str()),
        display_name: Arc::clone(&member.name),
        phone_display: None,
        is_admin: false,
        is_super_admin: false,
    }
}

pub const fn can_add_members(controls: &crate::backend::api::GroupControls) -> bool {
    controls.i_am_admin || controls.members_can_add
}

/// WhatsApp Web's rules for an ordinary group: only admins act on others, never on themselves,
/// and the group's creator cannot be dismissed as admin.
pub fn member_change_allowed(
    controls: &crate::backend::api::GroupControls,
    member: &GroupParticipantInfo,
    change: MemberChange,
) -> bool {
    let is_me = controls.me.as_ref() == Some(&member.jid);
    if !controls.i_am_admin || is_me {
        return false;
    }
    match change {
        MemberChange::Promote => !member.is_admin,
        MemberChange::Demote => member.is_admin && !member.is_super_admin,
        MemberChange::Remove => true,
    }
}

#[cfg(test)]
#[path = "group_members_tests.rs"]
mod tests;
