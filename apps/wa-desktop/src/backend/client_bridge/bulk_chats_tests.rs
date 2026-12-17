use super::super::BridgeContext;
use super::super::session_end::tests::{linked_account, run};
use super::{prepare_change, save_change, summary};
use crate::backend::store::{ArchiveRevision, UiCacheStore};
use crate::model::ChatMute;
use crate::model::{
    AppError, BackendCommand, BackendEvent, BulkChatAction, ChatId, MessageContent, ReceiptStatus,
    UiMessage,
};
use diesel::connection::SimpleConnection;
use diesel::{Connection, SqliteConnection};
use std::sync::Arc;
use whatsapp_rust::bot::Bot;
use whatsapp_rust::store::SqliteStore;
use whatsapp_rust::transport::TokioWebSocketTransportFactory;

const ADA: &str = "15550100001@s.whatsapp.net";
const BO: &str = "15550100002@s.whatsapp.net";
const CY: &str = "15550100003@s.whatsapp.net";

/// `linked_account` already holds Ada's chat.
fn add_chats(ctx: &BridgeContext) {
    for id in [BO, CY] {
        let message = UiMessage {
            id: Arc::from(format!("m-{id}")),
            chat_id: ChatId::from(id),
            sender_jid: Arc::from(id),
            sender_name: Arc::from("Test"),
            sender_color_idx: 0,
            from_me: false,
            timestamp: 1_800_000_000,
            content: MessageContent::Text("hi".to_string()),
            receipt: ReceiptStatus::Delivered,
            is_edited: false,
            is_starred: false,
            is_forwarded: false,
            quoted: None,
            reactions: Vec::new(),
        };
        ctx.store.upsert_message(&message, true).expect("message");
    }
}

/// A client that never connected, so every change it is asked to sync fails.
async fn go_offline(ctx: &mut BridgeContext) {
    let path = ctx.config.data_dir.join("offline.db");
    let backend = SqliteStore::open(path.to_string_lossy().as_ref())
        .await
        .expect("session store");
    let bot = Bot::builder()
        .with_backend(backend)
        .with_transport_factory(TokioWebSocketTransportFactory::new())
        .with_http_client_arc(ctx.http_client.clone())
        .build()
        .await
        .expect("bot");
    ctx.client = Some(bot.client());
}

fn errors(events: &[BackendEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match event {
            BackendEvent::ToastError(error) => Some(error.to_string()),
            _ => None,
        })
        .collect()
}

/// Makes the local database refuse to change one chat's unread count.
fn reject_unread_update(ctx: &BridgeContext, id: &str) {
    let path = ctx.config.data_dir.join("ui_cache.db");
    let mut conn =
        SqliteConnection::establish(path.to_string_lossy().as_ref()).expect("second connection");
    conn.batch_execute(&format!(
        "CREATE TRIGGER reject_unread BEFORE UPDATE OF unread_count ON chats
         WHEN OLD.jid = '{id}' BEGIN SELECT RAISE(ABORT, 'rejected'); END;"
    ))
    .expect("trigger");
}

fn apply_cache_change(
    store: &UiCacheStore,
    id: &ChatId,
    action: BulkChatAction,
) -> Result<(), AppError> {
    let change = prepare_change(
        store,
        id,
        action,
        ArchiveRevision::synced(1_800_000_001_000, false),
    )?;
    save_change(store, id, change)
}

#[test]
fn a_chat_that_cannot_be_marked_read_locally_is_reported_and_the_others_still_are() {
    let account = linked_account("bulk_read_local_failure");
    add_chats(&account.ctx);
    reject_unread_update(&account.ctx, CY);

    let action = BulkChatAction::SetRead(true);
    let outcomes =
        [BO, CY].map(|id| apply_cache_change(&account.ctx.store, &ChatId::from(id), action));
    let error = summary(action, &outcomes).expect("partial failure");
    assert!(error.to_string().contains("1 of 2 failed"));
    let unread = |id: &str| {
        account
            .ctx
            .store
            .get_chat_summary(&ChatId::from(id))
            .expect("query")
            .expect("row")
            .unread_count
    };
    assert_eq!(unread(BO), 0);
    assert!(unread(CY) > 0);
}

#[test]
fn the_entire_scope_must_pass_before_any_change() {
    let account = linked_account("bulk_scope");
    add_chats(&account.ctx);
    let validate = |ids: &[&str]| {
        run(account
            .ctx
            .validate_bulk_selection(ids.iter().copied().map(ChatId::from).collect()))
    };
    validate(&[ADA, BO]).expect("valid direct chats");
    assert!(validate(&[]).is_err());
    assert!(validate(&[ADA, ADA]).is_err());
    assert!(validate(&[ADA, "15550100004@s.whatsapp.net"]).is_err());
    let bo = ChatId::from(BO);
    account.ctx.store.update_chat_lock(&bo, true).expect("lock");
    assert!(validate(&[ADA, BO]).is_err());
    assert!(
        apply_cache_change(&account.ctx.store, &bo, BulkChatAction::SetArchived(true)).is_err()
    );
    assert!(
        !account
            .ctx
            .store
            .get_chat_summary(&bo)
            .expect("query")
            .expect("row")
            .is_archived
    );
}

#[test]
fn bulk_archive_keeps_its_original_cutoff_and_cannot_overwrite_newer_synced_state() {
    let account = linked_account("bulk_archive_conflict");
    add_chats(&account.ctx);
    let store = &account.ctx.store;
    let bo = ChatId::from(BO);
    let cy = ChatId::from(CY);
    let older = ArchiveRevision::synced(1_800_000_001_000, false);
    let newer = ArchiveRevision::synced(1_800_000_005_000, false);
    let prepare = |id| prepare_change(store, id, BulkChatAction::SetArchived(true), older);
    let chat_is_archived = |store: &UiCacheStore, id| {
        store
            .get_chat_summary(id)
            .expect("query")
            .expect("row")
            .is_archived
    };

    let for_bo = prepare(&bo).expect("prepare first chat");
    let for_cy = prepare(&cy).expect("prepare second chat");
    let mut incoming = store
        .query_messages(&bo, None, 1)
        .expect("old message")
        .0
        .into_iter()
        .next()
        .expect("message");
    incoming.id = Arc::from("new-while-archive-in-flight");
    incoming.timestamp += 2;
    store
        .set_unarchive_chats_at(true, older)
        .expect("allow unarchive");
    store.upsert_message(&incoming, true).expect("new message");
    store
        .update_chat_archive_at(&cy, false, None, newer)
        .expect("newer linked change");

    save_change(store, &bo, for_bo).expect("acknowledge first chat");
    assert!(!chat_is_archived(store, &bo));
    save_change(store, &cy, for_cy).expect("acknowledge second chat");
    assert!(!chat_is_archived(store, &cy));
}

#[test]
fn closed_or_unavailable_session_never_mutates_only_the_cache() {
    let mut account = linked_account("bulk_offline");
    add_chats(&account.ctx);
    let bo = ChatId::from(BO);
    let before = account
        .ctx
        .store
        .get_chat_summary(&bo)
        .expect("query")
        .expect("row");
    for offline in [false, true] {
        if offline {
            run(go_offline(&mut account.ctx));
        }
        for action in [
            BulkChatAction::SetArchived(true),
            BulkChatAction::SetRead(true),
            BulkChatAction::Mute(ChatMute::Always),
        ] {
            run(account.ctx.handle_command(BackendCommand::BulkChats {
                owner: Arc::from("15550100009@s.whatsapp.net"),
                chat_ids: vec![ChatId::from(ADA), bo.clone()],
                action,
            }));
            let events = account.drain();
            assert_eq!(errors(&events).len(), 1);
            assert!(!events.iter().any(|event| matches!(
                event,
                BackendEvent::ChatRemoved(_) | BackendEvent::ChatUpserted(_)
            )));
            let after = account
                .ctx
                .store
                .get_chat_summary(&bo)
                .expect("query")
                .expect("row");
            assert_eq!(after.is_archived, before.is_archived);
            assert_eq!(after.is_muted, before.is_muted);
            assert_eq!(after.unread_count, before.unread_count);
        }
    }
}

#[test]
fn a_rejected_mute_reports_partial_failure_without_masking_the_unchanged_row() {
    let account = linked_account("bulk_mute_failure");
    add_chats(&account.ctx);
    let path = account.ctx.config.data_dir.join("ui_cache.db");
    let mut conn =
        SqliteConnection::establish(path.to_string_lossy().as_ref()).expect("second connection");
    conn.batch_execute(&format!(
        "CREATE TRIGGER reject_mute BEFORE UPDATE OF is_muted ON chats
         WHEN OLD.jid = '{CY}' BEGIN SELECT RAISE(ABORT, 'rejected'); END;"
    ))
    .expect("trigger");
    let action = BulkChatAction::Mute(ChatMute::Until {
        epoch_ms: 1_950_000_000_000,
    });
    let apply = |action| {
        [BO, CY].map(|id| apply_cache_change(&account.ctx.store, &ChatId::from(id), action))
    };
    let outcomes = apply(action);
    assert!(
        summary(action, &outcomes)
            .expect("partial failure")
            .to_string()
            .contains("1 of 2 failed")
    );
    let row = |id: &str| {
        account
            .ctx
            .store
            .get_chat_summary(&ChatId::from(id))
            .expect("query")
            .expect("row")
    };
    assert_eq!(row(BO).mute_until_ts, Some(1_950_000_000_000));
    assert!(!row(CY).is_muted);
    conn.batch_execute("DROP TRIGGER reject_mute")
        .expect("drop test trigger");
    let off = BulkChatAction::Mute(ChatMute::Off);
    assert!(summary(off, &apply(off)).is_none());
    assert_eq!(row(BO).mute_until_ts, None);
    assert!(!row(BO).is_muted);
}
