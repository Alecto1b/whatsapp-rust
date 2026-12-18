use super::BridgeContext;
use crate::backend::{api::FeatureEvent, store::ArchiveRevision};
use crate::model::ChatId;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::time::Duration;
use wacore::time::{Instant, Timestamp};
use wacore::types::events::{
    ArchiveUpdate, Event, MarkChatAsReadUpdate, UnarchiveChatsSettingUpdate,
};
use waproto::whatsapp::sync_action_value::SyncActionMessageRange;
use whatsapp_rust::WAPatchName;

// Archive traffic retains only its scalar state and calendar cursor, never a full payload.
const CAPACITY: usize = 1024;
const MIN_REPLAY_INTERVAL: Duration = Duration::from_secs(60);
pub(super) struct ArchiveEnvelope {
    epoch: u64,
    value: ArchiveMessage,
}
enum ArchiveMessage {
    Mutation(ArchiveMutation),
    ReplayFinished {
        observed: Option<(bool, i64)>,
        drops_at_start: usize,
    },
}
enum ArchiveMutation {
    Chat {
        jid: ChatId,
        archived: bool,
        cutoff: i64,
        revision: ArchiveRevision,
    },
    Setting {
        unarchive: bool,
        revision: ArchiveRevision,
    },
}
#[derive(Clone)]
pub(super) struct ArchiveProducer {
    tx: async_channel::Sender<ArchiveEnvelope>,
    epoch: u64,
    drops: Arc<AtomicUsize>,
    tracking: Arc<AtomicBool>,
}
impl ArchiveProducer {
    pub fn offer(&self, event: &Event) -> bool {
        let change = match event {
            Event::ArchiveUpdate(upd) => ArchiveMutation::archive(upd),
            Event::UnarchiveChatsSettingUpdate(upd) => Some(ArchiveMutation::setting(upd)),
            _ => return false,
        };
        if let Some(value) = change
            && self
                .tx
                .try_send(ArchiveEnvelope {
                    epoch: self.epoch,
                    value: ArchiveMessage::Mutation(value),
                })
                .is_err()
        {
            self.drops.fetch_add(1, Ordering::SeqCst);
        }
        true
    }
    pub fn note_regular_drop(&self) {
        if self.tracking.load(Ordering::SeqCst) {
            self.drops.fetch_add(1, Ordering::SeqCst);
        }
    }
    async fn finish(&self, observed: Option<(bool, i64)>, drops_at_start: usize) {
        // Off the bridge loop, so a full lane does not lose completion or deadlock.
        let _ = self
            .tx
            .send(ArchiveEnvelope {
                epoch: self.epoch,
                value: ArchiveMessage::ReplayFinished {
                    observed,
                    drops_at_start,
                },
            })
            .await;
    }
}
pub(super) struct ArchiveLane {
    pub rx: async_channel::Receiver<ArchiveEnvelope>,
    tx: async_channel::Sender<ArchiveEnvelope>,
    epoch: u64,
    drops: Arc<AtomicUsize>,
    observed: usize,
    tracking: Arc<AtomicBool>,
    task: Option<tokio::task::JoinHandle<()>>,
    last_attempt: Option<Instant>,
    unsaved: bool,
    refresh: bool,
}
impl Default for ArchiveLane {
    fn default() -> Self {
        let (tx, rx) = async_channel::bounded(CAPACITY);
        Self {
            tx,
            rx,
            epoch: 0,
            drops: Arc::new(AtomicUsize::new(0)),
            observed: 0,
            tracking: Arc::new(AtomicBool::new(false)),
            task: None,
            last_attempt: None,
            unsaved: false,
            refresh: false,
        }
    }
}
impl ArchiveLane {
    pub fn producer(&self) -> ArchiveProducer {
        ArchiveProducer {
            tx: self.tx.clone(),
            epoch: self.epoch,
            drops: self.drops.clone(),
            tracking: self.tracking.clone(),
        }
    }
    fn dropped(&self) -> usize {
        self.drops.load(Ordering::SeqCst)
    }
    fn saw_drop(&mut self) -> bool {
        let n = self.dropped();
        std::mem::replace(&mut self.observed, n) != n
    }
    fn stop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        self.rx.close();
        *self = Self {
            epoch: self.epoch.wrapping_add(1),
            ..Self::default()
        };
    }
}

fn covered_up_to(range: Option<&SyncActionMessageRange>, at: Timestamp) -> i64 {
    range
        .and_then(|range| {
            range
                .last_message_timestamp
                .filter(|&s| s > 0 && wacore::time::from_secs(s).is_some())
                .or_else(|| {
                    range
                        .messages
                        .iter()
                        .filter_map(|m| m.timestamp)
                        .filter(|&s| s > 0 && wacore::time::from_secs(s).is_some())
                        .max()
                })
        })
        .unwrap_or_else(|| at.as_secs())
}
impl ArchiveMutation {
    fn archive(upd: &ArchiveUpdate) -> Option<Self> {
        let archived = upd.action.archived?;
        let at = upd.action_timestamp.unwrap_or_else(|| {
            if upd.from_full_sync {
                wacore::time::from_secs_or_now(0)
            } else {
                upd.timestamp
            }
        });
        Some(Self::Chat {
            jid: ChatId::new(upd.jid.to_non_ad_string()),
            archived,
            cutoff: covered_up_to(upd.action.message_range.as_option(), at),
            revision: ArchiveRevision::synced(at.as_millis(), upd.from_full_sync),
        })
    }
    fn setting(upd: &UnarchiveChatsSettingUpdate) -> Self {
        Self::Setting {
            unarchive: upd.unarchive_chats,
            revision: ArchiveRevision::synced(upd.timestamp.as_millis(), upd.from_full_sync),
        }
    }
}

impl BridgeContext {
    pub(super) async fn apply_archive_update(&mut self, update: &ArchiveUpdate) {
        if let Some(mutation) = ArchiveMutation::archive(update) {
            self.apply_archive_mutation(mutation).await;
            self.refresh_archive().await;
        }
    }
    pub(super) async fn apply_unarchive_setting(&mut self, update: &UnarchiveChatsSettingUpdate) {
        self.apply_archive_mutation(ArchiveMutation::setting(update))
            .await;
        self.refresh_archive().await;
    }
    async fn apply_archive_mutation(&mut self, mutation: ArchiveMutation) {
        let result = match mutation {
            ArchiveMutation::Chat {
                jid,
                archived,
                cutoff,
                revision,
            } => {
                let key = jid.clone();
                let result = self
                    .with_store(move |s| {
                        s.update_chat_archive_at(&key, archived, Some(cutoff), revision)
                    })
                    .await;
                if result.is_ok() {
                    self.emit_chat_upserted(&jid).await;
                }
                result
            }
            ArchiveMutation::Setting {
                unarchive,
                revision,
            } => {
                self.with_store(move |s| s.set_unarchive_chats_at(unarchive, revision))
                    .await
            }
        };
        match result {
            Ok(()) => self.archive_lane.refresh = true,
            Err(err) => {
                self.note_archive_loss().await;
                self.emit_error(err);
            }
        }
    }
    async fn refresh_archive(&mut self) {
        if std::mem::take(&mut self.archive_lane.refresh) {
            self.emit_current_chats_page().await;
        }
    }
    async fn note_archive_loss(&mut self) {
        self.archive_lane.unsaved = true;
        if let Err(err) = self.with_store(|s| s.owe_archive_setting_resync()).await {
            log::warn!("could not record archive retry: {err}");
        }
    }
    pub(super) async fn stop_archive_lane(&mut self) {
        self.archive_lane.rx.close();
        if !self.archive_lane.rx.is_empty() || self.archive_lane.unsaved {
            self.note_archive_loss().await;
        }
        self.archive_lane.stop();
    }
    pub(super) async fn handle_archive_envelope(&mut self, envelope: ArchiveEnvelope) {
        if envelope.epoch != self.archive_lane.epoch {
            return;
        }
        if self.archive_lane.saw_drop() {
            self.note_archive_loss().await;
        }
        match envelope.value {
            ArchiveMessage::Mutation(change) => self.apply_archive_mutation(change).await,
            ArchiveMessage::ReplayFinished {
                observed,
                drops_at_start,
            } => {
                drop(self.archive_lane.task.take());
                self.archive_lane.tracking.store(false, Ordering::SeqCst);
                self.finish_archive_setting_resync(observed, drops_at_start)
                    .await;
            }
        }
        if self.archive_lane.rx.is_empty() {
            self.refresh_archive().await;
        }
    }
    pub(super) async fn emit_archive_setting(&self) {
        match self.with_store(|s| s.unarchive_chats()).await {
            Ok(unarchive_chats) => {
                self.emit_feature(FeatureEvent::ArchiveSettingLoaded { unarchive_chats })
            }
            Err(err) => log::warn!("could not read archive setting: {err}"),
        }
    }
    pub(super) async fn resync_archive_setting(&mut self) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.archive_lane.task.is_some()
            || self
                .archive_lane
                .last_attempt
                .is_some_and(|last| last.elapsed() < MIN_REPLAY_INTERVAL)
        {
            return;
        }
        if self.archive_lane.saw_drop() {
            self.note_archive_loss().await;
        }
        match self.with_store(|s| s.archive_setting_resync_owed()).await {
            Ok(true) => {}
            Ok(false) if self.archive_lane.unsaved => self.note_archive_loss().await,
            Ok(false) => return,
            Err(err) => return log::warn!("could not read archive retry: {err}"),
        }
        self.archive_lane.unsaved = false;
        // Reconnects may trigger the repair; never loop on an ambiguous answer.
        self.archive_lane.last_attempt = Some(Instant::now());
        let drops_at_start = self.archive_lane.dropped();
        self.archive_lane.tracking.store(true, Ordering::SeqCst);
        let producer = self.archive_lane.producer();
        self.archive_lane.task = Some(tokio::spawn(async move {
            let observed = match client
                .resync_app_state_collection(WAPatchName::RegularLow)
                .await
            {
                Ok(report) if report.all_synced() => report.replayed_unarchive_chats_setting(),
                Ok(report) => {
                    log::warn!("archive replay incomplete: {report:?}");
                    None
                }
                Err(err) => {
                    log::warn!("archive replay failed: {err}");
                    None
                }
            };
            producer.finish(observed, drops_at_start).await;
        }));
    }
    async fn finish_archive_setting_resync(
        &mut self,
        observed: Option<(bool, i64)>,
        drops_at_start: usize,
    ) {
        if self.archive_lane.unsaved || self.archive_lane.dropped() != drops_at_start {
            self.note_archive_loss().await;
            return;
        }
        let Some((unarchive, stamp)) = observed else {
            return;
        };
        if let Err(err) = self
            .with_store(move |s| s.confirm_archive_setting_replay(unarchive, stamp))
            .await
        {
            log::warn!("could not persist archive replay completion: {err}");
        }
    }
    pub(super) async fn is_stale_read_replay(&self, update: &MarkChatAsReadUpdate) -> bool {
        if !update.from_full_sync || !update.action.read.unwrap_or(true) {
            return false;
        }
        let cutoff = covered_up_to(
            update.action.message_range.as_option(),
            update
                .action_timestamp
                .unwrap_or_else(|| wacore::time::from_secs_or_now(0)),
        );
        let jid = ChatId::new(update.jid.to_non_ad_string());
        self.with_store(move |s| s.has_peer_message_after(&jid, cutoff))
            .await
            .unwrap_or_else(|err| {
                log::warn!("could not check read replay cutoff: {err}");
                true
            })
    }
}

#[cfg(test)]
mod tests {
    use super::super::send::Outbound;
    use super::super::session_end::tests::{Account, linked_account, run};
    use super::super::{BridgeEventHandler, sdk_event_queue};
    use super::{ArchiveEnvelope, ArchiveMessage, CAPACITY};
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
                .action_timestamp(wacore::time::from_secs(made_at).expect("timestamp"))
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
                .action_timestamp(wacore::time::from_secs(made_at).expect("timestamp"))
                .action(Box::new(action))
                .from_full_sync(true)
                .build(),
        )
    }

    fn setting(unarchive_chats: bool) -> Event {
        setting_at(unarchive_chats, START, false)
    }

    fn setting_at(unarchive_chats: bool, stamp: i64, replayed: bool) -> Event {
        let mut action = wa::sync_action_value::UnarchiveChatsSetting::default();
        action.unarchive_chats = Some(unarchive_chats);
        Event::UnarchiveChatsSettingUpdate(
            UnarchiveChatsSettingUpdate::builder()
                .unarchive_chats(unarchive_chats)
                .timestamp(wacore::time::from_secs(stamp).expect("timestamp"))
                .action(Box::new(action))
                .from_full_sync(replayed)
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
    fn bounded_archive_burst_cannot_fill_the_regular_message_queue() {
        let mut account = linked_account("archive_burst");
        let (tx, rx) = sdk_event_queue();
        assert_eq!(rx.capacity(), Some(256));
        let listener = BridgeEventHandler {
            tx,
            archive: account.ctx.archive_lane.producer(),
            generation: account.ctx.bot_generation,
        };
        for _ in 0..300 {
            listener.handle_event(Arc::new(archive(START, Some(START))));
        }
        listener.handle_event(Arc::new(setting(true)));
        listener.handle_event(Arc::new(message("new", START + 10)));
        let live = rx.try_recv().unwrap();
        assert!(matches!(live.1.as_ref(), Event::Messages(_)));
        assert!(rx.is_empty());
        assert_eq!(account.ctx.archive_lane.dropped(), 0);
        run(async {
            account.ctx.handle_bot_event(live).await;
            while let Ok(envelope) = account.ctx.archive_lane.rx.try_recv() {
                account.ctx.handle_archive_envelope(envelope).await;
            }
        });
        assert_eq!(account.ctx.store.unarchive_chats().unwrap(), Some(true));
        assert!(!summary(&account).is_archived);
        assert_eq!(summary(&account).unread_count, 2);
    }

    #[test]
    fn retiring_a_bot_rejects_already_queued_message_and_archive_updates() {
        let mut account = linked_account("archive_and_pins_retired_generation");
        let old_generation = account.ctx.bot_generation;
        let producer = account.ctx.archive_lane.producer();
        assert!(producer.offer(&archive(START, Some(START))));
        let old_archive = account.ctx.archive_lane.rx.try_recv().unwrap();
        let old_message = Arc::new(message("old-bot-message", START + 10));
        let before = summary(&account);

        run(async {
            account.ctx.shutdown_bot().await;
            account.ctx.handle_archive_envelope(old_archive).await;
            account
                .ctx
                .handle_bot_event((old_generation, old_message))
                .await;
        });

        let after = summary(&account);
        assert_eq!(after.is_archived, before.is_archived);
        assert_eq!(after.unread_count, before.unread_count);
        assert_ne!(account.ctx.bot_generation, old_generation);
    }

    #[test]
    fn overflow_and_old_bot_marker_cannot_clear_the_durable_retry() {
        let mut account = linked_account("archive_over_cap");
        let store = account.ctx.store.clone();
        let producer = account.ctx.archive_lane.producer();
        store.owe_archive_setting_resync().unwrap();
        for _ in 0..=CAPACITY {
            assert!(producer.offer(&archive(START, Some(START))));
        }
        assert_eq!(account.ctx.archive_lane.rx.len(), CAPACITY);
        assert_eq!(account.ctx.archive_lane.dropped(), 1);
        let first = account.ctx.archive_lane.rx.try_recv().unwrap();
        run(account.ctx.handle_archive_envelope(first));
        run(account
            .ctx
            .finish_archive_setting_resync(Some((true, START * 1000)), 0));
        assert!(store.archive_setting_resync_owed().unwrap());
        let old = account.ctx.archive_lane.epoch;
        account.ctx.archive_lane.stop();
        run(account.ctx.handle_archive_envelope(ArchiveEnvelope {
            epoch: old,
            value: ArchiveMessage::ReplayFinished {
                observed: Some((true, START * 1000)),
                drops_at_start: 0,
            },
        }));
        assert!(store.archive_setting_resync_owed().unwrap());
    }

    #[test]
    fn the_fifo_marker_is_after_the_setting_write() {
        let mut account = linked_account("archive_fifo");
        let store = account.ctx.store.clone();
        let producer = account.ctx.archive_lane.producer();
        store.owe_archive_setting_resync().unwrap();
        assert!(producer.offer(&setting_at(true, START, true)));
        run(producer.finish(Some((true, START * 1000)), 0));
        let first = account.ctx.archive_lane.rx.try_recv().unwrap();
        run(account.ctx.handle_archive_envelope(first));
        assert!(store.archive_setting_resync_owed().unwrap());
        let end = account.ctx.archive_lane.rx.try_recv().unwrap();
        run(account.ctx.handle_archive_envelope(end));
        assert!(!store.archive_setting_resync_owed().unwrap());
    }

    #[test]
    fn empty_and_stale_replays_cannot_clear_archive_retry_debt() {
        let mut account = linked_account("archive_replay_evidence");
        let store = account.ctx.store.clone();
        let producer = account.ctx.archive_lane.producer();
        store.owe_archive_setting_resync().unwrap();
        run(producer.finish(None, 0));
        let end = account.ctx.archive_lane.rx.try_recv().unwrap();
        run(account.ctx.handle_archive_envelope(end));
        assert!(store.archive_setting_resync_owed().unwrap());
        assert_eq!(store.unarchive_chats().unwrap(), None);

        deliver(&mut account, setting_at(false, START + 10, false));
        assert!(producer.offer(&setting_at(true, START, true)));
        run(producer.finish(Some((true, START * 1000)), 0));
        while let Ok(event) = account.ctx.archive_lane.rx.try_recv() {
            run(account.ctx.handle_archive_envelope(event));
        }
        assert!(store.archive_setting_resync_owed().unwrap());
        assert_eq!(store.unarchive_chats().unwrap(), Some(false));
    }

    #[test]
    fn a_failed_replay_write_retains_debt_and_a_clean_retry_can_finish() {
        for (label, event) in [
            ("setting", setting(true)),
            ("archive", archive(START, Some(START))),
        ] {
            let mut account = linked_account(label);
            let store = account.ctx.store.clone();
            store.owe_archive_setting_resync().unwrap();
            store.refuse_archive_writes(true).unwrap();
            deliver(&mut account, event);
            store.refuse_archive_writes(false).unwrap();
            run(account
                .ctx
                .finish_archive_setting_resync(Some((true, START * 1000)), 0));
            assert!(store.archive_setting_resync_owed().unwrap());
            account.ctx.archive_lane.unsaved = false;
            deliver(&mut account, setting_at(true, START, true));
            run(account
                .ctx
                .finish_archive_setting_resync(Some((true, START * 1000)), 0));
            assert_eq!(store.unarchive_chats().unwrap(), Some(true));
            assert!(!store.archive_setting_resync_owed().unwrap());
        }
    }

    #[test]
    fn replay_cannot_undo_a_newer_toggle_in_either_direction() {
        let mut account = linked_account("archive_order");
        let mut unarchive = wa::sync_action_value::ArchiveChatAction::default();
        unarchive.archived = Some(false);
        let later = wacore::time::from_secs(START + 20).unwrap();
        deliver(
            &mut account,
            Event::ArchiveUpdate(
                ArchiveUpdate::builder()
                    .jid(jid())
                    .timestamp(later)
                    .action_timestamp(later)
                    .action(Box::new(unarchive))
                    .from_full_sync(false)
                    .build(),
            ),
        );
        deliver(&mut account, archive(START + 10, Some(START + 10)));
        assert!(!summary(&account).is_archived);
        let toggle = |flag, when, replay| {
            Event::UnarchiveChatsSettingUpdate(
                UnarchiveChatsSettingUpdate::builder()
                    .unarchive_chats(flag)
                    .timestamp(wacore::time::from_secs(when).unwrap())
                    .action(Box::default())
                    .from_full_sync(replay)
                    .build(),
            )
        };
        deliver(&mut account, toggle(true, START + 20, false));
        deliver(&mut account, toggle(false, START + 10, true));
        assert_eq!(account.ctx.store.unarchive_chats().unwrap(), Some(true));
    }
}
