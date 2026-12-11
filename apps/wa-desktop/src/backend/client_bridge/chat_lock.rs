use super::names::mapping_for;
use super::{BridgeContext, SdkInput};
use crate::backend::chat_lock::{ChatLockSettings, ChatLockSnapshot, LockCheck, SecretCode};
use crate::backend::store::address_pair;
use crate::model::{BackendEvent, ChatId};
use std::future::Future;
use std::time::Duration;
use tokio::sync::oneshot;
use wacore::appstate::patch_decode::WAPatchName;
use wacore::types::events::{ChatLockSettingsUpdate, LockChatUpdate};
use wacore::types::message::MessageSource;
use wacore_binary::Jid;
use whatsapp_rust::features::AppStateError;
use whatsapp_rust::schemas;

/// The app state actions chat lock is made of.
const LOCK_ACTIONS: [&str; 2] = [schemas::LOCK_CHAT.name, schemas::CHAT_LOCK_SETTINGS.name];

/// Only for a read that hangs. A cut read starts over from the first page, so this sits well
/// past the library's own bounds, the longest being 450 s for another writer to finish.
const READ_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const FIRST_RETRY_PAUSE: Duration = Duration::from_secs(1);
const LONGEST_RETRY_PAUSE: Duration = Duration::from_secs(60);

/// The one-time read of the locks the account already holds.
#[derive(Default)]
pub(super) struct LockRead {
    /// Reads, and reads again after growing pauses, until one attempt gets everything.
    task: Option<tokio::task::JoinHandle<()>>,
    /// Tells a queued result of a replaced task from one of the current task.
    generation: u64,
    failed: bool,
    /// A lock the store refused leaves the current attempt unfinished.
    write_failed: bool,
}

impl LockRead {
    pub(super) fn stop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        self.failed = false;
    }

    fn is_current(&self, generation: u64) -> bool {
        self.task.is_some() && self.generation == generation
    }
}

async fn read_until_complete<F>(
    replay: impl Fn() -> F,
    generation: u64,
    queue: async_channel::Sender<SdkInput>,
) where
    F: Future<Output = Result<(), AppStateError>>,
{
    let report = |input| {
        if let Err(err) = queue.try_send(input) {
            log::warn!("bridge sdk event queue closed: {err}");
        }
    };
    let pauses = std::iter::successors(Some(FIRST_RETRY_PAUSE), |pause| {
        Some((*pause * 2).min(LONGEST_RETRY_PAUSE))
    });
    for pause in pauses {
        match tokio::time::timeout(READ_TIMEOUT, replay()).await {
            Ok(Ok(())) => {
                let (verdict, kept) = oneshot::channel();
                // Queued behind the events the replay dispatched, so they are applied first.
                report(SdkInput::ChatLocksReplayed {
                    generation,
                    verdict,
                });
                // Anything but a refusal ends the task, a dropped answer included.
                if !matches!(kept.await, Ok(false)) {
                    return;
                }
            }
            Ok(Err(err)) => {
                log::warn!("could not read the chat locks: {err}");
                report(SdkInput::ChatLocksReadFailed { generation });
            }
            Err(_) => {
                log::warn!("reading the chat locks timed out");
                report(SdkInput::ChatLocksReadFailed { generation });
            }
        }
        tokio::time::sleep(pause).await;
    }
}

impl BridgeContext {
    /// Sent ahead of every chat page, so the UI never shows a page it cannot filter.
    pub(super) async fn emit_chat_lock(&self) {
        match self.with_store(|store| store.chat_lock_snapshot()).await {
            Ok(snapshot) => {
                let check = match snapshot.check {
                    LockCheck::Checking if self.lock_read.failed => LockCheck::Failed,
                    check => check,
                };
                self.queue_avatars(&snapshot.chats);
                self.emit(BackendEvent::ChatLockChanged(Box::new(ChatLockSnapshot {
                    check,
                    ..snapshot
                })));
            }
            Err(err) => self.emit_error(err),
        }
    }

    pub(super) async fn apply_chat_lock(&mut self, update: &LockChatUpdate) {
        self.learn_lid_pair(&update.jid).await;
        let chat_id = ChatId::new(update.jid.to_non_ad_string());
        let locked = update.action.locked.unwrap_or(false);
        let decided_at = update.timestamp.as_millis();
        match self
            .with_store(move |store| store.set_chat_lock(&chat_id, locked, decided_at))
            .await
        {
            Ok(()) => self.stale.locked_content = true,
            Err(err) => {
                self.lock_read.write_failed = true;
                self.emit_error(err);
            }
        }
    }

    pub(super) async fn apply_chat_lock_settings(&mut self, update: &ChatLockSettingsUpdate) {
        let settings = ChatLockSettings {
            hide_entry: update.hide_locked_chats,
            secret_code: update
                .action
                .secret_code
                .as_option()
                .and_then(SecretCode::from_wire),
        };
        match self
            .with_store(move |store| store.save_chat_lock_settings(&settings))
            .await
        {
            Ok(()) => self.stale.chats = true,
            Err(err) => {
                self.lock_read.write_failed = true;
                self.emit_error(err);
            }
        }
    }

    /// Locks set before the app listened for them are not sent again, so they are read once.
    /// The UI shows no chat until that read has succeeded.
    pub(super) async fn read_chat_locks_again(&mut self) {
        let Some(client) = self.client.clone() else {
            return;
        };
        self.backfill_chat_locks(move || {
            let client = client.clone();
            async move {
                client
                    .replay_app_state(WAPatchName::RegularLow, &LOCK_ACTIONS)
                    .await
            }
        })
        .await;
    }

    pub(super) async fn retry_chat_lock_read(&mut self) {
        self.lock_read.stop();
        self.emit_chat_lock().await;
        self.read_chat_locks_again().await;
    }

    async fn backfill_chat_locks<F>(&mut self, replay: impl Fn() -> F + Send + 'static)
    where
        F: Future<Output = Result<(), AppStateError>> + Send + 'static,
    {
        let running = self
            .lock_read
            .task
            .as_ref()
            .is_some_and(|task| !task.is_finished());
        // After a failure the task is only pausing, which a new connection cuts short.
        if running && !self.lock_read.failed {
            return;
        }
        match self.with_store(|store| store.chat_lock_backfilled()).await {
            Ok(false) => {}
            Ok(true) => return,
            Err(err) => {
                self.lock_read.failed = true;
                self.emit(BackendEvent::ChatLockCheckFailed);
                return self.emit_error(err);
            }
        }
        let had_failed = self.lock_read.failed;
        self.lock_read.stop();
        self.lock_read.write_failed = false;
        if had_failed {
            self.emit_chat_lock().await;
        }
        self.lock_read.generation += 1;
        let generation = self.lock_read.generation;
        let queue = self.sdk_evt_tx.clone();
        let read = read_until_complete(replay, generation, queue);
        self.lock_read.task = Some(tokio::spawn(read));
    }

    /// Marks the read done if every lock of this attempt was kept, and otherwise has the
    /// task read again.
    pub(super) async fn finish_chat_lock_backfill(
        &mut self,
        generation: u64,
        verdict: oneshot::Sender<bool>,
    ) {
        if !self.lock_read.is_current(generation) {
            return;
        }
        let refused = std::mem::take(&mut self.lock_read.write_failed);
        let marked = !refused
            && match self
                .with_store(|store| store.mark_chat_lock_backfilled())
                .await
            {
                Ok(()) => true,
                Err(err) => {
                    self.emit_error(err);
                    false
                }
            };
        if marked {
            self.lock_read.task = None;
        }
        self.lock_read.failed = !marked;
        self.stale.locked_content = true;
        if verdict.send(marked).is_err() {
            log::warn!("the chat lock read ended before its answer");
        }
    }

    pub(super) async fn note_chat_lock_read_failed(&mut self, generation: u64) {
        if self.lock_read.is_current(generation) {
            self.lock_read.write_failed = false;
            self.lock_read.failed = true;
            self.emit_chat_lock().await;
        }
    }

    /// A lock is kept under one of a person's addresses, so the other one has to be known
    /// before anything from it is stored or announced.
    pub(super) async fn learn_inbound_addresses(&mut self, source: &MessageSource) {
        let sender = source.sender.to_non_ad_string();
        let chat = source.chat.to_non_ad_string();
        let named: Vec<(String, String)> = [
            (&sender, &source.sender_alt),
            (&chat, &source.recipient_alt),
        ]
        .into_iter()
        .filter_map(|(jid, other)| {
            let other = other.as_ref()?.to_non_ad_string();
            address_pair(jid, &other).map(|(lid, pn)| (lid.to_string(), pn.to_string()))
        })
        .collect();
        let hidden = [chat, sender].into_iter().find(|jid| jid.ends_with("@lid"));
        let pairs = match (&self.client, hidden) {
            (Some(client), Some(lid)) if named.is_empty() => {
                mapping_for(client.clone(), lid).await.into_iter().collect()
            }
            _ => named,
        };
        if pairs.is_empty() {
            return;
        }
        match self
            .with_store(move |store| store.learn_addresses(&pairs))
            .await
        {
            // The UI still takes the other address for an open one, so it hears first.
            Ok(true) => {
                self.emit_chat_lock().await;
                self.stale.locked_content = true;
            }
            Ok(false) => {}
            Err(err) => log::warn!("could not pair a sender's addresses: {err}"),
        }
    }

    /// A lock set under one of a person's addresses has to cover the other one too.
    async fn learn_lid_pair(&mut self, jid: &Jid) {
        let Some(client) = &self.client else { return };
        let entry = match client.get_lid_pn_entry(jid).await {
            Ok(Some(entry)) => entry,
            Ok(None) => return,
            Err(err) => {
                log::warn!("phone number lookup failed: {err}");
                return;
            }
        };
        let pair = (
            Jid::lid(entry.lid.as_ref()).to_string(),
            Jid::pn(entry.phone_number.as_ref()).to_string(),
        );
        if let Err(err) = self
            .with_store(move |store| store.learn_addresses(&[pair]))
            .await
        {
            log::warn!("could not pair a locked chat's addresses: {err}");
        }
    }

    pub(super) async fn emit_lock_filtered_lists(&self) {
        self.emit_statuses_loaded().await;
        match self
            .with_store(|store| store.query_starred_messages())
            .await
        {
            Ok(items) => self.emit(BackendEvent::StarredMessagesLoaded(items)),
            Err(err) => self.emit_error(err),
        }
        match self.with_store(|store| store.load_communities()).await {
            Ok(communities) => self.emit(BackendEvent::CommunitiesLoaded(communities)),
            Err(err) => self.emit_error(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::session_end::tests::{Account, linked_account, run};
    use super::super::{SdkInput, bridge_event_interest, sdk_event_queue};
    use super::read_until_complete;
    use crate::backend::chat_lock::LockCheck;
    use crate::model::{BackendCommand, BackendEvent, ChatFilter, ChatId};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    use wacore::proto_helpers::MessageBuilderExt;
    use wacore::types::events::{
        BatchOrigin, ChatLockSettingsUpdate, Event, InboundMessage, LockChatUpdate, MessageBatch,
    };
    use wacore::types::message::{MessageInfo, MessageSource};
    use waproto::protobuf::MessageField;
    use waproto::whatsapp as wa;
    use whatsapp_rust::features::AppStateError;

    const MAYA: &str = "15550100001@s.whatsapp.net";

    fn lock_event(locked: bool) -> Arc<Event> {
        let mut action = wa::sync_action_value::LockChatAction::default();
        action.locked = Some(locked);
        Arc::new(Event::LockChatUpdate(
            LockChatUpdate::builder()
                .jid(MAYA.parse().expect("jid"))
                .timestamp(wacore::time::now_utc())
                .action(Box::new(action))
                .from_full_sync(false)
                .build(),
        ))
    }

    /// For each chat page sent, whether the chat was in it and whether the lock sent last
    /// before it covered the chat.
    fn pages(events: &[BackendEvent]) -> Vec<(bool, bool)> {
        let maya = ChatId::from(MAYA);
        events
            .iter()
            .enumerate()
            .filter_map(|(index, event)| match event {
                BackendEvent::ChatsLoaded { chats, .. } => {
                    let locked = events[..index].iter().rev().any(|earlier| {
                        matches!(earlier, BackendEvent::ChatLockChanged(lock) if lock.jids.contains(&maya))
                    });
                    Some((chats.iter().any(|chat| chat.id == maya), locked))
                }
                _ => None,
            })
            .collect()
    }

    fn statuses(events: &[BackendEvent]) -> Option<usize> {
        events.iter().rev().find_map(|event| match event {
            BackendEvent::StatusesLoaded(items) => Some(items.len()),
            _ => None,
        })
    }

    fn load_chats() -> BackendCommand {
        BackendCommand::LoadChats {
            filter: ChatFilter::All,
            search: String::new(),
            include_archived: false,
            limit: 50,
            offset: 0,
        }
    }

    #[test]
    fn a_lock_from_the_phone_is_known_before_any_page_without_the_chat() {
        run(async {
            let mut account = linked_account("bridge-chat-lock");

            account.ctx.handle_sdk_event(lock_event(true)).await;
            let events = account.drain();

            assert_eq!(pages(&events), [(false, true)]);
            assert_eq!(statuses(&events), Some(0));

            account.ctx.handle_command(load_chats()).await;
            assert_eq!(pages(&account.drain()), [(false, true)]);

            account.ctx.handle_sdk_event(lock_event(false)).await;
            let events = account.drain();
            assert_eq!(pages(&events), [(true, false)]);
            assert_eq!(statuses(&events), Some(1));
        });
    }

    #[test]
    fn the_secret_code_from_the_phone_reaches_the_ui() {
        run(async {
            let mut account = linked_account("bridge-chat-lock-settings");
            let mut code = wa::UserPassword::default();
            code.encoding = Some(wa::user_password::Encoding::UTF8);
            code.transformer = Some(wa::user_password::Transformer::PBKDF2_HMAC_SHA512);
            code.transformed_data = Some(vec![7; 32]);
            code.transformer_arg = vec![
                argument(
                    "iterations",
                    wa::user_password::transformer_arg::value::Value::AsUnsignedInteger(1_000),
                ),
                argument(
                    "salt",
                    wa::user_password::transformer_arg::value::Value::AsBlob(vec![1; 16]),
                ),
            ];
            let mut settings = wa::ChatLockSettings::default();
            settings.hide_locked_chats = Some(true);
            settings.secret_code = MessageField::some(code);
            let event = Arc::new(Event::ChatLockSettingsUpdate(
                ChatLockSettingsUpdate::builder()
                    .hide_locked_chats(true)
                    .timestamp(wacore::time::now_utc())
                    .action(Box::new(settings))
                    .from_full_sync(true)
                    .build(),
            ));
            assert!(bridge_event_interest().wants(event.kind()));

            account.ctx.handle_sdk_event(event).await;

            let received = account.drain().into_iter().find_map(|event| match event {
                BackendEvent::ChatLockChanged(lock) => Some(lock.settings),
                _ => None,
            });
            let received = received.expect("settings");
            assert!(received.hide_entry);
            assert_eq!(
                received.secret_code.map(|code| code.iterations.get()),
                Some(1_000)
            );
        });
    }

    const LID: &str = "100000000000001@lid";

    /// An incoming message addressed by the hidden identifier, naming the number as well.
    fn from_the_hidden_identifier(chat: &str) -> Arc<Event> {
        let info = MessageInfo {
            id: "m-lid".into(),
            source: MessageSource {
                chat: chat.parse().expect("chat"),
                sender: LID.parse().expect("sender"),
                sender_alt: Some(MAYA.parse().expect("alternate")),
                ..Default::default()
            },
            timestamp: wacore::time::now_utc(),
            ..Default::default()
        };
        let inbound = InboundMessage::builder()
            .message(Arc::new(wa::Message::text("the secret")))
            .info(Arc::new(info))
            .build();
        Arc::new(Event::Messages(
            MessageBatch::builder()
                .messages(Arc::from(vec![inbound]))
                .origin(BatchOrigin::Live)
                .build(),
        ))
    }

    /// Whether the UI had been told the hidden identifier is locked when it first heard of
    /// something the predicate picks.
    fn told_before(events: &[BackendEvent], picks: impl Fn(&BackendEvent) -> bool) -> bool {
        let lid = ChatId::from(LID);
        events
            .iter()
            .take_while(|event| !picks(event))
            .any(|event| {
                matches!(event, BackendEvent::ChatLockChanged(lock) if lock.jids.contains(&lid))
            })
    }

    #[test]
    fn a_message_under_the_other_address_of_a_locked_person_arrives_locked() {
        run(async {
            let mut account = linked_account("bridge-lock-alt");
            account.ctx.handle_sdk_event(lock_event(true)).await;
            account.drain();

            account
                .ctx
                .handle_sdk_event(from_the_hidden_identifier(LID))
                .await;
            let events = account.drain();

            let summary = events.iter().find_map(|event| match event {
                BackendEvent::ChatUpserted(chat) if chat.id.as_str() == LID => Some(chat),
                _ => None,
            });
            assert!(summary.expect("summary").is_locked);
            assert!(told_before(&events, |event| matches!(
                event,
                BackendEvent::MessageUpserted(_) | BackendEvent::LiveMessageReceived { .. }
            )));
        });
    }

    #[test]
    fn a_status_under_the_other_address_of_a_locked_person_arrives_locked() {
        run(async {
            let mut account = linked_account("bridge-lock-alt-status");
            account.ctx.handle_sdk_event(lock_event(true)).await;
            account.drain();

            account
                .ctx
                .handle_sdk_event(from_the_hidden_identifier("status@broadcast"))
                .await;
            let events = account.drain();

            assert!(told_before(&events, |event| matches!(
                event,
                BackendEvent::StatusUpserted(_)
            )));
        });
    }

    /// What each lock snapshot told the UI about the account's locks.
    fn checks(events: &[BackendEvent]) -> Vec<LockCheck> {
        events
            .iter()
            .filter_map(|event| match event {
                BackendEvent::ChatLockChanged(lock) => Some(lock.check),
                _ => None,
            })
            .collect()
    }

    fn marked(account: &Account) -> bool {
        account.ctx.store.chat_lock_backfilled().expect("marker")
    }

    #[test]
    fn a_failed_read_is_tried_again_until_the_locks_are_all_in() {
        run(async {
            let mut account = linked_account("bridge-lock-read");
            account.ctx.handle_command(load_chats()).await;
            assert_eq!(checks(&account.drain()), [LockCheck::Checking]);

            let attempts = Arc::new(AtomicUsize::new(0));
            let (counted, queue) = (Arc::clone(&attempts), account.ctx.sdk_evt_tx.clone());
            let replay = move || {
                let first = counted.fetch_add(1, Ordering::SeqCst) == 0;
                let queue = queue.clone();
                async move {
                    if first {
                        return Err(AppStateError::NotConnected);
                    }
                    queue
                        .try_send(SdkInput::Event(lock_event(true)))
                        .expect("queued");
                    Ok(())
                }
            };
            account.ctx.backfill_chat_locks(replay).await;
            account.apply_next().await;
            assert_eq!(checks(&account.drain()), [LockCheck::Failed]);
            assert!(!marked(&account));

            account.apply_next().await;
            let events = account.drain();
            assert_eq!(checks(&events).last(), Some(&LockCheck::Verified));
            assert_eq!(pages(&events), [(false, true)]);
            assert!(marked(&account));

            account
                .ctx
                .backfill_chat_locks(|| async { Err(AppStateError::NotConnected) })
                .await;
            assert!(account.ctx.lock_read.task.is_none());
            assert_eq!(attempts.load(Ordering::SeqCst), 2);

            // A later start has nothing to wait for.
            account.drain();
            account.ctx.handle_command(load_chats()).await;
            assert_eq!(checks(&account.drain()), [LockCheck::Verified]);
        });
    }

    #[test]
    fn a_retry_or_a_new_connection_starts_a_failed_read_over() {
        run(async {
            let mut account = linked_account("bridge-lock-retry");
            let failing = || async { Err(AppStateError::NotConnected) };
            account.ctx.backfill_chat_locks(failing).await;
            account.apply_next().await;
            account.drain();

            account
                .ctx
                .handle_command(BackendCommand::RetryChatLockRead)
                .await;
            assert_eq!(checks(&account.drain()), [LockCheck::Checking]);

            account.ctx.backfill_chat_locks(failing).await;
            account.apply_next().await;
            account.drain();
            account.ctx.backfill_chat_locks(|| async { Ok(()) }).await;
            assert_eq!(checks(&account.drain()), [LockCheck::Checking]);

            account.apply_next().await;
            assert_eq!(checks(&account.drain()).last(), Some(&LockCheck::Verified));
        });
    }

    #[tokio::test(start_paused = true)]
    async fn a_read_slower_than_the_librarys_own_waits_is_not_cut_short() {
        let (queue, queued) = sdk_event_queue();
        // The library alone may wait 450 s for another writer of the collection.
        let slow = || async {
            tokio::time::sleep(Duration::from_secs(10 * 60)).await;
            Ok(())
        };
        let _read = tokio::spawn(read_until_complete(slow, 1, queue));

        assert!(matches!(
            queued.recv().await,
            Ok(SdkInput::ChatLocksReplayed { .. })
        ));
    }

    #[test]
    fn a_superseded_read_cannot_complete_or_fail_the_one_after_it() {
        run(async {
            let mut account = linked_account("bridge-lock-superseded");
            let hanging = std::future::pending::<Result<(), AppStateError>>;

            account.ctx.backfill_chat_locks(|| async { Ok(()) }).await;
            let completed = account.next_input().await;
            account.ctx.lock_read.stop();
            account.ctx.backfill_chat_locks(hanging).await;
            account.apply(completed).await;
            assert!(!marked(&account));
            assert!(account.ctx.lock_read.task.is_some());

            account.ctx.lock_read.stop();
            account
                .ctx
                .backfill_chat_locks(|| async { Err(AppStateError::NotConnected) })
                .await;
            let failed = account.next_input().await;
            account.ctx.lock_read.stop();
            account.ctx.backfill_chat_locks(hanging).await;
            account.drain();
            account.apply(failed).await;
            assert_eq!(checks(&account.drain()), []);
        });
    }

    #[test]
    fn a_lock_the_store_refused_is_read_again() {
        run(async {
            let mut account = linked_account("bridge-lock-refused");
            account.ctx.store.refuse_chat_locks(true);
            let queue = account.ctx.sdk_evt_tx.clone();
            let replay = move || {
                let queue = queue.clone();
                async move {
                    queue
                        .try_send(SdkInput::Event(lock_event(true)))
                        .expect("queued");
                    Ok(())
                }
            };
            account.ctx.backfill_chat_locks(replay).await;
            account.apply_next().await;
            assert_eq!(checks(&account.drain()).last(), Some(&LockCheck::Failed));
            assert!(!marked(&account));

            account.ctx.store.refuse_chat_locks(false);
            account.apply_next().await;
            assert_eq!(checks(&account.drain()).last(), Some(&LockCheck::Verified));
            assert!(marked(&account));
        });
    }

    #[test]
    fn a_marker_that_cannot_be_read_is_reported_as_a_failed_check() {
        run(async {
            let mut account = linked_account("bridge-lock-marker");
            account.ctx.store.drop_chat_lock_marker();

            account
                .ctx
                .backfill_chat_locks(std::future::pending::<Result<(), AppStateError>>)
                .await;

            let events = account.drain();
            assert!(
                events
                    .iter()
                    .any(|event| matches!(event, BackendEvent::ChatLockCheckFailed))
            );
        });
    }

    fn argument(
        key: &str,
        value: wa::user_password::transformer_arg::value::Value,
    ) -> wa::user_password::TransformerArg {
        let mut wrapped = wa::user_password::transformer_arg::Value::default();
        wrapped.value = Some(value);
        let mut arg = wa::user_password::TransformerArg::default();
        arg.key = Some(key.to_string());
        arg.value = MessageField::some(wrapped);
        arg
    }
}
