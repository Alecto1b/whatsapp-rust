use super::{BridgeContext, SdkMessage};
use crate::backend::api::FeatureEvent;
use crate::model::ChatId;
use wacore::time::Timestamp;
use wacore::types::events::{ArchiveUpdate, MarkChatAsReadUpdate, UnarchiveChatsSettingUpdate};
use waproto::whatsapp::sync_action_value::SyncActionMessageRange;
use whatsapp_rust::WAPatchName;

/// An action without a range can only cover what existed when it was made.
fn covered_up_to(range: Option<&SyncActionMessageRange>, made_at: Timestamp) -> i64 {
    range
        .and_then(|range| range.last_message_timestamp)
        .unwrap_or_else(|| made_at.as_secs())
}

impl BridgeContext {
    pub(super) async fn apply_archive_update(&mut self, update: &ArchiveUpdate) {
        let chat_id = ChatId::new(update.jid.to_non_ad_string());
        let archived = update.action.archived.unwrap_or(false);
        let range_end = covered_up_to(update.action.message_range.as_option(), update.timestamp);
        let cid = chat_id.clone();
        match self
            .with_store(move |store| store.update_chat_archive(&cid, archived, Some(range_end)))
            .await
        {
            Ok(()) => {
                self.emit_chat_upserted(&chat_id).await;
                self.emit_current_chats_page().await;
            }
            Err(err) => {
                log::warn!("could not apply the archive update: {err}");
                self.archive_state_unsaved = true;
            }
        }
    }

    pub(super) async fn emit_archive_setting(&self) {
        match self.with_store(|store| store.unarchive_chats()).await {
            Ok(unarchive_chats) => {
                self.emit_feature(FeatureEvent::ArchiveSettingLoaded { unarchive_chats });
            }
            Err(err) => log::warn!("could not read the archive setting: {err}"),
        }
    }

    pub(super) async fn apply_unarchive_setting(&mut self, update: &UnarchiveChatsSettingUpdate) {
        let unarchive_chats = update.unarchive_chats;
        match self
            .with_store(move |store| store.set_unarchive_chats(unarchive_chats))
            .await
        {
            Ok(()) => self.emit_current_chats_page().await,
            Err(err) => {
                self.archive_state_unsaved = true;
                self.emit_error(err);
            }
        }
    }

    /// The library keeps the version of a synced collection, not its values, so a setting that
    /// arrived before the cache could keep it only comes back with a fresh snapshot. Retried on
    /// each connection until one succeeds.
    pub(super) async fn resync_archive_setting(&self) {
        let Some(client) = self.client.clone() else {
            return;
        };
        match self
            .with_store(|store| store.archive_setting_resync_owed())
            .await
        {
            Ok(true) => {}
            Ok(false) => return,
            Err(err) => return log::warn!("could not check the archive setting resync: {err}"),
        }
        let queue = self.sdk_evt_tx.clone();
        // The replayed mutations reach this bridge as events, so it cannot wait for them here.
        tokio::spawn(async move {
            match client
                .resync_app_state_collection(WAPatchName::RegularLow)
                .await
            {
                Ok(report) if report.all_synced() => {
                    if let Err(err) = queue.try_send(SdkMessage::ArchiveSettingReplayed) {
                        log::warn!("bridge sdk event queue closed: {err}");
                    }
                }
                Ok(report) => log::warn!("archive setting resync incomplete: {report:?}"),
                Err(err) => log::warn!("archive setting resync failed: {err}"),
            }
        });
    }

    /// Reaching the end of the replay shows its events were dequeued, not that they were saved.
    pub(super) async fn finish_archive_setting_resync(&mut self) {
        if std::mem::take(&mut self.archive_state_unsaved) {
            return log::warn!("archive state was not saved, so the resync stays owed");
        }
        if let Err(err) = self
            .with_store(|store| store.archive_setting_resynced())
            .await
        {
            log::warn!("could not record the archive setting resync: {err}");
        }
    }

    /// A snapshot replays old read actions; WA Web leaves messages past their range unread.
    pub(super) async fn is_stale_read_replay(&self, update: &MarkChatAsReadUpdate) -> bool {
        if !update.from_full_sync || !update.action.read.unwrap_or(true) {
            return false;
        }
        let range_end = covered_up_to(update.action.message_range.as_option(), update.timestamp);
        let chat_id = ChatId::new(update.jid.to_non_ad_string());
        self.with_store(move |store| store.has_peer_message_after(&chat_id, range_end))
            .await
            .unwrap_or_else(|err| {
                log::warn!("could not check a replayed read: {err}");
                false
            })
    }
}

#[cfg(test)]
mod tests {
    use super::super::send::Outbound;
    use super::super::session_end::tests::{Account, linked_account, run};
    use super::super::{BridgeEventHandler, SdkMessage, sdk_event_queue};
    use crate::model::{BackendEvent, ChatId, MessageContent, UiMessage};
    use std::sync::Arc;
    use wacore::proto_helpers::MessageBuilderExt;
    use wacore::types::events::{
        ArchiveUpdate, BatchOrigin, DecryptFailMode, Event, EventHandler, InboundMessage,
        MarkChatAsReadUpdate, MessageBatch, UnarchiveChatsSettingUpdate, UnavailableType,
        UndecryptableMessage,
    };
    use wacore::types::message::{MessageInfo, MessageSource};
    use wacore_binary::Jid;
    use waproto::protobuf::MessageField;
    use waproto::whatsapp as wa;

    const CHAT: &str = "15550100001@s.whatsapp.net";
    /// The timestamp of the message `linked_account` starts with.
    const START: i64 = 1_800_000_000;

    fn jid() -> Jid {
        CHAT.parse().expect("jid")
    }

    fn info(id: &str, ts: i64) -> Arc<MessageInfo> {
        Arc::new(MessageInfo {
            id: id.into(),
            timestamp: wacore::time::from_secs(ts).expect("timestamp"),
            source: MessageSource {
                chat: jid(),
                sender: jid(),
                ..Default::default()
            },
            ..Default::default()
        })
    }

    fn message(id: &str, ts: i64) -> Event {
        let inbound = InboundMessage::builder()
            .message(Arc::new(wa::Message::text("hello")))
            .info(info(id, ts))
            .build();
        Event::Messages(
            MessageBatch::builder()
                .messages(Arc::from(vec![inbound]))
                .origin(BatchOrigin::Live)
                .build(),
        )
    }

    fn view_once(id: &str, ts: i64) -> Event {
        Event::UndecryptableMessage(
            UndecryptableMessage::builder()
                .info(info(id, ts))
                .is_unavailable(true)
                .unavailable_type(UnavailableType::ViewOnce)
                .decrypt_fail_mode(DecryptFailMode::Show)
                .build(),
        )
    }

    fn range(end: Option<i64>) -> MessageField<wa::sync_action_value::SyncActionMessageRange> {
        end.map(|end| {
            let mut range = wa::sync_action_value::SyncActionMessageRange::default();
            range.last_message_timestamp = Some(end);
            range
        })
        .into()
    }

    fn archive(made_at: i64, range_end: Option<i64>) -> Event {
        let mut action = wa::sync_action_value::ArchiveChatAction::default();
        action.archived = Some(true);
        action.message_range = range(range_end);
        Event::ArchiveUpdate(
            ArchiveUpdate::builder()
                .jid(jid())
                .timestamp(wacore::time::from_secs(made_at).expect("timestamp"))
                .action(Box::new(action))
                .from_full_sync(true)
                .build(),
        )
    }

    fn read_replay(made_at: i64, range_end: Option<i64>) -> Event {
        let mut action = wa::sync_action_value::MarkChatAsReadAction::default();
        action.read = Some(true);
        action.message_range = range(range_end);
        Event::MarkChatAsReadUpdate(
            MarkChatAsReadUpdate::builder()
                .jid(jid())
                .timestamp(wacore::time::from_secs(made_at).expect("timestamp"))
                .action(Box::new(action))
                .from_full_sync(true)
                .build(),
        )
    }

    fn setting(unarchive_chats: bool) -> Event {
        let mut action = wa::sync_action_value::UnarchiveChatsSetting::default();
        action.unarchive_chats = Some(unarchive_chats);
        Event::UnarchiveChatsSettingUpdate(
            UnarchiveChatsSettingUpdate::builder()
                .unarchive_chats(unarchive_chats)
                .timestamp(wacore::time::from_secs(START).expect("timestamp"))
                .action(Box::new(action))
                .from_full_sync(false)
                .build(),
        )
    }

    fn deliver(account: &mut Account, event: Event) {
        run(account.ctx.handle_sdk_event(Arc::new(event)));
    }

    fn summary(account: &Account) -> crate::model::ChatSummary {
        account
            .ctx
            .store
            .get_chat_summary(&ChatId::from(CHAT))
            .expect("summary")
            .expect("listed")
    }

    #[test]
    fn keeping_chats_archived_arriving_after_a_message_puts_the_chat_back() {
        let mut account = linked_account("archive_late_keep");
        deliver(&mut account, archive(START, Some(START)));
        deliver(&mut account, message("new", START + 10));
        assert!(!summary(&account).is_archived);
        account.drain();

        deliver(&mut account, setting(false));

        assert!(summary(&account).is_archived);
        assert!(account.drain().iter().any(|event| matches!(
            event,
            BackendEvent::ChatsLoaded {
                archived_count: 1,
                ..
            }
        )));
    }

    #[test]
    fn unarchiving_arriving_after_a_message_moves_the_chat_out() {
        let mut account = linked_account("archive_late_unarchive");
        deliver(&mut account, setting(false));
        deliver(&mut account, archive(START, Some(START)));
        deliver(&mut account, message("new", START + 10));
        assert!(summary(&account).is_archived);

        deliver(&mut account, setting(true));

        assert!(!summary(&account).is_archived);
    }

    #[test]
    fn an_archive_older_than_a_stored_message_follows_the_setting() {
        let mut account = linked_account("archive_after_message");
        deliver(&mut account, message("new", START + 10));

        deliver(&mut account, archive(START, Some(START)));
        assert!(!summary(&account).is_archived);

        deliver(&mut account, setting(false));
        assert!(summary(&account).is_archived);
    }

    #[test]
    fn a_replayed_archive_without_a_range_covers_only_up_to_when_it_was_made() {
        let mut account = linked_account("archive_replay_no_range");
        deliver(&mut account, message("new", START + 10));

        deliver(&mut account, archive(START + 5, None));

        assert!(!summary(&account).is_archived);
    }

    #[test]
    fn a_message_whose_content_never_arrives_still_unarchives() {
        let mut account = linked_account("archive_view_once");
        deliver(&mut account, archive(START, Some(START)));

        deliver(&mut account, view_once("secret", START + 10));

        assert!(!summary(&account).is_archived);
    }

    #[test]
    fn a_message_sent_from_this_device_unarchives() {
        let account = linked_account("archive_own_send");
        // A send is stamped with the real clock, so the history behind it has to be old.
        let store = account.ctx.store.clone();
        let chat = ChatId::from("15550100002@s.whatsapp.net");
        let (messages, _) = store
            .query_messages(&ChatId::from(CHAT), None, 1)
            .expect("messages");
        let old = UiMessage {
            chat_id: chat.clone(),
            timestamp: 5,
            ..messages[0].clone()
        };
        store.upsert_message(&old, false).expect("old message");
        store
            .update_chat_archive(&chat, true, Some(10))
            .expect("archive");

        run(account.ctx.publish_outbound(
            Outbound {
                chat_id: chat.clone(),
                message_id: Arc::from("sent"),
                content: MessageContent::Text("on my way".to_string()),
                is_forwarded: false,
                sender: None,
            },
            &wa::Message::default(),
        ))
        .expect("publish");

        let sent_to = store.get_chat_summary(&chat).expect("summary");
        assert!(!sent_to.expect("listed").is_archived);
    }

    #[test]
    fn a_replayed_read_leaves_newer_messages_unread() {
        let mut account = linked_account("archive_read_replay");

        deliver(&mut account, read_replay(START - 10, Some(START - 10)));
        assert_eq!(summary(&account).unread_count, 1);

        deliver(&mut account, read_replay(START, Some(START)));
        assert_eq!(summary(&account).unread_count, 0);
    }

    #[test]
    fn a_replayed_read_without_a_range_covers_only_up_to_when_it_was_made() {
        let mut account = linked_account("archive_read_replay_no_range");

        deliver(&mut account, read_replay(START - 10, None));
        assert_eq!(summary(&account).unread_count, 1);

        deliver(&mut account, read_replay(START, None));
        assert_eq!(summary(&account).unread_count, 0);
    }

    #[test]
    fn a_long_replay_loses_neither_the_setting_nor_a_live_message() {
        let mut account = linked_account("archive_long_replay");
        let (tx, queued) = sdk_event_queue();
        let library = BridgeEventHandler { tx };

        for _ in 0..300 {
            library.handle_event(Arc::new(archive(START, Some(START))));
        }
        library.handle_event(Arc::new(setting(true)));
        library.handle_event(Arc::new(message("live", START + 10)));
        while let Ok(queued_message) = queued.try_recv() {
            run(account.ctx.handle_sdk_message(queued_message));
        }

        let applied = account.ctx.store.unarchive_chats().expect("setting");
        assert_eq!(applied, Some(true));
        assert!(!summary(&account).is_archived);
        assert_eq!(summary(&account).unread_count, 2);
    }

    #[test]
    fn the_resync_stays_owed_until_what_it_replayed_has_been_applied() {
        let mut account = linked_account("archive_resync_owed");
        let store = account.ctx.store.clone();
        store.owe_archive_setting_resync().expect("owe");
        let (tx, queued) = sdk_event_queue();
        tx.try_send(SdkMessage::Event(Arc::new(setting(true))))
            .expect("replayed setting");
        tx.try_send(SdkMessage::ArchiveSettingReplayed)
            .expect("end of replay");

        run(account
            .ctx
            .handle_sdk_message(queued.try_recv().expect("setting")));
        assert!(store.archive_setting_resync_owed().expect("still owed"));

        run(account
            .ctx
            .handle_sdk_message(queued.try_recv().expect("end")));
        assert!(!store.archive_setting_resync_owed().expect("done"));
    }

    #[test]
    fn a_setting_that_failed_to_save_keeps_the_resync_owed() {
        let mut account = linked_account("archive_setting_unsaved");
        let store = account.ctx.store.clone();
        store.owe_archive_setting_resync().expect("owe");
        store.refuse_archive_writes(true).expect("refuse");

        deliver(&mut account, setting(true));
        store.refuse_archive_writes(false).expect("recover");
        run(account
            .ctx
            .handle_sdk_message(SdkMessage::ArchiveSettingReplayed));

        assert_eq!(store.unarchive_chats().expect("setting"), None);
        assert!(store.archive_setting_resync_owed().expect("still owed"));
    }

    #[test]
    fn an_archive_that_failed_to_save_keeps_the_resync_owed() {
        let mut account = linked_account("archive_unsaved");
        let store = account.ctx.store.clone();
        store.owe_archive_setting_resync().expect("owe");
        store.refuse_archive_writes(true).expect("refuse");

        deliver(&mut account, archive(START, Some(START)));
        store.refuse_archive_writes(false).expect("recover");
        run(account
            .ctx
            .handle_sdk_message(SdkMessage::ArchiveSettingReplayed));

        assert!(store.archive_setting_resync_owed().expect("still owed"));
    }

    #[test]
    fn a_resync_after_a_failed_one_can_finish() {
        let mut account = linked_account("archive_resync_retry");
        let store = account.ctx.store.clone();
        store.owe_archive_setting_resync().expect("owe");
        store.refuse_archive_writes(true).expect("refuse");
        deliver(&mut account, setting(true));
        store.refuse_archive_writes(false).expect("recover");
        run(account
            .ctx
            .handle_sdk_message(SdkMessage::ArchiveSettingReplayed));

        deliver(&mut account, setting(true));
        run(account
            .ctx
            .handle_sdk_message(SdkMessage::ArchiveSettingReplayed));

        assert_eq!(store.unarchive_chats().expect("setting"), Some(true));
        assert!(!store.archive_setting_resync_owed().expect("done"));
    }
}
