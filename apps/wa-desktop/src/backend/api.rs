use crate::model::{
    ChannelSummary, ChatId, HubPage, HubQuery, HubTicket, MediaAttachment, MessageContent,
    StatusItem, UiMessage,
};
use std::path::PathBuf;
use std::sync::Arc;
pub use whatsapp_rust::privacy_settings::{PrivacyCategory, PrivacyValue};

pub const MAX_FORWARD_TARGETS: usize = 5;
pub const EDIT_WINDOW_SECS: i64 = 15 * 60;
pub const MAX_POLL_OPTIONS: usize = 12;
pub const CHANNEL_PAGE_SIZE: u32 = 30;

/// How the timeline arrives at a message it was asked to open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrival {
    /// Slide to it, then flash it.
    Slide,
    /// Land on it at once, then flash it.
    Highlight,
    /// Land on it and nothing else.
    Quiet,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryAnchor {
    Message(Arc<str>),
    /// The first message at or after this instant, else the last one before it.
    Since(i64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryRequest {
    Earliest,
    Around {
        ticket: u64,
        chat_id: ChatId,
        anchor: HistoryAnchor,
        arrival: Arrival,
    },
}

/// A stretch of a chat holding `target`, which may end before the newest message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryPage {
    pub target: Arc<str>,
    pub messages: Vec<UiMessage>,
    pub has_older: bool,
    pub has_newer: bool,
}

#[derive(Debug, Clone)]
pub enum HistoryReply {
    Earliest(Option<i64>),
    Around {
        ticket: u64,
        chat_id: ChatId,
        anchor: HistoryAnchor,
        arrival: Arrival,
        page: Option<HistoryPage>,
    },
    Failed {
        ticket: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactEntry {
    pub jid: ChatId,
    pub name: Arc<str>,
    pub phone: String,
    pub is_saved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactCard {
    pub name: String,
    pub phone: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollRequest {
    pub question: String,
    pub options: Vec<String>,
    pub allow_multiple: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRequest {
    pub name: String,
    pub description: Option<String>,
    pub location: Option<String>,
    pub start_ts: i64,
    pub end_ts: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceClip {
    pub path: PathBuf,
    pub duration_secs: u32,
    pub waveform: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StickerItem {
    pub id: Arc<str>,
    pub attachment: MediaAttachment,
    pub is_animated: bool,
    pub is_favorite: bool,
    pub last_used_ts: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatList {
    pub id: Arc<str>,
    pub name: String,
    pub color: Option<i32>,
    pub chats: Vec<ChatId>,
}

/// One person's reaction to a message, as listed when the reaction pill is opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reactor {
    pub sender_jid: Arc<str>,
    pub name: String,
    pub emoji: String,
    pub from_me: bool,
    pub timestamp: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusDraft {
    Text {
        text: String,
        background_argb: u32,
    },
    Image {
        path: PathBuf,
        caption: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelPreview {
    pub summary: ChannelSummary,
    pub is_followed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelPage {
    pub channel_id: ChatId,
    pub messages: Vec<UiMessage>,
    pub next_before: Option<u64>,
    pub is_older: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkItem {
    pub message_id: Arc<str>,
    pub sender_name: Arc<str>,
    pub url: String,
    pub text: String,
    pub timestamp: i64,
}

/// Newest first in every bucket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMediaIndex {
    pub chat_id: ChatId,
    pub media: Vec<UiMessage>,
    pub docs: Vec<UiMessage>,
    pub links: Vec<LinkItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockedContact {
    pub jid: ChatId,
    pub name: Arc<str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum DisappearingTimer {
    #[default]
    Off,
    Day,
    Week,
    NinetyDays,
}

impl DisappearingTimer {
    pub const ALL: [Self; 4] = [Self::Off, Self::Day, Self::Week, Self::NinetyDays];

    pub const fn secs(self) -> u32 {
        match self {
            Self::Off => 0,
            Self::Day => 86_400,
            Self::Week => 604_800,
            Self::NinetyDays => 7_776_000,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Day => "24 hours",
            Self::Week => "7 days",
            Self::NinetyDays => "90 days",
        }
    }
}

pub const fn privacy_options(category: &PrivacyCategory) -> &'static [PrivacyValue] {
    match category {
        PrivacyCategory::Last | PrivacyCategory::Profile | PrivacyCategory::Status => &[
            PrivacyValue::All,
            PrivacyValue::Contacts,
            PrivacyValue::None,
        ],
        PrivacyCategory::GroupAdd => &[PrivacyValue::All, PrivacyValue::Contacts],
        PrivacyCategory::ReadReceipts => &[PrivacyValue::All, PrivacyValue::None],
        PrivacyCategory::Online => &[PrivacyValue::All, PrivacyValue::MatchLastSeen],
        _ => &[],
    }
}

#[derive(Debug, Clone)]
pub enum FeatureCommand {
    Forward {
        sources: Vec<UiMessage>,
        targets: Vec<ChatId>,
    },
    SendContacts {
        chat_id: ChatId,
        contacts: Vec<ContactCard>,
    },
    SendPoll {
        chat_id: ChatId,
        poll: PollRequest,
    },
    VotePoll {
        chat_id: ChatId,
        message_id: Arc<str>,
        option_index: usize,
    },
    SendEvent {
        chat_id: ChatId,
        event: EventRequest,
    },
    SendVoiceNote {
        chat_id: ChatId,
        clip: VoiceClip,
    },
    SetRecording {
        chat_id: ChatId,
        recording: bool,
    },
    SendStickerFile {
        chat_id: ChatId,
        path: PathBuf,
    },
    SendSticker {
        chat_id: ChatId,
        sticker: Box<StickerItem>,
    },
    LoadStickers,
    MarkUnread {
        chat_id: ChatId,
    },
    LoadContacts,
    SaveContact {
        jid: ChatId,
        first_name: String,
        full_name: String,
        sync_to_phone: bool,
    },
    RemoveContact {
        jid: ChatId,
    },
    LookUpNumber {
        digits: String,
    },
    LoadLists,
    CreateList {
        name: String,
    },
    RenameList {
        list_id: Arc<str>,
        name: String,
    },
    DeleteList {
        list_id: Arc<str>,
    },
    SetListMembership {
        list_id: Arc<str>,
        chat_id: ChatId,
        member: bool,
    },
    LoadChatsById {
        chat_ids: Vec<ChatId>,
    },
    LoadReactors {
        chat_id: ChatId,
        message_id: Arc<str>,
    },
    SetFavorite {
        chat_id: ChatId,
        favorite: bool,
    },
    PostStatus(StatusDraft),
    PreviewChannel {
        invite_code: String,
    },
    FollowChannel {
        channel_id: ChatId,
    },
    UnfollowChannel {
        channel_id: ChatId,
    },
    LoadChannelMessages {
        channel_id: ChatId,
        before: Option<u64>,
    },
    LoadMediaIndex {
        chat_id: ChatId,
    },
    LoadMediaHub {
        ticket: HubTicket,
        query: HubQuery,
    },
    LoadPrivacy,
    SetPrivacy {
        category: PrivacyCategory,
        value: PrivacyValue,
    },
    LoadBlocked,
    SetDefaultTimer(DisappearingTimer),
    SetChatTimer {
        chat_id: ChatId,
        timer: DisappearingTimer,
    },
    LoadSecurityCode {
        chat_id: ChatId,
    },
    SetProfilePhoto {
        path: PathBuf,
    },
}

/// Which of WhatsApp's two security code conventions a code follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeSet {
    /// Built from phone numbers.
    Older,
    /// Built from hidden ids.
    Newer,
}

#[derive(Debug, Clone)]
pub enum FeatureEvent {
    MessageContentChanged {
        chat_id: ChatId,
        message_id: Arc<str>,
        content: MessageContent,
    },
    StickersLoaded(Vec<StickerItem>),
    ContactsLoaded(Vec<ContactEntry>),
    /// Each person's other address paired with the one-to-one chat they already have.
    PersonChatsLoaded(Vec<(Arc<str>, ChatId)>),
    NumberLookedUp {
        digits: String,
        chat_id: Result<Option<ChatId>, String>,
    },
    ListsLoaded(Vec<ChatList>),
    StatusPosted(StatusItem),
    ChannelPreviewed(ChannelPreview),
    ChannelFollowChanged {
        channel_id: ChatId,
        followed: bool,
    },
    ChannelPageLoaded(ChannelPage),
    MediaIndexLoaded(ChatMediaIndex),
    MediaHubLoaded {
        ticket: HubTicket,
        page: Result<HubPage, String>,
    },
    ReactorsLoaded {
        chat_id: ChatId,
        message_id: Arc<str>,
        reactors: Vec<Reactor>,
    },
    PrivacyLoaded(Vec<(PrivacyCategory, PrivacyValue)>),
    BlockedLoaded(Vec<BlockedContact>),
    DefaultTimerChanged(DisappearingTimer),
    ChatTimerChanged {
        chat_id: ChatId,
        timer: DisappearingTimer,
    },
    ChatTimerFailed {
        chat_id: ChatId,
    },
    SecurityCodeLoaded {
        chat_id: ChatId,
        /// The codes WhatsApp Web would offer, the one it shows first leading.
        codes: Result<Vec<(CodeSet, Arc<str>)>, String>,
    },
    ProfilePhotoChanged(Option<PathBuf>),
}
