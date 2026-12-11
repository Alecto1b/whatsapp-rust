use super::super::BridgeContext;
use super::super::session_end::tests::{linked_account, run};
use crate::model::{
    BackendCommand, BackendEvent, BulkChatAction, ChatId, MessageContent, ReceiptStatus, UiMessage,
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

fn delete(ids: &[&str]) -> BackendCommand {
    BackendCommand::BulkChats {
        chat_ids: ids.iter().map(|id| ChatId::from(*id)).collect(),
        action: BulkChatAction::Delete,
    }
}

fn pages(events: &[BackendEvent]) -> Vec<Vec<String>> {
    events
        .iter()
        .filter_map(|event| match event {
            BackendEvent::ChatsLoaded { chats, .. } => {
                let mut ids: Vec<String> = chats
                    .iter()
                    .map(|chat| chat.id.as_str().to_string())
                    .collect();
                ids.sort();
                Some(ids)
            }
            _ => None,
        })
        .collect()
}

fn removed(events: &[BackendEvent]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|event| match event {
            BackendEvent::ChatRemoved(id) => Some(id.as_str()),
            _ => None,
        })
        .collect()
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

#[test]
fn a_chat_that_cannot_be_marked_read_locally_is_reported_and_the_others_still_are() {
    let mut account = linked_account("bulk_read_local_failure");
    add_chats(&account.ctx);
    reject_unread_update(&account.ctx, CY);

    run(account.ctx.handle_command(BackendCommand::BulkChats {
        chat_ids: [BO, CY].into_iter().map(ChatId::from).collect(),
        action: BulkChatAction::SetRead(true),
    }));

    let events = account.drain();
    let unread: Vec<Vec<(String, u32)>> = events
        .iter()
        .filter_map(|event| match event {
            BackendEvent::ChatsLoaded { chats, .. } => Some(
                chats
                    .iter()
                    .filter(|chat| [BO, CY].contains(&chat.id.as_str()))
                    .map(|chat| (chat.id.as_str().to_string(), chat.unread_count))
                    .collect(),
            ),
            _ => None,
        })
        .collect();
    assert_eq!(unread.len(), 1, "one reload: {unread:?}");
    let count = |id: &str| unread[0].iter().find(|(chat, _)| chat == id).map(|c| c.1);
    assert_eq!(count(BO), Some(0));
    assert!(count(CY) > Some(0), "{unread:?}");
    let errors = errors(&events);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("1 of 2 failed"), "{errors:?}");
}

#[test]
fn a_batch_deletes_every_chat_before_it_reloads_the_list_once() {
    let mut account = linked_account("bulk_delete");
    add_chats(&account.ctx);

    run(account.ctx.handle_command(delete(&[ADA, BO])));

    let events = account.drain();
    assert_eq!(removed(&events), [ADA, BO]);
    assert_eq!(pages(&events), [[CY]]);
    assert!(errors(&events).is_empty());
}

#[test]
fn a_batch_that_fails_brings_the_chats_back_and_reports_once() {
    let mut account = linked_account("bulk_delete_offline");
    add_chats(&account.ctx);

    run(async {
        go_offline(&mut account.ctx).await;
        account.ctx.handle_command(delete(&[ADA, BO])).await;
    });

    let events = account.drain();
    assert!(removed(&events).is_empty());
    assert_eq!(pages(&events), [[ADA, BO, CY]]);
    let errors = errors(&events);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("2 of 2 failed"), "{errors:?}");
}
