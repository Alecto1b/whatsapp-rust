use super::BridgeContext;
use crate::backend::media_cache::MediaCache;
use crate::backend::store::UiCacheStore;
use crate::model::{AppError, BackendEvent, ChatId};
use futures::future::BoxFuture;
use std::collections::VecDeque;
use std::sync::Arc;
use whatsapp_rust::Client;

const MAX_QUEUED: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DownloadKey(ChatId, Arc<str>);

impl DownloadKey {
    pub(super) fn failed(self, error: impl Into<String>) -> BackendEvent {
        BackendEvent::MediaFailed {
            chat_id: self.0,
            message_id: self.1,
            error: error.into(),
        }
    }
}

type Job = (DownloadKey, BoxFuture<'static, BackendEvent>);

/// A single active task progresses even when the bridge is handling another
/// command, including Forward, which uses the same media cache.
#[derive(Default)]
pub(super) struct Downloads {
    active: Option<(DownloadKey, tokio::task::JoinHandle<BackendEvent>)>,
    pending: VecDeque<Job>,
}

impl Downloads {
    pub(super) fn has_work(&self) -> bool {
        self.active.is_some()
    }

    fn enqueue(&mut self, key: DownloadKey, job: BoxFuture<'static, BackendEvent>) -> bool {
        if self
            .active
            .as_ref()
            .is_some_and(|(active, _)| *active == key)
            || self.pending.iter().any(|(pending, _)| *pending == key)
        {
            return true;
        }
        if self.active.is_none() {
            self.active = Some((key, tokio::spawn(job)));
        } else if self.pending.len() < MAX_QUEUED {
            self.pending.push_back((key, job));
        } else {
            return false;
        }
        true
    }

    pub(super) async fn next(&mut self) -> Option<BackendEvent> {
        let (key, task) = self.active.as_mut()?;
        let event = task
            .await
            .unwrap_or_else(|error| key.clone().failed(format!("Media download task: {error}")));
        self.active = self
            .pending
            .pop_front()
            .map(|(key, job)| (key, tokio::spawn(job)));
        Some(event)
    }

    /// Drop queued transfers, but let the active task finish writing before a
    /// caller wipes the account cache. Its result is not delivered as success.
    pub(super) async fn drain_for_disconnect(&mut self) -> Vec<DownloadKey> {
        let mut keys = Vec::with_capacity(self.pending.len() + 1);
        if let Some((key, task)) = self.active.take() {
            let _ = task.await;
            keys.push(key);
        }
        keys.extend(self.pending.drain(..).map(|(key, _)| key));
        keys
    }
}

impl BridgeContext {
    pub(super) fn queue_media_download(&mut self, chat_id: ChatId, message_id: Arc<str>) {
        let key = DownloadKey(chat_id, message_id);
        let Some(client) = self.client.clone() else {
            self.emit(key.failed("Not connected"));
            return;
        };
        let future = run_download(
            key.clone(),
            self.store.clone(),
            self.media_cache.clone(),
            client,
        );
        if !self.media_downloads.enqueue(key.clone(), Box::pin(future)) {
            self.emit(key.failed("Media download queue is full. Try again shortly."));
        }
    }
}

async fn run_download(
    key: DownloadKey,
    store: UiCacheStore,
    cache: MediaCache,
    client: Arc<Client>,
) -> BackendEvent {
    let cid = key.0.clone();
    let mid = key.1.clone();
    let lookup = store.clone();
    let attachment =
        super::dispatch::off_thread(move || lookup.get_message_media_attachment(&cid, &mid))
            .await
            .and_then(|attachment| {
                attachment.ok_or_else(|| AppError::Media("Attachment metadata not found".into()))
            });
    let attachment = match attachment {
        Ok(attachment) => attachment,
        Err(error) => return key.failed(error.to_string()),
    };

    match cache
        .download_attachment(&client, &key.0, &key.1, &attachment)
        .await
    {
        Ok(downloaded) => {
            let cid = key.0.clone();
            let mid = key.1.clone();
            let lp = downloaded.local_path.clone();
            let tp = downloaded.thumb_path.clone();
            let _ = super::dispatch::off_thread(move || {
                store.update_message_media_paths(&cid, &mid, &lp, tp.as_deref())
            })
            .await;
            BackendEvent::MediaReady {
                chat_id: key.0,
                message_id: key.1,
                local_path: downloaded.local_path,
                thumb_path: downloaded.thumb_path,
            }
        }
        Err(error) => key.failed(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::FutureExt;
    use std::future::pending;

    fn key(id: usize) -> DownloadKey {
        DownloadKey(ChatId::new("test@g.us"), Arc::from(id.to_string()))
    }

    fn completed(id: usize) -> Job {
        (
            key(id),
            async move { key(id).failed("synthetic result") }.boxed(),
        )
    }

    #[tokio::test]
    async fn media_download_deduplicates_and_preserves_order() {
        let mut downloads = Downloads::default();
        for id in [1, 1, 2, 2, 3] {
            let (key, future) = completed(id);
            assert!(downloads.enqueue(key, future));
        }
        for id in [1, 2, 3] {
            assert!(matches!(
                downloads.next().await,
                Some(BackendEvent::MediaFailed { message_id, .. }) if message_id == key(id).1
            ));
        }
        assert!(!downloads.has_work());
    }

    #[tokio::test]
    async fn media_download_wait_can_be_dropped_without_losing_the_active_job() {
        let mut downloads = Downloads::default();
        let (send, receive) = tokio::sync::oneshot::channel();
        assert!(
            downloads.enqueue(
                key(1),
                async move {
                    receive.await.unwrap();
                    key(1).failed("synthetic result")
                }
                .boxed(),
            )
        );
        assert!(downloads.next().now_or_never().is_none());
        send.send(()).unwrap();
        assert!(downloads.next().await.is_some());
        assert!(!downloads.has_work());
    }

    #[tokio::test]
    async fn media_download_queue_is_bounded_and_cancel_drains_all_keys() {
        let mut downloads = Downloads::default();
        let (send, receive) = tokio::sync::oneshot::channel();
        assert!(
            downloads.enqueue(
                key(0),
                async move {
                    receive.await.unwrap();
                    key(0).failed("synthetic result")
                }
                .boxed(),
            )
        );
        for id in 1..=MAX_QUEUED {
            let (key, future) = completed(id);
            assert!(downloads.enqueue(key, future));
        }
        assert!(!downloads.enqueue(key(MAX_QUEUED + 1), pending().boxed()));
        let keys = {
            let drain = downloads.drain_for_disconnect();
            tokio::pin!(drain);
            assert!(futures::poll!(drain.as_mut()).is_pending());
            send.send(()).unwrap();
            drain.await
        };
        assert_eq!(keys, (0..=MAX_QUEUED).map(key).collect::<Vec<_>>());
        assert!(downloads.next().await.is_none());
        let (key, future) = completed(0);
        assert!(downloads.enqueue(key, future));
        assert!(downloads.next().await.is_some());
    }
}
