//! Open a bookmark by its chat *and* message, only from the current Starred list.
use super::{AppState, COMPOSER_ID, Message};
use crate::model::{AuthState, BackendCommand, ChatId, ChatSummary, NavTab, StarredMessageItem};
use iced::{Task, widget::operation};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StarredTarget {
    list: u64,
    chat: ChatId,
    message: Arc<str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StarredPageScope {
    owner: Arc<str>,
    list: u64,
}

#[derive(Debug, Default)]
pub(super) struct StarredNavigation {
    serial: u64,
    list: u64,
    owner: Option<Arc<str>>,
    pending: Option<(u64, StarredTarget)>,
}

impl StarredNavigation {
    fn next(&mut self) -> u64 {
        self.serial = self.serial.wrapping_add(1);
        self.serial
    }

    fn begin_list(&mut self) {
        self.list = self.next();
        self.pending = None;
    }
}

impl AppState {
    pub(super) fn invalidate_starred(&mut self) {
        self.starred_navigation.begin_list();
        self.starred_navigation.owner = None;
        self.starred_messages.clear();
    }

    pub(super) fn update_starred_account(&mut self, next: &AuthState) -> bool {
        match next {
            AuthState::Connected { self_jid, .. } => {
                if self.starred_navigation.owner.as_ref() == Some(self_jid) {
                    return false;
                }
                self.invalidate_starred();
                self.starred_navigation.owner = Some(self_jid.clone());
                self.quote_jump = None;
                true
            }
            AuthState::Initializing
            | AuthState::LoggedOut { .. }
            | AuthState::NeedsPairing { .. } => {
                self.invalidate_starred();
                self.quote_jump = None;
                false
            }
            // The normal offline shell still has access to this same profile's local cache.
            AuthState::Connecting | AuthState::Syncing { .. } | AuthState::Disconnected { .. } => {
                false
            }
        }
    }

    pub(super) fn starred_page_scope(&self) -> Option<StarredPageScope> {
        let owner = match &self.auth {
            AuthState::Connected { self_jid, .. } => self_jid,
            AuthState::Connecting | AuthState::Syncing { .. } | AuthState::Disconnected { .. } => {
                self.starred_navigation.owner.as_ref()?
            }
            _ => return None,
        };
        Some(StarredPageScope {
            owner: Arc::clone(owner),
            list: self.starred_navigation.list,
        })
    }

    fn starred_available(&self) -> bool {
        crate::views::shows_shell(&self.auth, !self.chats.is_empty())
    }

    pub(super) fn refresh_starred(&mut self) {
        // Retain this account's existing rows during a refresh; don't flash a false empty list.
        self.starred_navigation.begin_list();
        if !self.starred_available() {
            self.starred_messages.clear();
            return;
        }
        if let Some(store) = &self.demo_store {
            self.starred_messages = store.collect_starred(&self.chats);
        } else {
            self.send_backend(BackendCommand::LoadStarredMessages {
                ticket: self.starred_navigation.list,
            });
        }
    }

    pub(super) fn accept_starred(&mut self, ticket: u64, items: Vec<StarredMessageItem>) {
        if ticket == self.starred_navigation.list && self.starred_available() {
            self.starred_messages = items;
        }
    }

    pub(crate) fn starred_action(&self, item: &StarredMessageItem) -> Option<Message> {
        if !item.message.is_starred
            || item.chat_id != item.message.chat_id
            || !self.starred_available()
            || self.known_locked(&item.chat_id)
        {
            return None;
        }
        Some(Message::OpenStarred(StarredTarget {
            list: self.starred_navigation.list,
            chat: item.chat_id.clone(),
            message: item.message.id.clone(),
        }))
    }

    pub(super) fn known_locked(&self, id: &ChatId) -> bool {
        self.chats
            .iter()
            .find(|chat| &chat.id == id)
            .or_else(|| self.active_chat().filter(|chat| &chat.id == id))
            .is_some_and(|chat| chat.is_locked)
    }

    pub(super) fn listed_starred_message(&self, chat: &ChatId, id: &str) -> bool {
        self.starred_messages.iter().any(|row| {
            &row.chat_id == chat
                && &row.message.chat_id == chat
                && row.message.id.as_ref() == id
                && row.message.is_starred
        })
    }

    fn current_starred(&self, target: &StarredTarget) -> bool {
        self.nav_tab == NavTab::Starred
            && self.starred_available()
            && self.starred_navigation.list == target.list
            && !self.known_locked(&target.chat)
            && self.listed_starred_message(&target.chat, &target.message)
    }

    pub(super) fn open_starred(&mut self, target: StarredTarget) -> Task<Message> {
        if !self.current_starred(&target)
            || self
                .starred_navigation
                .pending
                .as_ref()
                .is_some_and(|(_, current)| *current == target)
        {
            return Task::none();
        }
        let ticket = self.starred_navigation.next();
        let chat_id = target.chat.clone();
        self.starred_navigation.pending = Some((ticket, target));
        if self.demo_store.is_some() {
            return self
                .resolved_starred(ticket, self.chats.iter().find(|c| c.id == chat_id).cloned());
        }
        let sent = self.backend.as_ref().is_some_and(|backend| {
            backend.try_send(BackendCommand::ResolveStarredChat { ticket, chat_id })
        });
        if sent {
            Task::none()
        } else {
            // A rejected command cannot produce a reply. Drop only this ticket so it can be retried.
            self.resolved_starred(ticket, None)
        }
    }

    pub(super) fn resolved_starred(
        &mut self,
        ticket: u64,
        chat: Option<ChatSummary>,
    ) -> Task<Message> {
        let Some((_, target)) = self
            .starred_navigation
            .pending
            .take_if(|(id, _)| *id == ticket)
        else {
            return Task::none();
        };
        if !self.current_starred(&target) {
            return Task::none();
        }
        let Some(chat) = chat.filter(|chat| chat.id == target.chat && !chat.is_locked) else {
            self.toast_error = Some("Couldn't find message".to_owned());
            return Task::none();
        };
        if !self.chats.iter().any(|listed| listed.id == chat.id) {
            self.nav_tab = if chat.is_archived {
                NavTab::Archived
            } else {
                NavTab::Chats
            };
            self.unlisted_chat = Some(chat);
        }
        self.open_at_starred_message(target.chat, target.message);
        operation::focus(COMPOSER_ID)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{BackendHandle, test_support::temp_dir};
    use crate::model::BackendEvent;
    use crate::views::test_support::demo_state;

    fn listed(state: &mut AppState) -> (StarredTarget, ChatSummary) {
        let _ = state.update(Message::SelectNavTab(NavTab::Starred));
        let item = state.starred_messages.first().unwrap();
        let Some(Message::OpenStarred(target)) = state.starred_action(item) else {
            panic!("ordinary star action");
        };
        let chat = state
            .chats
            .iter()
            .find(|chat| chat.id == target.chat)
            .unwrap()
            .clone();
        (target, chat)
    }

    #[test]
    fn unavailable_bookmark_shows_the_bounded_fallback_without_selecting_a_neighbor() {
        let mut state = demo_state("starred_missing_row");
        let (target, _) = listed(&mut state);
        let history = state
            .demo_store
            .as_mut()
            .unwrap()
            .messages_by_chat
            .get_mut(&target.chat)
            .unwrap();
        history.retain(|message| message.id != target.message);
        let _ = state.update(Message::OpenStarred(target.clone()));
        assert_eq!(state.active_chat_id, Some(target.chat));
        assert_eq!(state.toast_error.as_deref(), Some("Couldn't find message"));
        assert!(state.quote_jump.is_none());
    }

    #[test]
    fn a_queued_card_from_an_old_list_or_a_locked_chat_never_opens() {
        let mut state = demo_state("starred_stale_or_locked");
        let (first, _) = listed(&mut state);
        let active = state.active_chat_id.clone();
        let (current, _) = listed(&mut state);
        assert_ne!(first.list, current.list);
        let _ = state.update(Message::OpenStarred(first));
        assert_eq!(state.nav_tab, NavTab::Starred);
        state
            .chats
            .iter_mut()
            .find(|c| c.id == current.chat)
            .unwrap()
            .is_locked = true;
        let _ = state.update(Message::OpenStarred(current));
        assert_eq!(state.nav_tab, NavTab::Starred);
        assert_eq!(state.active_chat_id, active);
        assert!(state.quote_jump.is_none());
    }

    #[test]
    fn a_filtered_out_chat_uses_the_exact_current_unlocked_summary_only() {
        let mut state = demo_state("starred_offlist_metadata");
        let (target, mut chat) = listed(&mut state);
        let _fake_store = state.demo_store.take();
        let (backend, _commands) =
            BackendHandle::with_command_receiver(&temp_dir("starred_offlist_backend")).unwrap();
        state.backend = Some(backend);
        state.chats.retain(|c| c.id != target.chat);
        let _ = state.update(Message::OpenStarred(target.clone()));
        let first = state.starred_navigation.pending.as_ref().unwrap().0;
        let _ = state.update(Message::OpenStarred(target.clone()));
        assert_eq!(state.starred_navigation.pending.as_ref().unwrap().0, first);
        let mut other = state
            .starred_messages
            .iter()
            .find(|row| row.message.id == target.message)
            .unwrap()
            .clone();
        other.message.id = Arc::from("another-star");
        let other_click = state.starred_action(&other).unwrap();
        state.starred_messages.push(other);
        let _ = state.update(other_click);
        let second = state.starred_navigation.pending.as_ref().unwrap().0;
        assert_ne!(first, second);
        let _ = state.resolved_starred(first, Some(chat.clone()));
        assert_eq!(state.nav_tab, NavTab::Starred);
        let mut locked = chat.clone();
        locked.is_locked = true;
        let _ = state.resolved_starred(second, Some(locked));
        assert_eq!(state.nav_tab, NavTab::Starred);
        assert!(state.quote_jump.is_none());
        let _ = state.update(Message::OpenStarred(target.clone()));
        let third = state.starred_navigation.pending.as_ref().unwrap().0;
        chat.is_archived = true;
        let _ = state.resolved_starred(third, Some(chat));
        assert_eq!(state.nav_tab, NavTab::Archived);
        assert_eq!(state.active_chat_id, Some(target.chat));
        assert!(state.quote_jump_row(&target.message).is_some());
    }

    #[test]
    fn a_cached_starred_card_remains_usable_when_the_same_profile_disconnects() {
        let mut state = demo_state("starred_disconnected");
        let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::AuthChanged(
            AuthState::Disconnected {
                reason: "synthetic offline session".into(),
            },
        ))));
        let (target, _) = listed(&mut state);
        let _ = state.update(Message::OpenStarred(target.clone()));
        assert_eq!(state.active_chat_id, Some(target.chat));
        assert!(state.quote_jump_row(&target.message).is_some());
    }

    #[test]
    fn a_full_resolution_queue_leaves_the_same_starred_card_retryable() {
        let mut state = demo_state("starred_full_resolution_queue");
        let (target, _) = listed(&mut state);
        state.demo_store = None;
        let (backend, commands) =
            BackendHandle::with_command_receiver(&temp_dir("starred_full_queue")).unwrap();
        for _ in 0..commands.capacity().unwrap() {
            assert!(backend.try_send(BackendCommand::LoadChannels));
        }
        assert!(commands.is_full());
        state.backend = Some(backend);

        let _ = state.update(Message::OpenStarred(target.clone()));
        assert!(
            state.starred_navigation.pending.is_none(),
            "a command that was not queued must not leave a pending jump"
        );
        assert_eq!(state.toast_error.as_deref(), Some("Couldn't find message"));
        assert_eq!(state.nav_tab, NavTab::Starred);
        assert!(state.quote_jump.is_none());

        while commands.try_recv().is_ok() {}
        let _ = state.update(Message::OpenStarred(target.clone()));
        let Some((pending, _)) = state.starred_navigation.pending else {
            panic!("retry queued");
        };
        assert!(matches!(
            commands.try_recv().unwrap(),
            BackendCommand::ResolveStarredChat { ticket, chat_id } if ticket == pending && chat_id == target.chat
        ));
        let _ = state.update(Message::OpenStarred(target));
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn a_previous_accounts_starred_reply_is_not_adopted_by_the_new_list() {
        let mut state = demo_state("starred_owner_changed");
        let (target, _) = listed(&mut state);
        let old_rows = state.starred_messages.clone();
        let _fake_store = state.demo_store.take();
        let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::AuthChanged(
            AuthState::Connected {
                self_jid: Arc::from("15550000002@s.whatsapp.net"),
                self_name: "Fixture B".into(),
                self_about: String::new(),
            },
        ))));
        assert!(state.starred_messages.is_empty());
        let _ = state.update(Message::BackendEvent(Box::new(
            BackendEvent::StarredMessagesLoaded {
                ticket: target.list,
                items: old_rows,
            },
        )));
        assert!(state.starred_messages.is_empty());
        let _ = state.update(Message::OpenStarred(target));
        assert!(state.starred_navigation.pending.is_none() && state.quote_jump.is_none());
    }

    type MarkerFixture = (
        AppState,
        ChatSummary,
        crate::model::UiMessage,
        async_channel::Receiver<BackendCommand>,
    );

    fn marker_fixture(label: &str) -> MarkerFixture {
        let mut state = demo_state(label);
        let (_, chat) = listed(&mut state);
        // Geometry marker only. This fixture never carries or renders chat text.
        let row = state
            .starred_messages
            .first_mut()
            .expect("demo starred row");
        row.message.id = Arc::from("fixture-starred-page-marker");
        row.message.content = crate::model::MessageContent::Text(String::new());
        row.message.quoted = None;
        row.message.reactions.clear();
        let marker = row.message.clone();
        state.demo_store = None;
        let (backend, commands) =
            BackendHandle::with_command_receiver(&temp_dir(label)).expect("in-memory outbox");
        state.backend = Some(backend);
        (state, chat, marker, commands)
    }

    fn open_marker(
        state: &mut AppState,
        commands: &async_channel::Receiver<BackendCommand>,
        chat: &ChatSummary,
    ) -> crate::model::StarredPageTicket {
        let open = state
            .starred_action(&state.starred_messages[0])
            .expect("marker");
        let _ = state.update(open);
        let mut resolved = None;
        while let Ok(cmd) = commands.try_recv() {
            if let BackendCommand::ResolveStarredChat { ticket, chat_id } = cmd {
                assert_eq!(chat_id, chat.id);
                assert!(resolved.replace(ticket).is_none());
            }
        }
        let _ = state.update(Message::BackendEvent(Box::new(
            BackendEvent::StarredChatResolved {
                ticket: resolved.expect("one resolution request"),
                chat: Some(Box::new(chat.clone())),
            },
        )));
        let mut first = None;
        while let Ok(cmd) = commands.try_recv() {
            match cmd {
                BackendCommand::LoadStarredFirstPage { ticket, chat_id } => {
                    assert_eq!(chat_id, chat.id);
                    assert!(first.replace(ticket).is_none(), "only one initial request");
                }
                BackendCommand::LoadMessages {
                    chat_id,
                    before: None,
                    ..
                } if chat_id == chat.id => {
                    panic!("duplicate ordinary first-page request");
                }
                _ => {}
            }
        }
        first.expect("one scoped initial request")
    }

    fn finish_marker(
        state: &mut AppState,
        chat: &ChatSummary,
        ticket: crate::model::StarredPageTicket,
        outcome: Result<(Vec<crate::model::UiMessage>, bool), crate::model::AppError>,
    ) {
        let _ = state.update(Message::BackendEvent(Box::new(
            BackendEvent::StarredFirstPageLoaded {
                ticket,
                chat_id: chat.id.clone(),
                outcome,
            },
        )));
    }

    fn assert_starred_open_page(label: &str, lock_during_open: bool) {
        let (mut state, mut chat, marker, commands) = marker_fixture(label);
        let target = Arc::clone(&marker.id);
        let first = open_marker(&mut state, &commands, &chat);
        assert_eq!(state.active_chat_id.as_ref(), Some(&chat.id));
        assert!(state.quote_jump_row(target.as_ref()).is_some());
        assert!(state.quote_measure_ticket_for_test().is_none());

        if lock_during_open {
            chat.is_locked = true;
            let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::ChatUpserted(
                Box::new(chat.clone()),
            ))));
            assert!(
                state.quote_jump_row(target.as_ref()).is_none(),
                "lock update must retire the pending target before a page can arrive",
            );
        }

        finish_marker(&mut state, &chat, first, Ok((vec![marker], false)));
        assert_eq!(
            state.quote_jump_row(target.as_ref()).is_some(),
            !lock_during_open,
        );
        assert_eq!(
            state.quote_measure_ticket_for_test().is_some(),
            !lock_during_open,
            "only the current unlocked target can reach measurement",
        );
    }

    #[test]
    fn the_active_chats_rail_keeps_the_pending_starred_page() {
        use crate::model::Popup;

        let (mut state, chat, marker, commands) = marker_fixture("starred-same-tab");
        let first = open_marker(&mut state, &commands, &chat);
        assert_eq!(state.nav_tab, NavTab::Chats);
        assert!(state.quote_measure_ticket_for_test().is_none());

        // A rail click still dismisses the menu, but it is not a new visit.
        state.popup = Popup::ListMenu;
        let _ = state.update(Message::SelectNavTab(NavTab::Chats));
        assert_eq!(state.popup, Popup::None);
        assert!(state.quote_measure_ticket_for_test().is_none());

        finish_marker(&mut state, &chat, first, Ok((vec![marker.clone()], false)));
        assert!(state.messages.iter().any(|row| row.id == marker.id));
        assert!(state.quote_measure_ticket_for_test().is_some());
    }

    #[test]
    fn only_the_new_starred_visit_can_install_its_first_page_and_measure_once() {
        let (mut state, chat, marker, commands) = marker_fixture("starred-initial-visit");
        let first = open_marker(&mut state, &commands, &chat);
        let _ = state.update(Message::SelectNavTab(NavTab::Starred));
        let second = open_marker(&mut state, &commands, &chat);
        assert_ne!(first, second);

        let page = || Ok((vec![marker.clone()], false));
        finish_marker(&mut state, &chat, first.clone(), page());
        assert!(!state.messages.iter().any(|row| row.id == marker.id));
        finish_marker(
            &mut state,
            &chat,
            first,
            Err(crate::model::AppError::Backend("fixture".into())),
        );
        assert!(state.quote_measure_ticket_for_test().is_none());

        finish_marker(&mut state, &chat, second.clone(), page());
        let measured = state
            .quote_measure_ticket_for_test()
            .expect("current visit");
        finish_marker(&mut state, &chat, second, Ok((Vec::new(), false)));
        assert!(state.messages.iter().any(|row| row.id == marker.id));
        assert_eq!(state.quote_measure_ticket_for_test(), Some(measured));
    }

    #[test]
    fn a_failed_starred_first_page_clears_only_its_visit_and_allows_a_new_click() {
        let (mut state, chat, marker, commands) = marker_fixture("starred-initial-retry");
        let first = open_marker(&mut state, &commands, &chat);
        finish_marker(
            &mut state,
            &chat,
            first.clone(),
            Err(crate::model::AppError::Backend("fixture".into())),
        );
        assert!(state.quote_jump.is_none());
        assert_eq!(state.toast_error.as_deref(), Some("Couldn't find message"));

        let _ = state.update(Message::SelectNavTab(NavTab::Starred));
        let second = open_marker(&mut state, &commands, &chat);
        assert_ne!(first, second);
        finish_marker(&mut state, &chat, second, Ok((vec![marker], false)));
        assert!(state.quote_measure_ticket_for_test().is_some());
    }

    #[test]
    fn an_ordinary_chat_refresh_cannot_authorize_a_starred_measurement() {
        let (mut state, chat, marker, commands) = marker_fixture("starred-unqualified-first-page");
        let _issued = open_marker(&mut state, &commands, &chat);
        // An ordinary update may refresh this chat; it is not evidence for a Starred jump.
        let _ = state.update(Message::BackendEvent(Box::new(
            BackendEvent::MessagesLoaded {
                chat_id: chat.id,
                messages: vec![marker.clone()],
                has_more_local: false,
                prepend: false,
            },
        )));
        assert!(state.messages.iter().any(|row| row.id == marker.id));
        assert!(
            state.quote_measure_ticket_for_test().is_none(),
            "ordinary refresh must not authorize a Starred measurement",
        );
    }

    #[test]
    fn a_newly_locked_starred_target_cannot_resume_from_the_matching_page() {
        assert_starred_open_page("starred-lock-while-opening", true);
    }

    #[test]
    fn the_matching_page_advances_an_unlocked_starred_target() {
        assert_starred_open_page("starred-page-unlocked", false);
    }
}
