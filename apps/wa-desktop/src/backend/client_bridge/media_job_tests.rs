use super::media_job::{
    BoxFuture, BuildMessage, MediaSendDeps, MediaSendJob, MediaUploader, SentMedia,
};
use super::media_send::local_attachment;
use super::session_end::tests::{Account, linked_account, run};
use crate::backend::store::AudienceMember;
use crate::model::{
    AppError, BackendCommand, BackendEvent, ChatFilter, ChatId, MediaQuality, MessageContent,
    ReceiptStatus, SendAs, UiMessage, optimistic_id,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;
use wacore_binary::Jid;
use waproto::whatsapp as wa;
use whatsapp_rust::SendOptions;
use whatsapp_rust::download::MediaType;

const CHAT: &str = "15550100001@s.whatsapp.net";

/// Each upload waits for the gate opened for its file contents. Message ids are
/// handed out in order as `srv-1`, `srv-2`, ...
#[derive(Default)]
struct GatedUploader {
    calls: AtomicUsize,
    ids: AtomicUsize,
    gates: Mutex<HashMap<Vec<u8>, oneshot::Receiver<()>>>,
    expirations: Mutex<HashMap<Vec<u8>, Option<u32>>>,
    audience: Vec<AudienceMember>,
}

impl GatedUploader {
    fn gate(&self, contents: &[u8]) -> oneshot::Sender<()> {
        let (open, wait) = oneshot::channel();
        self.gates
            .lock()
            .expect("gates")
            .insert(contents.to_vec(), wait);
        open
    }
}

impl MediaUploader for GatedUploader {
    fn new_message_id(&self) -> Arc<str> {
        Arc::from(format!(
            "srv-{}",
            self.ids.fetch_add(1, Ordering::SeqCst) + 1
        ))
    }

    fn upload_and_send(
        &self,
        _to: Jid,
        options: SendOptions,
        (bytes, _media_type): (Vec<u8>, MediaType),
        _build: BuildMessage,
    ) -> BoxFuture<'_, Result<SentMedia, AppError>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.expirations
            .lock()
            .expect("expirations")
            .insert(bytes.clone(), options.ephemeral_expiration);
        let gate = self.gates.lock().expect("gates").remove(&bytes);
        let sent_name = format!("{}.pdf", String::from_utf8_lossy(&bytes));
        let audience = self.audience.clone();
        Box::pin(async move {
            let wait = gate.ok_or_else(|| AppError::Media("upload failed".to_string()))?;
            wait.await
                .map_err(|_| AppError::Media("upload failed".to_string()))?;
            Ok(SentMedia {
                message: Arc::new(wa::Message::default()),
                attachment: local_attachment(Path::new(&sent_name), SendAs::Document, None),
                audience,
            })
        })
    }
}

fn deps(account: &Account, uploader: &Arc<GatedUploader>) -> MediaSendDeps {
    MediaSendDeps {
        uploader: Arc::clone(uploader) as Arc<dyn MediaUploader>,
        store: account.ctx.store.clone(),
        evt_tx: account.ctx.evt_tx.clone(),
        own_jid: Arc::from("15550100099@s.whatsapp.net"),
    }
}

fn job(path: PathBuf, temp_id: &str) -> MediaSendJob {
    MediaSendJob {
        chat_id: ChatId::from(CHAT),
        temp_id: Arc::from(temp_id),
        path,
        caption: None,
        send_as: SendAs::Document,
        quality: MediaQuality::Standard,
    }
}

fn file(account: &Account, name: &str, contents: &[u8]) -> PathBuf {
    let path = account.ctx.config.data_dir.join(name);
    std::fs::write(&path, contents).expect("file");
    path
}

async fn events_until(
    account: &Account,
    seen: &mut Vec<BackendEvent>,
    done: impl Fn(&[BackendEvent]) -> bool,
) {
    let waited = tokio::time::timeout(Duration::from_secs(10), async {
        while !done(seen) {
            seen.extend(account.drain());
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert!(waited.is_ok(), "timed out, events so far: {seen:?}");
}

fn confirmed(events: &[BackendEvent], temp: &str) -> Option<Arc<str>> {
    events.iter().find_map(|event| match event {
        BackendEvent::MessageSentConfirmed {
            temp_id, server_id, ..
        } if temp_id.as_ref() == temp => Some(Arc::clone(server_id)),
        _ => None,
    })
}

fn sent(events: &[BackendEvent], id: &str) -> bool {
    events.iter().any(|event| {
        matches!(event, BackendEvent::MessageUpserted(m)
            if m.id.as_ref() == id && m.receipt == ReceiptStatus::Sent)
    })
}

fn stored(account: &Account, id: &str) -> UiMessage {
    let (messages, _) = account
        .ctx
        .store
        .query_messages(&ChatId::from(CHAT), None, 50)
        .expect("messages");
    messages
        .into_iter()
        .find(|m| m.id.as_ref() == id)
        .expect("stored message")
}

fn file_name(message: &UiMessage) -> Option<String> {
    match &message.content {
        MessageContent::Media { attachment, .. } => attachment.file_name.clone(),
        _ => None,
    }
}

fn failure(events: &[BackendEvent], temp: &str) -> Option<String> {
    events.iter().find_map(|event| match event {
        BackendEvent::MessageSendFailed { temp_id, error, .. } if temp_id.as_ref() == temp => {
            Some(error.clone())
        }
        _ => None,
    })
}

#[test]
fn out_of_order_uploads_confirm_their_own_bubbles() {
    let mut account = linked_account("media-order");
    let uploader = Arc::new(GatedUploader::default());
    let open_first = uploader.gate(b"first");
    let open_second = uploader.gate(b"second");
    let first = file(&account, "first.pdf", b"first");
    let second = file(&account, "second.pdf", b"second");
    let (temp_first, temp_second) = (optimistic_id(1), optimistic_id(2));

    let (first_id, second_id) = run(async {
        let deps = deps(&account, &uploader);
        account
            .ctx
            .spawn_media_send(job(first, &temp_first), deps.clone());
        account
            .ctx
            .spawn_media_send(job(second, &temp_second), deps);
        let mut seen = Vec::new();
        events_until(&account, &mut seen, |e| {
            confirmed(e, &temp_first).is_some() && confirmed(e, &temp_second).is_some()
        })
        .await;
        let first_id = confirmed(&seen, &temp_first).expect("first id");
        let second_id = confirmed(&seen, &temp_second).expect("second id");
        open_second.send(()).expect("second gate");
        events_until(&account, &mut seen, |e| sent(e, &second_id)).await;
        assert!(!sent(&seen, &first_id));
        open_first.send(()).expect("first gate");
        events_until(&account, &mut seen, |e| sent(e, &first_id)).await;
        (first_id, second_id)
    });

    assert_ne!(first_id, second_id);
    let (first_row, second_row) = (stored(&account, &first_id), stored(&account, &second_id));
    assert_eq!(file_name(&first_row).as_deref(), Some("first.pdf"));
    assert_eq!(file_name(&second_row).as_deref(), Some("second.pdf"));
    assert_eq!(first_row.receipt, ReceiptStatus::Sent);
    assert_eq!(second_row.receipt, ReceiptStatus::Sent);
}

#[test]
fn a_group_file_keeps_who_it_was_sent_to() {
    let mut account = linked_account("media-audience");
    let member = |jid: &str| AudienceMember {
        member: jid.to_string(),
        alternate: None,
    };
    let uploader = Arc::new(GatedUploader {
        audience: vec![
            member("15550100002@s.whatsapp.net"),
            member("15550100003@s.whatsapp.net"),
        ],
        ..GatedUploader::default()
    });
    let open = uploader.gate(b"shared");
    let shared = file(&account, "shared.pdf", b"shared");
    let temp = optimistic_id(1);
    let group = ChatId::from("120363000000000077@g.us");

    let id = run(async {
        let job = MediaSendJob {
            chat_id: group.clone(),
            ..job(shared, &temp)
        };
        account.ctx.spawn_media_send(job, deps(&account, &uploader));
        open.send(()).expect("gate");
        let mut seen = Vec::new();
        events_until(&account, &mut seen, |e| {
            confirmed(e, &temp).is_some_and(|id| sent(e, &id))
        })
        .await;
        confirmed(&seen, &temp).expect("message id")
    });

    let audience = account.ctx.store.message_audience(&group, &id);
    assert_eq!(audience.expect("audience"), Some(2));
}

#[test]
fn a_delivery_receipt_that_beats_the_send_result_is_kept() {
    let mut account = linked_account("media-early-receipt");
    let uploader = Arc::new(GatedUploader::default());
    let open = uploader.gate(b"quick");
    let quick = file(&account, "quick.pdf", b"quick");
    let temp = optimistic_id(1);

    let id = run(async {
        account
            .ctx
            .spawn_media_send(job(quick, &temp), deps(&account, &uploader));
        let mut seen = Vec::new();
        events_until(&account, &mut seen, |e| confirmed(e, &temp).is_some()).await;
        let id = confirmed(&seen, &temp).expect("message id");
        let upgraded = account
            .ctx
            .store
            .update_receipt(&ChatId::from(CHAT), &id, ReceiptStatus::Delivered)
            .expect("receipt");
        assert!(upgraded, "the receipt should find the pending row");
        open.send(()).expect("gate");
        events_until(&account, &mut seen, |e| sent(e, &id)).await;
        id
    });

    assert_eq!(stored(&account, &id).receipt, ReceiptStatus::Delivered);
}

#[test]
fn a_file_sent_into_a_chat_with_a_timer_carries_the_timer() {
    let mut account = linked_account("media-timer");
    let uploader = Arc::new(GatedUploader::default());
    let open_before = uploader.gate(b"before");
    let open_after = uploader.gate(b"after");
    let before = file(&account, "before.pdf", b"before");
    let after = file(&account, "after.pdf", b"after");
    let (temp_before, temp_after) = (optimistic_id(1), optimistic_id(2));

    run(async {
        account
            .ctx
            .spawn_media_send(job(before, &temp_before), deps(&account, &uploader));
        open_before.send(()).expect("gate");
        let mut seen = Vec::new();
        events_until(&account, &mut seen, |e| {
            confirmed(e, &temp_before).is_some_and(|id| sent(e, &id))
        })
        .await;
        account
            .ctx
            .store
            .set_chat_timer(&ChatId::from(CHAT), 604_800)
            .expect("timer");
        account
            .ctx
            .spawn_media_send(job(after, &temp_after), deps(&account, &uploader));
        open_after.send(()).expect("gate");
        events_until(&account, &mut seen, |e| {
            confirmed(e, &temp_after).is_some_and(|id| sent(e, &id))
        })
        .await;
    });

    let expirations = uploader.expirations.lock().expect("expirations");
    assert_eq!(expirations.get(b"before".as_slice()), Some(&None));
    assert_eq!(expirations.get(b"after".as_slice()), Some(&Some(604_800)));
}

#[test]
fn a_retry_resends_under_the_id_the_bubble_already_has() {
    let mut account = linked_account("media-retry-id");
    let uploader = Arc::new(GatedUploader::default());
    let open = uploader.gate(b"again");
    let again = file(&account, "again.pdf", b"again");
    open.send(()).expect("gate");

    let events = run(async {
        account
            .ctx
            .spawn_media_send(job(again, "srv-earlier"), deps(&account, &uploader));
        let mut seen = Vec::new();
        events_until(&account, &mut seen, |e| sent(e, "srv-earlier")).await;
        seen
    });

    assert_eq!(confirmed(&events, "srv-earlier"), None);
    assert_eq!(uploader.ids.load(Ordering::SeqCst), 0);
    assert_eq!(stored(&account, "srv-earlier").receipt, ReceiptStatus::Sent);
}

#[test]
fn a_file_deleted_before_sending_fails_without_uploading() {
    let mut account = linked_account("media-missing");
    let uploader = Arc::new(GatedUploader::default());
    let gone = account.ctx.config.data_dir.join("gone.pdf");

    let events = run(async {
        account
            .ctx
            .spawn_media_send(job(gone, "tmp-gone"), deps(&account, &uploader));
        let mut seen = Vec::new();
        events_until(&account, &mut seen, |e| failure(e, "tmp-gone").is_some()).await;
        seen
    });

    let error = failure(&events, "tmp-gone").expect("failure event");
    assert!(error.contains("File not found"), "{error}");
    assert_eq!(uploader.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn an_upload_in_flight_does_not_hold_up_other_commands() {
    let mut account = linked_account("media-busy");
    let uploader = Arc::new(GatedUploader::default());
    let _never_opened = uploader.gate(b"big");
    let big = file(&account, "big.pdf", b"big");

    let events = run(async {
        account
            .ctx
            .spawn_media_send(job(big, "tmp-big"), deps(&account, &uploader));
        let handled = tokio::time::timeout(
            Duration::from_secs(10),
            account.ctx.handle_command(BackendCommand::LoadChats {
                filter: ChatFilter::All,
                search: String::new(),
                include_archived: false,
                limit: 50,
                offset: 0,
            }),
        )
        .await;
        assert!(handled.is_ok());
        account.drain()
    });

    assert!(
        events
            .iter()
            .any(|e| matches!(e, BackendEvent::ChatsLoaded { .. }))
    );
    assert!(events.iter().all(|e| !matches!(
        e,
        BackendEvent::MessageUpserted(m) if m.receipt == ReceiptStatus::Sent
    )));
}

#[test]
fn logging_out_stops_uploads_in_flight() {
    let mut account = linked_account("media-logout");
    let uploader = Arc::new(GatedUploader::default());
    let open = uploader.gate(b"late");
    let late = file(&account, "late.pdf", b"late");

    let events = run(async {
        account
            .ctx
            .spawn_media_send(job(late, "tmp-late"), deps(&account, &uploader));
        let mut seen = Vec::new();
        events_until(&account, &mut seen, |e| {
            e.iter()
                .any(|e| matches!(e, BackendEvent::MessageUpserted(_)))
        })
        .await;
        account
            .ctx
            .end_session("Logged out by user".to_string())
            .await;
        let opened_after_logout = open.send(()).is_ok();
        tokio::time::sleep(Duration::from_millis(50)).await;
        seen.extend(account.drain());
        (seen, opened_after_logout)
    });

    let (events, opened_after_logout) = events;
    assert!(!opened_after_logout, "the upload task should be gone");
    let removed = events
        .iter()
        .position(|e| matches!(e, BackendEvent::AccountRemoved))
        .expect("account removed");
    assert!(events[removed..].iter().all(|e| !matches!(
        e,
        BackendEvent::MessageSentConfirmed { .. }
            | BackendEvent::MessageSendFailed { .. }
            | BackendEvent::MessageUpserted(_)
            | BackendEvent::ChatUpserted(_)
    )));
}

#[test]
fn a_group_read_during_upload_is_published_when_the_send_completes() {
    use wacore::types::events::Receipt;
    use wacore::types::message::MessageSource;
    use wacore::types::presence::ReceiptType;

    const MEMBER: &str = "15550100002@s.whatsapp.net";
    let mut account = linked_account("media-early-group-read");
    let uploader = Arc::new(GatedUploader {
        audience: vec![AudienceMember {
            member: MEMBER.to_owned(),
            alternate: None,
        }],
        ..GatedUploader::default()
    });
    let open = uploader.gate(b"shared");
    let shared = file(&account, "shared.pdf", b"shared");
    let temp = optimistic_id(1);
    let group = ChatId::from("120363000000000077@g.us");

    run(async {
        let job = MediaSendJob {
            chat_id: group.clone(),
            ..job(shared, &temp)
        };
        account.ctx.spawn_media_send(job, deps(&account, &uploader));
        let mut seen = Vec::new();
        events_until(&account, &mut seen, |events| {
            confirmed(events, &temp).is_some()
        })
        .await;
        let id = confirmed(&seen, &temp).expect("message id");
        let receipt = Receipt::builder()
            .message_ids(vec![id.as_ref().into()])
            .source(MessageSource {
                chat: group.as_str().parse().expect("group"),
                sender: MEMBER.parse().expect("member"),
                ..MessageSource::default()
            })
            .timestamp(wacore::time::now_utc())
            .r#type(ReceiptType::Read)
            .offline(false)
            .build();
        account.ctx.apply_receipt(&receipt).await;

        let store = &account.ctx.store;
        let stored = || store.get_message(&group, &id).expect("query").expect("row");
        assert_eq!(stored().receipt, ReceiptStatus::Pending);
        assert_eq!(
            store.message_receipts(&group, &id).expect("receipts").len(),
            1
        );

        open.send(()).expect("gate");
        let completed = |event: &BackendEvent| match event {
            BackendEvent::MessageUpserted(message)
                if message.id == id && message.receipt != ReceiptStatus::Pending =>
            {
                Some(message.receipt)
            }
            _ => None,
        };
        events_until(&account, &mut seen, |events| {
            events.iter().any(|event| completed(event).is_some())
        })
        .await;

        assert_eq!(
            store.group_ticks(&group, &id).expect("ticks"),
            Some(ReceiptStatus::Read)
        );
        assert_eq!(stored().receipt, ReceiptStatus::Read);
        assert_eq!(seen.iter().find_map(completed), Some(ReceiptStatus::Read));
    });
}
