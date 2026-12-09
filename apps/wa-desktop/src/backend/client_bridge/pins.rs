use super::BridgeContext;
use super::dispatch::{parse_jid, send_failed};
use crate::backend::api::FeatureEvent;
use crate::backend::pins::{KeepUpdate, PinChange, PinState, PinTarget, PinUpdate};
use crate::model::{AppError, ChatId};
use std::sync::Arc;
use wacore_binary::{Jid, JidExt};
use whatsapp_rust::{MessageId, MessageRef};

impl BridgeContext {
    pub(super) async fn emit_pins(&self, chat_id: ChatId) -> Result<(), AppError> {
        let now = wacore::time::now_secs();
        let pins = self
            .with_store(move |store| store.chat_pins(&chat_id, now))
            .await?;
        self.emit_feature(FeatureEvent::PinsChanged(pins));
        Ok(())
    }

    /// Whatever happens, the app ends up showing what the cache holds, which undoes its
    /// optimistic change when WhatsApp refused it.
    pub(super) async fn set_pin(&self, chat_id: ChatId, change: PinChange) -> Result<(), AppError> {
        let sent = self.send_pin(&chat_id, &change).await;
        let shown = self.emit_pins(chat_id).await;
        sent.and(shown)
    }

    pub(super) async fn set_keep(
        &self,
        chat_id: ChatId,
        target: PinTarget,
        keep: bool,
    ) -> Result<(), AppError> {
        let sent = self.send_keep(&chat_id, &target, keep).await;
        let shown = self.emit_pins(chat_id).await;
        sent.and(shown)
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

    async fn send_pin(&self, chat_id: &ChatId, change: &PinChange) -> Result<(), AppError> {
        let client = self.connected()?;
        let chat = parse_jid(chat_id)?;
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
        let now_ms = wacore::time::now_millis();
        let (target, state) = match change {
            PinChange::Pin { target, length } => {
                let sender = sender_jid(target)?;
                client
                    .pin_message(
                        &message_ref(&chat, target, sender.as_ref())?,
                        length.duration(),
                    )
                    .await
                    .map_err(send_failed)?;
                let expires_at = now_ms / 1000 + length.secs();
                (
                    target,
                    PinState::Pinned {
                        expires_at: Some(expires_at),
                    },
                )
            }
            PinChange::Unpin(target) => {
                let sender = sender_jid(target)?;
                client
                    .unpin_message(&message_ref(&chat, target, sender.as_ref())?)
                    .await
                    .map_err(send_failed)?;
                (target, PinState::Unpinned)
            }
        };
        self.store_pin(chat_id, target, state, now_ms).await
    }

    async fn store_pin(
        &self,
        chat_id: &ChatId,
        target: &PinTarget,
        state: PinState,
        at_ms: i64,
    ) -> Result<(), AppError> {
        let update = PinUpdate {
            chat_id: chat_id.clone(),
            target: target.clone(),
            state,
            at_ms,
        };
        self.with_store(move |store| store.apply_pin(&update)).await
    }

    async fn send_keep(
        &self,
        chat_id: &ChatId,
        target: &PinTarget,
        keep: bool,
    ) -> Result<(), AppError> {
        let client = self.connected()?;
        let chat = parse_jid(chat_id)?;
        let sender = sender_jid(target)?;
        client
            .keep_message(&message_ref(&chat, target, sender.as_ref())?, keep)
            .await
            .map_err(send_failed)?;
        let update = KeepUpdate {
            chat_id: chat_id.clone(),
            message_id: Arc::clone(&target.message_id),
            kept: keep,
            at_ms: wacore::time::now_millis(),
        };
        self.with_store(move |store| store.apply_keep(&update))
            .await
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
    use super::{can_edit_group_pins, message_ref, sender_jid};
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
                FeatureEvent::PinsChanged(pins) => Some(pins),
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
    fn a_pin_whatsapp_did_not_take_shows_the_stored_pins_again_and_reports_it() {
        let mut account = linked_account("failed_pin");
        run(account.ctx.handle_command(BackendCommand::Feature(Box::new(
            FeatureCommand::SetPin {
                chat_id: ChatId::from(MAYA),
                change: PinChange::Pin {
                    target: target("m-1"),
                    length: PinLength::Week,
                },
            },
        ))));

        let events = account.drain();
        assert!(
            pins_shown(&events).is_some_and(|pins| pins.pins.is_empty()),
            "the optimistic pin is undone"
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, BackendEvent::ToastError(AppError::Backend(_))))
        );
    }
}
