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
    Group(GroupCommand),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupCommand {
    Create {
        subject: String,
        members: Vec<ChatId>,
    },
    AddMembers {
        chat_id: ChatId,
        members: Vec<ChatId>,
    },
    ChangeMember {
        chat_id: ChatId,
        member: ChatId,
        change: MemberChange,
    },
    SetSubject {
        chat_id: ChatId,
        subject: String,
    },
    /// `None` deletes the description.
    SetDescription {
        chat_id: ChatId,
        description: Option<String>,
    },
    InviteLink {
        chat_id: ChatId,
        reset: bool,
    },
    SetSetting {
        chat_id: ChatId,
        setting: GroupSetting,
        on: bool,
    },
    /// `None` removes the icon.
    SetIcon {
        chat_id: ChatId,
        path: Option<PathBuf>,
    },
    /// This account's member tag. An empty one removes it.
    SetMemberLabel {
        chat_id: ChatId,
        member: ChatId,
        label: String,
    },
    LoadJoinRequests {
        chat_id: ChatId,
    },
    AnswerJoinRequest {
        chat_id: ChatId,
        member: ChatId,
        approve: bool,
    },
}

/// Member tags of a group, each by participant address.
pub type ParticipantLabels = Vec<(Arc<str>, Arc<str>)>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinRequest {
    pub member: ChatId,
    /// The saved or business name, else the number.
    pub name: Arc<str>,
    pub push_name: Option<Arc<str>>,
    pub requested_at: Option<i64>,
}

/// Why a join request was not answered, with the server's code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinRequestError {
    /// The request was accepted by the server and refused for this person.
    Person(u16),
    /// The whole request was refused for the group.
    Group(u16),
    Unknown,
}

pub const MEMBER_LABEL_MAX_CHARS: usize = 30;

/// Someone else's tag as it may be drawn, or `None` when nothing visible is left. The
/// direction marks, zero-width characters and separators go, which WhatsApp Web refuses
/// and which can panic the text shaper.
pub fn visible_member_label(label: &str) -> Option<String> {
    let kept: String = label
        .chars()
        .filter(|c| {
            !matches!(
                c,
                '\u{061c}'
                    | '\u{200b}'..='\u{200f}'
                    | '\u{2028}'..='\u{202e}'
                    | '\u{2060}'..='\u{206f}'
                    | '\u{feff}'
            )
        })
        .collect();
    let kept = kept.trim();
    (!kept.is_empty()).then(|| kept.to_string())
}

/// The start of `text` that fits a member tag, counting UTF-16 units as the rule does.
pub fn capped_member_label(text: &str) -> String {
    text.chars()
        .scan(0, |units, c| {
            *units += c.len_utf16();
            (*units <= MEMBER_LABEL_MAX_CHARS).then_some(c)
        })
        .collect()
}

/// Characters WhatsApp Web refuses in a member tag.
pub fn has_unsupported_label_char(label: &str) -> bool {
    label
        .chars()
        .any(|c| c.is_control() || "·@#$%/~\\^`".contains(c))
}

/// WhatsApp Web's rule for a member tag that is not empty, counting UTF-16 units as it does.
pub fn is_valid_member_label(label: &str) -> bool {
    !label.trim().is_empty()
        && (2..=MEMBER_LABEL_MAX_CHARS).contains(&label.encode_utf16().count())
        && !has_unsupported_label_char(label)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconError {
    TooSmall,
    Failed,
}

/// The switches of WhatsApp Web's Group permissions drawer. The first three grant members a
/// right, so on means members may; Approve new members on means admins must approve joiners.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GroupSetting {
    EditInfo,
    SendMessages,
    AddMembers,
    ApproveMembers,
}

impl GroupSetting {
    pub const fn is_on(self, controls: &GroupControls) -> bool {
        match self {
            Self::EditInfo => !controls.locked,
            Self::SendMessages => !controls.announce,
            Self::AddMembers => controls.members_can_add,
            Self::ApproveMembers => controls.approval,
        }
    }

    pub fn applied(self, controls: GroupControls, on: bool) -> GroupControls {
        match self {
            Self::EditInfo => GroupControls {
                locked: !on,
                ..controls
            },
            Self::SendMessages => GroupControls {
                announce: !on,
                ..controls
            },
            Self::AddMembers => GroupControls {
                members_can_add: on,
                ..controls
            },
            Self::ApproveMembers => GroupControls {
                approval: on,
                ..controls
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberChange {
    Promote,
    Demote,
    Remove,
}

/// What this account may do in a group, from its latest metadata.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GroupControls {
    pub i_am_admin: bool,
    /// This account's entry in the participant list.
    pub me: Option<Arc<str>>,
    pub locked: bool,
    pub announce: bool,
    pub approval: bool,
    pub members_can_add: bool,
    /// A community's announcement group, whose icon is the community's.
    pub community_announcements: bool,
}

impl GroupControls {
    pub(crate) const fn reviews_joiners(&self) -> bool {
        self.i_am_admin && self.approval
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupEvent {
    Created {
        chat_id: ChatId,
        subject: Arc<str>,
    },
    CreateFailed(String),
    Controls {
        chat_id: ChatId,
        controls: GroupControls,
    },
    IconAnswered {
        chat_id: ChatId,
        removed: bool,
        result: Result<(), IconError>,
    },
    MemberLabels {
        chat_id: ChatId,
        labels: ParticipantLabels,
    },
    MemberLabelAnswered {
        deleted: bool,
        applied: bool,
    },
    JoinRequestsLoaded {
        chat_id: ChatId,
        requests: Result<Vec<JoinRequest>, String>,
    },
    JoinRequestAnswered {
        chat_id: ChatId,
        member: ChatId,
        approve: bool,
        result: Result<(), JoinRequestError>,
    },
    InviteLink {
        chat_id: ChatId,
        link: Arc<str>,
        reset: bool,
    },
    /// The server's answer to turning `setting` to `on`, sent whether or not it reached the server and
    /// before the refresh, whose `Controls` then wins.
    SettingAnswered {
        chat_id: ChatId,
        setting: GroupSetting,
        on: bool,
        applied: bool,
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
    /// The synced `setting_unarchiveChats`; `None` until the phone sends it.
    ArchiveSettingLoaded {
        unarchive_chats: Option<bool>,
    },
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
    Group(GroupEvent),
}
