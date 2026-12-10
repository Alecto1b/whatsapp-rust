use super::BridgeContext;
use crate::backend::chat_lock::{ChatLockSettings, SecretCode};
use crate::model::{BackendEvent, ChatId};
use wacore::types::events::{ChatLockSettingsUpdate, LockChatUpdate};
use wacore_binary::Jid;

impl BridgeContext {
    /// Sent ahead of every chat page, so the UI never shows a page it cannot filter.
    pub(super) async fn emit_chat_lock(&self) {
        match self.with_store(|store| store.chat_lock_snapshot()).await {
            Ok(snapshot) => self.emit(BackendEvent::ChatLockChanged(Box::new(snapshot))),
            Err(err) => self.emit_error(err),
        }
    }

    pub(super) async fn apply_chat_lock(&self, update: &LockChatUpdate) {
        self.learn_lid_pair(&update.jid).await;
        let chat_id = ChatId::new(update.jid.to_non_ad_string());
        let locked = update.action.locked.unwrap_or(false);
        let key = chat_id.clone();
        if let Err(err) = self
            .with_store(move |store| store.set_chat_lock(&key, locked))
            .await
        {
            self.emit_error(err);
            return;
        }
        self.emit_current_chats_page().await;
        self.emit_chat_upserted(&chat_id).await;
        self.emit_lock_filtered_lists().await;
    }

    pub(super) async fn apply_chat_lock_settings(&self, update: &ChatLockSettingsUpdate) {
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
            Ok(()) => self.emit_chat_lock().await,
            Err(err) => self.emit_error(err),
        }
    }

    /// A lock set under one of a person's addresses has to cover the other one too.
    async fn learn_lid_pair(&self, jid: &Jid) {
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
            .with_store(move |store| store.save_lid_numbers(&[pair]))
            .await
        {
            log::warn!("could not pair a locked chat's addresses: {err}");
        }
    }

    async fn emit_lock_filtered_lists(&self) {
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
    use super::super::bridge_event_interest;
    use super::super::session_end::tests::{linked_account, run};
    use crate::model::{BackendCommand, BackendEvent, ChatFilter, ChatId};
    use std::sync::Arc;
    use wacore::types::events::{ChatLockSettingsUpdate, Event, LockChatUpdate};
    use waproto::protobuf::MessageField;
    use waproto::whatsapp as wa;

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
