//! Pinned and kept messages: what the store, the bridge and the UI exchange, and how
//! the protocol messages that change them are read.

use crate::backend::store::{ExtractedProtoAction, ProtoMessageMeta};
use crate::model::{ChatId, UiMessage};
use std::collections::HashSet;
use std::sync::Arc;
use wacore_binary::Jid;
use waproto::whatsapp as wa;
use whatsapp_rust::PinDuration;

/// WhatsApp Web reads the limit from the `pinned_messages_m2_pin_max` AB prop; three is
/// the limit WhatsApp documents for chats.
pub const MAX_PINS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PinLength {
    Day,
    #[default]
    Week,
    Month,
}

impl PinLength {
    pub const ALL: [Self; 3] = [Self::Day, Self::Week, Self::Month];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Day => "24 hours",
            Self::Week => "7 days",
            Self::Month => "30 days",
        }
    }

    pub const fn secs(self) -> i64 {
        match self {
            Self::Day => 86_400,
            Self::Week => 604_800,
            Self::Month => 2_592_000,
        }
    }

    pub const fn duration(self) -> PinDuration {
        match self {
            Self::Day => PinDuration::Hours24,
            Self::Week => PinDuration::Days7,
            Self::Month => PinDuration::Days30,
        }
    }
}

/// The message a pin or keep points at, as far as its key tells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinTarget {
    pub message_id: Arc<str>,
    pub sender_jid: Arc<str>,
    pub from_me: bool,
}

impl PinTarget {
    pub fn of(message: &UiMessage) -> Self {
        Self {
            message_id: Arc::clone(&message.id),
            sender_jid: Arc::clone(&message.sender_jid),
            from_me: message.from_me,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinChange {
    /// `replacing` is the pin WhatsApp Web unpins first when the chat is full.
    Pin {
        target: PinTarget,
        length: PinLength,
        replacing: Option<PinTarget>,
    },
    Unpin(PinTarget),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedMessage {
    pub target: PinTarget,
    pub pinned_at_ms: i64,
    /// Unix seconds; `None` never expires.
    pub expires_at: Option<i64>,
    /// The pinned message when it is in the local cache.
    pub message: Option<Box<UiMessage>>,
}

impl PinnedMessage {
    pub fn expired_at(&self, now_secs: i64) -> bool {
        self.expires_at.is_some_and(|at| at <= now_secs)
    }

    fn timeline_ts(&self) -> i64 {
        self.message
            .as_ref()
            .map_or(self.pinned_at_ms / 1000, |message| message.timestamp)
    }
}

/// A chat's live pins, oldest message first as WhatsApp Web orders the banner, and the
/// ids of its kept messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatPins {
    pub chat_id: ChatId,
    pub pins: Vec<PinnedMessage>,
    pub kept: HashSet<Arc<str>>,
}

impl ChatPins {
    pub fn empty(chat_id: ChatId) -> Self {
        Self {
            chat_id,
            pins: Vec::new(),
            kept: HashSet::new(),
        }
    }

    pub fn sorted(chat_id: ChatId, pins: Vec<PinnedMessage>, kept: HashSet<Arc<str>>) -> Self {
        let mut pins = pins;
        pins.sort_by_key(PinnedMessage::timeline_ts);
        Self {
            chat_id,
            pins,
            kept,
        }
    }

    pub fn is_pinned(&self, message_id: &str) -> bool {
        self.pins
            .iter()
            .any(|pin| &*pin.target.message_id == message_id)
    }

    pub fn is_kept(&self, message_id: &str) -> bool {
        self.kept.contains(message_id)
    }

    /// The pin a new one replaces when the chat is full: the one pinned longest ago.
    pub fn oldest_pin(&self) -> Option<&PinnedMessage> {
        self.pins.iter().min_by_key(|pin| pin.pinned_at_ms)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinState {
    Pinned { expires_at: Option<i64> },
    Unpinned,
}

/// A pin or unpin, from anyone; the one with the later sender timestamp wins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinUpdate {
    pub chat_id: ChatId,
    pub target: PinTarget,
    pub state: PinState,
    pub at_ms: i64,
}

impl PinUpdate {
    /// Someone else's group pin names my message by my phone number or my LID, while
    /// its key's `fromMe` only says the message was not theirs.
    pub fn claimed_by(self, own_jids: &[Jid]) -> Self {
        let mine = self.target.from_me
            || self.target.sender_jid.parse::<Jid>().is_ok_and(|sender| {
                own_jids
                    .iter()
                    .any(|own| own.user == sender.user && own.server == sender.server)
            });
        Self {
            target: PinTarget {
                from_me: mine,
                ..self.target
            },
            ..self
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeepUpdate {
    pub chat_id: ChatId,
    pub message_id: Arc<str>,
    pub kept: bool,
    pub at_ms: i64,
}

/// A live `pinInChatMessage` or `keepInChatMessage`, or `None` for anything else.
pub fn inbound_action(meta: &ProtoMessageMeta, base: &wa::Message) -> Option<ExtractedProtoAction> {
    if let Some(pin) = base.pin_in_chat_message.as_option() {
        let duration = base
            .message_context_info
            .as_option()
            .and_then(|info| info.message_add_on_duration_in_secs);
        return Some(
            pin_update(meta, pin, duration)
                .map_or(ExtractedProtoAction::Ignore, ExtractedProtoAction::Pin),
        );
    }
    let keep = base.keep_in_chat_message.as_option()?;
    Some(keep_update(meta, keep).map_or(ExtractedProtoAction::Ignore, ExtractedProtoAction::Keep))
}

fn pin_update(
    meta: &ProtoMessageMeta,
    pin: &wa::message::PinInChatMessage,
    duration_secs: Option<u32>,
) -> Option<PinUpdate> {
    let key = pin.key.as_option()?;
    let state = match pin.r#type? {
        wa::message::pin_in_chat_message::Type::PIN_FOR_ALL => PinState::Pinned {
            expires_at: expiry(meta.timestamp, duration_secs),
        },
        wa::message::pin_in_chat_message::Type::UNPIN_FOR_ALL => PinState::Unpinned,
        _ => return None,
    };
    Some(PinUpdate {
        chat_id: meta.chat_id.clone(),
        target: target_of(meta, key)?,
        state,
        at_ms: pin
            .sender_timestamp_ms
            .unwrap_or(meta.timestamp.saturating_mul(1000)),
    })
}

fn keep_update(
    meta: &ProtoMessageMeta,
    keep: &wa::message::KeepInChatMessage,
) -> Option<KeepUpdate> {
    let target = target_of(meta, keep.key.as_option()?)?;
    let kept = match keep.keep_type? {
        wa::KeepType::KEEP_FOR_ALL => true,
        wa::KeepType::UNDO_KEEP_FOR_ALL => false,
        _ => return None,
    };
    Some(KeepUpdate {
        chat_id: meta.chat_id.clone(),
        message_id: target.message_id,
        kept,
        at_ms: keep
            .timestamp_ms
            .unwrap_or(meta.timestamp.saturating_mul(1000)),
    })
}

/// WhatsApp Web expires a pin at its own time plus the add-on duration, and keeps it
/// forever when no duration came with it.
fn expiry(pinned_at_secs: i64, duration_secs: Option<u32>) -> Option<i64> {
    duration_secs
        .filter(|secs| *secs > 0)
        .map(|secs| pinned_at_secs.saturating_add(i64::from(secs)))
}

/// The key's `fromMe` is seen from whoever sent the pin, so it only means "mine" when
/// that was me. In a one-to-one chat someone else's "not mine" is mine; in a group the
/// participant names the sender, which [`PinUpdate::claimed_by`] checks against my JIDs.
fn target_of(meta: &ProtoMessageMeta, key: &wa::MessageKey) -> Option<PinTarget> {
    let message_id = key.id.as_deref().filter(|id| !id.is_empty())?;
    let key_from_me = key.from_me.unwrap_or(false);
    let from_me = match (meta.from_me, meta.chat_id.is_group()) {
        (true, _) => key_from_me,
        (false, false) => !key_from_me,
        (false, true) => false,
    };
    let participant = key.participant.as_deref().filter(|jid| !jid.is_empty());
    let sender_jid = match (participant, from_me) {
        (Some(jid), _) => jid,
        (None, false) => meta.chat_id.as_str(),
        (None, true) => "",
    };
    Some(PinTarget {
        message_id: Arc::from(message_id),
        sender_jid: Arc::from(sender_jid),
        from_me,
    })
}

/// Pins and keeps a history-synced message carries about itself.
pub fn history_updates(
    message: &UiMessage,
    web_msg: &wa::WebMessageInfo,
) -> (Vec<PinUpdate>, Option<KeepUpdate>) {
    let pinned_now = web_msg.pin_in_chat.as_option().and_then(|pin| {
        let state = match pin.r#type? {
            wa::pin_in_chat::Type::PIN_FOR_ALL => PinState::Pinned { expires_at: None },
            wa::pin_in_chat::Type::UNPIN_FOR_ALL => PinState::Unpinned,
            _ => return None,
        };
        let at_ms = pin.sender_timestamp_ms.or(pin.server_timestamp_ms)?;
        let pinned_at = pin.server_timestamp_ms.unwrap_or(at_ms) / 1000;
        let duration = pin
            .message_add_on_context_info
            .as_option()
            .and_then(|info| info.message_add_on_duration_in_secs);
        Some(history_pin(message, state, pinned_at, duration, at_ms))
    });
    let add_ons = web_msg.message_add_ons.iter().filter_map(|add_on| {
        let pin = add_on
            .message_add_on
            .as_option()?
            .pin_in_chat_message
            .as_option()?;
        let at_ms = add_on
            .sender_timestamp_ms
            .or(pin.sender_timestamp_ms)
            .or(add_on.server_timestamp_ms)?;
        let state = match pin.r#type? {
            wa::message::pin_in_chat_message::Type::PIN_FOR_ALL => {
                PinState::Pinned { expires_at: None }
            }
            wa::message::pin_in_chat_message::Type::UNPIN_FOR_ALL => PinState::Unpinned,
            _ => return None,
        };
        let pinned_at = add_on.server_timestamp_ms.unwrap_or(at_ms) / 1000;
        let duration = add_on
            .add_on_context_info
            .as_option()
            .and_then(|info| info.message_add_on_duration_in_secs);
        Some(history_pin(message, state, pinned_at, duration, at_ms))
    });
    let pins = match web_msg.pin_in_chat.as_option() {
        Some(_) => pinned_now.into_iter().collect(),
        None => add_ons.collect(),
    };

    let keep = web_msg.keep_in_chat.as_option().and_then(|keep| {
        let kept = match keep.keep_type? {
            wa::KeepType::KEEP_FOR_ALL => true,
            wa::KeepType::UNDO_KEEP_FOR_ALL => false,
            _ => return None,
        };
        Some(KeepUpdate {
            chat_id: message.chat_id.clone(),
            message_id: Arc::clone(&message.id),
            kept,
            at_ms: keep
                .client_timestamp_ms
                .or(keep.server_timestamp_ms)
                .unwrap_or(message.timestamp.saturating_mul(1000)),
        })
    });
    (pins, keep)
}

fn history_pin(
    message: &UiMessage,
    state: PinState,
    pinned_at_secs: i64,
    duration_secs: Option<u32>,
    at_ms: i64,
) -> PinUpdate {
    let state = match state {
        PinState::Pinned { .. } => PinState::Pinned {
            expires_at: expiry(pinned_at_secs, duration_secs),
        },
        PinState::Unpinned => PinState::Unpinned,
    };
    PinUpdate {
        chat_id: message.chat_id.clone(),
        target: PinTarget::of(message),
        state,
        at_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::store::extract_proto_message;
    use crate::model::{MessageContent, ReceiptStatus};

    const BOB: &str = "15550100002@s.whatsapp.net";
    const GROUP: &str = "120363000000000999@g.us";
    const MY_PN: &str = "15550100009@s.whatsapp.net";
    const MY_LID: &str = "100000000000009@lid";

    fn meta(chat: &str, from_me: bool) -> ProtoMessageMeta {
        ProtoMessageMeta {
            chat_id: ChatId::from(chat),
            message_id: Arc::from("PIN-STANZA"),
            sender_jid: Arc::from(BOB),
            sender_name: Arc::from("Bob"),
            from_me,
            timestamp: 1_700_000_000,
            receipt: ReceiptStatus::Delivered,
            is_starred: false,
        }
    }

    fn key(id: &str, from_me: bool, participant: Option<&str>) -> wa::MessageKey {
        let mut key = wa::MessageKey::default();
        key.id = Some(id.to_string());
        key.from_me = Some(from_me);
        key.participant = participant.map(str::to_string);
        key
    }

    fn pin_message(
        target: wa::MessageKey,
        kind: wa::message::pin_in_chat_message::Type,
        duration: Option<u32>,
    ) -> wa::Message {
        let mut message = wa::Message::default();
        message.pin_in_chat_message = waproto::protobuf::MessageField::some({
            let mut pin = wa::message::PinInChatMessage::default();
            pin.key = waproto::protobuf::MessageField::some(target);
            pin.r#type = Some(kind);
            pin.sender_timestamp_ms = Some(1_700_000_000_500);
            pin
        });
        message.message_context_info = waproto::protobuf::MessageField::some({
            let mut info = wa::MessageContextInfo::default();
            info.message_add_on_duration_in_secs = duration;
            info
        });
        message
    }

    #[test]
    fn someone_pinning_my_message_in_a_one_to_one_chat_pins_it_until_the_duration_ends() {
        let message = pin_message(
            key("MINE", false, None),
            wa::message::pin_in_chat_message::Type::PIN_FOR_ALL,
            Some(604_800),
        );
        let ExtractedProtoAction::Pin(update) = extract_proto_message(meta(BOB, false), &message)
        else {
            panic!("a pin is read as a pin");
        };
        assert_eq!(update.target.message_id.as_ref(), "MINE");
        assert!(update.target.from_me);
        assert_eq!(
            update.state,
            PinState::Pinned {
                expires_at: Some(1_700_000_000 + 604_800)
            }
        );
        assert_eq!(update.at_ms, 1_700_000_000_500);
    }

    #[test]
    fn an_unpin_from_my_other_device_unpins_the_group_message_it_names() {
        let message = pin_message(
            key("THEIRS", false, Some(BOB)),
            wa::message::pin_in_chat_message::Type::UNPIN_FOR_ALL,
            Some(0),
        );
        let Some(ExtractedProtoAction::Pin(update)) = inbound_action(&meta(GROUP, true), &message)
        else {
            panic!("an unpin is read as a pin change");
        };
        assert_eq!(update.state, PinState::Unpinned);
        assert!(!update.target.from_me);
        assert_eq!(update.target.sender_jid.as_ref(), BOB);
    }

    #[test]
    fn a_keep_names_the_message_it_keeps_and_an_undo_releases_it() {
        let mut message = wa::Message::default();
        message.keep_in_chat_message = waproto::protobuf::MessageField::some({
            let mut keep = wa::message::KeepInChatMessage::default();
            keep.key = waproto::protobuf::MessageField::some(key("KEPT", true, None));
            keep.keep_type = Some(wa::KeepType::KEEP_FOR_ALL);
            keep.timestamp_ms = Some(42);
            keep
        });
        let Some(ExtractedProtoAction::Keep(update)) = inbound_action(&meta(BOB, true), &message)
        else {
            panic!("a keep is read as a keep");
        };
        assert_eq!(update.message_id.as_ref(), "KEPT");
        assert!(update.kept);
        assert_eq!(update.at_ms, 42);

        if let Some(keep) = message.keep_in_chat_message.as_option_mut() {
            keep.keep_type = Some(wa::KeepType::UNDO_KEEP_FOR_ALL);
        }
        let Some(ExtractedProtoAction::Keep(undo)) = inbound_action(&meta(BOB, true), &message)
        else {
            panic!("an undo is read as a keep change");
        };
        assert!(!undo.kept);
    }

    #[test]
    fn a_group_pin_by_someone_else_naming_my_number_or_lid_targets_my_message() {
        let own: Vec<Jid> = [MY_PN, MY_LID]
            .iter()
            .map(|jid| jid.parse().expect("jid"))
            .collect();
        let pinned = |participant: &str| {
            let message = pin_message(
                key("TARGET", false, Some(participant)),
                wa::message::pin_in_chat_message::Type::PIN_FOR_ALL,
                None,
            );
            let Some(ExtractedProtoAction::Pin(update)) =
                inbound_action(&meta(GROUP, false), &message)
            else {
                panic!("a pin is read as a pin");
            };
            update.claimed_by(&own).target.from_me
        };
        assert!(pinned(MY_PN));
        assert!(pinned(MY_LID));
        assert!(!pinned(BOB));
    }

    #[test]
    fn a_history_message_with_its_own_pin_ignores_the_pin_add_ons() {
        let message = UiMessage {
            id: Arc::from("OLD"),
            chat_id: ChatId::from(BOB),
            sender_jid: Arc::from(BOB),
            sender_name: Arc::from("Bob"),
            sender_color_idx: 0,
            from_me: false,
            timestamp: 1_699_000_000,
            content: MessageContent::Text("hello".into()),
            receipt: ReceiptStatus::Delivered,
            is_edited: false,
            is_starred: false,
            is_forwarded: false,
            quoted: None,
            reactions: Vec::new(),
        };
        let unpin_add_on = {
            let mut add_on = wa::MessageAddOn::default();
            add_on.message_add_on = waproto::protobuf::MessageField::some({
                let mut inner = wa::Message::default();
                inner.pin_in_chat_message = waproto::protobuf::MessageField::some({
                    let mut pin = wa::message::PinInChatMessage::default();
                    pin.r#type = Some(wa::message::pin_in_chat_message::Type::UNPIN_FOR_ALL);
                    pin
                });
                inner
            });
            add_on.sender_timestamp_ms = Some(1_699_600_000_000);
            add_on
        };
        let mut web = wa::WebMessageInfo::default();
        web.message_add_ons = vec![unpin_add_on];
        let (pins, _) = history_updates(&message, &web);
        assert_eq!(
            pins.iter().map(|pin| pin.state).collect::<Vec<_>>(),
            [PinState::Unpinned],
            "without its own pin the message's add-ons are read"
        );

        web.pin_in_chat = waproto::protobuf::MessageField::some({
            let mut pin = wa::PinInChat::default();
            pin.r#type = Some(wa::pin_in_chat::Type::PIN_FOR_ALL);
            pin.sender_timestamp_ms = Some(1_699_500_000_000);
            pin
        });
        let (pins, _) = history_updates(&message, &web);
        assert_eq!(
            pins.iter().map(|pin| pin.state).collect::<Vec<_>>(),
            [PinState::Pinned { expires_at: None }]
        );
    }

    #[test]
    fn a_history_message_brings_its_pin_and_keep_along() {
        let message = UiMessage {
            id: Arc::from("OLD"),
            chat_id: ChatId::from(BOB),
            sender_jid: Arc::from(BOB),
            sender_name: Arc::from("Bob"),
            sender_color_idx: 0,
            from_me: false,
            timestamp: 1_699_000_000,
            content: MessageContent::Text("hello".into()),
            receipt: ReceiptStatus::Delivered,
            is_edited: false,
            is_starred: false,
            is_forwarded: false,
            quoted: None,
            reactions: Vec::new(),
        };
        let mut web = wa::WebMessageInfo::default();
        web.pin_in_chat = waproto::protobuf::MessageField::some({
            let mut pin = wa::PinInChat::default();
            pin.r#type = Some(wa::pin_in_chat::Type::PIN_FOR_ALL);
            pin.sender_timestamp_ms = Some(1_699_500_000_000);
            pin.server_timestamp_ms = Some(1_699_500_001_000);
            pin.message_add_on_context_info = waproto::protobuf::MessageField::some({
                let mut info = wa::MessageAddOnContextInfo::default();
                info.message_add_on_duration_in_secs = Some(86_400);
                info
            });
            pin
        });
        web.keep_in_chat = waproto::protobuf::MessageField::some({
            let mut keep = wa::KeepInChat::default();
            keep.keep_type = Some(wa::KeepType::KEEP_FOR_ALL);
            keep.client_timestamp_ms = Some(7);
            keep
        });

        let (pins, keep) = history_updates(&message, &web);
        assert_eq!(
            pins,
            vec![PinUpdate {
                chat_id: ChatId::from(BOB),
                target: PinTarget::of(&message),
                state: PinState::Pinned {
                    expires_at: Some(1_699_500_001 + 86_400)
                },
                at_ms: 1_699_500_000_000,
            }]
        );
        assert!(keep.is_some_and(|keep| keep.kept && keep.message_id.as_ref() == "OLD"));
    }
}
