use super::BridgeContext;
use crate::backend::media_cache::MediaCache;
use crate::backend::store::UiCacheStore;
use crate::model::{BackendEvent, ChatId, ChatSummary};
use futures::StreamExt;
use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::task::JoinSet;
use wacore_binary::JidExt;
use whatsapp_rust::http::{HttpClient, HttpRequest, UreqHttpClient};
use whatsapp_rust::{Client, Jid, ProfilePictureRequest, ProfilePictureTarget, ProfilePictureType};

const CONCURRENT_AVATARS: usize = 4;

/// Chats whose photo was already asked for in this run.
pub(super) type RequestedAvatars = Arc<Mutex<HashSet<ChatId>>>;

/// Photo downloads of the signed-in account, stopped when it signs out so none
/// writes into the erased cache.
#[derive(Default)]
pub(super) struct PhotoTasks(Mutex<JoinSet<()>>);

impl PhotoTasks {
    pub(super) fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) {
        let mut tasks = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        while tasks.try_join_next().is_some() {}
        tasks.spawn(work);
    }

    pub(super) async fn stop_all(&self) {
        let mut tasks = std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner));
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
    }
}

fn locked(requested: &RequestedAvatars) -> MutexGuard<'_, HashSet<ChatId>> {
    requested.lock().unwrap_or_else(PoisonError::into_inner)
}

fn needing_photo(chats: &[ChatSummary], requested: &HashSet<ChatId>) -> Vec<ChatId> {
    chats
        .iter()
        .filter(|chat| !chat.id.is_newsletter() && !requested.contains(&chat.id))
        .filter(|chat| !chat.avatar_path.as_ref().is_some_and(|path| path.is_file()))
        .map(|chat| chat.id.clone())
        .collect()
}

#[derive(Clone)]
struct AvatarFetcher {
    client: Arc<Client>,
    http_client: Arc<UreqHttpClient>,
    media_cache: MediaCache,
    store: UiCacheStore,
    events: async_channel::Sender<BackendEvent>,
    requested: RequestedAvatars,
}

impl AvatarFetcher {
    async fn fetch(&self, chat_id: ChatId) {
        if let Err(reason) = self.download(&chat_id).await {
            log::debug!("profile photo not loaded: {reason}");
            locked(&self.requested).remove(&chat_id);
        }
    }

    /// `Ok` also covers a contact without a visible photo, so only failures
    /// are asked again.
    async fn download(&self, chat_id: &ChatId) -> Result<(), String> {
        let jid: Jid = chat_id.as_str().parse().map_err(|_| "bad address")?;
        let target = if jid.is_group() {
            ProfilePictureTarget::Group(&jid)
        } else {
            ProfilePictureTarget::Contact(&jid)
        };
        let lookup = self
            .client
            .pictures()
            .lookup(ProfilePictureRequest::new(
                target,
                ProfilePictureType::Preview,
            ))
            .await
            .map_err(|err| err.to_string())?;
        let Some(picture) = lookup.found() else {
            return Ok(());
        };
        let response = self
            .http_client
            .execute(HttpRequest::get(&picture.url))
            .await
            .map_err(|err| err.to_string())?;
        if response.status_code >= 400 || response.body.is_empty() {
            return Err(format!("download status {}", response.status_code));
        }
        let path = self
            .media_cache
            .store_avatar_bytes(chat_id, &picture.id, response.body)
            .await
            .map_err(|err| err.to_string())?;
        let store = self.store.clone();
        let (key, saved, picture_id) = (chat_id.clone(), path.clone(), picture.id.clone());
        tokio::task::spawn_blocking(move || {
            store.update_chat_avatar(&key, Some(&saved), Some(&picture_id))
        })
        .await
        .map_err(|err| err.to_string())?
        .map_err(|err| err.to_string())?;
        self.events
            .try_send(BackendEvent::AvatarReady {
                chat_id: chat_id.clone(),
                path,
            })
            .map_err(|err| err.to_string())
    }
}

impl BridgeContext {
    fn avatar_fetcher(&self) -> Option<AvatarFetcher> {
        let client = self.client.clone().filter(|client| client.is_logged_in())?;
        Some(AvatarFetcher {
            client,
            http_client: Arc::clone(&self.http_client),
            media_cache: self.media_cache.clone(),
            store: self.store.clone(),
            events: self.evt_tx.clone(),
            requested: Arc::clone(&self.requested_avatars),
        })
    }

    /// Loads missing photos in the background so the command loop never waits.
    pub(super) fn queue_avatars(&self, chats: &[ChatSummary]) {
        let Some(fetcher) = self.avatar_fetcher() else {
            return;
        };
        let pending = {
            let mut requested = locked(&self.requested_avatars);
            let pending = needing_photo(chats, &requested);
            requested.extend(pending.iter().cloned());
            pending
        };
        if pending.is_empty() {
            return;
        }
        self.photo_tasks.spawn(async move {
            futures::stream::iter(pending)
                .for_each_concurrent(CONCURRENT_AVATARS, |chat_id| fetcher.fetch(chat_id))
                .await;
        });
    }

    /// A change is announced for one address, while the chat may be filed
    /// under another one of the same contact.
    pub(super) async fn apply_picture_change(&self, jid: &str, removed: bool) {
        let key = jid.to_string();
        let media = self.media_cache.clone();
        let applied = self
            .with_store(move |store| {
                let chats = store.chats_of_contact(&key)?;
                if removed {
                    media.forget_avatar(&ChatId::new(key.as_str()));
                    chats.iter().try_for_each(|chat| {
                        media.forget_avatar(&ChatId::new(chat.as_str()));
                        store.update_chat_avatar(&ChatId::new(chat.as_str()), None, None)
                    })?;
                }
                Ok(chats)
            })
            .await;
        match applied {
            Ok(chats) => {
                let person = ChatId::new(jid);
                let known_person = !removed
                    && !chats.iter().any(|chat| chat.as_str() == jid)
                    && locked(&self.requested_avatars).contains(&person);
                if known_person {
                    self.refresh_avatar(person);
                }
                for chat in chats.into_iter().map(ChatId::new) {
                    if removed {
                        self.emit_chat_upserted(&chat).await;
                    } else {
                        self.refresh_avatar(chat);
                    }
                }
            }
            Err(err) => log::warn!("picture change not applied: {err}"),
        }
    }

    /// Reloads one photo even if it is already cached.
    pub(super) fn refresh_avatar(&self, chat_id: ChatId) {
        let Some(fetcher) = self.avatar_fetcher() else {
            return;
        };
        locked(&self.requested_avatars).insert(chat_id.clone());
        self.photo_tasks
            .spawn(async move { fetcher.fetch(chat_id).await });
    }

    /// Photos of people met outside the chat list, such as group members and
    /// status authors. One kept from an earlier run is shown without asking.
    pub(super) async fn queue_people_avatars(&self, people: Vec<ChatId>) {
        let fresh: Vec<ChatId> = {
            let mut requested = locked(&self.requested_avatars);
            people
                .into_iter()
                .filter(|id| !id.is_newsletter() && requested.insert(id.clone()))
                .collect()
        };
        let media = self.media_cache.clone();
        let (cached, missing): (Vec<_>, Vec<_>) = tokio::task::spawn_blocking(move || {
            media
                .cached_avatars(fresh)
                .into_iter()
                .partition(|(_, path)| path.is_some())
        })
        .await
        .unwrap_or_default();
        for (chat_id, path) in cached {
            if let Some(path) = path {
                self.emit(BackendEvent::AvatarReady { chat_id, path });
            }
        }
        let missing: Vec<ChatId> = missing.into_iter().map(|(id, _)| id).collect();
        let Some(fetcher) = self.avatar_fetcher() else {
            let mut requested = locked(&self.requested_avatars);
            missing.iter().for_each(|id| {
                requested.remove(id);
            });
            return;
        };
        self.photo_tasks.spawn(async move {
            futures::stream::iter(missing)
                .for_each_concurrent(CONCURRENT_AVATARS, |chat_id| fetcher.fetch(chat_id))
                .await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::demo_seed::build_demo_dataset;

    #[test]
    fn only_chats_without_a_photo_are_asked_for_and_only_once() {
        let seeded = build_demo_dataset().chats.remove(0);
        let chat = |id: &str, path: Option<&str>| ChatSummary {
            id: ChatId::new(id),
            avatar_path: path.map(Into::into),
            ..seeded.clone()
        };
        let existing = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
        let chats = [
            chat("100000000000001@lid", None),
            chat("100000000000002@lid", Some(existing)),
            chat("100000000000003@lid", None),
            chat("120363000000000001@newsletter", None),
        ];
        let requested = HashSet::from([ChatId::new("100000000000003@lid")]);

        assert_eq!(
            needing_photo(&chats, &requested),
            [ChatId::new("100000000000001@lid")]
        );
    }
}
