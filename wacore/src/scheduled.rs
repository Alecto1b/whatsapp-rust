use crate::libsignal::crypto::{CryptoProviderError, aes_256_gcm_decrypt};
use crate::reporting_token::MESSAGE_SECRET_SIZE;
use serde::Serialize;
use wacore_binary::NodeRef;
use waproto::whatsapp::{
    self as wa, message::conditional_reveal_message::ConditionalRevealMessageType,
};

const KEY_LEN: usize = 32;
const IV_LEN: usize = 12;
const TAG_LEN: usize = 16;
const META_TYPE: &str = "scheduled_message";

#[derive(Clone)]
pub struct ScheduledRevealKey([u8; KEY_LEN]);

impl ScheduledRevealKey {
    pub fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; KEY_LEN] {
        &self.0
    }

    pub fn from_base64(value: &str) -> Option<Self> {
        use base64::{Engine, engine::general_purpose::*};

        [URL_SAFE, URL_SAFE_NO_PAD, STANDARD, STANDARD_NO_PAD]
            .iter()
            .find_map(|engine| {
                let mut key = [0; KEY_LEN];
                let length = engine.decode_slice(value, &mut key).ok()?;
                (length == KEY_LEN).then_some(Self(key))
            })
    }
}

impl Drop for ScheduledRevealKey {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.0);
    }
}

impl std::fmt::Debug for ScheduledRevealKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ScheduledRevealKey(..)")
    }
}

#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct ScheduledMessageMetadata {
    pub reveal_key_id: wacore_binary::CompactString,
    /// Unix seconds.
    pub scheduled_at: u64,
    #[serde(skip)]
    pub reveal_key: Option<ScheduledRevealKey>,
}

impl ScheduledMessageMetadata {
    pub fn new(
        reveal_key_id: impl Into<wacore_binary::CompactString>,
        scheduled_at: u64,
        reveal_key: ScheduledRevealKey,
    ) -> Self {
        Self {
            reveal_key_id: reveal_key_id.into(),
            scheduled_at,
            reveal_key: Some(reveal_key),
        }
    }

    /// Own-device history includes the same metadata for messages still scheduled.
    pub fn from_history(message: &wa::WebMessageInfo) -> Option<Self> {
        if message.key.as_option()?.from_me != Some(true) {
            return None;
        }
        let metadata = message.scheduled_message_metadata.as_option()?;
        let reveal_key_id = metadata
            .reveal_key_id
            .as_deref()
            .filter(|id| !id.is_empty())?;
        let scheduled_at = metadata.scheduled_time.filter(|&time| time > 0)?;
        let reveal_key = metadata.reveal_key.as_deref()?.try_into().ok()?;
        Some(Self {
            reveal_key_id: reveal_key_id.into(),
            scheduled_at,
            reveal_key: Some(ScheduledRevealKey(reveal_key)),
        })
    }

    #[cold]
    pub(crate) fn from_meta(meta: &NodeRef<'_>, from_me: bool) -> Option<Self> {
        let scheduled_at = meta.attrs().optional_u64("st").filter(|&time| time > 0)?;
        let key = meta.get_optional_child("key")?;
        let reveal_key_id = key
            .attrs()
            .optional_string("rkid")
            .filter(|id| !id.is_empty())?;
        let reveal_key = if from_me {
            let bytes = key.content_bytes()?;
            let mut raw = [0; KEY_LEN];
            if bytes.len() == raw.len() {
                raw.copy_from_slice(bytes);
            } else {
                hex::decode_to_slice(bytes, &mut raw).ok()?;
            }
            Some(ScheduledRevealKey(raw))
        } else {
            None
        };
        Some(Self {
            reveal_key_id: reveal_key_id.as_ref().into(),
            scheduled_at,
            reveal_key,
        })
    }
}

pub(crate) fn is_scheduled_meta(meta: &NodeRef<'_>) -> bool {
    meta.attrs().optional_string("type").as_deref() == Some(META_TYPE)
}

/// The conditional-reveal fields of a scheduled message, borrowed from its protobuf.
#[derive(Clone, Copy)]
pub struct ScheduledMessage<'a> {
    id: &'a str,
    iv: &'a [u8; IV_LEN],
    ciphertext: &'a [u8],
    outer_secret: Option<&'a [u8]>,
}

impl<'a> ScheduledMessage<'a> {
    pub fn from_message(message: &'a wa::Message) -> Option<Self> {
        let inner = crate::send::unwrap_message(message);
        let reveal = inner.conditional_reveal_message.as_option()?;
        if reveal.conditional_reveal_message_type
            != Some(ConditionalRevealMessageType::SCHEDULED_MESSAGE)
        {
            return None;
        }
        Some(Self {
            id: reveal
                .reveal_key_id
                .as_deref()
                .filter(|id| !id.is_empty())?,
            iv: reveal.enc_iv.as_deref()?.try_into().ok()?,
            ciphertext: reveal
                .enc_payload
                .as_deref()
                .filter(|bytes| bytes.len() > TAG_LEN)?,
            outer_secret: crate::reporting_token::extract_message_secret(inner)
                .or_else(|| crate::reporting_token::extract_message_secret(message)),
        })
    }

    pub fn reveal_key_id(&self) -> &'a str {
        self.id
    }

    /// Authenticate the ciphertext and decode the original protobuf.
    pub fn open(&self, key: &ScheduledRevealKey) -> Result<wa::Message, ScheduledCryptoError> {
        let mut plaintext =
            zeroize::Zeroizing::new(Vec::with_capacity(self.ciphertext.len() - TAG_LEN));
        aes_256_gcm_decrypt(
            key.as_bytes(),
            self.iv,
            &[],
            self.ciphertext,
            &mut plaintext,
        )?;
        let mut message = waproto::codec::message_decode(&plaintext)?;
        if let Some(secret) = self
            .outer_secret
            .filter(|secret| secret.len() == MESSAGE_SECRET_SIZE)
            && crate::reporting_token::extract_message_secret(&message).is_none()
        {
            message
                .message_context_info
                .get_or_insert_default()
                .message_secret = Some(secret.to_vec());
        }
        Ok(message)
    }
}

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ScheduledCryptoError {
    #[error("scheduled message authentication failed")]
    Crypto(#[from] CryptoProviderError),
    #[error("invalid scheduled message protobuf")]
    Decode(#[from] waproto::protobuf::DecodeError),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_unpadded_protobuf_aes_gcm_vector() {
        let mut reveal = wa::message::ConditionalRevealMessage::default();
        reveal.conditional_reveal_message_type =
            Some(ConditionalRevealMessageType::SCHEDULED_MESSAGE);
        reveal.reveal_key_id = Some("vector-key".into());
        reveal.enc_iv = Some(vec![0x5a; IV_LEN]);
        reveal.enc_payload =
            Some(hex::decode("8d338c3bcb286b3e8ba2da1a3e1a8ea7f469996dd3").unwrap());
        let mut message = wa::Message::default();
        message.conditional_reveal_message = Some(reveal).into();

        let key = ScheduledRevealKey::from_bytes(std::array::from_fn(|i| i as u8));
        let envelope = ScheduledMessage::from_message(&message).unwrap();
        assert_eq!(
            envelope.open(&key).unwrap().conversation.as_deref(),
            Some("hey")
        );
        assert!(
            envelope
                .open(&ScheduledRevealKey::from_bytes([0; KEY_LEN]))
                .is_err()
        );
        message
            .conditional_reveal_message
            .get_or_insert_default()
            .enc_iv = Some(vec![0; 11]);
        assert!(ScheduledMessage::from_message(&message).is_none());
    }

    #[test]
    fn live_metadata_only_exposes_the_key_for_our_messages() {
        use wacore_binary::builder::NodeBuilder;
        let meta = NodeBuilder::new("meta")
            .attr("type", "scheduled_message")
            .attr("st", "1234")
            .children([NodeBuilder::new("key")
                .attr("rkid", "key-id")
                .bytes(vec![7; KEY_LEN])
                .build()])
            .build();
        let node = meta.as_node_ref();
        let incoming = ScheduledMessageMetadata::from_meta(&node, false).unwrap();
        assert_eq!(incoming.reveal_key_id, "key-id");
        assert!(incoming.reveal_key.is_none());
        let own = ScheduledMessageMetadata::from_meta(&node, true).unwrap();
        assert_eq!(own.reveal_key.unwrap().as_bytes(), &[7; KEY_LEN]);
    }

    #[test]
    fn history_sync_keeps_scheduled_metadata_and_created_stub() {
        let mut item = wa::WebMessageInfo::default();
        item.key.get_or_insert_default().from_me = Some(true);
        item.message_stub_type = Some(wa::web_message_info::StubType::SCHEDULED_MESSAGE_CREATED);
        let metadata = item.scheduled_message_metadata.get_or_insert_default();
        metadata.reveal_key_id = Some("history-key".into());
        metadata.reveal_key = Some(vec![9; KEY_LEN]);
        metadata.scheduled_time = Some(1234);

        let mut history = wa::HistorySync::default();
        let mut conversation = wa::Conversation::default();
        conversation.id = "12@s.whatsapp.net".into();
        let mut entry = wa::HistorySyncMsg::default();
        entry.message = Some(item).into();
        conversation.messages.push(entry);
        history.conversations.push(conversation);
        let raw = waproto::codec::history_sync_to_vec(&history);
        let decoded = waproto::codec::history_sync_decode(&raw).unwrap();
        let item = decoded.conversations[0].messages[0]
            .message
            .as_option()
            .unwrap();
        assert_eq!(
            item.message_stub_type,
            Some(wa::web_message_info::StubType::SCHEDULED_MESSAGE_CREATED)
        );
        let metadata = ScheduledMessageMetadata::from_history(item).unwrap();
        assert_eq!(metadata.scheduled_at, 1234);
        assert_eq!(metadata.reveal_key.unwrap().as_bytes(), &[9; KEY_LEN]);
    }
}
