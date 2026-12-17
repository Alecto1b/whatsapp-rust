//! Changing and removing a group's icon, with WhatsApp Web's rules and notices.

use super::group_info::can_edit_info;
use super::groups::{GroupAction, GroupConfirm};
use super::{AppState, Message};
use crate::backend::api::{FeatureCommand, GroupCommand, GroupControls, IconError};
use crate::model::{BackendCommand, ChatId};
use iced::Task;
use std::path::PathBuf;

/// Whoever may edit the group info may change its icon, except in a community's
/// announcement group, which wears the community's icon.
pub const fn can_change_icon(controls: &GroupControls) -> bool {
    controls.me.is_some() && !controls.community_announcements && can_edit_info(controls)
}

async fn pick_icon() -> Option<PathBuf> {
    rfd::AsyncFileDialog::new()
        .set_title("Group icon")
        .add_filter("Photos", &["png", "jpg", "jpeg", "gif", "webp"])
        .pick_file()
        .await
        .map(|file| file.path().to_path_buf())
}

impl AppState {
    pub fn group_icon_pending(&self, chat_id: &ChatId) -> bool {
        self.groups.pending_icons.contains(chat_id)
    }

    fn changeable_icon_chat(&self) -> Option<ChatId> {
        self.active_group_details()
            .filter(|details| can_change_icon(&self.group_controls(details)))
            .map(|details| details.chat_id.clone())
            .filter(|chat_id| !self.group_icon_pending(chat_id))
    }

    /// Whether a group request is on screen as a spinner.
    pub(super) fn group_work_pending(&self) -> bool {
        !self.groups.pending_icons.is_empty() || self.join_answer_pending()
    }

    pub(super) fn pick_group_icon(&mut self) -> Task<Message> {
        let Some(chat_id) = self.changeable_icon_chat() else {
            return Task::none();
        };
        Task::perform(pick_icon(), move |path| {
            Message::Groups(GroupAction::IconPicked(chat_id.clone(), path))
        })
    }

    /// Dropped when the chat was switched or the right was lost while the file dialog was open.
    pub(super) fn group_icon_picked(&mut self, chat_id: ChatId, path: Option<PathBuf>) {
        let Some(path) = path else {
            return;
        };
        if self.changeable_icon_chat().as_ref() == Some(&chat_id) {
            self.write_group_icon(chat_id, Some(path));
        }
    }

    pub(super) fn ask_remove_group_icon(&mut self) {
        if let Some(chat_id) = self.changeable_icon_chat() {
            self.groups.confirm = Some(GroupConfirm::RemoveIcon { chat_id });
        }
    }

    pub(super) fn remove_group_icon(&mut self, chat_id: ChatId) {
        if self.changeable_icon_chat().as_ref() == Some(&chat_id) {
            self.write_group_icon(chat_id, None);
        }
    }

    fn write_group_icon(&mut self, chat_id: ChatId, path: Option<PathBuf>) {
        let removed = path.is_none();
        if self.demo_store.is_some() {
            self.show_demo_icon(&chat_id, path);
            self.group_icon_answered(chat_id, removed, Ok(()));
            return;
        }
        let command =
            BackendCommand::Feature(Box::new(FeatureCommand::Group(GroupCommand::SetIcon {
                chat_id: chat_id.clone(),
                path,
            })));
        if !self
            .backend
            .as_ref()
            .is_some_and(|backend| backend.try_send(command))
        {
            self.group_icon_answered(chat_id, removed, Err(IconError::Failed));
            return;
        }
        self.groups.pending_icons.insert(chat_id);
        self.toast_error = Some(
            if removed {
                "Removing group icon"
            } else {
                "Setting group icon"
            }
            .to_string(),
        );
    }

    fn show_demo_icon(&mut self, chat_id: &ChatId, path: Option<PathBuf>) {
        let notice = if path.is_some() {
            "You changed this group's icon"
        } else {
            "You deleted this group's icon"
        };
        if let Some(chat) = self.chats.iter_mut().find(|chat| &chat.id == chat_id) {
            chat.avatar_path = path;
        }
        self.push_demo_notice(chat_id, notice.to_string());
    }

    pub(super) fn group_icon_answered(
        &mut self,
        chat_id: ChatId,
        removed: bool,
        result: Result<(), IconError>,
    ) {
        self.groups.pending_icons.remove(&chat_id);
        let notice = match (result, removed) {
            (Ok(()), false) => "Group icon set",
            (Ok(()), true) => "Group icon removed",
            (Err(IconError::TooSmall), _) => {
                "This photo is too small. Please select a photo with height and width of at least 192 pixels."
            }
            (Err(IconError::Failed), false) => "Couldn't set group icon.",
            (Err(IconError::Failed), true) => "Couldn't remove group icon.",
        };
        self.toast_error = Some(notice.to_string());
    }
}

#[cfg(test)]
#[path = "group_icon_tests.rs"]
mod tests;
