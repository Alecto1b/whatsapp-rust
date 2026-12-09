//! WhatsApp Web's Group permissions drawer: what members may do and whether joiners need approval.

use super::AppState;
use crate::backend::api::{FeatureCommand, GroupCommand, GroupSetting};
use crate::model::{ChatId, RightDrawerMode};

impl AppState {
    pub(super) fn open_group_permissions(&mut self) {
        if self
            .active_group_details()
            .is_some_and(|details| self.group_controls(details).i_am_admin)
        {
            self.right_drawer = RightDrawerMode::GroupPermissions;
        }
    }

    /// Applied at once so the switch moves; a refused write puts it back, and a live group's next
    /// metadata refresh has the last word.
    pub(super) fn set_group_setting(&mut self, setting: GroupSetting, on: bool) {
        let Some(details) = self.active_group_details() else {
            return;
        };
        let controls = self.group_controls(details);
        if !controls.i_am_admin || setting.is_on(&controls) == on {
            return;
        }
        let chat_id = details.chat_id.clone();
        self.groups
            .controls
            .insert(chat_id.clone(), setting.applied(controls, on));
        if self.demo_store.is_none() {
            self.send_feature(FeatureCommand::Group(GroupCommand::SetSetting {
                chat_id,
                setting,
                on,
            }));
            return;
        }
        self.push_demo_notice(&chat_id, setting_notice(setting, on).to_string());
    }

    /// A switch only moves when it was off, so the value before the refused change is `!on`.
    pub(super) fn group_setting_failed(
        &mut self,
        chat_id: ChatId,
        setting: GroupSetting,
        on: bool,
    ) {
        if let Some(controls) = self.groups.controls.get(&chat_id).cloned() {
            self.groups
                .controls
                .insert(chat_id, setting.applied(controls, !on));
        }
    }
}

const fn setting_notice(setting: GroupSetting, on: bool) -> &'static str {
    match (setting, on) {
        (GroupSetting::EditInfo, true) => {
            "You changed the settings so all members can edit the group settings"
        }
        (GroupSetting::EditInfo, false) => {
            "You changed the settings so only admins can edit the group settings"
        }
        (GroupSetting::SendMessages, true) => {
            "You changed this group's settings to allow all members to send messages to this group"
        }
        (GroupSetting::SendMessages, false) => {
            "You allowed only admins to send messages to this group"
        }
        (GroupSetting::AddMembers, true) => {
            "You changed this group's setting to allow all members to add others to this group."
        }
        (GroupSetting::AddMembers, false) => {
            "You changed this group's setting to allow only admins to add others to this group."
        }
        (GroupSetting::ApproveMembers, true) => "You turned on admin approval to join this group",
        (GroupSetting::ApproveMembers, false) => "You turned off admin approval to join this group",
    }
}

#[cfg(test)]
#[path = "group_permissions_tests.rs"]
mod tests;
