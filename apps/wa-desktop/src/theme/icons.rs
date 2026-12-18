use iced::widget::svg::{self, Handle, Svg};
use iced::{Color, ContentFit, Length};
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum Icon {
    WhatsAppLogo = 0,
    Chats,
    Status,
    Channels,
    Communities,
    Archived,
    Starred,
    Settings,
    Sun,
    Moon,
    Search,
    Plus,
    MoreVert,
    Pin,
    Mute,
    Volume,
    CheckSingle,
    CheckDouble,
    Clock,
    Lock,
    Attach,
    Emoji,
    Send,
    Mic,
    Close,
    Back,
    Info,
    Image,
    Video,
    Audio,
    Document,
    Reply,
    Star,
    Edit,
    Trash,
    Forward,
    Play,
    Pause,
    Phone,
    Refresh,
    Logout,
    ChevronRight,
    Copy,
    Block,
    Download,
    Verified,
    Poll,
    PersonSilhouette,
    GroupSilhouette,
    BubbleTailIn,
    BubbleTailOut,
    ChevronDown,
    NewChat,
    Heart,
    Camera,
    Unread,
    EmojiNature,
    EmojiFood,
    EmojiActivity,
    EmojiTravel,
    EmojiObjects,
    EmojiSymbols,
    EmojiFlags,
    Event,
    Sticker,
    Key,
    FileShape,
    Person,
    ArrowForward,
    InviteLink,
    MediaLibrary,
    Sort,
    Link,
    PushPin,
    PushPinSlash,
    Bookmark,
    BookmarkFilled,
    BookmarkSlash,
}

impl Icon {
    pub const ALL: &'static [Self] = &[
        Self::WhatsAppLogo,
        Self::Chats,
        Self::Status,
        Self::Channels,
        Self::Communities,
        Self::Archived,
        Self::Starred,
        Self::Settings,
        Self::Sun,
        Self::Moon,
        Self::Search,
        Self::Plus,
        Self::MoreVert,
        Self::Pin,
        Self::Mute,
        Self::Volume,
        Self::CheckSingle,
        Self::CheckDouble,
        Self::Clock,
        Self::Lock,
        Self::Attach,
        Self::Emoji,
        Self::Send,
        Self::Mic,
        Self::Close,
        Self::Back,
        Self::Info,
        Self::Image,
        Self::Video,
        Self::Audio,
        Self::Document,
        Self::Reply,
        Self::Star,
        Self::Edit,
        Self::Trash,
        Self::Forward,
        Self::Play,
        Self::Pause,
        Self::Phone,
        Self::Refresh,
        Self::Logout,
        Self::ChevronRight,
        Self::Copy,
        Self::Block,
        Self::Download,
        Self::Verified,
        Self::Poll,
        Self::PersonSilhouette,
        Self::GroupSilhouette,
        Self::BubbleTailIn,
        Self::BubbleTailOut,
        Self::ChevronDown,
        Self::NewChat,
        Self::Heart,
        Self::Camera,
        Self::Unread,
        Self::EmojiNature,
        Self::EmojiFood,
        Self::EmojiActivity,
        Self::EmojiTravel,
        Self::EmojiObjects,
        Self::EmojiSymbols,
        Self::EmojiFlags,
        Self::Event,
        Self::Sticker,
        Self::Key,
        Self::FileShape,
        Self::Person,
        Self::ArrowForward,
        Self::InviteLink,
        Self::MediaLibrary,
        Self::Sort,
        Self::Link,
        Self::PushPin,
        Self::PushPinSlash,
        Self::Bookmark,
        Self::BookmarkFilled,
        Self::BookmarkSlash,
    ];

    pub const fn svg_bytes(self) -> &'static [u8] {
        match self {
            Self::WhatsAppLogo => SVG_WHATSAPP_LOGO,
            Self::Chats => SVG_CHATS,
            Self::Status => SVG_STATUS,
            Self::Channels => SVG_CHANNELS,
            Self::Communities => SVG_COMMUNITIES,
            Self::Archived => SVG_ARCHIVED,
            Self::Starred => SVG_STARRED,
            Self::Settings => SVG_SETTINGS,
            Self::Sun => SVG_SUN,
            Self::Moon => SVG_MOON,
            Self::Search => SVG_SEARCH,
            Self::Plus => SVG_PLUS,
            Self::MoreVert => SVG_MORE_VERT,
            Self::Pin => SVG_PIN,
            Self::Mute => SVG_MUTE,
            Self::Volume => SVG_VOLUME,
            Self::CheckSingle => SVG_CHECK_SINGLE,
            Self::CheckDouble => SVG_CHECK_DOUBLE,
            Self::Clock => SVG_CLOCK,
            Self::Lock => SVG_LOCK,
            Self::Attach => SVG_ATTACH,
            Self::Emoji => SVG_EMOJI,
            Self::Send => SVG_SEND,
            Self::Mic => SVG_MIC,
            Self::Close => SVG_CLOSE,
            Self::Back => SVG_BACK,
            Self::Info => SVG_INFO,
            Self::Image => SVG_IMAGE,
            Self::Video => SVG_VIDEO,
            Self::Audio => SVG_AUDIO,
            Self::Document => SVG_DOCUMENT,
            Self::Reply => SVG_REPLY,
            Self::Star => SVG_STAR,
            Self::Edit => SVG_EDIT,
            Self::Trash => SVG_TRASH,
            Self::Forward => SVG_FORWARD,
            Self::Play => SVG_PLAY,
            Self::Pause => SVG_PAUSE,
            Self::Phone => SVG_PHONE,
            Self::Refresh => SVG_REFRESH,
            Self::Logout => SVG_LOGOUT,
            Self::ChevronRight => SVG_CHEVRON_RIGHT,
            Self::Copy => SVG_COPY,
            Self::Block => SVG_BLOCK,
            Self::Download => SVG_DOWNLOAD,
            Self::Verified => SVG_VERIFIED,
            Self::Poll => SVG_POLL,
            Self::PersonSilhouette => SVG_PERSON_SILHOUETTE,
            Self::GroupSilhouette => SVG_GROUP_SILHOUETTE,
            Self::BubbleTailIn => SVG_BUBBLE_TAIL_IN,
            Self::BubbleTailOut => SVG_BUBBLE_TAIL_OUT,
            Self::ChevronDown => SVG_CHEVRON_DOWN,
            Self::NewChat => SVG_NEW_CHAT,
            Self::Heart => SVG_HEART,
            Self::Camera => SVG_CAMERA,
            Self::Unread => SVG_UNREAD,
            Self::EmojiNature => SVG_EMOJI_NATURE,
            Self::EmojiFood => SVG_EMOJI_FOOD,
            Self::EmojiActivity => SVG_EMOJI_ACTIVITY,
            Self::EmojiTravel => SVG_EMOJI_TRAVEL,
            Self::EmojiObjects => SVG_EMOJI_OBJECTS,
            Self::EmojiSymbols => SVG_EMOJI_SYMBOLS,
            Self::EmojiFlags => SVG_EMOJI_FLAGS,
            Self::Event => SVG_EVENT,
            Self::Sticker => SVG_STICKER,
            Self::Key => SVG_KEY,
            Self::FileShape => SVG_FILE_SHAPE,
            Self::Person => SVG_PERSON,
            Self::ArrowForward => SVG_ARROW_FORWARD,
            Self::InviteLink => SVG_INVITE_LINK,
            Self::MediaLibrary => SVG_MEDIA_LIBRARY,
            Self::Sort => SVG_SORT,
            Self::Link => SVG_LINK,
            Self::PushPin => SVG_PUSH_PIN,
            Self::PushPinSlash => SVG_PUSH_PIN_SLASH,
            Self::Bookmark => SVG_BOOKMARK,
            Self::BookmarkFilled => SVG_BOOKMARK_FILLED,
            Self::BookmarkSlash => SVG_BOOKMARK_SLASH,
        }
    }

    pub fn handle(self) -> Handle {
        handle(self)
    }
}

static HANDLES: OnceLock<Vec<Handle>> = OnceLock::new();

pub fn handle(kind: Icon) -> Handle {
    let table = HANDLES.get_or_init(|| {
        Icon::ALL
            .iter()
            .map(|item| Handle::from_memory(item.svg_bytes()))
            .collect()
    });
    table[kind as usize].clone()
}

pub fn icon<'a>(kind: Icon, size: f32, color: Color) -> Svg<'a> {
    icon_sized(kind, (size, size), color)
}

pub fn icon_sized<'a>(kind: Icon, (width, height): (f32, f32), color: Color) -> Svg<'a> {
    let opaque_tint = Color { a: 1.0, ..color };
    Svg::new(handle(kind))
        .width(Length::Fixed(width))
        .height(Length::Fixed(height))
        .content_fit(ContentFit::Contain)
        .opacity(color.a)
        .style(move |_theme, _status| svg::Style {
            color: Some(opaque_tint),
        })
}

const SVG_EVENT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="5" width="18" height="16" rx="2"/><path d="M3 10h18M8 3v4M16 3v4"/></svg>"##;

const SVG_STICKER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 13V8a4 4 0 0 0-4-4H8a4 4 0 0 0-4 4v8a4 4 0 0 0 4 4h5l7-7z"/><path d="M20 13h-4a3 3 0 0 0-3 3v4"/></svg>"##;

const SVG_KEY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="7" cy="12" r="4"/><path d="M11 12h11M18 12v4M22 12v3"/></svg>"##;

const SVG_WHATSAPP_LOGO: &[u8] =br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#FFFFFF"><path d="M12.04 2C6.58 2 2.13 6.45 2.13 11.91c0 1.75.46 3.45 1.32 4.95L2.05 22l5.25-1.38c1.45.79 3.08 1.21 4.74 1.21 5.46 0 9.91-4.45 9.91-9.91S17.5 2 12.04 2zm0 18.14c-1.48 0-2.93-.4-4.2-1.15l-.3-.18-3.12.82.83-3.04-.2-.31a8.2 8.2 0 0 1-1.26-4.37c0-4.54 3.7-8.24 8.25-8.24 4.54 0 8.24 3.7 8.24 8.24 0 4.55-3.7 8.23-8.24 8.23zm4.52-6.17c-.25-.12-1.47-.72-1.7-.81-.22-.08-.39-.12-.55.13-.17.25-.64.81-.79.97-.14.17-.29.19-.54.06-.25-.12-1.05-.39-2-1.23-.74-.66-1.24-1.47-1.38-1.72-.14-.25-.02-.38.11-.51.11-.11.25-.29.37-.43.12-.15.17-.25.25-.41.08-.17.04-.31-.02-.44-.06-.12-.55-1.34-.76-1.83-.2-.48-.4-.42-.55-.43h-.47c-.17 0-.44.06-.66.31-.23.25-.87.85-.87 2.07s.89 2.4 1.01 2.57c.12.17 1.75 2.67 4.24 3.75.59.26 1.06.41 1.42.52.6.19 1.14.16 1.57.1.48-.07 1.47-.6 1.68-1.18.21-.58.21-1.08.15-1.18-.06-.1-.23-.17-.48-.29z"/></svg>"##;

const SVG_CHATS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#FFFFFF"><path fill-rule="evenodd" d="M2 4h18a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8.5L1.1 5.5C.7 4.8 1.1 4 2 4zM8 9a1 1 0 0 0 0 2h9a1 1 0 0 0 0-2zM8 13a1 1 0 0 0 0 2h6a1 1 0 0 0 0-2z"/></svg>"##;

const SVG_STATUS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round"><path d="M3.2 14.8A9.25 9.25 0 0 1 10 3"/><path d="M14 3a9.25 9.25 0 0 1 6.8 11.8"/><path d="M18.6 18.4a9.25 9.25 0 0 1-13.2 0"/><circle cx="12" cy="12" r="5"/></svg>"##;

const SVG_CHANNELS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4.4 16.6L3 21l4.4-1.2a9 9 0 1 0-3-3.2z"/><path d="M8 9.2q-1.8 2.8 0 5.6M16 9.2q1.8 2.8 0 5.6"/><circle cx="12" cy="12" r="1.5" fill="#FFFFFF" stroke="none"/></svg>"##;

const SVG_COMMUNITIES: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#FFFFFF"><circle cx="12" cy="7.4" r="2.3" fill="none" stroke="#FFFFFF" stroke-width="2"/><path d="M7 18v-1.5c0-2 2.2-3 5-3s5 1 5 3V18z" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linejoin="round"/><circle cx="4.4" cy="9.4" r="2.5"/><circle cx="19.6" cy="9.4" r="2.5"/><path d="M4.5 13.4C1.8 13.5 0 14.9 0 16.8V19h4v-2.5c0-1.2.1-2.2.5-3.1zM19.5 13.4c2.7.1 4.5 1.5 4.5 3.4V19h-4v-2.5c0-1.2-.1-2.2-.5-3.1z"/></svg>"##;

const SVG_ARCHIVED: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="4" rx="1"/><path d="M5 8v10a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8"/><path d="M10 13h4"/></svg>"##;

const SVG_STARRED: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3l2.9 5.9 6.5.9-4.7 4.6 1.1 6.5L12 17.8 6.2 20.9l1.1-6.5L2.6 9.8l6.5-.9L12 3z"/></svg>"##;

const SVG_SETTINGS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.01a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.01a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/></svg>"##;

const SVG_SUN: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M4.93 19.07l1.41-1.41M17.66 6.34l1.41-1.41"/></svg>"##;

const SVG_MOON: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z"/></svg>"##;

const SVG_SEARCH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round"><circle cx="11" cy="11" r="7"/><path d="M20 20l-3.9-3.9"/></svg>"##;

const SVG_PLUS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round"><path d="M12 5v14M5 12h14"/></svg>"##;

const SVG_MORE_VERT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#FFFFFF"><circle cx="12" cy="5.5" r="1.75"/><circle cx="12" cy="12" r="1.75"/><circle cx="12" cy="18.5" r="1.75"/></svg>"##;

const SVG_PIN: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M15 4l5 5-3.5 3.5L18 16l-2 2-4.5-4.5L6 19l-1-1 5.5-5.5L6 8l2-2 3.5 1.5L15 4z"/></svg>"##;

const SVG_PUSH_PIN: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#FFFFFF"><path d="M16 5v7l1.7 1.7a1 1 0 0 1 .3.73V15c0 .28-.1.52-.29.71A.94.94 0 0 1 17 16h-4v5.85c0 .28-.1.52-.29.71a.94.94 0 0 1-.71.29.97.97 0 0 1-.71-.29.97.97 0 0 1-.29-.71V16H7a.97.97 0 0 1-.71-.29A.97.97 0 0 1 6 15v-.57a1.03 1.03 0 0 1 .3-.73L8 12V5a.97.97 0 0 1-.71-.29A.97.97 0 0 1 7 4c0-.28.1-.52.29-.71.19-.2.43-.29.71-.29h8c.28 0 .52.1.71.29.2.19.29.43.29.71 0 .28-.1.52-.29.71A.94.94 0 0 1 16 5Zm-7.15 9h6.3L14 12.85V5h-4v7.85L8.85 14Z"/></svg>"##;

const SVG_PUSH_PIN_SLASH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#FFFFFF"><path d="M14.71 4h-4v2.17L7.96 3.42a.85.85 0 0 1-.18-.27.77.77 0 0 1-.07-.3.9.9 0 0 1 .23-.59.75.75 0 0 1 .6-.26h8.17c.29 0 .52.1.71.29.2.19.3.43.3.71 0 .27-.13.45-.37.56-.24.11-.45.26-.64.44v6c0 .28-.1.52-.29.71a.91.91 0 0 1-.7.29.97.97 0 0 1-.72-.29.97.97 0 0 1-.29-.71V4Zm-3 17v-6h-3.6c-.41 0-.75-.15-1-.44a1.48 1.48 0 0 1-.26-1.54c.08-.18.2-.35.36-.52l1.5-1.5V9.85L2.81 3.9a.98.98 0 0 1-.28-.69.95.95 0 0 1 .99-.99c.28 0 .5.1.7.28l16.97 16.98c.2.2.3.43.29.7a1.02 1.02 0 0 1-1.02 1 .92.92 0 0 1-.7-.28l-5.9-5.9h-.15v6c0 .28-.1.52-.29.71a.91.91 0 0 1-.7.29.97.97 0 0 1-.72-.29.97.97 0 0 1-.29-.71Zm-2.15-8h2.3l-1.1-1.1-.05-.05L9.56 13Z"/></svg>"##;

const SVG_BOOKMARK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#FFFFFF"><path d="m12 18-4.2 1.8c-.67.28-1.3.23-1.9-.16-.6-.4-.9-.95-.9-1.66V5c0-.55.2-1.02.59-1.41C5.98 3.19 6.45 3 7 3h10c.55 0 1.02.2 1.41.59.4.39.59.86.59 1.41v12.98c0 .71-.3 1.27-.9 1.66-.6.39-1.23.44-1.9.16L12 18Zm0-2.2 5 2.15V5H7v12.95l5-2.15Z"/></svg>"##;

const SVG_BOOKMARK_FILLED: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#FFFFFF"><path d="m12 18-4.2 1.8c-.67.28-1.3.23-1.9-.16-.6-.4-.9-.95-.9-1.66V5c0-.55.2-1.02.59-1.41C5.98 3.19 6.45 3 7 3h10c.55 0 1.02.2 1.41.59.4.39.59.86.59 1.41v12.98c0 .71-.3 1.27-.9 1.66-.6.39-1.23.44-1.9.16L12 18Z"/></svg>"##;

const SVG_BOOKMARK_SLASH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#FFFFFF"><path d="M17 5v8.59l2 2V5a2 2 0 0 0-2-2H7a2 2 0 0 0-.52.07L8.41 5H17Z"/><path fill-rule="evenodd" d="M5 6.41V18a2 2 0 0 0 2.74 1.86l4.26-1.7 4.26 1.7a2 2 0 0 0 1.93-.25l1.1 1.1a1 1 0 0 0 1.42-1.42l-16-16a1 1 0 0 0-1.42 1.42L5 6.4Zm2 2 9.31 9.31L12 16l-5 2V8.41Z"/></svg>"##;

const SVG_MUTE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M11 5L6 9H2v6h4l5 4V5z"/><path d="M22 9l-6 6M16 9l6 6"/></svg>"##;

const SVG_VOLUME: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M11 5L6 9H2v6h4l5 4V5z"/><path d="M15.5 8.5a5 5 0 0 1 0 7M18.8 5.2a9.5 9.5 0 0 1 0 13.6"/></svg>"##;

const SVG_CHECK_SINGLE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 13l4 4L19 7"/></svg>"##;

const SVG_CHECK_DOUBLE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"><path d="M2.5 13l4 4 8.5-9.5"/><path d="M9.5 13.5l3 3.5L21.5 7.5"/></svg>"##;

const SVG_CLOCK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/></svg>"##;

const SVG_LOCK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/></svg>"##;

const SVG_ATTACH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21.44 11.05l-8.49 8.49a5.5 5.5 0 0 1-7.78-7.78l8.49-8.49a3.5 3.5 0 0 1 4.95 4.95l-8.49 8.49a1.5 1.5 0 0 1-2.12-2.12l7.78-7.78"/></svg>"##;

const SVG_EMOJI: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M8.5 14.5a4 4 0 0 0 7 0"/><circle cx="9" cy="10" r="1" fill="#FFFFFF" stroke="none"/><circle cx="15" cy="10" r="1" fill="#FFFFFF" stroke="none"/></svg>"##;

const SVG_SEND: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#FFFFFF"><path d="M3.4 20.4l17.45-7.48a1 1 0 0 0 0-1.84L3.4 3.6a.99.99 0 0 0-1.39.91L2 9.12c0 .5.37.93.87.99L17 12 2.87 13.88a1 1 0 0 0-.87.99l.01 4.61a.99.99 0 0 0 1.39.92z"/></svg>"##;

const SVG_MIC: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0"/><path d="M12 18v4M9 22h6"/></svg>"##;

const SVG_CLOSE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>"##;

const SVG_BACK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M19 12H5"/><path d="M12 19l-7-7 7-7"/></svg>"##;

const SVG_INFO: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="9"/><path d="M12 11v5"/><circle cx="12" cy="8" r="1" fill="#FFFFFF" stroke="none"/></svg>"##;

const SVG_IMAGE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="2"/><circle cx="8.5" cy="9.5" r="1.5" fill="#FFFFFF" stroke="none"/><path d="M21 16l-5-5-6 6-3-3-4 4"/></svg>"##;

const SVG_VIDEO: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="6" width="13" height="12" rx="2"/><path d="M16 10l5-3v10l-5-3v-4z"/></svg>"##;

const SVG_AUDIO: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 18V6l11-2v12"/><circle cx="6.5" cy="18" r="2.5"/><circle cx="17.5" cy="16" r="2.5"/></svg>"##;

const SVG_DOCUMENT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M14 3H6a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V9l-6-6z"/><path d="M14 3v6h6"/><path d="M8 13h8M8 17h6"/></svg>"##;

const SVG_FILE_SHAPE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M4.5 0H14v6a2 2 0 0 0 2 2h6v13.5a2.5 2.5 0 0 1-2.5 2.5h-15A2.5 2.5 0 0 1 2 21.5v-19A2.5 2.5 0 0 1 4.5 0z" fill="#FFFFFF"/><path d="M15 0l7 7h-5.5A1.5 1.5 0 0 1 15 5.5z" fill="#FFFFFF" fill-opacity="0.6"/></svg>"##;

const SVG_INVITE_LINK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#FFFFFF"><path d="M7 17a4.82 4.82 0 0 1-3.54-1.46A4.82 4.82 0 0 1 2 12c0-1.38.49-2.56 1.46-3.54A4.82 4.82 0 0 1 7 7h3c.28 0 .52.1.71.29.2.19.29.43.29.71 0 .28-.1.52-.29.71A.94.94 0 0 1 10 9H7c-.83 0-1.54.3-2.13.88A2.9 2.9 0 0 0 4 12c0 .83.3 1.54.88 2.13.58.58 1.29.87 2.12.87h3c.28 0 .52.1.71.29.2.19.29.43.29.71 0 .28-.1.52-.29.71A.94.94 0 0 1 10 17H7Zm2-4a.97.97 0 0 1-.71-.29A.97.97 0 0 1 8 12c0-.28.1-.52.29-.71.19-.2.43-.29.71-.29h6c.28 0 .52.1.71.29.2.19.29.43.29.71 0 .28-.1.52-.29.71A.94.94 0 0 1 15 13H9Zm5 4a.97.97 0 0 1-.71-.29A.97.97 0 0 1 13 16c0-.28.1-.52.29-.71.19-.2.43-.29.71-.29h3c.83 0 1.54-.3 2.13-.88.58-.58.87-1.29.87-2.12 0-.83-.3-1.54-.88-2.13A2.9 2.9 0 0 0 17 9h-3a.97.97 0 0 1-.71-.29A.97.97 0 0 1 13 8c0-.28.1-.52.29-.71.19-.2.43-.29.71-.29h3c1.38 0 2.56.49 3.54 1.46A4.82 4.82 0 0 1 22 12c0 1.38-.49 2.56-1.46 3.54A4.82 4.82 0 0 1 17 17h-3Z"/></svg>"##;
const SVG_ARROW_FORWARD: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12h14"/><path d="M12 5l7 7-7 7"/></svg>"##;

const SVG_MEDIA_LIBRARY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#FFFFFF"><path d="M13.25 12.5 12.1 11a.48.48 0 0 0-.4-.2c-.17 0-.3.07-.4.2l-1.68 2.2a.47.47 0 0 0-.06.53c.1.18.25.27.46.27h7.96c.21 0 .37-.1.46-.28.09-.18.07-.35-.07-.52l-2.42-3.17a.48.48 0 0 0-.4-.2c-.17 0-.3.06-.4.2l-1.9 2.47ZM8 18c-.55 0-1.02-.2-1.41-.59-.4-.39-.59-.86-.59-1.41V4c0-.55.2-1.02.59-1.41C6.98 2.19 7.45 2 8 2h12c.55 0 1.02.2 1.41.59.4.39.59.86.59 1.41v12c0 .55-.2 1.02-.59 1.41-.39.4-.86.59-1.41.59H8Zm0-2h12V4H8v12Zm-4 6c-.55 0-1.02-.2-1.41-.59-.4-.39-.59-.86-.59-1.41V7c0-.28.1-.52.29-.71.19-.2.43-.29.71-.29.28 0 .52.1.71.29.2.19.29.43.29.71v13h13c.28 0 .52.1.71.29.2.19.29.43.29.71 0 .28-.1.52-.29.71A.94.94 0 0 1 17 22H4Z"/></svg>"##;

const SVG_SORT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 7h16M7 12h10M10 17h4"/></svg>"##;

const SVG_LINK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M10 14a4 4 0 0 0 5.66 0l3-3a4 4 0 0 0-5.66-5.66l-1 1"/><path d="M14 10a4 4 0 0 0-5.66 0l-3 3A4 4 0 0 0 11 18.66l1-1"/></svg>"##;

const SVG_PERSON: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="8" r="4"/><path d="M4 21v-1a6 6 0 0 1 6-6h4a6 6 0 0 1 6 6v1z"/></svg>"##;

const SVG_REPLY: &[u8] =br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 14L4 9l5-5"/><path d="M20 20v-7a4 4 0 0 0-4-4H4"/></svg>"##;

const SVG_STAR: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#FFFFFF"><path d="M12 2.8l2.92 5.92 6.53.95-4.73 4.61 1.12 6.51L12 17.72l-5.84 3.07 1.12-6.51-4.73-4.61 6.53-.95L12 2.8z"/></svg>"##;

const SVG_EDIT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 20h9"/><path d="M16.5 3.5a2.12 2.12 0 0 1 3 3L7 19l-4 1 1-4L16.5 3.5z"/></svg>"##;

const SVG_TRASH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18"/><path d="M8 6V4a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v2"/><path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6"/><path d="M10 11v6M14 11v6"/></svg>"##;

const SVG_FORWARD: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M15 14l5-5-5-5"/><path d="M4 20v-7a4 4 0 0 1 4-4h12"/></svg>"##;

const SVG_PLAY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#FFFFFF"><path d="M7 5.2v13.6a1 1 0 0 0 1.52.85l10.8-6.8a1 1 0 0 0 0-1.7L8.52 4.35A1 1 0 0 0 7 5.2z"/></svg>"##;

const SVG_PAUSE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#FFFFFF"><rect x="6" y="4.5" width="4.2" height="15" rx="1.2"/><rect x="13.8" y="4.5" width="4.2" height="15" rx="1.2"/></svg>"##;

const SVG_PHONE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M22 16.92v3a2 2 0 0 1-2.18 2 19.8 19.8 0 0 1-8.63-3.07 19.5 19.5 0 0 1-6-6A19.8 19.8 0 0 1 2.12 4.18 2 2 0 0 1 4.11 2h3a2 2 0 0 1 2 1.72c.13.96.36 1.9.7 2.81a2 2 0 0 1-.45 2.11L8.09 9.91a16 16 0 0 0 6 6l1.27-1.27a2 2 0 0 1 2.11-.45c.91.34 1.85.57 2.81.7A2 2 0 0 1 22 16.92z"/></svg>"##;

const SVG_REFRESH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 4v6h-6"/><path d="M3 20v-6h6"/><path d="M20.49 9A9 9 0 0 0 5.64 5.64L3 8"/><path d="M3.51 15a9 9 0 0 0 14.85 3.36L21 16"/></svg>"##;

const SVG_LOGOUT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4"/><path d="M16 17l5-5-5-5"/><path d="M21 12H9"/></svg>"##;

const SVG_CHEVRON_RIGHT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 6l6 6-6 6"/></svg>"##;

const SVG_COPY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/></svg>"##;

const SVG_BLOCK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="9"/><path d="M5.64 5.64l12.72 12.72"/></svg>"##;

const SVG_DOWNLOAD: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3v12"/><path d="M7 10l5 5 5-5"/><path d="M4 20h16"/></svg>"##;

const SVG_VERIFIED: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#FFFFFF"><path d="M12 2l2.4 2.1 3.2-.3.9 3.1 2.8 1.6-1 3 1 3-2.8 1.6-.9 3.1-3.2-.3L12 22l-2.4-2.1-3.2.3-.9-3.1-2.8-1.6 1-3-1-3 2.8-1.6.9-3.1 3.2.3L12 2zm-1.2 13.4l5.2-5.2-1.4-1.4-3.8 3.8-1.8-1.8-1.4 1.4 3.2 3.2z"/></svg>"##;

const SVG_POLL: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round"><path d="M5 7h8"/><path d="M5 12h14"/><path d="M5 17h10"/></svg>"##;

const SVG_PERSON_SILHOUETTE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#FFFFFF"><circle cx="12" cy="7.5" r="5"/><path d="M12 14c-5.2 0-9.5 2.6-9.5 6.2V22h19v-1.8c0-3.6-4.3-6.2-9.5-6.2z"/></svg>"##;

const SVG_GROUP_SILHOUETTE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#FFFFFF"><circle cx="9" cy="8" r="3.8"/><path d="M9 13.6c-4.2 0-7.6 2.1-7.6 5v1.6h15.2v-1.6c0-2.9-3.4-5-7.6-5z"/><circle cx="17" cy="8.8" r="3"/><path d="M17 13.6c-.6 0-1.2.1-1.7.2 1.8 1.2 2.9 2.9 2.9 4.8v1.6h4.4v-1.4c0-2.9-2.5-5.2-5.6-5.2z"/></svg>"##;

const SVG_BUBBLE_TAIL_IN: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 13" fill="#FFFFFF"><path d="M1.533,2.568L8,11.193V0L2.812,0C1.042,0,0.474,1.156,1.533,2.568z"/></svg>"##;

const SVG_BUBBLE_TAIL_OUT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 13" fill="#FFFFFF"><path d="M5.188,0H0v11.193l6.467-8.625C7.526,1.156,6.958,0,5.188,0z"/></svg>"##;

const SVG_CHEVRON_DOWN: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 9l6 6 6-6"/></svg>"##;

const SVG_NEW_CHAT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#FFFFFF"><path fill-rule="evenodd" d="M2 4h18a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8.5L1.1 5.5C.7 4.8 1.1 4 2 4zM12.5 8a1 1 0 0 0-1 1v2h-2a1 1 0 0 0 0 2h2v2a1 1 0 0 0 2 0v-2h2a1 1 0 0 0 0-2h-2V9a1 1 0 0 0-1-1z"/></svg>"##;

const SVG_EMOJI_NATURE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.8"><circle cx="9" cy="8" r="2.6"/><circle cx="5.5" cy="13" r="2.6"/><circle cx="12.5" cy="13" r="2.6"/><circle cx="9" cy="18" r="2.6"/><path d="M18 3.500l.9 2.100 2.100.9-2.100.9-.9 2.100-.9-2.100-2.100-.9 2.100-.9z" stroke-linejoin="round"/></svg>"##;

const SVG_EMOJI_FOOD: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M5 5h11v9a3 3 0 0 1-3 3H8a3 3 0 0 1-3-3zM16 7h2a2.500 2.500 0 0 1 0 5h-2M4 20h14M8 8h4v4H8z"/></svg>"##;

const SVG_EMOJI_ACTIVITY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.8"><circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3v18M5.600 5.600c4 3.300 4 9.500 0 12.800M18.400 5.600c-4 3.300-4 9.500 0 12.800"/></svg>"##;

const SVG_EMOJI_TRAVEL: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 17v-5l2.200-6h11.600l2.200 6v5zM4 12h16M6 17v2.500M18 17v2.500"/><path d="M7.500 14.600h.1M16.500 14.600h.1" stroke-width="2.600"/></svg>"##;

const SVG_EMOJI_OBJECTS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M9 16.500c0-2-3-3.500-3-7a6 6 0 0 1 12 0c0 3.500-3 5-3 7zM9.500 19.500h5M10.500 22h3M12 16v-5"/></svg>"##;

const SVG_EMOJI_SYMBOLS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 5h7M6.500 5v5M15 9.500V4l5-1M4 20l6-6M20 20c-2-2-5-4-5-5.500a1.500 1.500 0 0 1 3 0c0 3-4 1.500-4 4s3 2.500 6-1"/><circle cx="4.800" cy="14.800" r="1"/><circle cx="9.200" cy="19.200" r="1"/><circle cx="13.500" cy="9.500" r="1.400"/></svg>"##;

const SVG_EMOJI_FLAGS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M6 21V4M6 5h7l1 2h5v8h-6l-1-2H6"/></svg>"##;

const SVG_HEART: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 20s-7.5-4.6-9-9.5C2 7 4.3 4.5 7.3 4.5c2 0 3.7 1.100 4.700 2.800 1-1.700 2.700-2.800 4.700-2.800 3 0 5.300 2.500 4.300 6-1.500 4.900-9 9.500-9 9.500z"/></svg>"##;

const SVG_CAMERA: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 8h3l2-3h6l2 3h3a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V9a1 1 0 0 1 1-1z"/><circle cx="12" cy="13.5" r="3.5"/></svg>"##;

const SVG_UNREAD: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M13 5H5a2 2 0 0 0-2 2v13l4-3h12a2 2 0 0 0 2-2v-3"/><circle cx="19" cy="6" r="2.6" fill="#FFFFFF" stroke="none"/></svg>"##;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn all_icons_have_valid_unique_svg_handles() {
        let mut seen = HashSet::new();
        for (idx, &kind) in Icon::ALL.iter().enumerate() {
            assert_eq!(kind as usize, idx, "Icon::ALL order must match enum repr");
            let bytes = kind.svg_bytes();
            let text = std::str::from_utf8(bytes).expect("SVG must be valid UTF-8");
            assert!(
                text.starts_with("<svg "),
                "{kind:?} SVG must start with <svg"
            );
            assert!(
                text.ends_with("</svg>"),
                "{kind:?} SVG must end with </svg>"
            );
            assert!(
                text.contains(r#"xmlns="http://www.w3.org/2000/svg""#),
                "{kind:?} SVG missing xmlns"
            );
            let view_box = match kind {
                Icon::BubbleTailIn | Icon::BubbleTailOut => r#"viewBox="0 0 8 13""#,
                _ => r#"viewBox="0 0 24 24""#,
            };
            assert!(text.contains(view_box), "{kind:?} SVG missing {view_box}");
            assert!(seen.insert(text), "{kind:?} duplicates another icon's SVG");

            let h1 = handle(kind);
            let h2 = kind.handle();
            assert_eq!(h1, h2);
        }
    }

    #[test]
    fn icon_helper_builds_widget_for_every_variant() {
        for &kind in Icon::ALL {
            let _widget = icon(kind, 20.0, Color::from_rgba(1.0, 1.0, 1.0, 0.6));
        }
    }
}
