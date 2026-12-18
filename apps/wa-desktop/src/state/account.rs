use super::preferences::{ChatPrefs, NotificationPrefs, Preferences};
use super::{AppState, Message};
use crate::backend::api::{
    BlockedContact, DisappearingTimer, FeatureCommand, PrivacyCategory, PrivacyValue,
};
use crate::model::{AuthState, BackendCommand, ChatId, SettingsPage};
use iced::Task;
use std::path::PathBuf;

mod blocked_contacts;
pub use blocked_contacts::{BlockedContacts, BlockedPhase};

#[derive(Debug, Clone, Default)]
pub struct AccountState {
    pub privacy: Vec<(PrivacyCategory, PrivacyValue)>,
    pub blocked: BlockedContacts,
    pub default_timer: DisappearingTimer,
    pub notifications: NotificationPrefs,
    pub chats: ChatPrefs,
    pub profile_photo: Option<PathBuf>,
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
                self.load_blocked(false);
            }
            SettingsPage::Blocked => self.load_blocked(false),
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
            AccountAction::LoadBlocked => self.load_blocked(false),
            AccountAction::Unblock(chat_id) => {
                self.account.blocked.remove_local(&chat_id);
                self.set_blocked(chat_id, false);
                if !self.is_demo_mode() {
                    self.load_blocked(true);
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

    pub(super) fn update_blocked_session(&mut self, auth: &AuthState) {
        match auth {
            AuthState::Connected { self_jid, .. } => self.account.blocked.set_owner(self_jid),
            AuthState::LoggedOut { .. } | AuthState::NeedsPairing { .. } => {
                self.account.blocked.reset()
            }
            _ => {}
        }
    }

    fn load_blocked(&mut self, force_refresh: bool) {
        if !force_refresh && self.account.blocked.phase() == BlockedPhase::Loading {
            return;
        }
        let ticket = self.account.blocked.begin();
        let Some(store) = &self.demo_store else {
            let queued = self.backend.as_ref().is_some_and(|backend| {
                backend.try_send(BackendCommand::Feature(Box::new(
                    FeatureCommand::LoadBlocked { ticket },
                )))
            });
            if !queued {
                self.account.blocked.finish(ticket, None);
            }
            return;
        };
        let contacts = self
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
        self.account.blocked.finish(ticket, Some(contacts));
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
            chats: self.account.chats,
        };
        if let Err(err) = preferences.save(&self.config.data_dir) {
            self.toast_error = Some(err.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::BackendHandle;
    use crate::backend::api::FeatureEvent;
    use crate::backend::test_support::temp_dir;
    use crate::model::{BackendEvent, ThemeMode};
    use crate::views::test_support::demo_state_with;
    use std::sync::Arc;

    fn load(state: &mut AppState, commands: &async_channel::Receiver<BackendCommand>) -> u64 {
        let _ = state.update(Message::Account(AccountAction::LoadBlocked));
        let BackendCommand::Feature(command) = commands.try_recv().expect("load command") else {
            panic!("expected feature command");
        };
        let FeatureCommand::LoadBlocked { ticket } = *command else {
            panic!("expected blocklist command");
        };
        ticket
    }

    fn finish(state: &mut AppState, ticket: u64, contacts: Option<Vec<BlockedContact>>) {
        let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::Feature(
            Box::new(FeatureEvent::BlockedLoaded { ticket, contacts }),
        ))));
    }

    #[test]
    fn blocklist_navigation_waits_for_the_matching_backend_reply_even_across_logout() {
        let mut state = demo_state_with("blocklist-load-ui", ThemeMode::Dark, true);
        state.demo_store = None;
        let dir = temp_dir("blocklist-load-backend");
        let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
        state.backend = Some(backend);
        assert_eq!(state.account.blocked.phase(), BlockedPhase::NotRequested);

        let pending = load(&mut state, &commands);
        assert_eq!(state.account.blocked.phase(), BlockedPhase::Loading);
        let _ = state.update(Message::Account(AccountAction::LoadBlocked));
        assert!(commands.try_recv().is_err());
        finish(&mut state, pending, None);
        assert_eq!(state.account.blocked.phase(), BlockedPhase::Failed);

        let retry = load(&mut state, &commands);
        finish(&mut state, retry, Some(Vec::new()));
        assert_eq!(state.account.blocked.phase(), BlockedPhase::Ready);
        assert!(state.account.blocked.contacts().is_empty());

        let populated = load(&mut state, &commands);
        let row = BlockedContact {
            jid: ChatId::from("15550100001@s.whatsapp.net"),
            name: Arc::from("Synthetic contact"),
        };
        finish(&mut state, populated, Some(vec![row.clone()]));
        assert_eq!(state.account.blocked.phase(), BlockedPhase::Ready);
        assert_eq!(state.account.blocked.contacts(), std::slice::from_ref(&row));

        let previous_session = load(&mut state, &commands);
        assert_eq!(state.account.blocked.contacts(), std::slice::from_ref(&row));
        let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::AuthChanged(
            AuthState::LoggedOut {
                reason: String::new(),
            },
        ))));
        finish(&mut state, previous_session, Some(vec![row]));
        assert_eq!(state.account.blocked.phase(), BlockedPhase::NotRequested);
        assert!(state.account.blocked.contacts().is_empty());
    }
}
