//! Locked chats. They live apart from `AppState::chats`, so every list, count and picker built
//! from that leaves them out without asking.

use super::{AppState, COMPOSER_ID, Message, sort_chats};
use crate::backend::api::ContactEntry;
use crate::backend::chat_lock::{ChatLockSettings, ChatLockSnapshot, LockCheck, SecretCode};
use crate::model::{
    AuthState, BackendCommand, ChatId, ChatSummary, DemoMode, NavTab, SettingsPage,
};
use iced::Task;
use std::collections::HashSet;

pub const SECRET_CODE_ID: &str = "chat-lock-code";

/// How far the secret code has opened the locked chats.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Unlock {
    #[default]
    Locked,
    /// Lasts while the locked chats drawer stays open.
    Folder,
    /// The code was typed into chat search; lasts while it stays there.
    Search(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prompt {
    /// No secret code has reached this device, so nothing can be opened.
    Setup,
    Enter {
        code: String,
        wrong: bool,
        /// The chat the user was heading to.
        open_chat: Option<ChatId>,
    },
}

#[derive(Debug, Default)]
pub struct ChatLock {
    check: LockCheck,
    chats: Vec<ChatSummary>,
    /// Every address of a locked chat, a superset of the ids in `chats`.
    jids: HashSet<ChatId>,
    settings: ChatLockSettings,
    unlock: Unlock,
    pub prompt: Option<Prompt>,
    pub search: String,
}

impl ChatLock {
    /// A live account starts unchecked. Demo data has no account to read locks from.
    pub(super) fn for_mode(mode: DemoMode) -> Self {
        Self {
            check: match mode {
                DemoMode::Live => LockCheck::Checking,
                DemoMode::DemoChats | DemoMode::DemoPairing => LockCheck::Verified,
            },
            ..Self::default()
        }
    }

    pub fn check(&self) -> LockCheck {
        self.check
    }

    /// A check that already passed stands.
    pub(super) fn note_check_failed(&mut self) {
        if self.check == LockCheck::Checking {
            self.check = LockCheck::Failed;
        }
    }

    pub fn chats(&self) -> &[ChatSummary] {
        &self.chats
    }

    pub fn holds(&self, chat_id: &ChatId) -> bool {
        self.jids.contains(chat_id)
    }

    pub fn is_unlocked(&self) -> bool {
        self.unlock != Unlock::Locked
    }

    /// Holds a chat that may not be shown or opened right now.
    pub fn seals(&self, chat_id: &ChatId) -> bool {
        !self.is_unlocked() && self.holds(chat_id)
    }

    /// Whether the chat list offers the Locked chats row. With the row hidden on the phone,
    /// only searching for the secret code brings it up.
    pub fn shows_entry(&self, plain_list: bool) -> bool {
        !self.chats.is_empty()
            && (matches!(self.unlock, Unlock::Search(_))
                || (plain_list && !self.settings.hide_entry))
    }
}

#[derive(Debug, Clone)]
pub enum ChatLockAction {
    OpenFolder,
    CodeChanged(String),
    Submit,
    CodeChecked {
        code: String,
        matches: bool,
    },
    SearchChecked {
        query: String,
        matches: bool,
    },
    Cancel,
    SearchChanged(String),
    CloseFolder,
    /// Reads the account's locks again after that failed.
    Retry,
}

/// The verifier is deliberately slow, so it runs off the UI thread.
async fn verify(secret: SecretCode, code: String) -> bool {
    tokio::task::spawn_blocking(move || secret.matches(&code))
        .await
        .unwrap_or(false)
}

async fn check_code(secret: SecretCode, code: String) -> ChatLockAction {
    let matches = verify(secret, code.clone()).await;
    ChatLockAction::CodeChecked { code, matches }
}

async fn check_search(secret: SecretCode, query: String) -> ChatLockAction {
    let matches = verify(secret, query.clone()).await;
    ChatLockAction::SearchChecked { query, matches }
}

impl AppState {
    pub(super) fn handle_chat_lock(&mut self, action: ChatLockAction) -> Task<Message> {
        match action {
            ChatLockAction::OpenFolder => {
                if !self.chat_lock.is_unlocked() {
                    return self.ask_secret_code(None);
                }
                self.show_locked_folder();
            }
            ChatLockAction::CodeChanged(value) => {
                if let Some(Prompt::Enter { code, wrong, .. }) = &mut self.chat_lock.prompt {
                    *code = value;
                    *wrong = false;
                }
            }
            ChatLockAction::Submit => {
                if let Some(Prompt::Enter { code, .. }) = &self.chat_lock.prompt
                    && !code.is_empty()
                    && let Some(secret) = &self.chat_lock.settings.secret_code
                {
                    return Task::perform(
                        check_code(secret.clone(), code.clone()),
                        Message::ChatLock,
                    );
                }
            }
            ChatLockAction::CodeChecked { code, matches } => {
                return self.finish_code_check(&code, matches);
            }
            ChatLockAction::SearchChecked { query, matches } => {
                if matches && self.search_query == query {
                    self.chat_lock.unlock = Unlock::Search(query);
                }
            }
            ChatLockAction::Cancel => self.chat_lock.prompt = None,
            ChatLockAction::SearchChanged(query) => self.chat_lock.search = query,
            ChatLockAction::CloseFolder => {
                return self.update(Message::SelectNavTab(NavTab::Chats));
            }
            ChatLockAction::Retry => {
                // Offline, the read can only be reached by connecting again.
                self.send_backend(if matches!(self.auth, AuthState::Disconnected { .. }) {
                    BackendCommand::Reconnect
                } else {
                    BackendCommand::RetryChatLockRead
                });
            }
        }
        Task::none()
    }

    /// Nothing from a chat may reach the screen, a notification or a badge while this holds,
    /// since a locked one cannot yet be told apart.
    pub(crate) fn chats_withheld(&self) -> bool {
        self.chat_lock.check != LockCheck::Verified
    }

    /// With the entry point hidden, the code typed into chat search is the way in.
    pub(super) fn check_search_for_code(&self) -> Task<Message> {
        let settings = &self.chat_lock.settings;
        match &settings.secret_code {
            Some(secret) if settings.hide_entry && !self.search_query.is_empty() => Task::perform(
                check_search(secret.clone(), self.search_query.clone()),
                Message::ChatLock,
            ),
            _ => Task::none(),
        }
    }

    pub(super) fn ask_secret_code(&mut self, open_chat: Option<ChatId>) -> Task<Message> {
        self.popup = crate::model::Popup::None;
        self.chat_lock.prompt = Some(match self.chat_lock.settings.secret_code {
            Some(_) => Prompt::Enter {
                code: String::new(),
                wrong: false,
                open_chat,
            },
            None => Prompt::Setup,
        });
        iced::widget::operation::focus(SECRET_CODE_ID)
    }

    fn finish_code_check(&mut self, checked: &str, matches: bool) -> Task<Message> {
        let Some(Prompt::Enter {
            code,
            wrong,
            open_chat,
        }) = &mut self.chat_lock.prompt
        else {
            return Task::none();
        };
        if code != checked {
            return Task::none();
        }
        if !matches {
            *wrong = true;
            return Task::none();
        }
        let open_chat = open_chat.take();
        self.chat_lock.prompt = None;
        self.show_locked_folder();
        let Some(chat_id) = open_chat else {
            return Task::none();
        };
        self.handle_select_chat(chat_id);
        iced::widget::operation::focus(COMPOSER_ID)
    }

    fn show_locked_folder(&mut self) {
        self.chat_lock.unlock = Unlock::Folder;
        self.chat_lock.search.clear();
        self.search_query.clear();
        self.nav_tab = NavTab::LockedChats;
        self.popup = crate::model::Popup::None;
        self.settings_page = SettingsPage::Root;
        self.request_live_chats();
    }

    /// For a window that is put away, which ends what the code opened.
    pub(super) fn lock_chats_again(&mut self) {
        // A typed code also goes while its check is still running, which would otherwise
        // unlock a window nobody is looking at.
        if self.chat_lock.settings.hide_entry && !self.search_query.is_empty() {
            self.search_query.clear();
            self.request_live_chats();
        }
        self.chat_lock.unlock = Unlock::Locked;
        self.chat_lock.prompt = None;
        self.enforce_chat_lock();
    }

    /// Relocks once the user has left what the code opened, and takes down whatever of a
    /// locked chat is still on screen.
    pub(super) fn enforce_chat_lock(&mut self) {
        let left = match &self.chat_lock.unlock {
            Unlock::Locked => false,
            Unlock::Folder => self.nav_tab != NavTab::LockedChats,
            Unlock::Search(query) => &self.search_query != query || self.nav_tab != NavTab::Chats,
        };
        if left {
            self.chat_lock.unlock = Unlock::Locked;
        }
        if self.chat_lock.is_unlocked() {
            return;
        }
        if self.nav_tab == NavTab::LockedChats {
            self.nav_tab = NavTab::Chats;
        }
        self.chat_lock.search.clear();
        if self
            .active_chat_id
            .as_ref()
            .is_some_and(|id| self.chat_lock.holds(id))
        {
            self.handle_close_active_chat();
        }
        if self
            .playback
            .as_ref()
            .is_some_and(|playback| self.chat_lock.holds(&playback.chat_id))
        {
            self.stop_playback();
        }
        if self
            .unlisted_chat
            .as_ref()
            .is_some_and(|chat| self.chat_lock.holds(&chat.id))
        {
            self.unlisted_chat = None;
        }
        if let Some(draft) = &mut self.forward {
            draft.targets.retain(|id| !self.chat_lock.holds(id));
        }
    }

    /// A listed or locked chat.
    pub(super) fn chat_mut(&mut self, chat_id: &ChatId) -> Option<&mut ChatSummary> {
        self.chats
            .iter_mut()
            .chain(&mut self.chat_lock.chats)
            .find(|chat| &chat.id == chat_id)
    }

    pub(super) fn sort_chat_lists(&mut self) {
        sort_chats(&mut self.chats);
        sort_chats(&mut self.chat_lock.chats);
    }

    pub(super) fn remove_listed_chat(&mut self, chat_id: &ChatId) {
        self.chats.retain(|chat| &chat.id != chat_id);
        self.chat_lock.chats.retain(|chat| &chat.id != chat_id);
    }

    pub(super) fn open_locked_chat(&self, chat_id: &ChatId) -> Option<&ChatSummary> {
        self.chat_lock
            .chats
            .iter()
            .find(|chat| &chat.id == chat_id && self.chat_lock.is_unlocked())
    }

    pub(crate) fn has_chats(&self) -> bool {
        !self.chats.is_empty() || !self.chat_lock.chats.is_empty()
    }

    /// Contacts offered by pickers. A locked chat's person must not turn up there.
    pub fn listed_contacts(&self) -> impl Iterator<Item = &ContactEntry> {
        self.library
            .contacts
            .iter()
            .filter(|contact| !self.chat_lock.holds(&contact.jid))
    }

    /// Files a chat under the list its lock state belongs to.
    pub(super) fn upsert_chat(&mut self, mut chat: ChatSummary) {
        if chat.is_locked && !self.chat_lock.holds(&chat.id) {
            self.chat_lock.jids.insert(chat.id.clone());
            self.forget_alerts_of(&chat.id);
        }
        let locked = self.chat_lock.holds(&chat.id);
        chat.is_locked = locked;
        let (list, other) = if locked {
            (&mut self.chat_lock.chats, &mut self.chats)
        } else {
            (&mut self.chats, &mut self.chat_lock.chats)
        };
        other.retain(|existing| existing.id != chat.id);
        match list.iter_mut().find(|existing| existing.id == chat.id) {
            Some(existing) => *existing = chat,
            None => list.push(chat),
        }
        sort_chats(list);
        if locked {
            self.hide_locked_content();
        }
    }

    pub(super) fn apply_chat_lock(&mut self, snapshot: ChatLockSnapshot) {
        let ChatLockSnapshot {
            check,
            chats,
            jids,
            settings,
        } = snapshot;
        self.chat_lock.check = check;
        let newly_locked: Vec<ChatId> = jids.difference(&self.chat_lock.jids).cloned().collect();
        let previous = std::mem::replace(&mut self.chat_lock.chats, chats);
        self.chat_lock.jids = jids;
        self.chat_lock
            .jids
            .extend(self.chat_lock.chats.iter().map(|chat| chat.id.clone()));
        self.chat_lock.settings = settings;

        let (hidden, listed): (Vec<_>, Vec<_>) = std::mem::take(&mut self.chats)
            .into_iter()
            .partition(|chat| self.chat_lock.holds(&chat.id));
        let released: Vec<_> = previous
            .into_iter()
            .filter(|chat| !self.chat_lock.holds(&chat.id))
            .collect();
        let moved = !hidden.is_empty() || !released.is_empty();
        self.chats = listed;
        self.chats
            .extend(released.into_iter().map(|chat| ChatSummary {
                is_locked: false,
                ..chat
            }));
        for chat in hidden {
            if self.chat_lock.chats.iter().all(|kept| kept.id != chat.id) {
                self.chat_lock.chats.push(ChatSummary {
                    is_locked: true,
                    ..chat
                });
            }
        }
        self.sort_chat_lists();

        for chat_id in newly_locked {
            self.forget_alerts_of(&chat_id);
        }
        self.hide_locked_content();
        if moved {
            self.recompute_chat_counters();
        }
    }

    /// Drops what was kept aside to show a chat quickly, from before it was locked.
    fn forget_alerts_of(&mut self, chat_id: &ChatId) {
        self.notifier.close_chat(chat_id);
        self.alerted_chats.remove(chat_id);
        self.warm.remove(chat_id);
        self.forget_attach_preview(chat_id);
    }

    /// Takes locked chats out of the lists that name them outside the chat list.
    pub(super) fn hide_locked_content(&mut self) {
        let lock = &self.chat_lock;
        self.starred_messages
            .retain(|item| !lock.holds(&item.chat_id));
        self.communities
            .retain(|community| !lock.holds(&community.id));
        for community in &mut self.communities {
            let listed = community.subgroups.len();
            community.subgroups.retain(|group| !lock.holds(&group.id));
            let hidden = (listed - community.subgroups.len()) as u32;
            community.subgroup_count = community.subgroup_count.saturating_sub(hidden);
        }
        let watching_locked = self.active_status().is_some_and(|status| {
            self.chat_lock
                .holds(&ChatId::new(status.author_jid.as_ref()))
        });
        if watching_locked {
            self.show_status(None);
        }
        let lock = &self.chat_lock;
        self.statuses
            .retain(|status| !lock.holds(&ChatId::new(status.author_jid.as_ref())));
    }
}

#[cfg(test)]
#[path = "chat_lock_tests.rs"]
mod tests;
