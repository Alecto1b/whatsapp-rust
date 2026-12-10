use super::AppState;
use crate::model::{BackendCommand, ChatId, ChatSummary, UiMessage};
use crate::state::chat_window::ChatWindow;
use std::collections::HashMap;

/// The latest page of every listed chat, so opening one never starts blank.
/// Opening still reloads from the store, so an entry may briefly lag behind.
pub(super) type WarmChats = HashMap<ChatId, ChatWindow>;

fn needing_preload(chats: &[ChatSummary], warm: &WarmChats) -> Vec<ChatId> {
    chats
        .iter()
        .filter(|chat| {
            warm.get(&chat.id)
                .and_then(ChatWindow::newest_message)
                .is_none_or(|newest| newest.timestamp < chat.last_message_ts)
        })
        .map(|chat| chat.id.clone())
        .collect()
}

impl AppState {
    pub(super) fn preload_listed_chats(&self) {
        let chat_ids = needing_preload(&self.chats, &self.warm);
        if !chat_ids.is_empty() {
            self.send_backend(BackendCommand::PreloadMessages { chat_ids });
        }
    }

    pub(super) fn keep_warm(
        &mut self,
        chat_id: ChatId,
        messages: Vec<UiMessage>,
        has_more_local: bool,
    ) {
        let mut window = ChatWindow::default();
        window.switch_chat(Some(chat_id.clone()));
        window.load_page(&chat_id, messages, has_more_local, false);
        self.warm.insert(chat_id, window);
    }

    pub(super) fn stash_open_chat(&mut self) {
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        // A window short of the newest message leaves the latest stretch kept when it moved off it.
        if self.has_newer_local_messages {
            return;
        }
        self.keep_warm(chat_id, self.messages.clone(), self.has_more_local_messages);
    }

    pub(super) fn show_warm_chat(&mut self, chat_id: &ChatId) {
        let Some(kept) = self.warm.get(chat_id) else {
            return;
        };
        let (messages, has_more_local) = (kept.messages().to_vec(), kept.has_more_local());
        self.with_chat_window(|win| win.load_page(chat_id, messages, has_more_local, false));
    }
}

#[cfg(test)]
mod tests {
    use crate::backend::test_support::temp_dir;
    use crate::model::{AppConfig, BackendEvent, ChatId, DemoMode, MessagePage, ThemeMode};
    use crate::state::demo_seed::{CHAT_MAYA, CHAT_OWEN, DemoDataset, build_demo_dataset};
    use crate::state::{AppState, Message};

    fn live_like_state(label: &str) -> AppState {
        let dir = temp_dir(label);
        let (mut state, _) = AppState::boot(AppConfig {
            data_dir: dir.join("data"),
            cache_dir: dir.join("cache"),
            demo_mode: DemoMode::DemoChats,
            initial_theme: ThemeMode::Dark,
            phone_pair: None,
        });
        state.demo_store = None;
        state
    }

    fn page(chat: &str) -> MessagePage {
        page_in(&build_demo_dataset(), chat)
    }

    fn page_in(data: &DemoDataset, chat: &str) -> MessagePage {
        let chat_id = ChatId::from(chat);
        let (messages, has_more_local) = data.store.initial_page(&chat_id);
        assert!(!messages.is_empty());
        MessagePage {
            chat_id,
            messages,
            has_more_local,
        }
    }

    fn receive(state: &mut AppState, event: BackendEvent) {
        let _ = state.update(Message::BackendEvent(Box::new(event)));
    }

    fn open(state: &mut AppState, chat: &str) {
        let _ = state.update(Message::SelectChat(ChatId::from(chat)));
    }

    fn shown(state: &AppState) -> Vec<&str> {
        state.messages.iter().map(|m| m.id.as_ref()).collect()
    }

    fn ids(page: &MessagePage) -> Vec<&str> {
        page.messages.iter().map(|m| m.id.as_ref()).collect()
    }

    #[test]
    fn a_preloaded_chat_shows_its_messages_the_moment_it_is_opened() {
        let mut state = live_like_state("preload_open");
        let maya = page(CHAT_MAYA);
        receive(
            &mut state,
            BackendEvent::MessagesPreloaded(vec![maya.clone()]),
        );

        open(&mut state, CHAT_MAYA);

        assert_eq!(shown(&state), ids(&maya));
    }

    #[test]
    fn a_message_arriving_in_a_closed_chat_is_there_when_it_is_opened() {
        let mut state = live_like_state("preload_incoming");
        let mut maya = page(CHAT_MAYA);
        let newest = maya.messages.pop().expect("newest");
        receive(
            &mut state,
            BackendEvent::MessagesPreloaded(vec![maya.clone()]),
        );
        receive(
            &mut state,
            BackendEvent::MessageUpserted(Box::new(newest.clone())),
        );

        open(&mut state, CHAT_MAYA);

        assert_eq!(shown(&state).last(), Some(&newest.id.as_ref()));
        assert_eq!(state.messages.len(), maya.messages.len() + 1);
    }

    #[test]
    fn going_back_to_a_visited_chat_does_not_blank_it() {
        let mut state = live_like_state("preload_revisit");
        let maya = page(CHAT_MAYA);
        open(&mut state, CHAT_MAYA);
        receive(
            &mut state,
            BackendEvent::MessagesLoaded {
                chat_id: maya.chat_id.clone(),
                messages: maya.messages.clone(),
                has_more_local: maya.has_more_local,
                before_ts: None,
            },
        );

        open(&mut state, CHAT_OWEN);
        open(&mut state, CHAT_MAYA);

        assert_eq!(shown(&state), ids(&maya));
    }

    #[test]
    fn logging_out_forgets_preloaded_messages() {
        let mut state = live_like_state("preload_logout");
        receive(
            &mut state,
            BackendEvent::MessagesPreloaded(vec![page(CHAT_MAYA)]),
        );
        receive(
            &mut state,
            BackendEvent::AuthChanged(crate::model::AuthState::LoggedOut {
                reason: "Removed from the phone".into(),
            }),
        );

        open(&mut state, CHAT_MAYA);

        assert!(state.messages.is_empty());
    }

    #[test]
    fn only_chats_whose_messages_are_missing_or_outdated_are_preloaded() {
        let mut state = live_like_state("preload_stale");
        let data = build_demo_dataset();
        let maya = page_in(&data, CHAT_MAYA);
        let mut outdated = page_in(&data, CHAT_OWEN);
        outdated.messages.pop();
        receive(
            &mut state,
            BackendEvent::MessagesPreloaded(vec![maya, outdated]),
        );
        let chats: Vec<_> = data
            .chats
            .iter()
            .filter(|chat| [CHAT_MAYA, CHAT_OWEN].contains(&chat.id.as_str()))
            .cloned()
            .map(|mut chat| {
                chat.last_message_ts = page_in(&data, chat.id.as_str())
                    .messages
                    .last()
                    .map_or(0, |m| m.timestamp);
                chat
            })
            .collect();

        assert_eq!(
            super::needing_preload(&chats, &state.warm),
            [ChatId::from(CHAT_OWEN)]
        );
    }
}
