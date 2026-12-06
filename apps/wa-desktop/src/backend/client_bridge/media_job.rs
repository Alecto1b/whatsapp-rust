use super::BridgeContext;
use super::dispatch::{off_thread, parse_jid, send_failed};
use super::media_send::{self, LocalMedia, MediaMeta, OutboundMedia};
use super::send::uploaded_attachment;
use crate::backend::store::UiCacheStore;
use crate::model::{
    AppError, BackendEvent, ChatId, MediaAttachment, MediaKind, MessageContent, ReceiptStatus,
    SendAs, UiMessage, avatar_color_index_for,
};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use wacore_binary::Jid;
use waproto::whatsapp as wa;
use whatsapp_rust::download::MediaType;
use whatsapp_rust::upload::UploadResponse;
use whatsapp_rust::{Client, SendRequest, UploadOptions};

pub(super) type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub(super) type BuildMessage =
    Box<dyn FnOnce(UploadResponse) -> (wa::Message, MediaAttachment) + Send>;

pub(super) struct SentMedia {
    pub id: Arc<str>,
    pub message: Arc<wa::Message>,
    pub attachment: MediaAttachment,
}

/// The upload and the send stay behind one call because the SDK's upload and
/// send results cannot be built outside it, so a fake replaces both at once.
pub(super) trait MediaUploader: Send + Sync {
    fn upload_and_send(
        &self,
        to: Jid,
        upload: (Vec<u8>, MediaType),
        build: BuildMessage,
    ) -> BoxFuture<'_, Result<SentMedia, AppError>>;
}

impl MediaUploader for Client {
    fn upload_and_send(
        &self,
        to: Jid,
        (bytes, media_type): (Vec<u8>, MediaType),
        build: BuildMessage,
    ) -> BoxFuture<'_, Result<SentMedia, AppError>> {
        Box::pin(async move {
            let upload = self
                .upload(bytes, media_type, UploadOptions::default())
                .await
                .map_err(|err| AppError::Media(format!("upload failed: {err}")))?;
            let (message, attachment) = build(upload);
            let sent = self
                .send(SendRequest::new(&to, message))
                .await
                .map_err(send_failed)?;
            Ok(SentMedia {
                id: Arc::from(sent.message_id.as_str()),
                message: sent.message,
                attachment,
            })
        })
    }
}

#[derive(Debug, Clone)]
pub(super) struct MediaSendJob {
    pub chat_id: ChatId,
    pub temp_id: Arc<str>,
    pub path: PathBuf,
    pub caption: Option<String>,
    pub send_as: SendAs,
}

#[derive(Clone)]
pub(super) struct MediaSendDeps {
    pub uploader: Arc<dyn MediaUploader>,
    pub store: UiCacheStore,
    pub evt_tx: async_channel::Sender<BackendEvent>,
    pub own_jid: Arc<str>,
}

impl MediaSendDeps {
    fn emit(&self, event: BackendEvent) {
        if let Err(err) = self.evt_tx.try_send(event) {
            log::warn!("backend event queue full/closed: {err}");
        }
    }
}

impl BridgeContext {
    pub(super) fn start_media_send(&mut self, job: MediaSendJob) {
        let Some(client) = self.client.clone() else {
            self.emit(BackendEvent::MessageSendFailed {
                chat_id: job.chat_id,
                temp_id: job.temp_id,
                error: "Not connected".to_string(),
            });
            return;
        };
        let deps = MediaSendDeps {
            own_jid: Arc::from(self.own_jid_string().unwrap_or_else(|| "me".to_string())),
            uploader: client,
            store: self.store.clone(),
            evt_tx: self.evt_tx.clone(),
        };
        self.spawn_media_send(job, deps);
    }

    pub(super) fn spawn_media_send(&mut self, job: MediaSendJob, deps: MediaSendDeps) {
        while self.media_sends.try_join_next().is_some() {}
        self.media_sends.spawn(send_media_job(job, deps));
    }
}

pub(super) async fn send_media_job(job: MediaSendJob, deps: MediaSendDeps) {
    let Err(err) = deliver(&job, &deps).await else {
        return;
    };
    let store = deps.store.clone();
    let (chat_id, temp_id) = (job.chat_id.clone(), Arc::clone(&job.temp_id));
    if let Err(store_err) =
        off_thread(move || store.update_receipt(&chat_id, &temp_id, ReceiptStatus::Failed)).await
    {
        log::warn!("mark media send failed: {store_err}");
    }
    deps.emit(BackendEvent::MessageSendFailed {
        chat_id: job.chat_id,
        temp_id: job.temp_id,
        error: err.to_string(),
    });
}

async fn deliver(job: &MediaSendJob, deps: &MediaSendDeps) -> Result<(), AppError> {
    let jid = parse_jid(&job.chat_id)?;
    let (path, send_as) = (job.path.clone(), job.send_as);
    let local = off_thread(move || media_send::read_local(&path, send_as)).await?;
    let LocalMedia {
        kind,
        media_type,
        mime_type,
        bytes,
        meta,
    } = local;

    let timestamp = wacore::time::now_secs();
    let pending = own_message(
        job,
        deps,
        (Arc::clone(&job.temp_id), timestamp),
        meta.describe(media_send::local_attachment(
            &job.path,
            job.send_as,
            Some(bytes.len() as u64),
        )),
        ReceiptStatus::Pending,
    );
    let store = deps.store.clone();
    let stored = pending.clone();
    let summary = off_thread(move || store.upsert_message(&stored, false)).await?;
    deps.emit(BackendEvent::MessageUpserted(Box::new(pending)));
    deps.emit(BackendEvent::ChatUpserted(Box::new(summary)));

    let upload = deps
        .uploader
        .upload_and_send(
            jid,
            (bytes, media_type),
            outbound_builder(job, kind, mime_type, meta),
        )
        .await?;

    let message = own_message(
        job,
        deps,
        (Arc::clone(&upload.id), timestamp),
        upload.attachment,
        ReceiptStatus::Sent,
    );
    let store = deps.store.clone();
    let (temp_id, stored, payload) = (Arc::clone(&job.temp_id), message.clone(), upload.message);
    let summary = off_thread(move || {
        store.confirm_sent_message(&stored.chat_id, &temp_id, &stored.id, ReceiptStatus::Sent)?;
        store.save_payload(&stored.chat_id, &stored.id, &payload)?;
        store.upsert_message(&stored, false)
    })
    .await?;
    deps.emit(BackendEvent::MessageSentConfirmed {
        chat_id: job.chat_id.clone(),
        temp_id: Arc::clone(&job.temp_id),
        server_id: upload.id,
        receipt: ReceiptStatus::Sent,
    });
    deps.emit(BackendEvent::MessageUpserted(Box::new(message)));
    deps.emit(BackendEvent::ChatUpserted(Box::new(summary)));
    Ok(())
}

fn outbound_builder(
    job: &MediaSendJob,
    kind: MediaKind,
    mime_type: String,
    meta: MediaMeta,
) -> BuildMessage {
    let (path, caption) = (job.path.clone(), job.caption.clone());
    Box::new(move |upload| {
        let attachment = meta.describe(uploaded_attachment(kind, &mime_type, &upload, path));
        let file_name = attachment
            .file_name
            .clone()
            .unwrap_or_else(|| "attachment".to_string());
        let proto = OutboundMedia::new(kind, &mime_type, &file_name, caption.as_deref(), &meta)
            .into_message(upload);
        (proto, attachment)
    })
}

fn own_message(
    job: &MediaSendJob,
    deps: &MediaSendDeps,
    (id, timestamp): (Arc<str>, i64),
    attachment: MediaAttachment,
    receipt: ReceiptStatus,
) -> UiMessage {
    UiMessage {
        id,
        chat_id: job.chat_id.clone(),
        sender_jid: Arc::clone(&deps.own_jid),
        sender_name: Arc::from("You"),
        sender_color_idx: avatar_color_index_for(&deps.own_jid),
        from_me: true,
        timestamp,
        content: MessageContent::Media {
            attachment: Box::new(attachment),
            caption: job.caption.clone(),
        },
        receipt,
        is_edited: false,
        is_starred: false,
        is_forwarded: false,
        quoted: None,
        reactions: Vec::new(),
    }
}
