use super::{Library, NavTab};
use crate::model::{AccountKind, ChatFilter};

impl super::AppState {
    pub(super) fn forget_account(&mut self) {
        self.notifier.invalidate_send_tones();
        self.account_kind = AccountKind::default();
        self.stop_playback();
        self.played_notes.clear();
        self.resume_positions.clear();
        self.drop_all_drafts();
        self.forget_people_photos();
        self.handle_close_active_chat();
        for chat_id in self.alerted_chats.keys() {
            self.notifier.close_chat(chat_id);
        }
        self.alerted_chats.clear();
        self.warm.clear();
        self.chats.clear();
        self.reset_chat_pin_quota();
        self.unlisted_chat = None;
        self.person_chats = Default::default();
        self.unarchive_chats = None;
        self.number_lookup = None;
        self.security_code = None;
        self.pending_chat_timers.clear();
        self.reaction_details = None;
        self.archived_count = 0;
        self.total_unread = 0;
        self.nav_tab = NavTab::Chats;
        self.chat_filter = ChatFilter::All;
        self.search_query.clear();
        self.new_chat_query.clear();
        self.statuses.clear();
        self.active_status_id = None;
        self.channels.clear();
        self.communities.clear();
        self.starred_messages.clear();
        // A late backend page from a previous account must never share a generation
        // with the first request after reopening the hub.
        self.library = Library {
            media_hub_generation: self.library.media_hub_generation,
            ..Library::default()
        };
        self.groups = super::groups::Groups::default();
        self.profile_name_draft.clear();
        self.profile_about_draft.clear();
        self.account.privacy.clear();
        self.account.blocked.reset();
        self.account.forget_block_observations();
        self.account.profile_photo = None;
        self.refresh_local_memory_stats();
    }
}

#[cfg(test)]
mod tests {
    use crate::model::{AccountKind, BackendEvent, ThemeMode};
    use crate::state::Message;
    use crate::views::test_support::demo_state_with;

    #[test]
    fn a_deleted_status_leaves_the_list_and_closes_if_it_is_on_screen() {
        let mut state = demo_state_with("status_removed", ThemeMode::Dark, true);
        let id = state.statuses[0].id.clone();
        let _ = state.update(Message::SelectStatus(id.clone()));

        let _ = state.update(Message::BackendEvent(Box::new(
            BackendEvent::StatusRemoved(id.clone()),
        )));

        assert!(state.statuses.iter().all(|s| s.id != id));
        assert_eq!(state.active_status_id, None);
    }

    #[test]
    fn removing_the_account_clears_everything_that_belonged_to_it() {
        let mut state = demo_state_with("forget_account", ThemeMode::Dark, true);
        state.profile_name_draft = "Maya Chen".to_string();
        state.search_query = "maya".to_string();
        assert!(!state.chats.is_empty());
        assert!(!state.messages.is_empty());
        assert!(!state.statuses.is_empty());

        let _ = state.update(Message::BackendEvent(Box::new(
            BackendEvent::AccountRemoved,
        )));

        assert!(state.chats.is_empty());
        assert!(state.messages.is_empty());
        assert!(state.statuses.is_empty());
        assert!(state.starred_messages.is_empty());
        assert!(state.channels.is_empty());
        assert!(state.library.contacts.is_empty());
        assert_eq!(state.active_chat_id, None);
        assert_eq!(state.total_unread, 0);
        assert!(state.profile_name_draft.is_empty());
        assert!(state.search_query.is_empty());
    }

    #[test]
    fn an_account_is_a_consumer_until_told_otherwise_and_again_once_removed() {
        let mut state = demo_state_with("account_kind_state", ThemeMode::Light, false);
        assert_eq!(state.account_kind, AccountKind::Consumer);

        let _ = state.update(Message::BackendEvent(Box::new(
            BackendEvent::AccountKindLoaded(AccountKind::Business),
        )));
        assert_eq!(state.account_kind, AccountKind::Business);

        let _ = state.update(Message::BackendEvent(Box::new(
            BackendEvent::AccountRemoved,
        )));
        assert_eq!(state.account_kind, AccountKind::Consumer);
    }
}
