use super::AppState;
use crate::model::{BackendCommand, ChatId};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Photos of people known from outside the chat list, keyed by address.
#[derive(Debug, Default)]
pub struct PeoplePhotos(HashMap<Arc<str>, PathBuf>);

impl AppState {
    /// One source for a person's photo wherever they appear: group messages,
    /// member lists, status and starred rows.
    pub fn photo_of(&self, jid: &str) -> Option<&Path> {
        self.people_photos
            .0
            .get(jid)
            .map(PathBuf::as_path)
            .or_else(|| {
                self.chats
                    .iter()
                    .chain(self.chat_lock.chats())
                    .find(|chat| chat.id.as_str() == jid)
                    .and_then(|chat| chat.avatar_path.as_deref())
            })
    }

    pub(super) fn note_photo(&mut self, chat_id: &ChatId, path: PathBuf) {
        if let Some(chat) = self.chat_mut(chat_id) {
            chat.avatar_path = Some(path.clone());
        }
        self.people_photos
            .0
            .insert(Arc::from(chat_id.as_str()), path);
    }

    pub(super) fn forget_people_photos(&mut self) {
        self.people_photos = PeoplePhotos::default();
    }

    pub(super) fn ask_photos<'a>(&self, jids: impl IntoIterator<Item = &'a str>) {
        if self.demo_store.is_some() {
            return;
        }
        let mut seen = HashSet::new();
        let people: Vec<ChatId> = jids
            .into_iter()
            .filter(|jid| !jid.is_empty() && self.photo_of(jid).is_none() && seen.insert(*jid))
            .map(ChatId::new)
            .collect();
        if !people.is_empty() {
            self.send_backend(BackendCommand::LoadAvatars { people });
        }
    }

    pub(super) fn ask_group_sender_photos(&self, chat_id: &ChatId) {
        if !chat_id.is_group() || self.active_chat_id.as_ref() != Some(chat_id) {
            return;
        }
        self.ask_photos(
            self.messages
                .iter()
                .filter(|msg| !msg.from_me)
                .map(|msg| msg.sender_jid.as_ref()),
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::backend::BackendHandle;
    use crate::backend::test_support::temp_dir;
    use crate::model::{BackendCommand, BackendEvent, ChatId};
    use crate::state::demo_seed::{CHAT_MAYA, CHAT_RUST_CORE};
    use crate::state::{AppState, Message};
    use crate::views::test_support::demo_state_with;

    fn live(
        label: &str,
        open: Option<&str>,
    ) -> (AppState, async_channel::Receiver<BackendCommand>) {
        let mut state = demo_state_with(label, crate::model::ThemeMode::Dark, false);
        if let Some(chat) = open {
            let _ = state.update(Message::SelectChat(ChatId::from(chat)));
        }
        let (backend, commands) =
            BackendHandle::with_command_receiver(&temp_dir(label)).expect("test backend");
        state.demo_store = None;
        state.backend = Some(backend);
        (state, commands)
    }

    fn backend_event(event: BackendEvent) -> Message {
        Message::BackendEvent(Box::new(event))
    }

    fn asked(commands: &async_channel::Receiver<BackendCommand>) -> Vec<ChatId> {
        std::iter::from_fn(|| commands.try_recv().ok())
            .filter_map(|command| match command {
                BackendCommand::LoadAvatars { people } => Some(people),
                _ => None,
            })
            .flatten()
            .collect()
    }

    #[test]
    fn a_group_member_photo_is_asked_once_and_then_shown_everywhere() {
        let (mut state, commands) = live("people_photos_group", Some(CHAT_RUST_CORE));
        let group = ChatId::from(CHAT_RUST_CORE);
        let messages = state.messages.clone();
        let member = messages
            .iter()
            .find(|msg| !msg.from_me)
            .map(|msg| ChatId::new(msg.sender_jid.as_ref()))
            .expect("an incoming group message");
        let _ = asked(&commands);

        let _ = state.update(backend_event(BackendEvent::MessagesLoaded {
            chat_id: group.clone(),
            messages: messages.clone(),
            has_more_local: false,
            prepend: false,
        }));
        assert!(asked(&commands).contains(&member));

        let photo = temp_dir("people_photos_file").join("member.png");
        let _ = state.update(backend_event(BackendEvent::AvatarReady {
            chat_id: member.clone(),
            path: photo.clone(),
        }));
        assert_eq!(state.photo_of(member.as_str()), Some(photo.as_path()));

        let _ = state.update(backend_event(BackendEvent::MessagesLoaded {
            chat_id: group,
            messages,
            has_more_local: false,
            prepend: false,
        }));
        assert!(!asked(&commands).contains(&member));
    }

    #[test]
    fn a_contact_with_a_chat_uses_the_chat_photo() {
        let (mut state, _commands) = live("people_photos_chat", None);
        let photo = temp_dir("people_photos_chat_file").join("maya.png");
        let maya = ChatId::from(CHAT_MAYA);
        if let Some(chat) = state.chats.iter_mut().find(|chat| chat.id == maya) {
            chat.avatar_path = Some(photo.clone());
        }

        assert_eq!(state.photo_of(CHAT_MAYA), Some(photo.as_path()));
    }
}
