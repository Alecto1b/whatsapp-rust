use super::preferences::{ChatPrefs, NotificationPrefs, Preferences};
use super::{AppState, Message};
use crate::backend::api::{
    BlockedContact, DisappearingTimer, FeatureCommand, PrivacyCategory, PrivacyValue,
};
use crate::model::{BackendCommand, ChatId, SettingsPage};
use iced::Task;
use std::path::PathBuf;

#[derive(Debug, Clone, Default)]
pub struct AccountState {
    pub privacy: Vec<(PrivacyCategory, PrivacyValue)>,
    pub blocked: Vec<BlockedContact>,
    pub default_timer: DisappearingTimer,
    pub notifications: NotificationPrefs,
    pub chats: ChatPrefs,
    pub profile_photo: Option<PathBuf>,
    pub view_once_intro_seen: bool,
}

impl AccountState {
    pub fn privacy_value(&self, category: &PrivacyCategory) -> Option<&PrivacyValue> {
        self.privacy
            .iter()
            .find(|(known, _)| known == category)
            .map(|(_, value)| value)
    }
}

#[derive(Debug, Clone)]
pub enum AccountAction {
    LoadPrivacy,
    SetPrivacy(PrivacyCategory, PrivacyValue),
    LoadBlocked,
    Unblock(ChatId),
    SetDefaultTimer(DisappearingTimer),
    SetNotifications(NotificationPrefs),
    PickProfilePhoto,
    ProfilePhotoPicked(Option<PathBuf>),
}

fn demo_privacy() -> Vec<(PrivacyCategory, PrivacyValue)> {
    vec![
        (PrivacyCategory::Last, PrivacyValue::Contacts),
        (PrivacyCategory::Online, PrivacyValue::All),
        (PrivacyCategory::Profile, PrivacyValue::Contacts),
        (PrivacyCategory::Status, PrivacyValue::Contacts),
        (PrivacyCategory::ReadReceipts, PrivacyValue::All),
        (PrivacyCategory::GroupAdd, PrivacyValue::All),
    ]
}

async fn pick_photo() -> Option<PathBuf> {
    rfd::AsyncFileDialog::new()
        .set_title("Profile photo")
        .add_filter("Photos", &["png", "jpg", "jpeg", "webp"])
        .pick_file()
        .await
        .map(|file| file.path().to_path_buf())
}

impl AppState {
    pub(super) fn on_settings_page_opened(&mut self, page: SettingsPage) {
        match page {
            SettingsPage::Privacy => {
                let _ = self.handle_account(AccountAction::LoadPrivacy);
                self.load_blocked();
            }
            SettingsPage::Blocked => self.load_blocked(),
            SettingsPage::Developer => {
                self.refresh_local_memory_stats();
                self.send_backend(BackendCommand::RequestMemoryStats);
            }
            SettingsPage::Root
            | SettingsPage::Profile
            | SettingsPage::Account
            | SettingsPage::Chats
            | SettingsPage::MediaUploadQuality
            | SettingsPage::Notifications
            | SettingsPage::Shortcuts
            | SettingsPage::AudioDevices => {}
        }
    }

    pub(super) fn handle_account(&mut self, action: AccountAction) -> Task<Message> {
        match action {
            AccountAction::LoadPrivacy => {
                if !self.is_demo_mode() {
                    self.send_feature(FeatureCommand::LoadPrivacy);
                } else if self.account.privacy.is_empty() {
                    self.account.privacy = demo_privacy();
                }
            }
            AccountAction::SetPrivacy(category, value) => {
                if !self.is_demo_mode() {
                    self.send_feature(FeatureCommand::SetPrivacy { category, value });
                } else if let Some((_, current)) = self
                    .account
                    .privacy
                    .iter_mut()
                    .find(|(known, _)| *known == category)
                {
                    *current = value;
                }
            }
            AccountAction::LoadBlocked => self.load_blocked(),
            AccountAction::Unblock(chat_id) => {
                self.account.blocked.retain(|c| c.jid != chat_id);
                self.set_blocked(chat_id, false);
                if !self.is_demo_mode() {
                    self.send_feature(FeatureCommand::LoadBlocked);
                }
            }
            AccountAction::SetDefaultTimer(timer) => {
                if !self.is_demo_mode() {
                    self.send_feature(FeatureCommand::SetDefaultTimer(timer));
                } else {
                    self.account.default_timer = timer;
                }
            }
            AccountAction::SetNotifications(notifications) => {
                if self.account.notifications.outgoing_sounds != notifications.outgoing_sounds {
                    self.notifier.invalidate_send_tones();
                }
                self.account.notifications = notifications;
                self.save_preferences();
            }
            AccountAction::PickProfilePhoto => {
                return Task::perform(pick_photo(), |path| {
                    Message::Account(AccountAction::ProfilePhotoPicked(path))
                });
            }
            AccountAction::ProfilePhotoPicked(path) => {
                if let Some(path) = path {
                    if self.is_demo_mode() {
                        self.account.profile_photo = Some(path);
                    } else {
                        self.send_feature(FeatureCommand::SetProfilePhoto { path });
                    }
                }
            }
        }
        Task::none()
    }

    fn load_blocked(&mut self) {
        let Some(store) = &self.demo_store else {
            self.send_feature(FeatureCommand::LoadBlocked);
            return;
        };
        self.account.blocked = self
            .chats
            .iter()
            .filter(|chat| {
                store
                    .details_by_chat
                    .get(&chat.id)
                    .is_some_and(|details| details.is_blocked)
            })
            .map(|chat| BlockedContact {
                jid: chat.id.clone(),
                name: chat.title.clone(),
            })
            .collect();
    }

    /// Only live sessions persist; demo mode never touches the data directory.
    pub(super) fn save_preferences(&mut self) {
        if self.is_demo_mode() {
            return;
        }
        let preferences = Preferences {
            notifications: self.account.notifications,
            default_timer: self.account.default_timer,
            reduce_motion: self.motion.preference(),
            view_once_intro_seen: self.account.view_once_intro_seen,
            chats: self.account.chats,
        };
        if let Err(err) = preferences.save(&self.config.data_dir) {
            self.toast_error = Some(err.to_string());
        }
    }
}
