use super::media_job::{
    BoxFuture, BuildMessage, MediaSendDeps, MediaSendJob, MediaUploader, SentMedia,
};
use super::media_send::local_attachment;
use super::session_end::tests::{Account, linked_account, run};
use crate::model::{AppError, BackendCommand, BackendEvent, ChatFilter, ChatId, SendAs};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;
use wacore_binary::Jid;
use waproto::whatsapp as wa;
use whatsapp_rust::download::MediaType;

const CHAT: &str = "15550100001@s.whatsapp.net";

type Gate = (Arc<str>, oneshot::Receiver<()>);

/// Each upload waits for the gate opened for its file contents, then reports
/// the server id paired with that gate.
#[derive(Default)]
struct GatedUploader {
    calls: AtomicUsize,
    gates: Mutex<HashMap<Vec<u8>, Gate>>,
}

impl GatedUploader {
    fn gate(&self, contents: &[u8], server_id: &str) -> oneshot::Sender<()> {
        let (open, wait) = oneshot::channel();
        self.gates
            .lock()
            .expect("gates")
            .insert(contents.to_vec(), (Arc::from(server_id), wait));
        open
    }
}

impl MediaUploader for GatedUploader {
    fn upload_and_send(
        &self,
        _to: Jid,
        (bytes, _media_type): (Vec<u8>, MediaType),
        _build: BuildMessage,
    ) -> BoxFuture<'_, Result<SentMedia, AppError>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let gate = self.gates.lock().expect("gates").remove(&bytes);
        Box::pin(async move {
            let (id, wait) = gate.ok_or_else(|| AppError::Media("upload failed".to_string()))?;
            wait.await
                .map_err(|_| AppError::Media("upload failed".to_string()))?;
            Ok(SentMedia {
                id,
                message: Arc::new(wa::Message::default()),
                attachment: local_attachment(Path::new("sent.pdf"), SendAs::Document, None),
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
    let open_first = uploader.gate(b"first", "srv-first");
    let open_second = uploader.gate(b"second", "srv-second");
    let first = file(&account, "first.pdf", b"first");
    let second = file(&account, "second.pdf", b"second");

    let events = run(async {
        let deps = deps(&account, &uploader);
        account
            .ctx
            .spawn_media_send(job(first, "tmp-first"), deps.clone());
        account
            .ctx
            .spawn_media_send(job(second, "tmp-second"), deps);
        let mut seen = Vec::new();
        events_until(&account, &mut seen, |e| {
            e.iter()
                .filter(|e| matches!(e, BackendEvent::MessageUpserted(_)))
                .count()
                == 2
        })
        .await;
        open_second.send(()).expect("second gate");
        events_until(&account, &mut seen, |e| {
            confirmed(e, "tmp-second").is_some()
        })
        .await;
        assert_eq!(confirmed(&seen, "tmp-first"), None);
        open_first.send(()).expect("first gate");
        events_until(&account, &mut seen, |e| confirmed(e, "tmp-first").is_some()).await;
        seen
    });

    assert_eq!(
        confirmed(&events, "tmp-first").as_deref(),
        Some("srv-first")
    );
    assert_eq!(
        confirmed(&events, "tmp-second").as_deref(),
        Some("srv-second")
    );
    let (stored, _) = account
        .ctx
        .store
        .query_messages(&ChatId::from(CHAT), None, 50)
        .expect("messages");
    let ids: Vec<&str> = stored
        .iter()
        .filter(|m| m.from_me)
        .map(|m| m.id.as_ref())
        .collect();
    assert_eq!(ids.len(), 2, "{ids:?}");
    assert!(ids.contains(&"srv-first") && ids.contains(&"srv-second"));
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
    let _never_opened = uploader.gate(b"big", "srv-big");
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
    assert_eq!(confirmed(&events, "tmp-big"), None);
}

#[test]
fn logging_out_stops_uploads_in_flight() {
    let mut account = linked_account("media-logout");
    let uploader = Arc::new(GatedUploader::default());
    let open = uploader.gate(b"late", "srv-late");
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
