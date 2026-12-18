use super::BridgeContext;
use super::dispatch::{parse_jid, send_failed};
use crate::backend::api::FeatureEvent;
use crate::backend::pins::{KeepUpdate, MAX_PINS, PinChange, PinState, PinTarget, PinUpdate};
use crate::model::{AppError, ChatId};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::Instant;
use wacore::types::events::ServerAck;
use wacore_binary::{Jid, JidExt};
use whatsapp_rust::{MessageId, MessageRef};

const MAX_PENDING: usize = 32;
const ACK_TIMEOUT: Duration = Duration::from_secs(30);

enum PinIntent {
    Pin(PinUpdate),
    Keep(KeepUpdate),
}

impl PinIntent {
    fn chat(&self) -> &ChatId {
        match self {
            Self::Pin(change) => &change.chat_id,
            Self::Keep(change) => &change.chat_id,
        }
    }

    fn target_id(&self) -> &str {
        match self {
            Self::Pin(change) => &change.target.message_id,
            Self::Keep(change) => &change.message_id,
        }
    }
}

struct PendingPin {
    owner: Arc<str>,
    wire_chat: Jid,
    intent: PinIntent,
    deadline: Instant,
}

#[derive(Default)]
pub(super) struct PendingPinCommands(Mutex<HashMap<String, PendingPin>>);

impl PendingPinCommands {
    pub(super) fn clear(&self) {
        self.0.lock().expect("pending pins").clear();
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.0
            .lock()
            .expect("pending pins")
            .values()
            .map(|pin| pin.deadline)
            .min()
    }

    pub(super) fn expire(&self) -> bool {
        let now = Instant::now();
        let mut pending = self.0.lock().expect("pending pins");
        let count = pending.len();
        pending.retain(|_, pin| pin.deadline > now);
        count != pending.len()
    }

    fn check_room(&self, chat: &ChatId) -> Result<(), AppError> {
        self.expire();
        let pending = self.0.lock().expect("pending pins");
        if pending.len() >= MAX_PENDING || pending.values().any(|pin| pin.intent.chat() == chat) {
            return Err(AppError::Protocol(
                "Wait for WhatsApp to confirm the previous change.".into(),
            ));
        }
        Ok(())
    }

    fn remember(&self, stanza: &str, owner: Arc<str>, wire_chat: Jid, intent: PinIntent) {
        self.0.lock().expect("pending pins").insert(
            stanza.to_string(),
            PendingPin {
                owner,
                wire_chat,
                intent,
                deadline: Instant::now() + ACK_TIMEOUT,
            },
        );
    }

    fn take(&self, owner: &str, ack: &ServerAck) -> Option<PinIntent> {
        let mut pending = self.0.lock().expect("pending pins");
        let record = pending.get(&ack.id)?;
        if ack.class.as_deref() != Some("message")
            || record.deadline <= Instant::now()
            || record.owner.as_ref() != owner
            || !ack
                .from
                .as_ref()
                .is_some_and(|source| source.to_non_ad() == record.wire_chat.to_non_ad())
        {
            return None;
        }
        pending.remove(&ack.id).map(|record| record.intent)
    }
}

impl BridgeContext {
    pub(super) async fn emit_pins(&self, chat_id: ChatId) -> Result<(), AppError> {
        let now = wacore::time::now_secs();
        let pins = self
            .with_store(move |store| store.chat_pins(&chat_id, now))
            .await?;
        self.emit_feature(FeatureEvent::PinsChanged {
            owner: self.own_jid_string().map(Arc::from),
            pins,
        });
        Ok(())
    }

    pub(super) async fn set_pin(
        &self,
        owner: Arc<str>,
        chat_id: ChatId,
        change: PinChange,
    ) -> Result<(), AppError> {
        self.send_pin(owner, &chat_id, &change).await
    }

    pub(super) async fn set_keep(
        &self,
        owner: Arc<str>,
        chat_id: ChatId,
        target: PinTarget,
        keep: bool,
    ) -> Result<(), AppError> {
        self.send_keep(owner, &chat_id, &target, keep).await
    }

    pub(super) async fn finish_pin_command(&self, ack: &ServerAck) -> Result<(), AppError> {
        let Some(owner) = self.own_jid_string() else {
            return Ok(());
        };
        self.finish_pin_command_for(&owner, ack).await
    }

    async fn finish_pin_command_for(&self, owner: &str, ack: &ServerAck) -> Result<(), AppError> {
        let Some(intent) = self.pin_commands.take(owner, ack) else {
            return Ok(());
        };
        if ack.error.is_some() {
            return Err(AppError::Protocol(
                "WhatsApp refused the pin or Keep change.".into(),
            ));
        }
        let chat = intent.chat().clone();
        self.with_store(move |store| {
            if store
                .get_message(intent.chat(), intent.target_id())?
                .is_none()
            {
                return Ok(());
            }
            match intent {
                PinIntent::Pin(update) => store.apply_pin(&update),
                PinIntent::Keep(update) => store.apply_keep(&update),
            }
        })
        .await?;
        self.emit_pins(chat).await
    }

    pub(super) async fn apply_inbound_pin(&self, update: PinUpdate) -> Result<(), AppError> {
        let chat_id = update.chat_id.clone();
        let update = update.claimed_by(&self.own_jids());
        self.with_store(move |store| store.apply_pin(&update))
            .await?;
        self.emit_pins(chat_id).await
    }

    fn own_jids(&self) -> Vec<Jid> {
        self.client
            .as_ref()
            .map(|client| [client.pn(), client.lid()].into_iter().flatten().collect())
            .unwrap_or_default()
    }

    pub(super) async fn apply_inbound_keep(&self, update: KeepUpdate) -> Result<(), AppError> {
        let chat_id = update.chat_id.clone();
        self.with_store(move |store| store.apply_keep(&update))
            .await?;
        self.emit_pins(chat_id).await
    }

    async fn send_pin(
        &self,
        owner: Arc<str>,
        chat_id: &ChatId,
        change: &PinChange,
    ) -> Result<(), AppError> {
        let client = self.connected()?;
        self.check_pin_owner(&owner)?;
        self.pin_commands.check_room(chat_id)?;
        let chat = parse_jid(chat_id)?;
        if matches!(change, PinChange::Pin { .. }) {
            let key = chat_id.clone();
            let now = wacore::time::now_secs();
            let count = self
                .with_store(move |store| Ok(store.chat_pins(&key, now)?.pins.len()))
                .await?;
            if count >= MAX_PINS {
                return Err(AppError::Protocol(
                    "Unpin a message before adding a new pin.".into(),
                ));
            }
        }
        if chat.is_group() {
            // Use current group settings, not a stale drawer or cached default.
            let meta = client
                .groups()
                .fetch_metadata(&chat)
                .await
                .map_err(send_failed)?;
            let admins = meta
                .participants
                .iter()
                .filter(|participant| participant.is_admin())
                .flat_map(|participant| {
                    std::iter::once(&participant.jid).chain(participant.phone_number.as_ref())
                });
            if !can_edit_group_pins(meta.is_locked, &self.own_jids(), admins) {
                return Err(AppError::Send(
                    "Only group admins can change pins in this chat.".to_string(),
                ));
            }
        }
        let raw_target = match change {
            PinChange::Pin { target, .. } | PinChange::Unpin(target) => target,
        };
        let checked = self
            .checked_pin_target(chat_id, raw_target, matches!(change, PinChange::Pin { .. }))
            .await?;
        let now_ms = wacore::time::now_millis();
        let (state, sent) = match change {
            PinChange::Pin { length, .. } => {
                let sender = sender_jid(&checked)?;
                let sent = client
                    .pin_message(
                        &message_ref(&chat, &checked, sender.as_ref())?,
                        length.duration(),
                    )
                    .await
                    .map_err(send_failed)?;
                let expires_at = now_ms / 1000 + length.secs();
                (
                    PinState::Pinned {
                        expires_at: Some(expires_at),
                    },
                    sent,
                )
            }
            PinChange::Unpin(_) => {
                let sender = sender_jid(&checked)?;
                let sent = client
                    .unpin_message(&message_ref(&chat, &checked, sender.as_ref())?)
                    .await
                    .map_err(send_failed)?;
                (PinState::Unpinned, sent)
            }
        };
        self.pin_commands.remember(
            sent.stanza_id().as_str(),
            owner,
            chat,
            PinIntent::Pin(PinUpdate {
                chat_id: chat_id.clone(),
                target: checked,
                state,
                at_ms: now_ms,
            }),
        );
        Ok(())
    }

    async fn checked_pin_target(
        &self,
        chat: &ChatId,
        target: &PinTarget,
        add: bool,
    ) -> Result<PinTarget, AppError> {
        let chat = chat.clone();
        let id = Arc::clone(&target.message_id);
        self.with_store(move |store| {
            let invalid = || AppError::Protocol("This message is unavailable.".into());
            let message = store.get_message(&chat, &id)?.ok_or_else(invalid)?;
            if matches!(
                message.receipt,
                crate::model::ReceiptStatus::Pending | crate::model::ReceiptStatus::Failed
            ) || (add && !store.pin_preview_allowed(&chat, &id, wacore::time::now_secs())?)
            {
                return Err(invalid());
            }
            Ok(PinTarget::of(&message))
        })
        .await
    }

    fn check_pin_owner(&self, owner: &str) -> Result<(), AppError> {
        if self.own_jid_string().as_deref() != Some(owner)
            || !self
                .client
                .as_ref()
                .is_some_and(|client| client.is_logged_in())
        {
            return Err(AppError::Protocol(
                "This chat's account is not connected.".into(),
            ));
        }
        Ok(())
    }

    async fn send_keep(
        &self,
        owner: Arc<str>,
        chat_id: &ChatId,
        target: &PinTarget,
        keep: bool,
    ) -> Result<(), AppError> {
        let client = self.connected()?;
        self.check_pin_owner(&owner)?;
        self.pin_commands.check_room(chat_id)?;
        let chat = parse_jid(chat_id)?;
        let at_ms = wacore::time::now_millis();
        let target = self.checked_pin_target(chat_id, target, keep).await?;
        let sender = sender_jid(&target)?;
        let sent = client
            .keep_message(&message_ref(&chat, &target, sender.as_ref())?, keep)
            .await
            .map_err(send_failed)?;
        let update = KeepUpdate {
            chat_id: chat_id.clone(),
            message_id: Arc::clone(&target.message_id),
            kept: keep,
            at_ms,
        };
        self.pin_commands.remember(
            sent.stanza_id().as_str(),
            owner,
            chat,
            PinIntent::Keep(update),
        );
        Ok(())
    }
}

fn sender_jid(target: &PinTarget) -> Result<Option<Jid>, AppError> {
    if target.from_me || target.sender_jid.is_empty() {
        return Ok(None);
    }
    target
        .sender_jid
        .parse()
        .map(Some)
        .map_err(|_| AppError::Backend("Invalid sender address".to_string()))
}

fn can_edit_group_pins<'a>(
    locked: bool,
    own: &[Jid],
    admins: impl IntoIterator<Item = &'a Jid>,
) -> bool {
    !locked
        || admins
            .into_iter()
            .any(|admin| own.iter().any(|me| me.to_non_ad() == admin.to_non_ad()))
}

fn message_ref<'a>(
    chat: &'a Jid,
    target: &PinTarget,
    sender: Option<&'a Jid>,
) -> Result<MessageRef<'a>, AppError> {
    let id = MessageId::new(target.message_id.as_ref()).map_err(send_failed)?;
    MessageRef::new(chat, id, sender, target.from_me).map_err(send_failed)
}

#[cfg(test)]
mod tests {
    use super::super::session_end::tests::{linked_account, run};
    use super::{PinIntent, can_edit_group_pins, message_ref, sender_jid};
    use crate::backend::api::{FeatureCommand, FeatureEvent};
    use crate::backend::pins::{ChatPins, PinChange, PinLength, PinState, PinTarget, PinUpdate};
    use crate::model::{AppError, BackendCommand, BackendEvent, ChatId};
    use std::sync::Arc;
    use wacore_binary::Jid;

    const MAYA: &str = "15550100001@s.whatsapp.net";
    const GROUP: &str = "120363000000000999@g.us";
    const MY_PN: &str = "15550100009@s.whatsapp.net";
    const MY_LID: &str = "100000000000009@lid";

    #[test]
    fn locked_group_pin_changes_require_an_admin_identity() {
        let own: Jid = MY_PN.parse().expect("own phone JID");
        let other: Jid = MAYA.parse().expect("other phone JID");
        let same_digits_other_namespace: Jid = "15550100009@lid".parse().expect("other LID");
        assert!(can_edit_group_pins(false, &[], []));
        assert!(!can_edit_group_pins(true, &[], [&own]));
        assert!(!can_edit_group_pins(
            true,
            std::slice::from_ref(&own),
            [&other, &same_digits_other_namespace],
        ));
        assert!(can_edit_group_pins(
            true,
            std::slice::from_ref(&own),
            [&own],
        ));
    }

    fn target(id: &str) -> PinTarget {
        PinTarget {
            message_id: Arc::from(id),
            sender_jid: Arc::from(MAYA),
            from_me: false,
        }
    }

    fn pins_shown(events: &[BackendEvent]) -> Option<&ChatPins> {
        events.iter().rev().find_map(|event| match event {
            BackendEvent::Feature(feature) => match feature.as_ref() {
                FeatureEvent::PinsChanged { pins, .. } => Some(pins),
                _ => None,
            },
            _ => None,
        })
    }

    #[test]
    fn a_pin_from_someone_else_is_stored_and_shown_with_its_message() {
        let account = linked_account("inbound_pin");
        run(account.ctx.apply_inbound_pin(PinUpdate {
            chat_id: ChatId::from(MAYA),
            target: target("m-1"),
            state: PinState::Pinned { expires_at: None },
            at_ms: 1,
        }))
        .expect("apply");

        let events = account.drain();
        let pins = pins_shown(&events).expect("pins shown");
        assert_eq!(pins.pins.len(), 1);
        assert!(
            pins.pins[0].message.is_some(),
            "the banner gets the cached message to preview"
        );
        assert!(
            account
                .ctx
                .store
                .chat_pins(&ChatId::from(MAYA), 0)
                .expect("pins")
                .is_pinned("m-1")
        );
    }

    #[test]
    fn a_group_pin_by_someone_else_naming_me_is_stored_and_unpinned_as_mine() {
        let account = linked_account("pin_names_me");
        let own: Vec<Jid> = [MY_PN, MY_LID]
            .iter()
            .map(|jid| jid.parse().expect("jid"))
            .collect();
        let update = PinUpdate {
            chat_id: ChatId::from(GROUP),
            target: PinTarget {
                message_id: Arc::from("g-1"),
                sender_jid: Arc::from(MY_LID),
                from_me: false,
            },
            state: PinState::Pinned { expires_at: None },
            at_ms: 1,
        };
        account
            .ctx
            .store
            .apply_pin(&update.claimed_by(&own))
            .expect("apply");

        let stored = account
            .ctx
            .store
            .chat_pins(&ChatId::from(GROUP), 0)
            .expect("pins")
            .pins
            .remove(0)
            .target;
        let chat: Jid = GROUP.parse().expect("group");
        let sender = sender_jid(&stored).expect("sender");
        let key = message_ref(&chat, &stored, sender.as_ref())
            .expect("ref")
            .to_raw_key();
        assert_eq!(key.from_me, Some(true));
        assert_eq!(key.participant, None);
    }

    #[test]
    fn pin_acceptance_is_owner_route_and_operation_scoped() {
        use wacore::types::events::ServerAck;
        let account = linked_account("pin_ack_scope");
        let chat = ChatId::from(MAYA);
        let send = |stanza: &str| {
            account.ctx.pin_commands.remember(
                stanza,
                Arc::from(MY_PN),
                MAYA.parse().expect("chat"),
                PinIntent::Pin(PinUpdate {
                    chat_id: chat.clone(),
                    target: target("m-1"),
                    state: PinState::Pinned { expires_at: None },
                    at_ms: 7,
                }),
            )
        };
        let ack = |id: &str, from: &str, error: Option<&str>| {
            ServerAck::builder()
                .id(id.to_string())
                .class("message".to_string())
                .from(from.parse::<Jid>().expect("from"))
                .maybe_error(error.map(str::to_owned))
                .build()
        };
        let visible = || {
            account
                .ctx
                .store
                .chat_pins(&chat, 0)
                .expect("pins")
                .is_pinned("m-1")
        };

        send("first");
        run(account
            .ctx
            .finish_pin_command_for(MY_LID, &ack("first", MAYA, None)))
        .expect("other owner ignored");
        run(account
            .ctx
            .finish_pin_command_for(MY_PN, &ack("wrong", MAYA, None)))
        .expect("other id ignored");
        run(account
            .ctx
            .finish_pin_command_for(MY_PN, &ack("first", GROUP, None)))
        .expect("other route ignored");
        assert!(!visible());
        assert!(
            run(account
                .ctx
                .finish_pin_command_for(MY_PN, &ack("first", MAYA, Some("479"))))
            .is_err()
        );
        assert!(!visible());

        send("second");
        run(account
            .ctx
            .finish_pin_command_for(MY_PN, &ack("second", MAYA, None)))
        .expect("accept");
        assert!(visible());
    }

    #[test]
    fn connect_failure_drops_pending_pin_without_changing_cached_pins() {
        use wacore::types::events::{ConnectFailure, ConnectFailureReason, Event, ServerAck};

        let mut account = linked_account("pin_connect_failure");
        let chat = ChatId::from(MAYA);
        let remember = |ctx: &super::BridgeContext, stanza: &str, at_ms| {
            ctx.pin_commands.remember(
                stanza,
                Arc::from(MY_PN),
                MAYA.parse().expect("chat"),
                PinIntent::Pin(PinUpdate {
                    chat_id: chat.clone(),
                    target: target("m-1"),
                    state: PinState::Pinned { expires_at: None },
                    at_ms,
                }),
            );
        };
        let ack = |stanza: &str| {
            ServerAck::builder()
                .id(stanza.to_string())
                .class("message".to_string())
                .from(MAYA.parse::<Jid>().expect("from"))
                .build()
        };
        let cached = |ctx: &super::BridgeContext| {
            ctx.store
                .chat_pins(&chat, 0)
                .expect("pins")
                .is_pinned("m-1")
        };
        let generation = account.ctx.bot_generation;
        remember(&account.ctx, "unconfirmed", 7);
        assert!(account.ctx.pin_commands.deadline().is_some());
        run(account.ctx.handle_bot_event((
            generation,
            Arc::new(Event::ConnectFailure(
                ConnectFailure::builder()
                    .reason(ConnectFailureReason::ServiceUnavailable)
                    .build(),
            )),
        )));
        assert_eq!(account.ctx.bot_generation, generation);
        assert!(account.drain().iter().any(|event| matches!(
            event,
            BackendEvent::AuthChanged(crate::model::AuthState::Disconnected { .. })
        )));
        run(account
            .ctx
            .finish_pin_command_for(MY_PN, &ack("unconfirmed")))
        .expect("ignore a late acknowledgment");
        assert!(
            !cached(&account.ctx),
            "an unconfirmed pin changed the cache"
        );
        assert!(account.ctx.pin_commands.deadline().is_none());
        assert!(pins_shown(&account.drain()).is_none());

        remember(&account.ctx, "fresh", 8);
        run(account.ctx.finish_pin_command_for(MY_PN, &ack("fresh")))
            .expect("fresh acknowledgment");
        assert!(cached(&account.ctx));
        assert!(pins_shown(&account.drain()).is_some());
        run(account.ctx.finish_pin_command_for(MY_PN, &ack("fresh")))
            .expect("ignore a duplicate acknowledgment");
        assert!(cached(&account.ctx));
        assert!(pins_shown(&account.drain()).is_none());
    }

    #[test]
    fn a_pin_that_could_not_send_reports_failure_and_keeps_cache() {
        let mut account = linked_account("failed_pin");
        run(account.ctx.handle_command(BackendCommand::Feature(Box::new(
            FeatureCommand::SetPin {
                owner: Arc::from(MY_PN),
                chat_id: ChatId::from(MAYA),
                change: PinChange::Pin {
                    target: target("m-1"),
                    length: PinLength::Week,
                },
            },
        ))));

        let events = account.drain();
        assert!(
            pins_shown(&events).is_none(),
            "no unconfirmed change was published"
        );
        assert!(
            account
                .ctx
                .store
                .chat_pins(&ChatId::from(MAYA), 0)
                .expect("cache")
                .pins
                .is_empty()
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, BackendEvent::ToastError(AppError::Backend(_))))
        );
    }
}
