use crate::backend::api::{FeatureCommand, FeatureEvent};
use crate::backend::calls::{CallCommand, CallEvent};
use crate::backend::inline_thumbnail::{InlineThumbnail, LinkThumbnail};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use thiserror::Error;

pub const ACTIVE_MESSAGE_WINDOW_LIMIT: usize = 120;
pub const CHAT_PAGE_SIZE: usize = 60;
pub const MEDIA_LRU_BUDGET_BYTES: usize = 8 * 1024 * 1024;
pub const QUICK_REACTIONS: [&str; 6] = ["👍", "❤️", "😂", "😮", "😢", "🙏"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DemoMode {
    #[default]
    Live,
    DemoChats,
    DemoPairing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AccountKind {
    #[default]
    Consumer,
    Business,
}

impl AccountKind {
    pub const fn from_is_business(is_business: bool) -> Self {
        if is_business {
            Self::Business
        } else {
            Self::Consumer
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

impl ThemeMode {
    pub const fn toggled(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub demo_mode: DemoMode,
    pub initial_theme: ThemeMode,
    pub phone_pair: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum NavTab {
    #[default]
    Chats,
    Calls,
    Status,
    Channels,
    Communities,
    Archived,
    Starred,
    Settings,
    NewChat,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Popup {
    #[default]
    None,
    ListMenu,
    ChatMenu,
    AttachMenu,
    EmojiPanel,
    CaptionEmoji,
    MessageMenu(Arc<str>),
    ReactionPicker(Arc<str>),
    Reactions(Arc<str>),
    ChatRowMenu(ChatId),
    ListFilter,
    ListChipMenu(Arc<str>),
    /// A group participant's menu in the info drawer, by participant address.
    ParticipantMenu(Arc<str>),
    /// The microphone and speaker menu of the call card.
    CallAudio,
    MediaHubSort,
    MediaHubItem(ChatId, Arc<str>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confirmation {
    ClearChat(ChatId),
    DeleteChat(ChatId),
    BlockChat(ChatId),
    LeaveGroup(ChatId),
    DeleteList(Arc<str>),
    Logout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachKind {
    Media,
    Document,
}

impl AttachKind {
    pub const fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Media => &["jpg", "jpeg", "png", "webp", "gif", "mp4", "webm"],
            Self::Document => &["*"],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendAs {
    Detect,
    Document,
}

/// Standard photos are scaled down before upload; HD keeps more pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MediaQuality {
    #[default]
    Standard,
    Hd,
}

impl From<AttachKind> for SendAs {
    fn from(kind: AttachKind) -> Self {
        match kind {
            AttachKind::Media => Self::Detect,
            AttachKind::Document => Self::Document,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsPage {
    #[default]
    Root,
    Profile,
    Developer,
    Account,
    Privacy,
    Blocked,
    Chats,
    Wallpaper,
    MediaUploadQuality,
    Notifications,
    Shortcuts,
    AudioDevices,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ChatFilter {
    #[default]
    All,
    Unread,
    Favorites,
    Groups,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PairingTab {
    #[default]
    QrCode,
    PhoneNumber,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RightDrawerMode {
    #[default]
    Closed,
    ChatInfo,
    SearchInChat,
    Media,
    Disappearing,
    Encryption,
    GroupInvite,
    GroupPermissions,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AuthState {
    #[default]
    Initializing,
    NeedsPairing {
        qr_code: Option<String>,
        qr_expires_in_secs: Option<u64>,
        qr_exhausted: bool,
        pairing_code: Option<String>,
        pairing_code_expires_in_secs: Option<u64>,
        phone_error: Option<String>,
        stay_logged_in: bool,
    },
    Connecting,
    Syncing {
        progress: u8,
        label: String,
    },
    Connected {
        self_jid: Arc<str>,
        self_name: String,
        self_about: String,
    },
    Disconnected {
        reason: String,
    },
    LoggedOut {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ChatId(pub Arc<str>);

impl ChatId {
    pub fn new(raw: impl Into<Arc<str>>) -> Self {
        Self(raw.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_group(&self) -> bool {
        self.0.ends_with("@g.us")
    }

    pub fn is_newsletter(&self) -> bool {
        self.0.ends_with("@newsletter")
    }

    pub fn avatar_color_index(&self) -> usize {
        avatar_color_index_for(&self.0)
    }
}

impl fmt::Display for ChatId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for ChatId {
    fn from(value: &str) -> Self {
        Self(Arc::from(value))
    }
}

impl From<String> for ChatId {
    fn from(value: String) -> Self {
        Self(Arc::from(value))
    }
}

const OPTIMISTIC_ID_PREFIX: &str = "local-tmp-";

pub fn optimistic_id(seq: u64) -> Arc<str> {
    Arc::from(format!("{OPTIMISTIC_ID_PREFIX}{seq}"))
}

pub fn is_optimistic_id(id: &str) -> bool {
    id.starts_with(OPTIMISTIC_ID_PREFIX)
}

pub fn avatar_color_index_for(key: &str) -> usize {
    let mut hash: u32 = 2_166_136_261;
    for byte in key.as_bytes() {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(16_777_619);
    }
    (hash as usize) % 11
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PresenceState {
    #[default]
    Unknown,
    Online,
    LastSeen(i64),
    Typing {
        sender: Option<Arc<str>>,
    },
    RecordingAudio {
        sender: Option<Arc<str>>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ReceiptStatus {
    #[default]
    Pending,
    Sent,
    Delivered,
    Read,
    Played,
    Failed,
}

mod wallpaper;
pub use wallpaper::{WallpaperPrefs, WallpaperPreset};

mod media_hub;
pub use media_hub::{
    HubCursor, HubFilter, HubItem, HubPage, HubQuery, HubSection, HubSort, HubTab, HubTicket,
    SentBy, message_links,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaKind {
    Image,
    Video,
    Audio,
    VoiceNote,
    Document,
    Sticker,
}

impl MediaKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Image => "Photo",
            Self::Video => "Video",
            Self::Audio => "Audio",
            Self::VoiceNote => "Voice message",
            Self::Document => "Document",
            Self::Sticker => "Sticker",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaBadge {
    Image,
    Video,
    Audio,
    VoiceNote,
    Document,
    Sticker,
    Poll,
    Location,
    Contact,
    Deleted,
    Passcode,
}

/// A message whose body this linked device cannot show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Withheld {
    OneTimePasscode,
    ViewOnce,
    PrimaryDeviceOnly,
    Waiting,
}

impl Withheld {
    pub const fn label(self) -> &'static str {
        match self {
            Self::OneTimePasscode => {
                "You received a one-time passcode. For added security, you can only see it on your primary phone."
            }
            Self::ViewOnce => "View once message. Open it on your phone.",
            Self::PrimaryDeviceOnly => "This message is only available on your phone.",
            Self::Waiting => "Waiting for this message. This may take a while.",
        }
    }

    pub const fn badge(self) -> Option<MediaBadge> {
        match self {
            Self::OneTimePasscode => Some(MediaBadge::Passcode),
            Self::ViewOnce | Self::PrimaryDeviceOnly | Self::Waiting => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MediaDownloadState {
    #[default]
    RemoteAvailable,
    Downloading,
    Ready,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaAttachment {
    pub kind: MediaKind,
    pub mime_type: String,
    pub file_name: Option<String>,
    pub file_size_bytes: Option<u64>,
    pub duration_secs: Option<u32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub waveform: Vec<u8>,
    pub local_path: Option<PathBuf>,
    pub thumb_path: Option<PathBuf>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::backend::inline_thumbnail::deserialize_lenient"
    )]
    pub thumbnail: Option<InlineThumbnail>,
    pub download_state: MediaDownloadState,
    pub direct_path: Option<String>,
    pub media_key: Option<Vec<u8>>,
    pub file_sha256: Option<Vec<u8>>,
    pub file_enc_sha256: Option<Vec<u8>>,
}

/// Who a one-to-one chat is with, as far as this device knows.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PeerIdentity {
    #[default]
    Unresolved,
    Saved,
    Business,
    Unsaved {
        push_name: Option<Arc<str>>,
    },
}

impl PeerIdentity {
    /// The profile name WhatsApp shows as `~Name` beside an unsaved number.
    pub fn tilde_name(&self) -> Option<&str> {
        match self {
            Self::Unsaved { push_name } => push_name.as_deref(),
            Self::Unresolved | Self::Saved | Self::Business => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatSummary {
    pub id: ChatId,
    pub title: Arc<str>,
    pub is_group: bool,
    pub is_archived: bool,
    pub is_pinned: bool,
    pub is_muted: bool,
    pub mute_until_ts: Option<i64>,
    pub is_favorite: bool,
    pub is_locked: bool,
    pub unread_count: u32,
    pub last_message_preview: String,
    pub last_message_ts: i64,
    pub last_message_from_me: bool,
    pub last_message_receipt: Option<ReceiptStatus>,
    pub last_message_media_tag: Option<MediaBadge>,
    pub presence: PresenceState,
    pub avatar_path: Option<PathBuf>,
    pub avatar_id: Option<String>,
    pub identity: PeerIdentity,
}

const FIRST_MILLISECOND_TIMESTAMP: i64 = 100_000_000_000;

pub(crate) const ACTIVE_CHAT_PIN_LIMIT: usize = 3;
pub(crate) const CHAT_PIN_LIMIT_NOTICE: &str =
    "You can pin up to three chats. Unpin a chat to pin another.";
pub(crate) const CHAT_PIN_SYNC_NOTICE: &str = "Chat pins are still syncing. Try again in a moment.";

/// Local UI/actor correlation only; never sent to WhatsApp.
#[derive(Debug, Clone)]
pub struct ChatPinTicket {
    account: Arc<()>,
    request: Arc<()>,
}

impl ChatPinTicket {
    pub(crate) fn new(account: &Arc<()>) -> Self {
        Self {
            account: Arc::clone(account),
            request: Arc::new(()),
        }
    }

    pub(crate) fn in_account(&self, account: &Arc<()>) -> bool {
        Arc::ptr_eq(&self.account, account)
    }

    pub(crate) fn same_request(&self, other: &Self) -> bool {
        self.in_account(&other.account) && Arc::ptr_eq(&self.request, &other.request)
    }
}

/// Actor order for pin facts only. Ordinary page content is not gated by revision.
#[derive(Debug, Clone)]
pub struct ChatPinStamp {
    pub(crate) scope: Arc<()>,
    pub(crate) revision: u64,
}

#[derive(Debug, Clone)]
pub struct ChatPinReply {
    pub stamp: Option<ChatPinStamp>,
    pub active_pinned_chat_ids: Option<Vec<ChatId>>,
    pub target_pinned: Option<bool>,
    pub error: Option<AppError>,
}

impl ChatSummary {
    pub(crate) fn in_active_chat_pin_scope(&self) -> bool {
        !self.is_archived && !self.id.is_newsletter()
    }

    /// Mute end times arrive in seconds from history sync and in milliseconds from app-state
    /// sync. A negative value means the chat is muted with no end.
    pub fn is_muted_at(&self, now_secs: i64) -> bool {
        self.is_muted
            && self.mute_until_ts.is_none_or(|until| {
                let until_secs = if until >= FIRST_MILLISECOND_TIMESTAMP {
                    until / 1000
                } else {
                    until
                };
                until < 0 || until_secs > now_secs
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatMute {
    Off,
    Always,
    Until { epoch_ms: i64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotedMessage {
    pub message_id: Arc<str>,
    pub sender_name: Arc<str>,
    pub sender_color_idx: usize,
    pub preview: String,
    pub media_badge: Option<MediaBadge>,
    /// Author of the quoted message, which the recipient needs to attribute the quote.
    #[serde(default)]
    pub sender_jid: Option<Arc<str>>,
    /// Set when the quote comes from another chat, as with a private reply to a group message.
    #[serde(default)]
    pub origin_chat: Option<ChatId>,
}

/// Someone else reacted live to a stored message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReactionAlert {
    pub target: Box<UiMessage>,
    pub reactor: Arc<str>,
    pub emoji: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactionSummary {
    pub emoji: String,
    pub count: u32,
    pub from_me: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollOptionView {
    pub name: String,
    pub votes: u32,
    pub selected_by_me: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkPreview {
    pub url: String,
    pub title: Option<String>,
    pub description: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::backend::inline_thumbnail::deserialize_link_thumbnail"
    )]
    pub thumbnail: Option<LinkThumbnail>,
}

impl LinkPreview {
    /// Only web links open from a card: the sender chooses the URL.
    fn web_url(&self) -> Option<url::Url> {
        let raw = self.url.trim();
        let parsed = if raw.starts_with("www.") {
            url::Url::parse(&format!("https://{raw}"))
        } else {
            url::Url::parse(raw)
        }
        .ok()?;
        matches!(parsed.scheme(), "http" | "https").then_some(parsed)
    }

    pub fn open_url(&self) -> Option<String> {
        self.web_url().map(String::from)
    }

    pub fn site(&self) -> Option<String> {
        self.web_url()?.host_str().map(ToOwned::to_owned)
    }
}

/// Validated scheduling fields for a received, read-only event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceivedEventSchedule {
    pub name: String,
    pub start_ts: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_ts: Option<i64>,
}

/// A received event remains non-forwardable even if its cache metadata is invalid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceivedEventCard {
    pub label: String,
    pub schedule: Option<ReceivedEventSchedule>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MessageContent {
    Text(String),
    Link {
        text: String,
        preview: Box<LinkPreview>,
    },
    Media {
        attachment: Box<MediaAttachment>,
        caption: Option<String>,
    },
    Poll {
        question: String,
        options: Vec<PollOptionView>,
        total_votes: u32,
    },
    System(String),
    Revoked,
    Unsupported(String),
    ReceivedEvent(Box<ReceivedEventCard>),
    Withheld(Withheld),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiMessage {
    pub id: Arc<str>,
    pub chat_id: ChatId,
    pub sender_jid: Arc<str>,
    pub sender_name: Arc<str>,
    pub sender_color_idx: usize,
    pub from_me: bool,
    pub timestamp: i64,
    pub content: MessageContent,
    pub receipt: ReceiptStatus,
    pub is_edited: bool,
    pub is_starred: bool,
    pub is_forwarded: bool,
    pub quoted: Option<QuotedMessage>,
    pub reactions: Vec<ReactionSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ComposerMode {
    #[default]
    Normal,
    ReplyingTo(QuotedMessage),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupParticipantInfo {
    pub jid: Arc<str>,
    pub display_name: Arc<str>,
    pub phone_display: Option<String>,
    pub is_admin: bool,
    pub is_super_admin: bool,
    pub avatar_color_idx: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaThumbItem {
    pub message_id: Arc<str>,
    pub thumb_path: Option<PathBuf>,
    pub kind: MediaKind,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatDetails {
    pub chat_id: ChatId,
    pub title: Arc<str>,
    pub subtitle: String,
    pub about_or_description: Option<String>,
    pub is_group: bool,
    pub is_blocked: bool,
    pub is_muted: bool,
    pub is_archived: bool,
    pub is_pinned: bool,
    pub ephemeral_secs: Option<u32>,
    pub starred_count: u32,
    pub participants: Vec<GroupParticipantInfo>,
    pub shared_media_thumbs: Vec<MediaThumbItem>,
    pub shared_media_count: u32,
    /// False in a group whose settings only admins may change when the user is not one.
    pub can_change_settings: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StarredMessageItem {
    pub chat_id: ChatId,
    pub chat_title: Arc<str>,
    pub message: UiMessage,
}

pub(crate) const STATUS_LIFETIME_SECS: i64 = 24 * 60 * 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusItem {
    pub id: Arc<str>,
    pub author_jid: Arc<str>,
    pub author_name: Arc<str>,
    pub timestamp: i64,
    pub text_preview: String,
    pub bg_color_hex: u32,
    pub seen: bool,
    pub avatar_color_idx: usize,
    pub has_media: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelSummary {
    pub id: ChatId,
    pub name: Arc<str>,
    pub description: String,
    pub subscribers: u64,
    pub verified: bool,
    pub unread_count: u32,
    pub last_post_preview: String,
    pub last_post_ts: i64,
    pub avatar_color_idx: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommunitySummary {
    pub id: ChatId,
    pub name: Arc<str>,
    pub description: String,
    pub subgroup_count: u32,
    pub subgroups: Vec<ChatSummary>,
    pub avatar_color_idx: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MemoryStats {
    pub vm_rss_kib: u64,
    pub rss_anon_kib: u64,
    pub rss_file_kib: u64,
    pub sdk_estimated_bytes: u64,
    pub ui_cached_messages: usize,
    pub ui_cached_chats: usize,
    pub media_lru_bytes: usize,
    pub media_lru_budget_bytes: usize,
    pub media_lru_entries: usize,
    pub db_size_bytes: u64,
}

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum AppError {
    #[error("backend error: {0}")]
    Backend(String),
    #[error("database error: {0}")]
    Database(String),
    #[error("media error: {0}")]
    Media(String),
    #[error("send failed: {0}")]
    Send(String),
    #[error("pairing failed: {0}")]
    Pairing(String),
    #[error("io error: {0}")]
    Io(String),
    #[error("protocol error: {0}")]
    Protocol(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatSearchKey {
    pub chat_id: ChatId,
    pub query: Arc<str>,
    pub generation: u64,
}

/// Exclusive page anchor in the same order as the local transcript index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessagePageCursor {
    pub timestamp: i64,
    pub message_id: Arc<str>,
}

impl From<&UiMessage> for MessagePageCursor {
    fn from(message: &UiMessage) -> Self {
        Self {
            timestamp: message.timestamp,
            message_id: Arc::clone(&message.id),
        }
    }
}

#[derive(Debug, Clone)]
pub enum BackendCommand {
    StartSession,
    Reconnect,
    RequestPairCode {
        phone_number: String,
    },
    CancelPairCode,
    LoadAvatars {
        people: Vec<ChatId>,
    },
    LoadChats {
        filter: ChatFilter,
        search: String,
        include_archived: bool,
        limit: usize,
        offset: usize,
    },
    LoadMessages {
        chat_id: ChatId,
        before: Option<MessagePageCursor>,
        limit: usize,
    },
    PreloadMessages {
        chat_ids: Vec<ChatId>,
    },
    FetchOlderHistory {
        chat_id: ChatId,
        oldest_msg_id: Arc<str>,
        oldest_ts: i64,
        count: u32,
    },
    SearchMessagesInChat {
        key: ChatSearchKey,
        limit: usize,
    },
    LoadChatDetails {
        chat_id: ChatId,
    },
    LoadStarredMessages,
    LoadChannels,
    LoadCommunities,
    SendText {
        chat_id: ChatId,
        text: String,
        reply_to: Option<QuotedMessage>,
        temp_id: Arc<str>,
    },
    EditMessage {
        chat_id: ChatId,
        message_id: Arc<str>,
        new_text: String,
    },
    RevokeMessage {
        chat_id: ChatId,
        message_id: Arc<str>,
        sender_jid: Arc<str>,
        from_me: bool,
    },
    DeleteMessageForMe {
        chat_id: ChatId,
        message_id: Arc<str>,
        sender_jid: Arc<str>,
        from_me: bool,
    },
    SendReaction {
        chat_id: ChatId,
        message_id: Arc<str>,
        sender_jid: Arc<str>,
        from_me: bool,
        emoji: String,
    },
    SendMediaFile {
        chat_id: ChatId,
        path: PathBuf,
        caption: Option<String>,
        send_as: SendAs,
        quality: MediaQuality,
        temp_id: Arc<str>,
    },
    DownloadMedia {
        chat_id: ChatId,
        message_id: Arc<str>,
    },
    MarkChatRead {
        chat_id: ChatId,
        message_ids: Vec<Arc<str>>,
    },
    MarkStatusSeen {
        status_id: Arc<str>,
        author_jid: Arc<str>,
    },
    SendChatState {
        chat_id: ChatId,
        composing: bool,
    },
    SubscribePresence {
        chat_id: ChatId,
    },
    TogglePin {
        chat_id: ChatId,
        pinned: bool,
        ticket: ChatPinTicket,
        reply: async_channel::Sender<ChatPinReply>,
    },
    SetMute {
        chat_id: ChatId,
        mute: ChatMute,
    },
    ToggleArchive {
        chat_id: ChatId,
        archived: bool,
    },
    ToggleStar {
        chat_id: ChatId,
        message_id: Arc<str>,
        sender_jid: Arc<str>,
        from_me: bool,
        starred: bool,
    },
    ToggleBlock {
        epoch: u64,
        session: crate::backend::account_session::AccountSession,
        chat_id: ChatId,
        blocked: bool,
    },
    ClearChat {
        chat_id: ChatId,
    },
    DeleteChat {
        chat_id: ChatId,
    },
    LeaveGroup {
        chat_id: ChatId,
    },
    UpdatePushName {
        name: String,
    },
    UpdateAboutText {
        text: String,
    },
    RequestMemoryStats,
    Logout,
    Shutdown,
    Feature(Box<FeatureCommand>),
    Call(Box<CallCommand>),
}

#[derive(Debug, Clone)]
pub struct MessagePage {
    pub chat_id: ChatId,
    pub messages: Vec<UiMessage>,
    pub has_more_local: bool,
}

#[derive(Debug, Clone)]
pub enum BackendEvent {
    AuthChanged(AuthState),
    ChatsLoaded {
        chats: Vec<ChatSummary>,
        archived_count: u32,
        total_unread: u32,
        /// All active chat pins in the local cache, independent of this page.
        active_pinned_chat_ids: Option<Vec<ChatId>>,
        pin_stamp: Option<ChatPinStamp>,
    },
    /// Actor-observed pin fact; None means the chat was removed.
    ChatPinFacts {
        active_pinned_chat_ids: Vec<ChatId>,
        removed_chat: Option<ChatId>,
        stamp: ChatPinStamp,
    },
    ChatPinSettled {
        chat_id: ChatId,
        pinned: bool,
        ticket: ChatPinTicket,
        reply: ChatPinReply,
    },
    ChatUpserted(Box<ChatSummary>),
    ChatRemoved(ChatId),
    MessagesLoaded {
        chat_id: ChatId,
        messages: Vec<UiMessage>,
        has_more_local: bool,
        prepend: bool,
    },
    MessagesPreloaded(Vec<MessagePage>),
    MessageUpserted(Box<UiMessage>),
    LiveMessageReceived {
        message: Box<UiMessage>,
        mentions_me: bool,
    },
    LiveReactionReceived(ReactionAlert),
    /// A local send succeeded. Never emitted by replay, optimistic rows or receipts.
    OutgoingMessageSent {
        owner: Arc<str>,
    },
    StatusRemoved(Arc<str>),
    AccountKindLoaded(AccountKind),
    AccountRemoved,
    MessageSentConfirmed {
        chat_id: ChatId,
        temp_id: Arc<str>,
        server_id: Arc<str>,
        receipt: ReceiptStatus,
    },
    MessageSendFailed {
        chat_id: ChatId,
        temp_id: Arc<str>,
        error: String,
    },
    MessageReceiptUpdated {
        chat_id: ChatId,
        message_id: Arc<str>,
        receipt: ReceiptStatus,
    },
    MessageReactionUpdated {
        chat_id: ChatId,
        message_id: Arc<str>,
        reactions: Vec<ReactionSummary>,
    },
    MessageEdited {
        chat_id: ChatId,
        message_id: Arc<str>,
        new_text: String,
    },
    MessageRevoked {
        chat_id: ChatId,
        message_id: Arc<str>,
    },
    MessageStarred {
        chat_id: ChatId,
        message_id: Arc<str>,
        starred: bool,
    },
    SearchResults {
        key: ChatSearchKey,
        outcome: Result<Vec<UiMessage>, AppError>,
    },
    ChatDetailsLoaded(Box<ChatDetails>),
    StarredMessagesLoaded(Vec<StarredMessageItem>),
    StatusesLoaded(Vec<StatusItem>),
    StatusUpserted(Box<StatusItem>),
    ChannelsLoaded(Vec<ChannelSummary>),
    CommunitiesLoaded(Vec<CommunitySummary>),
    PresenceUpdated {
        chat_id: ChatId,
        presence: PresenceState,
    },
    MediaReady {
        chat_id: ChatId,
        message_id: Arc<str>,
        local_path: PathBuf,
        thumb_path: Option<PathBuf>,
    },
    MediaFailed {
        chat_id: ChatId,
        message_id: Arc<str>,
        error: String,
    },
    AvatarReady {
        chat_id: ChatId,
        path: PathBuf,
    },
    MemoryStatsUpdated(MemoryStats),
    ToastError(AppError),
    Feature(Box<FeatureEvent>),
    Call(Box<CallEvent>),
}
