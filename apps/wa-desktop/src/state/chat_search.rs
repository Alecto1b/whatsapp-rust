//! One lookup at a time for the active chat and trimmed search query.

use crate::model::{ChatId, ChatSearchKey, UiMessage};

#[derive(Default)]
pub(super) struct ChatSearch {
    generation: u64,
    current: Option<(ChatSearchKey, SearchStatus)>,
}

pub(crate) enum SearchStatus {
    Idle,
    Pending,
    Failed,
    Complete(Vec<UiMessage>),
}

impl ChatSearch {
    pub(super) fn clear(&mut self) {
        // Keep the generation across chat and account resets, including ABA queries.
        self.current = None;
    }

    pub(super) fn retain_query(&mut self, chat_id: Option<&ChatId>, query: &str) {
        if self.matching(chat_id, query).is_none() {
            self.clear();
        }
    }

    pub(super) fn start(&mut self, chat_id: ChatId, query: &str) -> Option<ChatSearchKey> {
        let query = query.trim();
        if query.is_empty() {
            self.clear();
            return None;
        }
        self.generation = self.generation.checked_add(1)?;
        let key = ChatSearchKey {
            chat_id,
            query: query.into(),
            generation: self.generation,
        };
        self.current = Some((key.clone(), SearchStatus::Pending));
        Some(key)
    }

    pub(super) fn finish(&mut self, key: &ChatSearchKey, outcome: Result<Vec<UiMessage>, ()>) {
        if let Some((pending, status @ SearchStatus::Pending)) = self.current.as_mut()
            && pending == key
        {
            *status = match outcome {
                Ok(results) => SearchStatus::Complete(results),
                Err(()) => SearchStatus::Failed,
            };
        }
    }

    pub(super) fn status(&self, chat_id: Option<&ChatId>, query: &str) -> &SearchStatus {
        self.matching(chat_id, query).unwrap_or(&SearchStatus::Idle)
    }

    fn matching(&self, chat_id: Option<&ChatId>, query: &str) -> Option<&SearchStatus> {
        self.current
            .as_ref()
            .filter(|(key, _)| chat_id == Some(&key.chat_id) && key.query.as_ref() == query.trim())
            .map(|(_, status)| status)
    }
}

#[cfg(test)]
pub(crate) fn fixture_with_backend() -> (
    super::AppState,
    async_channel::Receiver<crate::model::BackendCommand>,
) {
    use crate::backend::BackendHandle;
    use crate::backend::test_support::temp_dir;
    use crate::views::test_support::demo_state;

    let mut state = demo_state("search-current-query");
    let (backend, commands) =
        BackendHandle::with_command_receiver(&temp_dir("search-current-query-backend"))
            .expect("fake backend");
    state.backend = Some(backend);
    state.demo_store = None;
    (state, commands)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_query_and_failed_search_never_display_previous_matches() {
        let chat = ChatId::from("chat");
        let mut search = ChatSearch::default();
        let alfa = search.start(chat.clone(), " alfa ").unwrap();
        search.finish(&alfa, Ok(vec![]));
        assert!(matches!(
            search.status(Some(&chat), "alfa"),
            SearchStatus::Complete(rows) if rows.is_empty()
        ));

        search.retain_query(Some(&chat), "zebra");
        assert!(matches!(
            search.status(Some(&chat), "zebra"),
            SearchStatus::Idle
        ));
        let zebra = search.start(chat.clone(), " zebra ").unwrap();
        assert_eq!(&*zebra.query, "zebra");
        search.finish(&alfa, Ok(vec![]));
        assert!(matches!(
            search.status(Some(&chat), "zebra"),
            SearchStatus::Pending
        ));

        search.finish(&zebra, Err(()));
        assert!(matches!(
            search.status(Some(&chat), "zebra"),
            SearchStatus::Failed
        ));
        let retry = search.start(chat.clone(), "zebra").unwrap();
        search.finish(&zebra, Err(()));
        assert!(matches!(
            search.status(Some(&chat), "zebra"),
            SearchStatus::Pending
        ));
        search.finish(&retry, Ok(vec![]));
        search.finish(&retry, Err(()));
        assert!(matches!(
            search.status(Some(&chat), "zebra"),
            SearchStatus::Complete(rows) if rows.is_empty()
        ));
    }

    #[test]
    fn an_old_lookup_cannot_complete_a_matching_query_after_chat_changes_or_aba_edits() {
        let chat = ChatId::from("one");
        let other = ChatId::from("two");
        let mut search = ChatSearch::default();
        let original = search.start(chat.clone(), "alfa").unwrap();
        assert!(matches!(
            search.status(Some(&other), "alfa"),
            SearchStatus::Idle
        ));

        search.retain_query(Some(&chat), "zebra");
        search.retain_query(Some(&chat), "alfa");
        assert!(matches!(
            search.status(Some(&chat), "alfa"),
            SearchStatus::Idle
        ));
        let again = search.start(chat.clone(), "alfa").unwrap();
        assert_ne!(again, original);
        search.finish(&original, Err(()));
        assert!(matches!(
            search.status(Some(&chat), "alfa"),
            SearchStatus::Pending
        ));

        search.clear();
        let reopened = search.start(chat.clone(), "alfa").unwrap();
        search.finish(&again, Ok(vec![]));
        assert!(matches!(
            search.status(Some(&chat), "alfa"),
            SearchStatus::Pending
        ));
        search.finish(&reopened, Ok(vec![]));
        assert!(matches!(
            search.status(Some(&chat), "alfa"),
            SearchStatus::Complete(_)
        ));
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::{SearchStatus, fixture_with_backend};
    use crate::backend::BackendHandle;
    use crate::backend::account_session::AccountSession;
    use crate::backend::api::{BlockedContact, FeatureCommand, FeatureEvent};
    use crate::backend::test_support::temp_dir;
    use crate::model::{
        AuthState, BackendCommand, BackendEvent, ChatId, ChatSearchKey, MessageContent, NavTab,
        RightDrawerMode, UiMessage,
    };
    use crate::state::account::{AccountAction, BlockedPhase};
    use crate::state::{AppState, Message};
    use crate::views::test_support::demo_state;
    use async_channel::Receiver;
    use std::sync::Arc;

    fn submit(state: &mut AppState, commands: &Receiver<BackendCommand>) -> ChatSearchKey {
        let _ = state.update(Message::SearchInChatChanged("same query".into()));
        let _ = state.update(Message::SubmitSearchInChat);
        while let Ok(command) = commands.try_recv() {
            if let BackendCommand::SearchMessagesInChat { key, .. } = command {
                return key;
            }
        }
        panic!("expected search request");
    }

    fn backend(state: &mut AppState, event: BackendEvent) {
        let _ = state.update(Message::BackendEvent(Box::new(event)));
    }

    fn expect_expired_attempt(state: &mut AppState, old: &ChatSearchKey) {
        assert!(state.search_in_chat_query.is_empty());
        assert_eq!(state.right_drawer, RightDrawerMode::Closed);
        backend(
            state,
            BackendEvent::SearchResults {
                key: old.clone(),
                outcome: Ok(vec![]),
            },
        );
        assert!(matches!(state.search_in_chat_status(), SearchStatus::Idle));
    }

    fn expect_fresh_attempt(
        state: &mut AppState,
        commands: &Receiver<BackendCommand>,
        old: ChatSearchKey,
    ) {
        let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::SearchInChat));
        let fresh = submit(state, commands);
        assert_eq!(old.chat_id, fresh.chat_id);
        assert_eq!(old.query, fresh.query);
        assert!(old.generation < fresh.generation);

        backend(
            state,
            BackendEvent::SearchResults {
                key: old,
                outcome: Ok(vec![]),
            },
        );
        assert!(matches!(
            state.search_in_chat_status(),
            SearchStatus::Pending
        ));
        backend(
            state,
            BackendEvent::SearchResults {
                key: fresh,
                outcome: Ok(vec![]),
            },
        );
        assert!(
            matches!(state.search_in_chat_status(), SearchStatus::Complete(rows) if rows.is_empty())
        );
    }

    #[test]
    fn leaving_the_drawer_via_navigation_invalidates_its_lookup() {
        let mut state = demo_state("search-nav-lifecycle");
        let (handle, commands) =
            BackendHandle::with_command_receiver(&temp_dir("search-nav")).expect("fake backend");
        state.backend = Some(handle);
        state.demo_store = None;
        for tab in [
            NavTab::Settings,
            NavTab::Status,
            NavTab::Calls,
            NavTab::Channels,
            NavTab::Communities,
        ] {
            let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::SearchInChat));
            let old = submit(&mut state, &commands);
            let _ = state.update(Message::SelectNavTab(tab));
            expect_expired_attempt(&mut state, &old);

            let _ = state.update(Message::SelectNavTab(NavTab::Chats));
            expect_fresh_attempt(&mut state, &commands, old);
            let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::SearchInChat));
        }
    }

    #[test]
    fn only_the_narrow_layout_invalidates_search_when_navigation_hides_the_drawer() {
        use super::SearchStatus::*;
        let mut state = demo_state("search-narrow-lifecycle");
        let (handle, commands) =
            BackendHandle::with_command_receiver(&temp_dir("search-narrow")).expect("fake backend");
        state.backend = Some(handle);
        state.demo_store = None;
        for (tab, resize) in [(NavTab::NewChat, false), (NavTab::Starred, true)] {
            let _ = state.update(Message::WindowResized(
                if resize { 748.5 } else { 748.0 },
                800.0,
            ));
            let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::SearchInChat));
            let old = submit(&mut state, &commands);
            let _ = state.update(Message::SelectNavTab(tab));
            if resize {
                assert_eq!(state.right_drawer, RightDrawerMode::SearchInChat);
                assert!(matches!(state.search_in_chat_status(), Pending));
                let _ = state.update(Message::WindowResized(748.0, 800.0));
            }
            expect_expired_attempt(&mut state, &old);
            let _ = state.update(Message::SearchInChatChanged("detached".into()));
            let _ = state.update(Message::SubmitSearchInChat);
            assert!(state.search_in_chat_query.is_empty());
            assert!(
                !std::iter::from_fn(|| commands.try_recv().ok())
                    .any(|cmd| matches!(cmd, BackendCommand::SearchMessagesInChat { .. }))
            );
            let _ = state.update(Message::SelectNavTab(NavTab::Chats));
            expect_fresh_attempt(&mut state, &commands, old);
            let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::SearchInChat));
        }
    }

    #[test]
    fn relinking_cannot_restore_a_search_from_the_ended_session() {
        let mut state = demo_state("search-auth-lifecycle");
        let connected = state.auth.clone();
        let (handle, commands) =
            BackendHandle::with_command_receiver(&temp_dir("search-auth")).expect("fake backend");
        state.backend = Some(handle);
        state.demo_store = None;
        for terminal in [
            AuthState::LoggedOut {
                reason: "fixture".into(),
            },
            AuthState::NeedsPairing {
                qr_code: None,
                qr_expires_in_secs: None,
                qr_exhausted: false,
                pairing_code: None,
                pairing_code_expires_in_secs: None,
                phone_error: None,
                stay_logged_in: true,
            },
        ] {
            let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::SearchInChat));
            let old = submit(&mut state, &commands);
            backend(&mut state, BackendEvent::AuthChanged(terminal));
            expect_expired_attempt(&mut state, &old);

            // A queued event from the removed input must not send new search metadata.
            let _ = state.update(Message::SearchInChatChanged("removed input".into()));
            let _ = state.update(Message::SubmitSearchInChat);
            assert!(state.search_in_chat_query.is_empty());
            assert!(
                !std::iter::from_fn(|| commands.try_recv().ok())
                    .any(|command| matches!(command, BackendCommand::SearchMessagesInChat { .. }))
            );

            backend(&mut state, BackendEvent::AuthChanged(connected.clone()));
            expect_fresh_attempt(&mut state, &commands, old);
            let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::SearchInChat));
        }
    }

    fn link(state: &mut AppState, owner: &str, generation: u64) {
        let owner: Arc<str> = owner.into();
        state
            .backend
            .as_ref()
            .expect("fake backend")
            .account_session
            .fixture(Arc::clone(&owner), generation);
        backend(
            state,
            BackendEvent::AuthChanged(AuthState::Connected {
                self_jid: owner,
                self_name: String::new(),
                self_about: String::new(),
            }),
        );
    }

    fn requests(
        state: &mut AppState,
        commands: &Receiver<BackendCommand>,
        owner: &str,
        generation: u64,
    ) -> (ChatSearchKey, u64) {
        let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::SearchInChat));
        let search = submit(state, commands);
        let _ = state.update(Message::Account(AccountAction::LoadBlocked));
        let ticket = std::iter::from_fn(|| commands.try_recv().ok())
            .find_map(|command| match command {
                BackendCommand::Feature(command) => match *command {
                    FeatureCommand::LoadBlocked { ticket, session } => {
                        assert_eq!(
                            session,
                            AccountSession::Fixture {
                                owner: owner.into(),
                                generation,
                            },
                        );
                        Some(ticket)
                    }
                    _ => None,
                },
                _ => None,
            })
            .expect("current blocklist request");
        (search, ticket)
    }

    fn replies(
        state: &mut AppState,
        request: &(ChatSearchKey, u64),
        message: &UiMessage,
        contact: &BlockedContact,
    ) {
        backend(
            state,
            BackendEvent::SearchResults {
                key: request.0.clone(),
                outcome: Ok(vec![message.clone()]),
            },
        );
        backend(
            state,
            BackendEvent::Feature(Box::new(FeatureEvent::BlockedLoaded {
                ticket: request.1,
                contacts: Some(vec![contact.clone()]),
            })),
        );
    }

    #[test]
    fn account_removal_and_distinct_relink_do_not_deliver_old_search_or_blocklist_rows() {
        let (mut state, commands) = fixture_with_backend();
        let owner_a = "15550100070@s.whatsapp.net";
        let owner_b = "15550100071@s.whatsapp.net";
        let chat = state.active_chat().expect("fake shared contact").clone();
        let mut row_a = state.messages[0].clone();
        row_a.id = "old-account-row".into();
        row_a.content = MessageContent::Text("same query: old account".into());
        let mut row_b = row_a.clone();
        row_b.id = "new-account-row".into();
        row_b.content = MessageContent::Text("same query: new account".into());
        let contact_a = BlockedContact {
            jid: ChatId::from("15550100072@s.whatsapp.net"),
            name: "Old fake blocked contact".into(),
        };
        let contact_b = BlockedContact {
            jid: ChatId::from("15550100073@s.whatsapp.net"),
            name: "New fake blocked contact".into(),
        };

        link(&mut state, owner_a, 10);
        let request_a = requests(&mut state, &commands, owner_a, 10);
        assert!(matches!(
            state.search_in_chat_status(),
            SearchStatus::Pending
        ));
        assert_eq!(state.blocked_display_phase(), BlockedPhase::Loading);

        // This is the device-removal event order, not just a drawer reset.
        backend(&mut state, BackendEvent::AccountRemoved);
        replies(&mut state, &request_a, &row_a, &contact_a);
        assert!(matches!(state.search_in_chat_status(), SearchStatus::Idle));
        assert_eq!(state.blocked_display_phase(), BlockedPhase::NotRequested);
        assert!(state.account.blocked.contacts().is_empty());
        backend(
            &mut state,
            BackendEvent::AuthChanged(AuthState::LoggedOut {
                reason: "fake remote unlink".into(),
            }),
        );
        assert!(state.chats.is_empty());

        link(&mut state, owner_b, 20);
        backend(
            &mut state,
            BackendEvent::ChatsLoaded {
                chats: vec![chat.clone()],
                archived_count: 0,
                total_unread: 0,
                active_pinned_chat_ids: None,
                pin_stamp: None,
            },
        );
        let _ = state.update(Message::SelectChat(chat.id));
        let request_b = requests(&mut state, &commands, owner_b, 20);
        assert_eq!(request_a.0.chat_id, request_b.0.chat_id);
        assert_eq!(request_a.0.query, request_b.0.query);
        assert!(request_a.0.generation < request_b.0.generation);
        assert!(request_a.1 < request_b.1);

        replies(&mut state, &request_a, &row_a, &contact_a);
        assert!(matches!(
            state.search_in_chat_status(),
            SearchStatus::Pending
        ));
        assert_eq!(state.blocked_display_phase(), BlockedPhase::Loading);
        assert!(state.account.blocked.contacts().is_empty());
        assert_eq!(state.blocked_action_ticket(), None);

        replies(&mut state, &request_b, &row_b, &contact_b);
        replies(&mut state, &request_a, &row_a, &contact_a);
        assert!(matches!(
            state.search_in_chat_status(),
            SearchStatus::Complete(rows) if rows.as_slice() == std::slice::from_ref(&row_b)
        ));
        assert_eq!(state.blocked_display_phase(), BlockedPhase::Ready);
        assert_eq!(state.account.blocked.contacts(), &[contact_b]);
        assert_eq!(state.blocked_action_ticket(), Some(request_b.1));
        assert!(
            commands.try_recv().is_err(),
            "read-only replies send no command"
        );
    }
}
