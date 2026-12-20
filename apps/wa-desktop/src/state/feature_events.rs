use super::{AppState, Message};
use crate::backend::api::FeatureEvent;
use iced::Task;

impl AppState {
    pub(super) fn handle_feature_event(&mut self, event: FeatureEvent) -> Task<Message> {
        match event {
            FeatureEvent::MessageContentChanged {
                chat_id,
                message_id,
                content,
            } => self.patch_content(&chat_id, &message_id, &content),
            FeatureEvent::FavoriteSelectionFinished {
                ticket,
                scope,
                applied,
            } => {
                if self.favorite_scope().as_ref() == Some(&scope) {
                    self.finish_favorite_selection(ticket, applied);
                }
            }
            FeatureEvent::FavoriteCandidates {
                ticket,
                scope,
                rows,
            } => {
                if self.favorite_scope().as_ref() == Some(&scope) {
                    self.receive_favorite_candidates(ticket, rows);
                }
            }
            FeatureEvent::StickersLoaded(stickers) => self.library.stickers = stickers,
            FeatureEvent::ReactorsLoaded {
                chat_id,
                message_id,
                reactors,
            } => self.reactors_loaded(&chat_id, &message_id, reactors),
            FeatureEvent::ContactsLoaded(contacts) => self.library.contacts = contacts,
            FeatureEvent::PersonChatsLoaded(pairs) => {
                let next = super::person_chats::PersonChats::new(pairs);
                if self.person_chats != next {
                    self.close_favorite_picker();
                }
                self.person_chats = next;
            }
            FeatureEvent::ArchiveSettingLoaded { unarchive_chats } => {
                self.unarchive_chats = unarchive_chats;
            }
            FeatureEvent::NumberLookedUp { digits, chat_id } => {
                self.number_looked_up(digits, chat_id);
            }
            FeatureEvent::ListsLoaded(lists) => {
                let before = self.selected_list().map(|list| list.chats.clone());
                self.library.lists = lists;
                if self.selected_list().is_none() {
                    self.library.selected_list = None;
                }
                if self.selected_list().map(|list| list.chats.clone()) != before {
                    self.request_list_chats();
                }
            }
            FeatureEvent::StatusPosted(status) => {
                self.statuses.retain(|known| known.id != status.id);
                self.statuses.insert(0, status);
            }
            FeatureEvent::ChannelPreviewed(preview) => {
                self.library.channel_preview = Some(preview);
            }
            FeatureEvent::ChannelFollowChanged {
                channel_id,
                followed,
            } => self.apply_follow_change(&channel_id, followed),
            FeatureEvent::ChannelPageLoaded(page) => self.apply_channel_page(page),
            FeatureEvent::MediaIndexLoaded(index) => {
                if self.active_chat_id.as_ref() == Some(&index.chat_id) {
                    self.library.media_index = Some(index);
                }
            }
            FeatureEvent::MediaHubLoaded { ticket, page } => self.media_hub_loaded(ticket, page),
            FeatureEvent::VoicePairChecked { pair, allowed } => {
                self.voice_pair_checked(*pair, allowed)
            }
            FeatureEvent::PrivacyLoaded(privacy) => self.account.privacy = privacy,
            FeatureEvent::BlockStateChecked {
                source,
                session,
                chat_id,
                blocked,
            } => self.accept_block_check(session, chat_id, blocked, source),
            FeatureEvent::BlockedLoaded { ticket, contacts } => {
                let same_session = self.demo_store.is_some()
                    || self
                        .account
                        .block_scope
                        .as_ref()
                        .is_some_and(|s| self.connected_block_scope().as_ref() == Some(s));
                self.account
                    .blocked
                    .finish(ticket, if same_session { contacts } else { None });
            }
            FeatureEvent::SecurityCodeLoaded { chat_id, codes } => {
                self.security_code_loaded(chat_id, codes);
            }
            FeatureEvent::ChatTimerChanged { chat_id, timer } => {
                self.chat_timer_changed(&chat_id, timer);
            }
            FeatureEvent::ChatTimerFailed { chat_id } => self.chat_timer_failed(&chat_id),
            FeatureEvent::DefaultTimerChanged(timer) => {
                self.account.default_timer = timer;
                self.save_preferences();
            }
            FeatureEvent::ProfilePhotoChanged(path) => self.account.profile_photo = path,
            FeatureEvent::Group(event) => return self.group_event(event),
        }
        Task::none()
    }
}
