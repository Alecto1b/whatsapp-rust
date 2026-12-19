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
    use super::SearchStatus;
    use crate::backend::BackendHandle;
    use crate::backend::test_support::temp_dir;
    use crate::model::{
        AuthState, BackendCommand, BackendEvent, ChatSearchKey, NavTab, RightDrawerMode,
    };
    use crate::state::{AppState, Message};
    use crate::views::test_support::demo_state;
    use async_channel::Receiver;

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
}
