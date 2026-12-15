use super::BridgeContext;
use crate::backend::media_cache::MediaCache;
use crate::backend::store::UiCacheStore;
use crate::model::{AppError, BackendEvent, ChatId};
use futures::future::BoxFuture;
use std::collections::VecDeque;
use std::sync::Arc;
use wacore::proto_helpers::MessageExt;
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
    let attachment =
        super::dispatch::off_thread(move || store.get_message_media_attachment(&cid, &mid))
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
        Ok(downloaded) => BackendEvent::MediaReady {
            chat_id: key.0,
            message_id: key.1,
            local_path: downloaded.local_path,
            thumb_path: downloaded.thumb_path,
        },
        Err(error) => key.failed(error.to_string()),
    }
}

// Run only after select! picks this transfer. While the bridge awaits the
// write it cannot process a replay between the identity check and UI event.
pub(super) async fn finish_download(store: UiCacheStore, event: BackendEvent) -> BackendEvent {
    let BackendEvent::MediaReady {
        chat_id,
        message_id,
        local_path,
        thumb_path,
    } = event
    else {
        return event;
    };
    let key = DownloadKey(chat_id.clone(), message_id.clone());
    let result = super::dispatch::off_thread(move || {
        if store
            .load_payload(&chat_id, &message_id)?
            .is_some_and(|payload| payload.is_view_once())
        {
            return Ok(None);
        }
        let saved = store.update_message_media_paths(
            &chat_id,
            &message_id,
            &local_path,
            thumb_path.as_deref(),
        )?;
        Ok(saved.then_some(BackendEvent::MediaReady {
            chat_id,
            message_id,
            local_path,
            thumb_path,
        }))
    })
    .await;
    match result {
        Ok(Some(ready)) => ready,
        Ok(None) => key.failed("Attachment changed. Try downloading again."),
        Err(error) => key.failed(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::FutureExt;
    use std::future::{Future, pending};
    use std::time::Duration;

    async fn bounded<T>(phase: &str, future: impl Future<Output = T>) -> T {
        tokio::time::timeout(Duration::from_secs(10), future)
            .await
            .unwrap_or_else(|_| panic!("media download test stalled: {phase}"))
    }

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
    async fn media_download_replaced_in_flight_does_not_publish_ready() {
        use super::super::{local_attachment, session_end::tests::linked_account};
        use crate::backend::media_cache::attachment_stem;
        use crate::model::{MediaDownloadState, MessageContent, SendAs};

        let mut account = linked_account("download-replaced");
        let chat = ChatId::from("15550100001@s.whatsapp.net");
        let store = account.ctx.store.clone();
        let mut message = store.get_message(&chat, "m-1").unwrap().unwrap();
        let dir = account.ctx.config.data_dir.join("media/files");
        let mut photo = local_attachment(&dir.join("image.png"), SendAs::Detect, None);
        photo.download_state = MediaDownloadState::RemoteAvailable;
        photo.local_path = None;
        photo.file_sha256 = Some(vec![7; 32]);
        let stem = attachment_stem(&chat, "m-1", photo.kind, &[7; 32]);
        message.content = MessageContent::Media {
            attachment: Box::new(photo),
            caption: None,
        };
        store.upsert_message(&message, false).unwrap();

        let downloads = &mut account.ctx.media_downloads;
        let key = DownloadKey(chat.clone(), Arc::from("m-1"));
        let (send, receive) = tokio::sync::oneshot::channel();
        assert!(
            downloads.enqueue(
                key.clone(),
                async move {
                    bounded("wait for transfer release", receive).await.unwrap();
                    let local_path = dir.join(format!("{stem}.png"));
                    std::fs::write(&local_path, b"previous photo").unwrap();
                    BackendEvent::MediaReady {
                        chat_id: key.0,
                        message_id: key.1,
                        local_path,
                        thumb_path: None,
                    }
                }
                .boxed(),
            )
        );

        let MessageContent::Media { attachment, .. } = &mut message.content else {
            panic!("expected photo");
        };
        attachment.file_sha256 = Some(vec![8; 32]);
        store.upsert_message(&message, false).unwrap();
        send.send(()).unwrap();
        let result = bounded("collect transfer result", downloads.next())
            .await
            .unwrap();
        assert!(matches!(
            bounded(
                "persist transfer result",
                finish_download(store.clone(), result)
            )
            .await,
            BackendEvent::MediaFailed { .. }
        ));
        let current = store
            .get_message_media_attachment(&chat, "m-1")
            .unwrap()
            .unwrap();
        assert!(current.local_path.is_none());
        assert_eq!(current.download_state, MediaDownloadState::RemoteAvailable);
    }

    #[tokio::test]
    async fn media_download_drains_before_account_erasure() {
        use super::super::session_end::tests::linked_account;
        use crate::model::BackendCommand;

        let mut account = linked_account("download-unlink");
        let file = account.ctx.config.data_dir.join("media/files/late.png");
        let partial = file.with_extension("png.part");
        let target = file.clone();
        let source = partial.clone();
        let (release, hold) = tokio::sync::oneshot::channel();
        let (started, wait_started) = tokio::sync::oneshot::channel();
        let downloads = &mut account.ctx.media_downloads;
        assert!(
            downloads.enqueue(
                key(1),
                async move {
                    std::fs::write(&source, b"in-flight download").unwrap();
                    started.send(()).unwrap();
                    bounded("wait for logout to release transfer", hold)
                        .await
                        .unwrap();
                    std::fs::rename(source, &target).unwrap();
                    BackendEvent::MediaReady {
                        chat_id: key(1).0,
                        message_id: key(1).1,
                        local_path: target,
                        thumb_path: None,
                    }
                }
                .boxed(),
            )
        );
        assert!(downloads.enqueue(key(2), pending().boxed()));
        bounded("wait for partial file", wait_started)
            .await
            .unwrap();

        let other_chat = ChatId::new("another-test@g.us");
        assert!(
            bounded(
                "switch chat during download",
                account.ctx.handle_command(BackendCommand::LoadMessages {
                    chat_id: other_chat.clone(),
                    before_ts: None,
                    limit: 10,
                }),
            )
            .await
        );
        let chat_loaded = account.drain().iter().any(|event| {
            matches!(event, BackendEvent::MessagesLoaded { chat_id, .. } if chat_id == &other_chat)
        });
        assert!(chat_loaded);

        {
            let end = account.ctx.end_session("unlinked".into());
            tokio::pin!(end);
            assert!(futures::poll!(end.as_mut()).is_pending());
            assert!(partial.is_file());
            release.send(()).unwrap();
            bounded("finish account erasure", end).await;
        }
        assert!(!file.exists());
        assert!(!partial.exists());
        assert!(!account.ctx.media_downloads.has_work());
        let events = account.drain();
        let removed = events
            .iter()
            .position(|event| matches!(event, BackendEvent::AccountRemoved))
            .expect("account removed");
        for id in [1, 2] {
            let expected = key(id).1;
            let reset = events[..removed].iter().any(|event| {
                matches!(event, BackendEvent::MediaFailed { message_id, .. } if message_id == &expected)
            });
            assert!(reset);
        }
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, BackendEvent::MediaReady { .. }))
        );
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
                bounded("collect transfer result", downloads.next()).await,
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
                    bounded("wait for transfer release", receive).await.unwrap();
                    key(1).failed("synthetic result")
                }
                .boxed(),
            )
        );
        assert!(downloads.next().now_or_never().is_none());
        send.send(()).unwrap();
        assert!(
            bounded("collect transfer result", downloads.next())
                .await
                .is_some()
        );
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
                    bounded("wait for transfer release", receive).await.unwrap();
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
            bounded("drain transfer queue", drain).await
        };
        assert_eq!(keys, (0..=MAX_QUEUED).map(key).collect::<Vec<_>>());
        assert!(
            bounded("collect transfer result", downloads.next())
                .await
                .is_none()
        );
        let (key, future) = completed(0);
        assert!(downloads.enqueue(key, future));
        assert!(
            bounded("collect transfer result", downloads.next())
                .await
                .is_some()
        );
    }
}
