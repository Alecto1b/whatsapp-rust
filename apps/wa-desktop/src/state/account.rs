use super::preferences::{ChatPrefs, NotificationPrefs, Preferences};
use super::{AppState, Message};
use crate::backend::api::{
    BlockObservation, BlockedContact, DisappearingTimer, FeatureCommand, PrivacyCategory,
    PrivacyValue,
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
    projection: BlockProjection,
    pub(super) block_scope: Option<crate::backend::account_session::AccountSession>,
    pub default_timer: DisappearingTimer,
    pub notifications: NotificationPrefs,
    pub chats: ChatPrefs,
    pub(super) voice_speed: crate::backend::playback::PlaybackSpeed,
    pub profile_photo: Option<PathBuf>,
}

#[derive(Debug, Clone, Default)]
struct BlockProjection {
    // Bound memory to recently inspected contacts; never persist or reuse
    // a metadata flag for a different account/connection after reconnect.
    session: Option<crate::backend::account_session::AccountSession>,
    epoch: u64,
    mutation: bool,
    rows: std::collections::VecDeque<(ChatId, Option<bool>)>,
}
impl BlockProjection {
    fn use_session(&mut self, session: &crate::backend::account_session::AccountSession) {
        if self.session.as_ref() != Some(session) {
            *self = Self {
                session: Some(session.clone()),
                ..Default::default()
            };
        }
    }
    fn begin_change(
        &mut self,
        session: &crate::backend::account_session::AccountSession,
    ) -> Option<u64> {
        self.use_session(session);
        if self.mutation {
            return None;
        }
        self.epoch = self.epoch.checked_add(1)?;
        self.rows.clear(); // A PN or LID may be an alias of any cached row.
        self.mutation = true;
        Some(self.epoch)
    }
    fn permits(&mut self, source: BlockObservation, chat: &ChatId) -> bool {
        match source {
            BlockObservation::Read(epoch) => {
                !self.mutation
                    && epoch == self.epoch
                    && self.rows.iter().any(|(k, v)| k == chat && v.is_none())
            }
            BlockObservation::Mutation(epoch) if self.mutation && epoch == self.epoch => {
                self.mutation = false;
                true
            }
            _ => false,
        }
    }
    fn put(
        &mut self,
        session: &crate::backend::account_session::AccountSession,
        chat: &ChatId,
        result: Option<bool>,
    ) {
        self.use_session(session);
        self.rows.retain(|(k, _)| k != chat);
        if self.rows.len() == 64 {
            self.rows.pop_front();
        }
        self.rows.push_back((chat.clone(), result));
    }
    fn get(
        &self,
        session: &crate::backend::account_session::AccountSession,
        chat: &ChatId,
    ) -> Option<Option<bool>> {
        if self.session.as_ref() != Some(session) {
            return None;
        }
        self.rows
            .iter()
            .find_map(|(k, v)| (k == chat).then_some(*v))
    }
}
impl AccountState {
    pub(super) fn from_preferences(preferences: Preferences) -> Self {
        Self {
            notifications: preferences.notifications,
            default_timer: preferences.default_timer,
            chats: preferences.chats,
            voice_speed: preferences.voice_speed,
            ..Self::default()
        }
    }

    pub(super) fn forget_block_observations(&mut self) {
        self.block_scope = None;
        self.projection = BlockProjection::default();
    }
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
    RetryBlocked(u64),
    CheckBlockStatus(ChatId),
    Unblock { ticket: u64, chat_id: ChatId },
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
    pub(super) fn on_settings_page_opened(&mut self, page: SettingsPage, entered: bool) {
        match page {
            SettingsPage::Privacy => {
                let _ = self.handle_account(AccountAction::LoadPrivacy);
                let renewed = self.refresh_block_entry(None);
                self.load_blocked(renewed || entered);
            }
            SettingsPage::Blocked => {
                let renewed = self.refresh_block_entry(None);
                self.load_blocked(renewed || entered);
            }
            SettingsPage::Developer => {
                self.refresh_local_memory_stats();
                self.send_backend(BackendCommand::RequestMemoryStats);
            }
            SettingsPage::Root
            | SettingsPage::Profile
            | SettingsPage::Account
            | SettingsPage::Chats
            | SettingsPage::Wallpaper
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
            AccountAction::LoadBlocked => {
                let renewed = self.refresh_block_entry(None);
                self.load_blocked(renewed);
            }
            AccountAction::RetryBlocked(ticket) => self.retry_blocked(ticket),
            AccountAction::CheckBlockStatus(chat) => {
                self.refresh_block_entry(Some(&chat));
                self.request_current_block(chat);
            }
            AccountAction::Unblock { ticket, chat_id } => {
                // A queued click must not operate on a refreshed or different account's list.
                if self.blocked_action_ticket() != Some(ticket)
                    || !self
                        .account
                        .blocked
                        .contacts()
                        .iter()
                        .any(|c| c.jid == chat_id)
                {
                    return Task::none();
                }
                if self.is_demo_mode() {
                    self.account.blocked.remove_local(&chat_id);
                }
                // Carry the rendered list's receipt into the command; do not
                // replace it with a new receipt after the first validity check.
                self.set_blocked_scoped(chat_id, false, self.account.block_scope.clone());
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

    pub(super) fn connected_block_scope(
        &self,
    ) -> Option<crate::backend::account_session::AccountSession> {
        let AuthState::Connected { self_jid, .. } = &self.auth else {
            return None;
        };
        self.backend.as_ref()?.account_session.snapshot(self_jid)
    }

    pub(crate) fn observed_current_block(&self, chat: &ChatId) -> Option<bool> {
        self.account
            .projection
            .get(&self.connected_block_scope()?, chat)
            .flatten()
    }
    pub(super) fn block_epoch(&self) -> Option<u64> {
        (!self.account.projection.mutation).then_some(self.account.projection.epoch)
    }
    pub(super) fn begin_block_change(
        &mut self,
        session: &crate::backend::account_session::AccountSession,
    ) -> Option<u64> {
        self.account.projection.begin_change(session)
    }
    // Entering a screen never confirms an unacknowledged mutation. Retire
    // its epoch and perform a new authoritative read instead. The command
    // bridge handles mutation commands serially before later reads. Group
    // playback still requires its own fresh, sender-bound authorization.
    fn refresh_block_entry(&mut self, retry: Option<&ChatId>) -> bool {
        let Some(session) = self.connected_block_scope() else {
            return false;
        };
        let p = &mut self.account.projection;
        p.use_session(&session);
        let abandoned_change = p.mutation;
        let abandoned_read = retry.is_some_and(|chat| p.get(&session, chat) == Some(None));
        if abandoned_change || abandoned_read {
            let Some(next) = p.epoch.checked_add(1) else {
                return false;
            };
            p.epoch = next;
            p.rows.clear();
            p.mutation = false;
            if abandoned_change {
                self.account.block_scope = None;
                self.account.blocked.disconnect();
            }
        }
        abandoned_change
    }
    pub(super) fn request_current_block(&mut self, chat: ChatId) {
        if self.is_demo_mode() {
            return;
        }
        self.refresh_block_entry(None); // rekey even when the new chat is a group
        if chat.is_group() || chat.is_newsletter() {
            return;
        }
        let Some(session) = self.connected_block_scope() else {
            return;
        };
        self.account.projection.use_session(&session);
        if self.account.projection.mutation
            || self.account.projection.get(&session, &chat) == Some(None)
        {
            return;
        }
        // A prior success is not a fresh read. Opening the drawer or reselecting
        // this chat invalidates it even if the command queue is full.
        self.account.projection.rows.retain(|(k, _)| k != &chat);
        if self.backend.as_ref().is_some_and(|b| {
            b.try_send(BackendCommand::Feature(Box::new(
                FeatureCommand::CheckBlockState {
                    epoch: self.account.projection.epoch,
                    session: session.clone(),
                    chat_id: chat.clone(),
                },
            )))
        }) {
            self.account.projection.put(&session, &chat, None);
        }
    }
    pub(super) fn accept_block_check(
        &mut self,
        session: crate::backend::account_session::AccountSession,
        chat: ChatId,
        blocked: Option<bool>,
        source: BlockObservation,
    ) {
        // On logout, retry or account swap this may arrive after a new screen renders.
        if self.connected_block_scope().as_ref() != Some(&session) {
            return;
        }
        if self.account.projection.session.as_ref() != Some(&session)
            || !self.account.projection.permits(source, &chat)
        {
            return;
        }
        // A mutation may have used the alternate PN/LID ID. Refresh the visible
        // row independently; never copy a permission to a guessed alias.
        if matches!(source, BlockObservation::Mutation(_))
            && let Some(active) = self.active_chat_id.clone()
            && (active != chat || blocked.is_none())
        {
            self.request_current_block(active);
        }
        let Some(blocked) = blocked else {
            if matches!(source, BlockObservation::Read(_))
                && self.account.projection.get(&session, &chat) == Some(None)
            {
                self.account.projection.rows.retain(|(k, _)| k != &chat);
            }
            return;
        };
        self.account.projection.put(&session, &chat, Some(blocked));
        if blocked {
            // A positive observation can name a PN/LID alias of an active
            // sender. Without a verified identity mapping, conservatively
            // invalidate only the automatic chain (never stop manual playback).
            self.voice_sequence.disarm();
        }
        if let Some(d) = &mut self.active_details
            && d.chat_id == chat
        {
            d.is_blocked = blocked;
        }
    }
    pub(crate) fn blocked_display_phase(&self) -> BlockedPhase {
        let phase = self.account.blocked.phase();
        if phase == BlockedPhase::Ready && self.blocked_action_ticket().is_none() {
            BlockedPhase::Failed
        } else {
            phase
        }
    }
    pub(crate) fn blocked_action_ticket(&self) -> Option<u64> {
        if self.demo_store.is_some()
            || self
                .account
                .block_scope
                .as_ref()
                .is_some_and(|s| self.connected_block_scope().as_ref() == Some(s))
        {
            self.account.blocked.ready_ticket()
        } else {
            None
        }
    }

    pub(super) fn update_blocked_session(&mut self, auth: &AuthState) {
        match auth {
            AuthState::Connected { self_jid, .. } => self.account.blocked.set_owner(self_jid),
            AuthState::LoggedOut { .. } | AuthState::NeedsPairing { .. } => {
                self.account.blocked.reset()
            }
            _ => self.account.blocked.disconnect(),
        }
    }

    pub(super) fn reload_visible_blocklist(&mut self) {
        if self.nav_tab == crate::model::NavTab::Settings
            && matches!(
                self.settings_page,
                SettingsPage::Privacy | SettingsPage::Blocked
            )
            && (self.account.blocked.phase() != BlockedPhase::Ready
                || self.blocked_action_ticket().is_none())
        {
            self.load_blocked(false);
        }
    }

    fn retry_blocked(&mut self, ticket: u64) {
        // Only the control for the currently displayed request may supersede
        // it. A second queued click for the old button does not flood reads.
        if ticket != self.account.blocked.request_ticket()
            || !matches!(
                self.blocked_display_phase(),
                BlockedPhase::Loading | BlockedPhase::Failed
            )
        {
            return;
        }
        self.refresh_block_entry(None);
        self.load_blocked(true);
    }

    fn load_blocked(&mut self, force_refresh: bool) {
        let scope = self.connected_block_scope();
        if !force_refresh
            && self.account.blocked.phase() == BlockedPhase::Loading
            && self.account.block_scope == scope
        {
            return;
        }
        self.account.block_scope = scope.clone();
        let ticket = self.account.blocked.begin();
        let Some(store) = &self.demo_store else {
            let Some(session) = scope else {
                self.account.blocked.finish(ticket, None);
                return;
            };
            let queued = self.backend.as_ref().is_some_and(|backend| {
                backend.try_send(BackendCommand::Feature(Box::new(
                    FeatureCommand::LoadBlocked { ticket, session },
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
            voice_speed: self.account.voice_speed,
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
        let FeatureCommand::LoadBlocked { ticket, .. } = *command else {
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
    fn change_invalidates_alias_and_older_pending_reads_without_guessing_identity() {
        use crate::backend::account_session::AccountSession;
        let scope = AccountSession::Fixture {
            owner: "A".into(),
            generation: 1,
        };
        let pn = ChatId::from("15550100001@s.whatsapp.net");
        let lid = ChatId::from("10001@lid");
        let mut p = BlockProjection::default();
        p.put(&scope, &pn, Some(false));
        p.put(&scope, &lid, None);
        let old = p.epoch;
        let epoch = p.begin_change(&scope).unwrap();
        assert_eq!(p.get(&scope, &pn), None);
        assert!(!p.permits(BlockObservation::Read(old), &lid));
        assert!(p.permits(BlockObservation::Mutation(epoch), &lid));
        p.put(&scope, &lid, Some(true));
        assert_eq!(p.get(&scope, &pn), None);
        assert!(!p.permits(BlockObservation::Read(old), &pn));
    }

    #[test]
    fn missing_mutation_reply_reopen_reconciles_and_group_rekeys_on_reconnect() {
        use crate::backend::account_session::AccountSession;
        use crate::model::DemoMode;
        let mut s = demo_state_with("lost-block-reply", ThemeMode::Dark, true);
        s.config.demo_mode = DemoMode::Live;
        s.demo_store = None;
        s.auth = AuthState::Connected {
            self_jid: "A".into(),
            self_name: String::new(),
            self_about: String::new(),
        };
        let (b, commands) =
            BackendHandle::with_command_receiver(&temp_dir("lost-block-tests")).unwrap();
        b.account_session.fixture("A".into(), 1);
        s.backend = Some(b.clone());
        let t = AccountSession::Fixture {
            owner: "A".into(),
            generation: 1,
        };
        let chat = ChatId::from("10001@lid");
        let old = s.begin_block_change(&t).unwrap();
        s.request_current_block(chat.clone());
        let BackendCommand::Feature(cmd) = commands.try_recv().unwrap() else {
            panic!("fresh read")
        };
        let FeatureCommand::CheckBlockState { epoch, session, .. } = *cmd else {
            panic!("fresh check")
        };
        assert!(epoch > old);
        s.accept_block_check(
            t.clone(),
            chat.clone(),
            Some(false),
            BlockObservation::Mutation(old),
        );
        assert_eq!(s.observed_current_block(&chat), None);
        s.accept_block_check(
            session,
            chat.clone(),
            Some(true),
            BlockObservation::Read(epoch),
        );
        assert_eq!(s.observed_current_block(&chat), Some(true));
        let retired = s.begin_block_change(&t).unwrap();
        b.account_session.fixture("A".into(), 2);
        s.request_current_block(ChatId::from("123@g.us"));
        assert_eq!(s.block_epoch(), Some(0));
        assert!(commands.try_recv().is_err());
        s.accept_block_check(
            t,
            chat.clone(),
            Some(false),
            BlockObservation::Mutation(retired),
        );
        assert_eq!(s.observed_current_block(&chat), None);
    }

    #[test]
    fn delayed_block_confirmation_never_rewrites_reconnected_or_other_account_ui() {
        use crate::backend::account_session::AccountSession;
        let mut s = demo_state_with("block-confirm-session", ThemeMode::Dark, true);
        s.demo_store = None;
        let chat = s
            .active_details
            .as_ref()
            .expect("fixture details")
            .chat_id
            .clone();
        s.active_details.as_mut().unwrap().is_blocked = false;
        s.auth = AuthState::Connected {
            self_jid: "A".into(),
            self_name: "".into(),
            self_about: "".into(),
        };
        let (b, _commands) =
            BackendHandle::with_command_receiver(&temp_dir("block-confirm-owner")).unwrap();
        b.account_session.fixture("A".into(), 2);
        s.backend = Some(b.clone());
        let fixture = |who: &str, generation| AccountSession::Fixture {
            owner: who.into(),
            generation,
        };
        for stale in [fixture("A", 1), fixture("B", 2)] {
            s.accept_block_check(stale, chat.clone(), Some(true), BlockObservation::Read(0));
            assert!(!s.active_details.as_ref().unwrap().is_blocked);
            assert_eq!(s.observed_current_block(&chat), None);
        }
        s.account.projection.put(&fixture("A", 2), &chat, None);
        s.accept_block_check(
            fixture("A", 2),
            chat.clone(),
            Some(true),
            BlockObservation::Read(0),
        );
        assert!(s.active_details.as_ref().unwrap().is_blocked);
        b.account_session.fixture("A".into(), 3);
        s.accept_block_check(
            fixture("A", 2),
            chat.clone(),
            Some(false),
            BlockObservation::Read(0),
        );
        assert_eq!(s.observed_current_block(&chat), None);
        assert!(s.active_details.as_ref().unwrap().is_blocked);
    }

    #[test]
    fn list_reentry_or_explicit_retry_supersedes_a_lost_full_list_reply() {
        let mut s = demo_state_with("lost-full-blocklist", ThemeMode::Dark, true);
        s.demo_store = None;
        s.config.demo_mode = crate::model::DemoMode::Live;
        s.auth = AuthState::Connected {
            self_jid: "A".into(),
            self_name: String::new(),
            self_about: String::new(),
        };
        let (b, queue) =
            BackendHandle::with_command_receiver(&temp_dir("lost-full-blocklist")).unwrap();
        b.account_session.fixture("A".into(), 1);
        s.backend = Some(b);
        let ticket = || {
            let BackendCommand::Feature(c) = queue.try_recv().unwrap() else {
                panic!("read")
            };
            let FeatureCommand::LoadBlocked { ticket, .. } = *c else {
                panic!("list")
            };
            ticket
        };
        s.load_blocked(false);
        let lost = ticket();
        s.retry_blocked(lost);
        let fresh = ticket();
        assert_ne!(lost, fresh);
        s.retry_blocked(lost);
        assert!(queue.try_recv().is_err());
        finish(&mut s, lost, Some(vec![]));
        assert_eq!(s.account.blocked.phase(), BlockedPhase::Loading);
        s.on_settings_page_opened(SettingsPage::Blocked, false);
        assert!(queue.try_recv().is_err());
        s.on_settings_page_opened(SettingsPage::Blocked, true);
        let reopened = ticket();
        assert_ne!(reopened, fresh);
        finish(&mut s, fresh, None);
        assert_eq!(s.blocked_action_ticket(), None);
        finish(&mut s, reopened, Some(vec![]));
        assert_eq!(s.blocked_action_ticket(), Some(reopened));
    }

    #[test]
    fn blocklist_navigation_waits_for_the_matching_backend_reply_even_across_logout() {
        let mut state = demo_state_with("blocklist-load-ui", ThemeMode::Dark, true);
        state.demo_store = None;
        let dir = temp_dir("blocklist-load-backend");
        let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
        state.auth = AuthState::Connected {
            self_jid: Arc::from("test-owner"),
            self_name: String::new(),
            self_about: String::new(),
        };
        backend.account_session.fixture(Arc::from("test-owner"), 1);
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
