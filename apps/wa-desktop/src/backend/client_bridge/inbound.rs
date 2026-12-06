use super::BridgeContext;
use super::send::poll_secret;
use crate::backend::api::FeatureEvent;
use crate::backend::outbound::OWN_VOTER;
use crate::backend::store::{fallback_display_name, favorite_sticker_item};
use crate::model::{
    BackendEvent, ChatId, MessageContent, ReceiptStatus, UiMessage, Withheld,
    avatar_color_index_for,
};
use std::sync::Arc;
use wacore::proto_helpers::MessageExt;
use wacore::types::events::{
    DecryptFailMode, FavoriteStickerUpdate, InboundMessage, RemoveRecentStickerUpdate,
    UnavailableType, UndecryptableMessage,
};
use wacore::types::message::MessageInfo;
use wacore_binary::Jid;
use waproto::whatsapp as wa;
use whatsapp_rust::PollVoteCiphertext;

impl BridgeContext {
    /// Votes arrive encrypted against the poll's secret, so they can only be
    /// counted for polls whose original message is cached.
    pub(super) async fn apply_poll_vote(&self, chat_id: ChatId, inbound: &InboundMessage) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(update) = inbound
            .message
            .get_base_message()
            .poll_update_message
            .as_option()
        else {
            return;
        };
        let Some(poll_id) = update
            .poll_creation_message_key
            .as_option()
            .and_then(|key| key.id.as_deref())
        else {
            return;
        };
        let Some((enc_payload, enc_iv)) = update
            .vote
            .as_option()
            .and_then(|vote| Some((vote.enc_payload.as_deref()?, vote.enc_iv.as_deref()?)))
        else {
            return;
        };
        let poll_id: Arc<str> = Arc::from(poll_id);
        let (chat, id) = (chat_id.clone(), Arc::clone(&poll_id));
        let Ok((Some(poll), Some(payload))) = self
            .with_store(move |store| {
                Ok((
                    store.get_message(&chat, &id)?,
                    store.load_payload(&chat, &id)?,
                ))
            })
            .await
        else {
            return;
        };
        let MessageContent::Poll {
            question, options, ..
        } = poll.content
        else {
            return;
        };
        let Some(secret) = poll_secret(&payload) else {
            return;
        };
        let Some(creator) = poll.sender_jid.parse::<Jid>().ok().or_else(|| client.pn()) else {
            return;
        };
        let voter = &inbound.info.source.sender;
        let hashes = match client
            .polls()
            .decrypt_vote_raw(
                PollVoteCiphertext {
                    enc_payload,
                    enc_iv,
                },
                secret.as_bytes(),
                &poll_id,
                &creator,
                voter,
            )
            .await
        {
            Ok(hashes) => hashes,
            Err(err) => {
                log::warn!("could not decrypt a poll vote: {err}");
                return;
            }
        };
        let voter_key = if inbound.info.source.is_from_me {
            OWN_VOTER.to_string()
        } else {
            voter.to_non_ad_string()
        };
        let sent_at = update
            .sender_timestamp_ms
            .unwrap_or_else(wacore::time::now_millis);
        let names = options.into_iter().map(|option| option.name).collect();
        match self
            .store_vote(
                chat_id.clone(),
                Arc::clone(&poll_id),
                (question, names),
                (voter_key, hashes, sent_at),
            )
            .await
        {
            Ok(content) => self.emit_feature(FeatureEvent::MessageContentChanged {
                chat_id,
                message_id: poll_id,
                content,
            }),
            Err(err) => self.emit_error(err),
        }
    }

    pub(super) async fn apply_favorite_sticker(&self, update: &FavoriteStickerUpdate) {
        let stored = if update.action.is_favorite == Some(true) {
            let Some(item) = favorite_sticker_item(&update.filehash, &update.action) else {
                return;
            };
            self.with_store(move |store| store.remember_sticker(&item))
                .await
        } else {
            let id = update.filehash.clone();
            self.with_store(move |store| store.unfavorite_sticker(&id))
                .await
        };
        self.after_sticker_change(stored).await;
    }

    pub(super) async fn apply_removed_recent_sticker(&self, update: &RemoveRecentStickerUpdate) {
        let id = update.filehash.clone();
        let not_after = update.action.last_sticker_sent_ts;
        let stored = self
            .with_store(move |store| store.forget_recent_sticker(&id, not_after))
            .await;
        self.after_sticker_change(stored).await;
    }

    async fn after_sticker_change(&self, stored: Result<(), crate::model::AppError>) {
        let result = match stored {
            Ok(()) => self.emit_stickers().await.map(drop),
            Err(err) => Err(err),
        };
        if let Err(err) = result {
            self.emit_error(err);
        }
    }

    /// Shows that a message exists even though its content did not arrive.
    pub(super) async fn apply_undecryptable(&self, event: &UndecryptableMessage) {
        let Some(message) = withheld_message(event) else {
            return;
        };
        let stored = message.clone();
        match self
            .with_store(move |store| store.insert_withheld(&stored))
            .await
        {
            Ok(Some(summary)) => {
                self.emit(BackendEvent::MessageUpserted(Box::new(message)));
                self.emit(BackendEvent::ChatUpserted(Box::new(summary)));
            }
            Ok(None) => {}
            Err(err) => self.emit_error(err),
        }
    }
}

pub(super) fn alerts_user(info: &MessageInfo) -> bool {
    !info.is_offline && !info.source.is_from_me
}

pub(super) fn mentions(message: &wa::Message, own: &[Jid]) -> bool {
    message.context_info().is_some_and(|ctx| {
        ctx.mentioned_jid
            .iter()
            .filter_map(|raw| raw.parse::<Jid>().ok())
            .any(|jid| own.iter().any(|me| me.is_same_chat_as(&jid)))
    })
}

fn withheld_message(event: &UndecryptableMessage) -> Option<UiMessage> {
    let info = &event.info;
    let chat = info.source.chat.to_non_ad_string();
    if chat == "status@broadcast" || event.decrypt_fail_mode == DecryptFailMode::Hide {
        return None;
    }
    let reason = match event.unavailable_type {
        UnavailableType::ViewOnce => Withheld::ViewOnce,
        UnavailableType::Hosted | UnavailableType::Bot => Withheld::PrimaryDeviceOnly,
        _ => Withheld::Waiting,
    };
    let sender_jid: Arc<str> = Arc::from(info.source.sender.to_non_ad_string());
    let sender_name: Arc<str> = if info.source.is_from_me {
        Arc::from("You")
    } else if info.push_name.is_empty() {
        Arc::from(fallback_display_name(&sender_jid))
    } else {
        Arc::from(info.push_name.as_str())
    };
    Some(UiMessage {
        id: Arc::from(info.id.as_str()),
        chat_id: ChatId::new(chat),
        sender_color_idx: avatar_color_index_for(&sender_jid),
        sender_jid,
        sender_name,
        from_me: info.source.is_from_me,
        timestamp: info.timestamp.as_secs(),
        content: MessageContent::Withheld(reason),
        receipt: ReceiptStatus::Delivered,
        is_edited: false,
        is_starred: false,
        is_forwarded: false,
        quoted: None,
        reactions: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use wacore::proto_helpers::MessageBuilderExt;
    use wacore::types::message::MessageSource;
    use waproto::protobuf::MessageField;

    fn event(chat: &str, kind: UnavailableType, mode: DecryptFailMode) -> UndecryptableMessage {
        let info = MessageInfo {
            id: "m-1".into(),
            source: MessageSource {
                chat: chat.parse().expect("chat"),
                sender: chat.parse().expect("sender"),
                ..Default::default()
            },
            ..Default::default()
        };
        UndecryptableMessage::builder()
            .info(Arc::new(info))
            .is_unavailable(true)
            .unavailable_type(kind)
            .decrypt_fail_mode(mode)
            .build()
    }

    #[test]
    fn a_message_mentions_the_user_by_phone_or_lid() {
        let own: Vec<Jid> = ["15550100999@s.whatsapp.net", "100000000000999@lid"]
            .iter()
            .map(|raw| raw.parse().expect("own jid"))
            .collect();
        let mentioning = |jids: &[&str]| {
            let mut context = wa::ContextInfo::default();
            context.mentioned_jid = jids.iter().map(|jid| (*jid).to_owned()).collect();
            let mut body = wa::message::ExtendedTextMessage::default();
            body.text = Some("hey".into());
            body.context_info = MessageField::some(context);
            let mut message = wa::Message::default();
            message.extended_text_message = MessageField::some(body);
            message
        };

        assert!(mentions(&mentioning(&["100000000000999@lid"]), &own));
        assert!(mentions(
            &mentioning(&["15550100001@s.whatsapp.net", "15550100999@s.whatsapp.net"]),
            &own
        ));
        assert!(!mentions(&mentioning(&["15550100999@lid"]), &own));
        assert!(!mentions(&wa::Message::text("hey"), &own));
    }

    #[test]
    fn unreadable_message_becomes_a_placeholder_naming_the_reason() {
        let message = withheld_message(&event(
            "100000000000001@lid",
            UnavailableType::ViewOnce,
            DecryptFailMode::Show,
        ))
        .expect("placeholder");

        assert_eq!(
            message.content,
            MessageContent::Withheld(Withheld::ViewOnce)
        );
    }

    #[test]
    fn only_a_live_message_from_someone_else_alerts_the_user() {
        let info = |is_offline: bool, is_from_me: bool| MessageInfo {
            source: MessageSource {
                is_from_me,
                ..Default::default()
            },
            is_offline,
            ..Default::default()
        };

        assert!(alerts_user(&info(false, false)));
        assert!(!alerts_user(&info(true, false)), "replayed after reconnect");
        assert!(!alerts_user(&info(false, true)), "sent from another device");
    }

    #[test]
    fn hidden_and_status_failures_add_nothing_to_chats() {
        let hidden = event(
            "100000000000001@lid",
            UnavailableType::Unknown,
            DecryptFailMode::Hide,
        );
        let status = event(
            "status@broadcast",
            UnavailableType::Unknown,
            DecryptFailMode::Show,
        );

        assert!(withheld_message(&hidden).is_none());
        assert!(withheld_message(&status).is_none());
    }
}
