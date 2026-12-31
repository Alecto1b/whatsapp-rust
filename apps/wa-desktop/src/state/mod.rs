pub mod account;
pub mod attach_preview;
pub mod audio_devices;
pub mod calls;
pub(crate) mod chat_search;
pub mod chat_settings;
mod chat_timer;
pub mod chat_window;
pub mod chats;
pub mod compose;
pub mod compose_access;
mod demo_actions;
pub mod demo_offchat_unstar;
pub mod demo_seed;
pub mod desktop;
mod drafts;
pub mod edit_draft;
mod feature_events;
pub mod floating_date;
pub mod group_info;
pub mod group_members;
pub mod group_permissions;
pub mod groups;
pub mod media_hub;
pub(crate) mod media_send;
pub mod media_viewer;
pub mod mini_voice;
pub mod motion;
pub mod mute;
pub mod new_chat;
mod new_group;
pub mod notifications;
pub(crate) mod open_chat;
mod paste;
mod people_photos;
mod person_chats;
pub mod playback;
pub mod preferences;
mod preload;
pub mod quote_jump;
pub mod reactions;
pub(crate) mod read_receipts;
pub mod recording;
pub mod security_code;
pub mod selection;
mod session_end;
pub mod shortcuts;
mod status_expiry;
mod status_reply;
pub mod text_buffer;
pub mod unread_divider;
pub mod updates;
pub mod video;

#[cfg(test)]
mod feature_tests;

use crate::backend::api::{
    ChannelPreview, ChatList, ChatMediaIndex, ContactEntry, FeatureCommand, StickerItem,
};
use crate::backend::capture::{ProcessLauncher, SystemLauncher};
use crate::backend::notifier::{NoopNotifier, Notifier, SystemNotifier};
use crate::backend::playback::{PlaybackEngine, PlaybackError, PlaybackEvent};
use crate::backend::video::{VideoDecoder, VideoEvent, VideoEvents};
use crate::backend::{BackendHandle, baseline_memory_stats, sample_process_memory};
use crate::model::{
    ACTIVE_MESSAGE_WINDOW_LIMIT, AccountKind, AppConfig, AttachKind, AuthState, BackendCommand,
    BackendEvent, CHAT_PAGE_SIZE, ChannelSummary, ChatDetails, ChatFilter, ChatId, ChatSummary,
    CommunitySummary, ComposerMode, Confirmation, DemoMode, MediaBadge, MediaDownloadState,
    MemoryStats, MessageContent, MessagePageCursor, NavTab, PairingTab, Popup, PresenceState,
    QuotedMessage, ReceiptStatus, RightDrawerMode, SendAs, SettingsPage, StarredMessageItem,
    StatusItem, ThemeMode, UiMessage, avatar_color_index_for,
};
use crate::state::account::{AccountAction, AccountState};
use crate::state::calls::{CallsMessage, CallsMode, CallsModel};
use crate::state::chat_window::{ChatWindow, apply_local_reaction, upgrade_receipt};
use crate::state::chats::{ChatsAction, LibraryDialog, MediaTab};
use crate::state::compose::{ComposeAction, Drafts, ExpressionTab};
use crate::state::demo_seed::{DemoStore, demo_pair_code_for_phone, demo_pairing_auth};
use crate::state::edit_draft::{EditAction, EditDraft};
use crate::state::notifications::{NotificationClicks, notification_click_stream};
use crate::state::playback::{PlaybackRateClaim, PlaybackState};
use crate::state::preferences::Preferences;
use crate::state::recording::{CameraState, CaptureAction, VoiceState};
use crate::state::selection::{ForwardAction, ForwardDraft, Selection, SelectionAction};
use crate::state::shortcuts::Shortcut;
use crate::state::text_buffer::TextBuffer;
use crate::state::updates::{ChannelFeed, StatusCompose, UpdatesAction};
use crate::state::video::{VideoAction, VideoViewer};
use crate::theme;
use crate::timefmt;
use iced::widget::text_editor;
use iced::{Subscription, Task, Theme};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use wacore::time::Instant;

const GROUP_WINDOW_SECS: i64 = 300;
const OLDER_HISTORY_PAGE_SIZE: usize = 40;
const OLDER_HISTORY_TIMEOUT: Duration = Duration::from_secs(30);
const SPINNER_FRAME_MS: u64 = 50;
const MEMORY_POLL_INTERVAL_SECS: u64 = 5;
const TYPING_FRAME_MS: u64 = 300;
const STATUS_TICK_MS: u64 = 50;
const STATUS_DURATION_MS: u64 = 5_000;
pub const TIMELINE_ID: &str = "timeline";
pub const COMPOSER_ID: &str = "composer";
pub const CHAT_SEARCH_ID: &str = "chat-search";
pub const SEARCH_IN_CHAT_ID: &str = "search-in-chat";

#[derive(Debug, Default)]
pub struct Library {
    pub contacts: Vec<ContactEntry>,
    pub stickers: Vec<StickerItem>,
    pub lists: Vec<ChatList>,
    pub selected_list: Option<Arc<str>>,
    pub new_list_name: String,
    pub channel_invite: String,
    pub channel_preview: Option<ChannelPreview>,
    pub channel_feed: Option<ChannelFeed>,
    pub media_index: Option<ChatMediaIndex>,
    pub media_tab: MediaTab,
    pub media_hub: Option<media_hub::MediaHub>,
    media_hub_generation: u64,
    pub dialog: Option<LibraryDialog>,
}

async fn pick_attachments(send_as: SendAs) -> Vec<PathBuf> {
    let dialog = match send_as {
        SendAs::Detect => rfd::AsyncFileDialog::new()
            .set_title("Photos and videos")
            .add_filter("Photos and videos", AttachKind::Media.extensions()),
        SendAs::Document => rfd::AsyncFileDialog::new().set_title("Document"),
    };
    dialog
        .pick_files()
        .await
        .unwrap_or_default()
        .iter()
        .map(|file| file.path().to_path_buf())
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutBreakpoint {
    /// `>= 1301px`: Full 3-column or 4-column inline layout (right drawer pushes conversation).
    Wide,
    /// `901px..=1300px`: 3-column layout; right info drawer overlays the conversation pane.
    Medium,
    /// `749px..=900px`: Compact 3-column; right info drawer overlays.
    Compact,
    /// `<= 748px`: Narrow single-pane switch (chat list OR active conversation with Back button).
    Narrow,
}

impl LayoutBreakpoint {
    pub fn from_width(width: f32) -> Self {
        if width >= 1301.0 {
            Self::Wide
        } else if width >= 901.0 {
            Self::Medium
        } else if width >= 749.0 {
            Self::Compact
        } else {
            Self::Narrow
        }
    }

    pub const fn is_drawer_overlay(self) -> bool {
        !matches!(self, Self::Wide)
    }

    pub const fn is_single_pane(self) -> bool {
        matches!(self, Self::Narrow)
    }
}

#[derive(Debug, Clone)]
pub struct MessageGroupItem<'a> {
    pub message: &'a UiMessage,
    pub date_separator: Option<String>,
    pub is_first_in_group: bool,
    pub is_last_in_group: bool,
    pub show_sender_name: bool,
    pub show_tail: bool,
}

#[derive(Debug, Clone)]
pub enum Message {
    BackendEvent(Box<BackendEvent>),
    WindowResized(f32, f32),
    WindowFocusChanged(bool),
    NotificationClicked(ChatId),
    ToggleTheme,
    SelectNavTab(NavTab),
    SelectChatFilter(ChatFilter),
    SearchChatsChanged(String),
    SelectChat(ChatId),
    CloseActiveChat,
    LoadOlderMessages,
    ComposerAction(text_editor::Action),
    SendComposerMessage,
    StartReply(QuotedMessage),
    ReplyPrivately(QuotedMessage),
    CancelComposerMode,
    TogglePopup(Popup),
    ClosePopup,
    PopupAction(Box<Message>),
    InsertEmoji(String),
    SelectEmojiGroup(usize),
    EmojiQueryChanged(String),
    CopyText(String),
    OpenLink(String),
    PickAttachment(AttachKind),
    AttachmentPicked(ChatId, SendAs, Vec<PathBuf>),
    FileDropped(PathBuf),
    ImagePasted(ChatId, Result<Option<PathBuf>, String>),
    AttachPreview(attach_preview::PreviewAction),
    TimelineScrolled(f32),
    Timeline(floating_date::TimelineAction),
    QuoteJump(quote_jump::QuoteJumpAction),
    JumpToBottom,
    AnimationTick,
    SpinnerTick,
    MarkAllRead,
    OpenSettingsPage(SettingsPage),
    NewChatQueryChanged(String),
    NumberLookupDue(String),
    StartChat(ChatId, Arc<str>),
    MessageAdmin,
    MessageAdminPicked(ChatId, Arc<str>),
    SendReaction { message_id: Arc<str>, emoji: String },
    RevokeMessage(Arc<str>),
    DeleteMessageForMe(Arc<str>),
    ToggleStarMessage(Arc<str>),
    DemoOffChatUnstar(demo_offchat_unstar::Action),
    DownloadMedia(Arc<str>),
    TogglePlayback(Arc<str>),
    MiniVoice(mini_voice::MiniVoiceAction),
    SeekVoiceNote(Arc<str>, f32),
    CyclePlaybackSpeed(Arc<PlaybackRateClaim>),
    PlaybackProgress { session: u64, position_ms: u64 },
    PlaybackFinished { session: u64 },
    PlaybackFailed { session: u64, error: PlaybackError },
    OpenLightbox(PathBuf),
    MediaViewer(media_viewer::ViewerAction),
    ToggleRightDrawer(RightDrawerMode),
    SwitchSecurityCode,
    SetChatTimer(ChatId, crate::backend::api::DisappearingTimer),
    SearchInChatChanged(String),
    SubmitSearchInChat,
    TogglePinChat(ChatId),
    ToggleMuteChat(ChatId),
    Mute(mute::MuteAction),
    Groups(groups::GroupAction),
    ChatSettings(chat_settings::ChatSettingsAction),
    Reactions(reactions::ReactionsAction),
    ToggleArchiveChat(ChatId),
    ToggleBlockChat(ChatId),
    ToggleMarkUnread(ChatId),
    ToggleFavoriteChat(ChatId),
    RequestConfirm(Confirmation),
    CancelConfirm,
    Confirm,
    ClearChat(ChatId),
    DeleteChat(ChatId),
    LeaveGroup(ChatId),
    SelectPairingTab(PairingTab),
    CountryCodeChanged(String),
    PhoneNumberChanged(String),
    ToggleStayLoggedIn(bool),
    SubmitPhonePair,
    RefreshQrCode,
    ReconnectSession,
    SelectStatus(Arc<str>),
    CloseStatusViewer,
    StatusReplyChanged(String),
    SendStatusReply,
    StatusTick,
    ExpireStatuses(i64),
    EscapePressed,
    UpdateProfileNameInput(String),
    SaveProfileName,
    UpdateProfileAboutInput(String),
    SaveProfileAbout,
    RefreshMemoryStats,
    DismissToast,
    Logout,
    Selection(SelectionAction),
    Forward(ForwardAction),
    Edit(EditAction),
    Compose(ComposeAction),
    Capture(CaptureAction),
    Chats(ChatsAction),
    Updates(UpdatesAction),
    Account(AccountAction),
    Shortcut(Shortcut),
    Calls(CallsMessage),
    AudioDevices(audio_devices::AudioDeviceAction),
    Video(VideoAction),
    MediaHub(media_hub::HubAction),
    Desktop(desktop::DesktopAction),
    Motion(motion::MotionAction),
}

struct ChatPinRequest {
    pinned: bool,
    reserves_slot: bool,
    ticket: crate::model::ChatPinTicket,
}

/// An available Archived row; no number is rendered when a demo has only
/// eligible read archived conversations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArchivedBanner {
    pub(crate) display_count: Option<u32>,
}

pub struct AppState {
    pub config: AppConfig,
    pub backend: Option<BackendHandle>,
    pub theme_mode: ThemeMode,
    pub account_kind: AccountKind,
    pub window_width: f32,
    pub window_height: f32,
    pub auth: AuthState,
    pub pairing_tab: PairingTab,
    pub country_code: String,
    pub phone_input: String,
    pub nav_tab: NavTab,
    pub chat_filter: ChatFilter,
    pub search_query: String,
    pub chats: Vec<ChatSummary>,
    // A filtered page is never evidence of spare pin capacity.
    confirmed_active_pins: Option<HashSet<ChatId>>,
    chat_pin_account: Option<Arc<()>>,
    chat_pin_revision: u64,
    chat_pin_requests: HashMap<ChatId, ChatPinRequest>,
    pub archived_count: u32,
    pub total_unread: u32,
    pub active_chat_id: Option<ChatId>,
    pub messages: Vec<UiMessage>,
    pub has_more_local_messages: bool,
    pub loading_older_messages: bool,
    older_history_deadline: Option<Instant>,
    pub spinner_frame: u8,
    pub composer: TextBuffer,
    pub composer_mode: ComposerMode,
    pub expression_tab: ExpressionTab,
    pub popup: Popup,
    pub confirm: Option<Confirmation>,
    pub settings_page: SettingsPage,
    pub emoji_group: usize,
    pub emoji_query: String,
    pub scrolled_from_bottom: f32,
    pub unread_divider: Option<unread_divider::UnreadDivider>,
    floating_date: floating_date::FloatingDate,
    quote_jump: Option<quote_jump::QuoteJump>,
    pub animation_frame: u8,
    pub new_chat_query: String,
    pub groups: groups::Groups,
    number_lookup: Option<(String, new_chat::NumberLookup)>,
    security_code: Option<(ChatId, security_code::SecurityCode)>,
    pending_chat_timers: HashMap<ChatId, crate::backend::api::DisappearingTimer>,
    pub right_drawer: RightDrawerMode,
    pub active_details: Option<ChatDetails>,
    people_photos: people_photos::PeoplePhotos,
    person_chats: person_chats::PersonChats,
    /// The account's synced `setting_unarchiveChats`, `None` until the phone sends it.
    pub unarchive_chats: Option<bool>,
    pub search_in_chat_query: String,
    chat_search: chat_search::ChatSearch,
    pub statuses: Vec<StatusItem>,
    pub active_status_id: Option<Arc<str>>,
    pub status_elapsed_ms: u64,
    pub status_reply: String,
    pub channels: Vec<ChannelSummary>,
    pub communities: Vec<CommunitySummary>,
    pub starred_messages: Vec<StarredMessageItem>,
    // Lifetime of the fictional Starred projection, independent of row equality.
    starred_projection_epoch: Arc<()>,
    demo_offchat_unstar: demo_offchat_unstar::State,
    pub profile_name_draft: String,
    pub profile_about_draft: String,
    pub media_viewer: Option<media_viewer::MediaViewer>,
    unlisted_chat: Option<ChatSummary>,
    pub memory_stats: MemoryStats,
    pub toast_error: Option<String>,
    pub selection: Option<Selection>,
    pub forward: Option<ForwardDraft>,
    pub edit_draft: Option<EditDraft>,
    pub drafts: Drafts,
    pub status_compose: Option<StatusCompose>,
    pub attach_previews: HashMap<ChatId, attach_preview::AttachPreview>,
    pub voice: VoiceState,
    pub camera: CameraState,
    pub library: Library,
    pub reaction_details: Option<reactions::ReactionDetails>,
    pub account: AccountState,
    pub calls: CallsModel,
    pub audio: audio_devices::AudioDevices,
    pub playback: Option<PlaybackState>,
    playback_rate_claim: Option<Arc<PlaybackRateClaim>>,
    voice_sequence: playback::VoiceSequence,
    mini_voice: Option<mini_voice::MiniVoiceSource>,
    played_notes: HashSet<Arc<str>>,
    resume_positions: HashMap<Arc<str>, u64>,
    playback_engine: PlaybackEngine,
    pub video: Option<VideoViewer>,
    video_decoder: VideoDecoder,
    video_sessions: u64,
    launcher: Arc<dyn ProcessLauncher>,
    notifier: Arc<dyn Notifier>,
    window_focused: bool,
    desktop: desktop::DesktopShell,
    pending_reads: read_receipts::PendingReads,
    timeline_snap_pending: bool,
    chat_drafts: drafts::ChatDrafts,
    drafts_dirty: bool,
    draft_generation: u64,
    drafts_written: Arc<std::sync::Mutex<u64>>,
    alerted_chats: HashMap<ChatId, ChatSummary>,
    demo_store: Option<DemoStore>,
    warm: preload::WarmChats,
    backend_session_id: u64,
    next_temp_id: u64,
    typing_sent_for: Option<ChatId>,
    pub motion: motion::Motion,
}

struct BackendEventFeed {
    session_id: u64,
    receiver: async_channel::Receiver<BackendEvent>,
}

impl Hash for BackendEventFeed {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.session_id.hash(state);
    }
}

fn backend_event_stream(
    feed: &BackendEventFeed,
) -> impl futures::Stream<Item = Message> + Send + use<> {
    let rx = feed.receiver.clone();
    futures::stream::unfold(rx, |rx| async move {
        let event = rx.recv().await.ok()?;
        Some((Message::BackendEvent(Box::new(event)), rx))
    })
}

struct PlaybackFeed(async_channel::Receiver<PlaybackEvent>);

impl Hash for PlaybackFeed {
    fn hash<H: Hasher>(&self, state: &mut H) {
        "playback".hash(state);
    }
}

fn playback_message(event: PlaybackEvent) -> Message {
    match event {
        PlaybackEvent::Progress {
            session,
            position_ms,
        } => Message::PlaybackProgress {
            session,
            position_ms,
        },
        PlaybackEvent::Finished { session } => Message::PlaybackFinished { session },
        PlaybackEvent::Failed { session, error } => Message::PlaybackFailed { session, error },
    }
}

fn playback_event_stream(
    feed: &PlaybackFeed,
) -> impl futures::Stream<Item = Message> + Send + use<> {
    futures::stream::unfold(feed.0.clone(), |rx| async move {
        let message = playback_message(rx.recv().await.ok()?);
        Some((message, rx))
    })
}

struct VideoFeed(VideoEvents);

impl Hash for VideoFeed {
    fn hash<H: Hasher>(&self, state: &mut H) {
        ("video", self.0.session()).hash(state);
    }
}

fn video_event_stream(feed: &VideoFeed) -> impl futures::Stream<Item = Message> + Send + use<> {
    use futures::StreamExt;
    feed.0
        .stream()
        .map(|event: VideoEvent| Message::Video(VideoAction::Event(event)))
}

impl AppState {
    pub fn boot(config: AppConfig) -> (Self, Task<Message>) {
        Self::boot_with_theme_override(config, None)
    }

    fn boot_with_theme_override(
        config: AppConfig,
        theme_override: Option<ThemeMode>,
    ) -> (Self, Task<Message>) {
        let preferences_mode = config.demo_mode;
        Self::boot_with_preferences_mode(config, theme_override, preferences_mode)
    }

    // Read the disposable profile through the production loader/constructor but never start
    // an account, audio device or transport in this regression fixture.
    #[cfg(test)]
    pub(crate) fn reopen_disposable_profile(config: AppConfig) -> Self {
        assert_eq!(config.demo_mode, DemoMode::DemoChats);
        Self::boot_with_preferences_mode(config, None, DemoMode::Live).0
    }

    fn boot_with_preferences_mode(
        config: AppConfig,
        theme_override: Option<ThemeMode>,
        preferences_mode: DemoMode,
    ) -> (Self, Task<Message>) {
        let initial_phone = config.phone_pair.clone().unwrap_or_default();
        let initial_pairing_tab = if config.phone_pair.is_some() {
            PairingTab::PhoneNumber
        } else {
            PairingTab::QrCode
        };

        let mut toast_error = None;
        let audio = audio_devices::AudioDevices::system(config.demo_mode, &config.data_dir);
        let backend = match config.demo_mode {
            DemoMode::Live => match BackendHandle::spawn(config.clone(), audio.router().clone()) {
                Ok(handle) => {
                    handle.send(BackendCommand::StartSession);
                    Some(handle)
                }
                Err(err) => {
                    log::error!("failed to start backend: {err}");
                    toast_error = Some(err.to_string());
                    None
                }
            },
            DemoMode::DemoChats | DemoMode::DemoPairing => None,
        };

        let preferences = match preferences_mode {
            DemoMode::Live => Preferences::load(&config.data_dir),
            DemoMode::DemoChats | DemoMode::DemoPairing => Preferences::default(),
        };

        let theme_mode = chat_settings::launch_theme(
            preferences.chats.theme,
            config.initial_theme,
            theme_override,
        );
        let mut state = Self {
            account: AccountState::from_preferences(preferences),
            selection: None,
            forward: None,
            edit_draft: None,
            drafts: Drafts::default(),
            status_compose: None,
            attach_previews: HashMap::new(),
            voice: VoiceState::default(),
            camera: CameraState::default(),
            library: Library::default(),
            reaction_details: None,
            calls: CallsModel::new(match config.demo_mode {
                DemoMode::Live => CallsMode::Live,
                DemoMode::DemoChats | DemoMode::DemoPairing => CallsMode::Demo,
            }),
            playback: None,
            playback_rate_claim: None,
            voice_sequence: Default::default(),
            mini_voice: None,
            played_notes: HashSet::new(),
            resume_positions: HashMap::new(),
            playback_engine: PlaybackEngine::system(audio.router().clone()),
            video: None,
            video_decoder: VideoDecoder::default(),
            video_sessions: 0,
            launcher: Arc::new(SystemLauncher),
            notifier: match config.demo_mode {
                DemoMode::Live => Arc::new(SystemNotifier::spawn(audio.router().clone())),
                DemoMode::DemoChats | DemoMode::DemoPairing => Arc::new(NoopNotifier),
            },
            audio,
            window_focused: true,
            desktop: desktop::DesktopShell::default(),
            pending_reads: read_receipts::PendingReads::default(),
            timeline_snap_pending: false,
            chat_drafts: match config.demo_mode {
                DemoMode::Live => drafts::ChatDrafts::load(&config.data_dir),
                DemoMode::DemoChats | DemoMode::DemoPairing => drafts::ChatDrafts::default(),
            },
            drafts_dirty: false,
            draft_generation: 0,
            drafts_written: Arc::default(),
            alerted_chats: HashMap::new(),
            config,
            backend,
            theme_mode,
            account_kind: AccountKind::default(),
            window_width: crate::desktop::window_prefs::DEFAULT_SIZE.width,
            window_height: crate::desktop::window_prefs::DEFAULT_SIZE.height,
            auth: AuthState::Initializing,
            pairing_tab: initial_pairing_tab,
            country_code: "+1".to_string(),
            phone_input: initial_phone,
            nav_tab: NavTab::Chats,
            chat_filter: ChatFilter::All,
            search_query: String::new(),
            chats: Vec::new(),
            confirmed_active_pins: None,
            chat_pin_account: None,
            chat_pin_revision: 0,
            chat_pin_requests: HashMap::new(),
            archived_count: 0,
            total_unread: 0,
            active_chat_id: None,
            messages: Vec::new(),
            has_more_local_messages: false,
            loading_older_messages: false,
            older_history_deadline: None,
            spinner_frame: 0,
            composer: TextBuffer::default(),
            composer_mode: ComposerMode::Normal,
            expression_tab: ExpressionTab::default(),
            popup: Popup::None,
            confirm: None,
            settings_page: SettingsPage::Root,
            emoji_group: 0,
            emoji_query: String::new(),
            scrolled_from_bottom: 0.0,
            unread_divider: None,
            floating_date: floating_date::FloatingDate::default(),
            quote_jump: None,
            animation_frame: 0,
            new_chat_query: String::new(),
            groups: groups::Groups::default(),
            number_lookup: None,
            security_code: None,
            pending_chat_timers: HashMap::new(),
            right_drawer: RightDrawerMode::Closed,
            active_details: None,
            people_photos: Default::default(),
            person_chats: Default::default(),
            unarchive_chats: None,
            search_in_chat_query: String::new(),
            chat_search: chat_search::ChatSearch::default(),
            statuses: Vec::new(),
            active_status_id: None,
            status_elapsed_ms: 0,
            status_reply: String::new(),
            channels: Vec::new(),
            communities: Vec::new(),
            starred_messages: Vec::new(),
            starred_projection_epoch: Arc::new(()),
            demo_offchat_unstar: Default::default(),
            profile_name_draft: String::new(),
            profile_about_draft: String::new(),
            media_viewer: None,
            unlisted_chat: None,
            memory_stats: baseline_memory_stats(0, 0),
            toast_error,
            demo_store: None,
            warm: preload::WarmChats::new(),
            backend_session_id: 1,
            next_temp_id: u64::try_from(wacore::time::now_millis()).unwrap_or(1),
            typing_sent_for: None,
            motion: motion::Motion::new(preferences.reduce_motion),
        };

        match state.config.demo_mode {
            DemoMode::DemoChats => state.init_demo_chats(),
            DemoMode::DemoPairing => state.init_demo_pairing(),
            DemoMode::Live => {}
        }

        state.refresh_local_memory_stats();
        let system_theme = if theme_override.is_some() {
            Task::none()
        } else {
            state.follow_system_theme()
        };
        (
            state,
            Task::batch([motion::read_desktop_setting(), system_theme]),
        )
    }

    fn init_demo_chats(&mut self) {
        let mut dataset = demo_seed::build_demo_dataset();
        if matches!(self.config.demo_mode, DemoMode::DemoChats) {
            dataset.store.add_received_event_preview_examples();
            dataset.store.offchat_unstar_seed = Some(Arc::new(()));
            dataset.store.archived_banner_authoritative = true;
        }
        if let AuthState::Connected {
            self_name,
            self_about,
            ..
        } = &dataset.auth
        {
            self.profile_name_draft = self_name.clone();
            self.profile_about_draft = self_about.clone();
        }
        self.auth = dataset.auth;
        self.chats = dataset.chats;
        sort_chats(&mut self.chats);
        self.recompute_chat_counters();
        self.statuses = dataset.statuses;
        self.channels = dataset.channels;
        self.communities = dataset.communities;
        self.retire_offchat_starred_projection();
        self.starred_messages = dataset.starred_messages;
        self.active_details = dataset.initial_details;
        self.demo_store = Some(dataset.store);

        let initial_chat = dataset.initial_active_chat;
        let initial_messages = dataset.initial_messages;
        let initial_has_more = dataset.initial_has_more;
        self.with_chat_window(|win| {
            win.switch_chat(Some(initial_chat.clone()));
            win.load_page(&initial_chat, initial_messages, initial_has_more, false);
        });
    }

    fn init_demo_pairing(&mut self) {
        let dataset = demo_seed::build_demo_dataset();
        self.demo_store = Some(dataset.store);
        self.auth = demo_pairing_auth(1);
        if !self.phone_input.trim().is_empty() {
            let code =
                demo_pair_code_for_phone(&format!("{}{}", self.country_code, self.phone_input));
            if let AuthState::NeedsPairing {
                pairing_code,
                pairing_code_expires_in_secs,
                ..
            } = &mut self.auth
            {
                *pairing_code = Some(code);
                *pairing_code_expires_in_secs = Some(180);
            }
        }
    }

    pub fn title(&self) -> String {
        if self.total_unread > 0 {
            format!("({}) WhatsApp", self.total_unread)
        } else {
            "WhatsApp".to_string()
        }
    }

    pub fn theme(&self) -> Theme {
        theme::iced_theme(self.theme_mode)
    }

    pub const fn is_demo_mode(&self) -> bool {
        !matches!(self.config.demo_mode, DemoMode::Live)
    }

    pub fn layout_breakpoint(&self) -> LayoutBreakpoint {
        LayoutBreakpoint::from_width(self.window_width)
    }

    pub fn is_right_drawer_overlay(&self) -> bool {
        self.layout_breakpoint().is_drawer_overlay()
    }

    pub fn is_narrow_single_pane(&self) -> bool {
        self.layout_breakpoint().is_single_pane()
    }

    pub(crate) fn shows_narrow_conversation(&self) -> bool {
        match self.nav_tab {
            NavTab::Chats | NavTab::Archived => self.active_chat_id.is_some(),
            NavTab::Channels => self.library.channel_feed.is_some(),
            NavTab::Calls
            | NavTab::Status
            | NavTab::Communities
            | NavTab::Starred
            | NavTab::Settings
            | NavTab::NewChat => false,
        }
    }

    pub fn active_chat(&self) -> Option<&ChatSummary> {
        let active = self.active_chat_id.as_ref()?;
        self.chats
            .iter()
            .find(|c| &c.id == active)
            .or_else(|| self.unlisted_active_chat())
    }

    pub fn active_status(&self) -> Option<&StatusItem> {
        let active = self.active_status_id.as_ref()?;
        self.statuses.iter().find(|s| &s.id == active)
    }

    pub fn has_unseen_status(&self) -> bool {
        self.statuses.iter().any(|status| !status.seen)
    }

    pub fn unread_channels_count(&self) -> u32 {
        self.channels
            .iter()
            .fold(0u32, |acc, ch| acc.saturating_add(ch.unread_count))
    }

    pub fn self_identity(&self) -> Option<(&str, &str, &str)> {
        if let AuthState::Connected {
            self_jid,
            self_name,
            self_about,
        } = &self.auth
        {
            Some((self_jid.as_ref(), self_name.as_str(), self_about.as_str()))
        } else {
            None
        }
    }

    fn demo_archive_scope_current(&self) -> bool {
        self.config.demo_mode == DemoMode::DemoChats
            && self.backend.is_none()
            && self.self_identity().map(|(owner, _, _)| owner) == Some(demo_seed::DEMO_SELF_JID)
    }

    fn demo_archive_rows_unique(&self) -> bool {
        let mut unique = HashSet::with_capacity(self.chats.len());
        self.chats.iter().all(|row| unique.insert(&row.id))
    }

    fn retire_demo_archive_authority(&mut self) {
        if let Some(store) = &mut self.demo_store {
            store.archived_banner_authoritative = false;
        }
    }

    fn reconcile_demo_archive_authority(&mut self) {
        if self
            .demo_store
            .as_ref()
            .is_some_and(|store| store.archived_banner_authoritative)
            && (!self.demo_archive_scope_current() || !self.demo_archive_rows_unique())
        {
            self.retire_demo_archive_authority();
        }
    }

    fn prepare_demo_archive_authority(&mut self, message: &Message) {
        self.reconcile_demo_archive_authority();
        if !self
            .demo_store
            .as_ref()
            .is_some_and(|store| store.archived_banner_authoritative)
        {
            return;
        }
        let untrusted_roster_or_read = match message {
            Message::BackendEvent(event) => match event.as_ref() {
                BackendEvent::ChatsLoaded { pin_stamp, .. } => {
                    // Match the reducer's scope rejection. A foreign page
                    // that will be discarded is not a replacement witness.
                    pin_stamp
                        .as_ref()
                        .is_none_or(|stamp| self.is_current_pin_scope(&stamp.scope))
                }
                BackendEvent::ChatUpserted(_)
                | BackendEvent::ChatRemoved(_)
                | BackendEvent::MessageUpserted(_)
                | BackendEvent::AccountRemoved => true,
                BackendEvent::MessagesLoaded {
                    chat_id, prepend, ..
                } => !*prepend && self.active_chat_id.as_ref() == Some(chat_id),
                BackendEvent::AuthChanged(auth) => !matches!(auth,
                    AuthState::Connected { self_jid, .. } if self_jid.as_ref() == demo_seed::DEMO_SELF_JID),
                BackendEvent::Feature(event) => matches!(event.as_ref(),
                    crate::backend::api::FeatureEvent::Group(crate::backend::api::GroupEvent::Created { .. })
                    if self.groups.new_group.is_some()),
                _ => false,
            },
            // An alerted snapshot can reinsert a row removed since the alert.
            Message::NotificationClicked(id) => {
                self.chats.iter().all(|row| &row.id != id) && self.alerted_chats.contains_key(id)
            }
            _ => false,
        };
        if untrusted_roster_or_read {
            self.retire_demo_archive_authority();
        }
    }

    /// A populated, offline demo owns its complete canonical roster locally.
    /// Once that authority is retired, neither equal IDs nor history keys can
    /// reestablish it. Only the populated demo initialization arms this flag.
    /// Live keeps the existing scalar rendering unchanged.
    pub(crate) fn archived_banner(&self) -> Option<ArchivedBanner> {
        if self.config.demo_mode != DemoMode::DemoChats {
            return (self.archived_count > 0).then_some(ArchivedBanner {
                display_count: Some(self.archived_count),
            });
        }
        let store = self.demo_store.as_ref()?;
        if !store.archived_banner_authoritative
            || !self.demo_archive_scope_current()
            || !self.demo_archive_rows_unique()
        {
            // The Archived pane itself does not yet implement lock eligibility
            // (#92). Unknown availability cannot safely introduce a new route.
            return None;
        }

        let mut has_archive = false;
        let mut unread = 0u32;
        for row in &self.chats {
            if !row.is_archived || row.is_locked {
                continue;
            }
            has_archive = true;
            unread = unread.saturating_add(u32::from(row.unread_count > 0));
        }
        has_archive.then_some(ArchivedBanner {
            display_count: (unread > 0).then_some(unread),
        })
    }

    /// Returns chats filtered for the current nav tab (`Chats` vs `Archived`),
    /// active filter pill (`All` / `Unread` / `Favorites` / `Groups`), and search query.
    pub fn visible_chats(&self) -> Vec<&ChatSummary> {
        let show_archived = matches!(self.nav_tab, NavTab::Archived);
        let query = self.search_query.trim().to_lowercase();

        let mut chats: Vec<_> = self
            .chats
            .iter()
            .filter(|chat| chat.is_archived == show_archived)
            .filter(|chat| show_archived || self.is_in_selected_list(&chat.id))
            .filter(|chat| {
                if show_archived {
                    return true;
                }
                match self.chat_filter {
                    ChatFilter::All => true,
                    ChatFilter::Unread => chat.unread_count > 0,
                    ChatFilter::Favorites => chat.is_favorite,
                    ChatFilter::Groups => chat.is_group,
                }
            })
            .filter(|chat| {
                if query.is_empty() {
                    return true;
                }
                chat.title.to_lowercase().contains(&query)
                    || chat.last_message_preview.to_lowercase().contains(&query)
            })
            .collect();

        if self.nav_tab == NavTab::Chats
            && self.chat_filter == ChatFilter::All
            && self.library.selected_list.is_none()
            && query.is_empty()
        {
            // Rank only this projection, never the canonical list used for paging.
            // Use the parked snapshot, not the live composer: reopening a draft
            // and editing it shouldn't move its row until leaving the chat.
            chats.sort_by_key(|chat| {
                if chat.is_pinned {
                    0
                } else if !chat.is_locked
                    && self
                        .chat_drafts
                        .get(&chat.id)
                        .is_some_and(|text| !text.trim().is_empty())
                {
                    1
                } else {
                    2
                }
            });
        }

        chats
    }

    /// Formats the active conversation header subtitle (typing/online/last seen/group members).
    pub fn active_chat_subtitle(&self) -> String {
        let Some(chat) = self.active_chat() else {
            return String::new();
        };

        match &chat.presence {
            PresenceState::Typing { sender: Some(name) } => format!("{name} is typing..."),
            PresenceState::Typing { sender: None } => "typing...".to_string(),
            PresenceState::RecordingAudio { sender: Some(name) } => {
                format!("{name} is recording audio...")
            }
            PresenceState::RecordingAudio { sender: None } => "recording audio...".to_string(),
            PresenceState::Online if !chat.is_group => "online".to_string(),
            PresenceState::LastSeen(ts) if !chat.is_group => {
                local_last_seen(*ts, wacore::time::now_secs())
            }
            _ => {
                if let Some(details) = &self.active_details
                    && details.chat_id == chat.id
                {
                    if details.is_group && !details.participants.is_empty() {
                        let names: Vec<&str> = details
                            .participants
                            .iter()
                            .take(4)
                            .map(|p| p.display_name.as_ref())
                            .collect();
                        if details.participants.len() > 4 {
                            return format!(
                                "{}, +{} more",
                                names.join(", "),
                                details.participants.len() - 4
                            );
                        }
                        return names.join(", ");
                    }
                    return details.subtitle.clone();
                }
                if chat.is_group {
                    "click here for group info".to_string()
                } else {
                    "click here for contact info".to_string()
                }
            }
        }
    }

    /// Produces display-grouped message metadata (date separators, consecutive same-sender grouping,
    /// bubble tails, and group sender labels) without copying `UiMessage`.
    pub fn grouped_messages(&self) -> Vec<MessageGroupItem<'_>> {
        let is_group = self.active_chat().is_some_and(|chat| chat.is_group);
        let now_secs = wacore::time::now_secs();
        let len = self.messages.len();
        let mut items = Vec::with_capacity(len);

        for idx in 0..len {
            let msg = &self.messages[idx];
            let prev = idx.checked_sub(1).and_then(|i| self.messages.get(i));
            let next = self.messages.get(idx + 1);

            let msg_day = timefmt::wall_clock(msg.timestamp).date();
            let prev_day = prev.map(|m| timefmt::wall_clock(m.timestamp).date());
            let date_separator = if prev_day != Some(msg_day) {
                Some(local_date_separator(msg.timestamp, now_secs))
            } else {
                None
            };

            let is_system = matches!(msg.content, MessageContent::System(_));
            let grouped_with_prev =
                !is_system && prev.is_some_and(|p| can_group_consecutive(p, msg));
            let grouped_with_next =
                !is_system && next.is_some_and(|n| can_group_consecutive(msg, n));

            let is_first_in_group = !grouped_with_prev;
            let is_last_in_group = !grouped_with_next;
            let show_tail = !is_system && is_first_in_group;
            let show_sender_name = !is_system && is_group && !msg.from_me && is_first_in_group;

            items.push(MessageGroupItem {
                message: msg,
                date_separator,
                is_first_in_group,
                is_last_in_group,
                show_sender_name,
                show_tail,
            });
        }

        items
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        self.prepare_demo_archive_authority(&message);
        self.prepare_demo_offchat_unstar(&message);
        let old_rate_view = self.playback_rate_view();
        let task = self.handle_message(message);
        self.reconcile_demo_archive_authority();
        self.reconcile_demo_offchat_scope();
        self.reconcile_demo_invite_qr();
        if old_rate_view != self.playback_rate_view() {
            self.rotate_playback_rate_claim();
        }
        self.sync_motion();
        let follow_ups: Vec<Task<Message>> = [
            self.take_timeline_snap(),
            self.take_draft_save(),
            self.take_quote_measure(),
        ]
        .into_iter()
        .flatten()
        .collect();
        if follow_ups.is_empty() {
            return task;
        }
        Task::batch(std::iter::once(task).chain(follow_ups))
    }

    fn handle_message(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::BackendEvent(event) => return self.handle_backend_event(*event),
            Message::WindowResized(width, height) => {
                self.window_width = width;
                self.window_height = height;
                self.reconcile_search_drawer_visibility();
            }
            Message::WindowFocusChanged(focused) => {
                if focused {
                    self.expire_cached_statuses(wacore::time::now_secs());
                }
                self.handle_window_focus(focused);
            }
            Message::NotificationClicked(chat_id) => {
                return self.handle_notification_click(chat_id);
            }
            Message::ToggleTheme => self.toggle_theme(),
            Message::SelectNavTab(tab) => self.handle_select_nav_tab(tab),
            Message::SelectChatFilter(filter) => {
                self.chat_filter = filter;
                self.library.selected_list = None;
                self.request_live_chats();
            }
            Message::SearchChatsChanged(query) => {
                self.search_query = query;
                self.request_live_chats();
            }
            Message::SelectChat(chat_id) => {
                self.handle_select_chat(chat_id);
                return iced::widget::operation::focus(COMPOSER_ID);
            }
            Message::CloseActiveChat => self.handle_close_active_chat(),
            Message::LoadOlderMessages => self.handle_load_older_messages(),
            Message::ComposerAction(action) => {
                if self.composer.perform(action) {
                    self.sync_typing_state();
                }
            }
            Message::SendComposerMessage => self.handle_send_composer_message(),
            Message::StartReply(quoted) => {
                self.composer_mode = ComposerMode::ReplyingTo(quoted);
                return iced::widget::operation::focus(COMPOSER_ID);
            }
            Message::ReplyPrivately(quoted) => return self.reply_privately(quoted),
            Message::CancelComposerMode => {
                self.composer_mode = ComposerMode::Normal;
                return iced::widget::operation::focus(COMPOSER_ID);
            }
            Message::TogglePopup(popup) => {
                self.popup = if self.popup == popup {
                    Popup::None
                } else {
                    popup
                };
                self.emoji_query.clear();
                self.on_popup_opened();
                if self.popup == Popup::EmojiPanel {
                    let tab = self.expression_tab;
                    return self.handle_compose(ComposeAction::ShowExpressions(tab));
                }
            }
            Message::ClosePopup => self.popup = Popup::None,
            Message::PopupAction(action) => {
                self.popup = Popup::None;
                return self.update(*action);
            }
            Message::InsertEmoji(emoji) => {
                self.composer.insert(&emoji);
                self.sync_typing_state();
            }
            Message::SelectEmojiGroup(group) => {
                self.emoji_group = group;
                self.emoji_query.clear();
            }
            Message::EmojiQueryChanged(query) => self.emoji_query = query,
            Message::CopyText(content) => return iced::clipboard::write(content),
            Message::OpenLink(url) => {
                if let Err(err) = open::that_detached(&url) {
                    self.toast_error = Some(format!("Could not open link: {err}"));
                }
            }
            Message::PickAttachment(kind) => {
                self.popup = Popup::None;
                if let Some(chat_id) = self.active_chat_id.clone() {
                    let send_as = SendAs::from(kind);
                    return Task::perform(pick_attachments(send_as), move |paths| {
                        Message::AttachmentPicked(chat_id.clone(), send_as, paths)
                    });
                }
            }
            Message::AttachmentPicked(chat_id, send_as, paths) => {
                return self.open_attach_preview(chat_id, send_as, paths);
            }
            Message::FileDropped(path) => {
                if let Some(chat_id) = self.active_chat_id.clone() {
                    return self.open_attach_preview(chat_id, SendAs::Detect, vec![path]);
                }
            }
            Message::ImagePasted(chat_id, pasted) => return self.image_pasted(chat_id, pasted),
            Message::AttachPreview(action) => return self.handle_attach_preview(action),
            Message::TimelineScrolled(from_bottom) => {
                self.note_timeline_scroll(from_bottom, Instant::now());
                self.scrolled_from_bottom = from_bottom;
                self.flush_pending_reads();
            }
            Message::Timeline(action) => self.handle_timeline_action(action, Instant::now()),
            Message::QuoteJump(action) => return self.handle_quote_jump(action),
            Message::JumpToBottom => {
                self.scrolled_from_bottom = 0.0;
                self.flush_pending_reads();
                return iced::widget::operation::snap_to(
                    TIMELINE_ID,
                    iced::widget::operation::RelativeOffset::START,
                );
            }
            Message::AnimationTick => {
                self.animation_frame = self.animation_frame.wrapping_add(1);
            }
            Message::SpinnerTick => self.handle_spinner_tick(Instant::now()),
            Message::MarkAllRead => self.handle_mark_all_read(),
            Message::OpenSettingsPage(page) => {
                let entered = self.settings_page != page;
                self.settings_page = page;
                self.on_settings_page_opened(page, entered);
            }
            Message::NewChatQueryChanged(query) => return self.new_chat_query_changed(query),
            Message::NumberLookupDue(digits) => self.number_lookup_due(digits),
            Message::StartChat(chat_id, title) => return self.open_chat_with(chat_id, title),
            Message::MessageAdmin => return self.message_admin(),
            Message::MessageAdminPicked(admin, name) => {
                self.library.dialog = None;
                return self.open_chat_with(admin, name);
            }
            Message::SendReaction { message_id, emoji } => {
                self.handle_send_reaction(message_id, emoji);
            }
            Message::RevokeMessage(message_id) => self.handle_revoke_message(message_id),
            Message::DeleteMessageForMe(message_id) => {
                self.handle_delete_message_for_me(message_id)
            }
            Message::ToggleStarMessage(message_id) => self.handle_toggle_star_message(message_id),
            Message::DemoOffChatUnstar(action) => self.handle_demo_offchat_unstar(action),
            Message::DownloadMedia(message_id) => {
                if let Some(chat_id) = self.active_chat_id.clone() {
                    self.handle_download_media(chat_id, message_id);
                }
            }
            Message::TogglePlayback(message_id) => self.handle_toggle_playback(message_id),
            Message::MiniVoice(action) => self.handle_mini_voice(action),
            Message::SeekVoiceNote(message_id, fraction) => {
                self.seek_voice_note(message_id, fraction);
            }
            Message::CyclePlaybackSpeed(claim) => self.handle_cycle_playback_speed(claim),
            Message::PlaybackProgress {
                session,
                position_ms,
            } => self.handle_playback_progress(session, position_ms),
            Message::PlaybackFinished { session } => self.handle_playback_finished(session),
            Message::PlaybackFailed { session, error } => {
                self.handle_playback_failed(session, error);
            }
            Message::OpenLightbox(path) => self.open_lightbox(path),
            Message::MediaViewer(action) => return self.handle_media_viewer(action),
            Message::Video(action) => self.handle_video(action),
            Message::MediaHub(action) => return self.handle_media_hub(action),
            Message::ToggleRightDrawer(mode) => self.handle_toggle_right_drawer(mode),
            Message::SwitchSecurityCode => self.switch_security_code(),
            Message::SetChatTimer(chat_id, timer) => self.set_chat_timer(chat_id, timer),
            Message::SearchInChatChanged(query) => self.handle_search_in_chat_changed(query),
            Message::SubmitSearchInChat => self.handle_submit_search_in_chat(),
            Message::TogglePinChat(chat_id) => return self.handle_toggle_pin_chat(chat_id),
            Message::ToggleMuteChat(chat_id) => self.toggle_mute_chat(chat_id),
            Message::Mute(action) => self.handle_mute(action),
            Message::Groups(action) => return self.handle_group(action),
            Message::ChatSettings(action) => return self.handle_chat_settings(action),
            Message::Reactions(action) => self.handle_reactions(action),
            Message::ToggleArchiveChat(chat_id) => self.handle_toggle_archive_chat(chat_id),
            Message::ToggleBlockChat(chat_id) => self.handle_toggle_block_chat(chat_id),
            Message::ToggleMarkUnread(chat_id) => self.handle_toggle_mark_unread(chat_id),
            Message::ToggleFavoriteChat(chat_id) => self.handle_toggle_favorite_chat(chat_id),
            Message::RequestConfirm(confirmation) => self.confirm = Some(confirmation),
            Message::CancelConfirm => self.confirm = None,
            Message::Confirm => {
                if let Some(confirmation) = self.confirm.take() {
                    return self.update(match confirmation {
                        Confirmation::ClearChat(chat_id) => Message::ClearChat(chat_id),
                        Confirmation::DeleteChat(chat_id) => Message::DeleteChat(chat_id),
                        Confirmation::BlockChat(chat_id) => Message::ToggleBlockChat(chat_id),
                        Confirmation::LeaveGroup(chat_id) => Message::LeaveGroup(chat_id),
                        Confirmation::DeleteList(id) => Message::Chats(ChatsAction::DeleteList(id)),
                        Confirmation::Logout => Message::Logout,
                    });
                }
            }
            Message::ClearChat(chat_id) => self.handle_clear_chat(chat_id),
            Message::DeleteChat(chat_id) => self.handle_delete_chat(chat_id),
            Message::LeaveGroup(chat_id) => self.handle_leave_group(chat_id),
            Message::SelectPairingTab(tab) => self.handle_select_pairing_tab(tab),
            Message::CountryCodeChanged(code) => {
                self.country_code = code;
                self.clear_phone_error();
            }
            Message::PhoneNumberChanged(phone) => {
                self.phone_input = phone;
                self.clear_phone_error();
            }
            Message::ToggleStayLoggedIn(stay) => {
                if let AuthState::NeedsPairing { stay_logged_in, .. } = &mut self.auth {
                    *stay_logged_in = stay;
                }
            }
            Message::SubmitPhonePair => self.handle_submit_phone_pair(),
            Message::RefreshQrCode => self.handle_refresh_qr_code(),
            Message::ReconnectSession => {
                if !matches!(self.auth, AuthState::Connecting) {
                    self.send_backend(BackendCommand::Reconnect);
                }
            }
            Message::SelectStatus(status_id) => {
                self.expire_cached_statuses(wacore::time::now_secs());
                if self.statuses.iter().any(|status| status.id == status_id) {
                    self.show_status(Some(status_id));
                }
            }
            Message::CloseStatusViewer => self.show_status(None),
            Message::StatusReplyChanged(reply) => self.status_reply = reply,
            Message::SendStatusReply => {
                self.expire_cached_statuses(wacore::time::now_secs());
                self.send_status_reply();
            }
            Message::StatusTick => {
                if self.active_status_id.is_none() || !self.status_reply.is_empty() {
                    return Task::none();
                }
                self.status_elapsed_ms += STATUS_TICK_MS;
                if self.status_elapsed_ms >= STATUS_DURATION_MS {
                    self.expire_cached_statuses(wacore::time::now_secs());
                    if self.active_status_id.is_some() {
                        let next = self.adjacent_status(1);
                        self.show_status(next);
                    }
                }
            }
            Message::ExpireStatuses(now_secs) => self.expire_cached_statuses(now_secs),
            Message::EscapePressed => return self.dismiss_topmost(),
            Message::UpdateProfileNameInput(name) => {
                self.profile_name_draft = name;
            }
            Message::SaveProfileName => self.handle_save_profile_name(),
            Message::UpdateProfileAboutInput(about) => {
                self.profile_about_draft = about;
            }
            Message::SaveProfileAbout => self.handle_save_profile_about(),
            Message::RefreshMemoryStats => {
                self.refresh_local_memory_stats();
                self.send_backend(BackendCommand::RequestMemoryStats);
            }
            Message::DismissToast => {
                self.toast_error = None;
            }
            Message::Logout => self.handle_logout(),
            Message::Selection(action) => return self.handle_selection(action),
            Message::Forward(action) => return self.handle_forward(action),
            Message::Edit(action) => return self.handle_edit(action),
            Message::Compose(action) => return self.handle_compose(action),
            Message::Capture(action) => return self.handle_capture(action),
            Message::Chats(action) => return self.handle_chats(action),
            Message::Updates(action) => return self.handle_updates(action),
            Message::Account(action) => return self.handle_account(action),
            Message::Shortcut(shortcut) => return self.handle_shortcut(shortcut),
            Message::Calls(action) => self.handle_calls(action),
            Message::AudioDevices(action) => return self.handle_audio_devices(action),
            Message::Desktop(action) => return self.handle_desktop(action),
            Message::Motion(action) => self.handle_motion(action),
        }
        Task::none()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subs = Vec::with_capacity(3);
        subs.push(
            iced::window::resize_events()
                .map(|(_id, size)| Message::WindowResized(size.width, size.height)),
        );
        subs.push(iced::event::listen_with(
            |event, _status, _window| match event {
                iced::Event::Window(iced::window::Event::Focused) => {
                    Some(Message::WindowFocusChanged(true))
                }
                iced::Event::Window(iced::window::Event::Unfocused) => {
                    Some(Message::WindowFocusChanged(false))
                }
                iced::Event::Window(iced::window::Event::FileDropped(path)) => {
                    Some(Message::FileDropped(path))
                }
                _ => None,
            },
        ));
        subs.push(Subscription::run_with(
            NotificationClicks(self.notifier.clicks()),
            notification_click_stream,
        ));
        subs.push(
            iced::time::every(Duration::from_secs(MEMORY_POLL_INTERVAL_SECS))
                .map(|_| Message::RefreshMemoryStats),
        );
        if self.active_status_id.is_some() {
            subs.push(
                iced::time::every(Duration::from_millis(STATUS_TICK_MS))
                    .map(|_| Message::StatusTick),
            );
        }
        subs.push(self.status_expiry_subscription());
        subs.push(iced::event::listen_with(shortcuts::from_event));
        if self.new_contact_field_navigation() {
            subs.push(iced::event::listen_with(chats::contact_tab_event));
        }
        subs.extend(self.desktop_subscriptions());
        subs.extend(self.call_ticks());
        subs.extend(self.audio_device_subscriptions());
        if self.is_recording_voice() {
            subs.push(
                iced::time::every(Duration::from_secs(1))
                    .map(|_| Message::Capture(CaptureAction::Tick)),
            );
        }
        if self.is_peer_typing() {
            subs.push(
                iced::time::every(Duration::from_millis(TYPING_FRAME_MS))
                    .map(|_| Message::AnimationTick),
            );
        }
        subs.extend(self.quote_jump_frames());
        if self.media_hub_refresh_due() {
            subs.push(
                iced::time::every(media_hub::REFRESH_DELAY)
                    .map(|_| Message::MediaHub(media_hub::HubAction::RefreshDue)),
            );
        }
        if self.floating_date.is_counting_down() {
            subs.push(
                iced::time::every(floating_date::FLOATING_DATE_POLL)
                    .map(|_| Message::Timeline(floating_date::TimelineAction::Tick)),
            );
        }
        if self.loading_older_messages
            || self.has_media_upload_in_flight()
            || !self.pending_chat_timers.is_empty()
        {
            subs.push(
                iced::time::every(Duration::from_millis(SPINNER_FRAME_MS))
                    .map(|_| Message::SpinnerTick),
            );
        }
        if self.playback.is_some() || self.video_audio_active() {
            subs.push(Subscription::run_with(
                PlaybackFeed(self.playback_engine.events()),
                playback_event_stream,
            ));
        }
        if let Some(events) = self.video_events() {
            subs.push(Subscription::run_with(
                VideoFeed(events),
                video_event_stream,
            ));
        }
        if let Some(backend) = &self.backend {
            let feed = BackendEventFeed {
                session_id: self.backend_session_id,
                receiver: backend.event_receiver(),
            };
            subs.push(Subscription::run_with(feed, backend_event_stream));
        }
        subs.extend(self.motion_frames());
        Subscription::batch(subs)
    }

    fn send_backend(&self, command: BackendCommand) {
        if let Some(backend) = &self.backend {
            backend.send(command);
        }
    }

    fn with_chat_window<R>(&mut self, f: impl FnOnce(&mut ChatWindow) -> R) -> R {
        let mut window = ChatWindow::from_parts(
            self.active_chat_id.clone(),
            std::mem::take(&mut self.messages),
            self.has_more_local_messages,
            self.loading_older_messages,
        );
        let result = f(&mut window);
        let (chat_id, messages, has_more_local, loading_older) = window.into_parts();
        self.active_chat_id = chat_id;
        self.messages = messages;
        self.has_more_local_messages = has_more_local;
        self.loading_older_messages = loading_older;
        result
    }

    fn refresh_local_memory_stats(&mut self) {
        let (vm_rss_kib, rss_anon_kib, rss_file_kib) = sample_process_memory();
        self.memory_stats.vm_rss_kib = vm_rss_kib;
        self.memory_stats.rss_anon_kib = rss_anon_kib;
        self.memory_stats.rss_file_kib = rss_file_kib;
        self.memory_stats.ui_cached_messages = self.messages.len();
        self.memory_stats.ui_cached_chats = self.chats.len();
        if self.memory_stats.media_lru_budget_bytes == 0 {
            self.memory_stats.media_lru_budget_bytes = crate::model::MEDIA_LRU_BUDGET_BYTES;
        }
    }

    fn recompute_chat_counters(&mut self) {
        let mut archived = 0u32;
        let mut unread = 0u32;
        for chat in &self.chats {
            if chat.is_archived {
                archived = archived.saturating_add(1);
            } else if chat.unread_count > 0 {
                unread = unread.saturating_add(1);
            }
        }
        self.archived_count = archived;
        self.total_unread = unread;
    }

    fn request_live_chats(&self) {
        if self.is_demo_mode() {
            return;
        }
        self.send_backend(BackendCommand::LoadChats {
            filter: self.chat_filter,
            search: self.search_query.clone(),
            include_archived: matches!(self.nav_tab, NavTab::Archived),
            limit: CHAT_PAGE_SIZE,
            offset: 0,
        });
    }

    fn stop_typing_if_needed(&mut self) {
        if let Some(chat_id) = self.typing_sent_for.take() {
            self.send_backend(BackendCommand::SendChatState {
                chat_id,
                composing: false,
            });
        }
    }

    fn next_optimistic_id(&mut self) -> Arc<str> {
        self.next_temp_id = self.next_temp_id.saturating_add(1);
        crate::model::optimistic_id(self.next_temp_id)
    }

    fn upsert_status(&mut self, incoming: StatusItem) {
        let Some(index) = self.statuses.iter().position(|s| s.id == incoming.id) else {
            let at = self
                .statuses
                .iter()
                .position(|s| s.timestamp < incoming.timestamp)
                .unwrap_or(self.statuses.len());
            self.statuses.insert(at, incoming);
            return;
        };
        let seen = self.statuses[index].seen || incoming.seen;
        self.statuses[index] = StatusItem { seen, ..incoming };
    }

    fn replace_statuses(&mut self, loaded: Vec<StatusItem>) {
        let previous = std::mem::take(&mut self.statuses);
        self.statuses = loaded
            .into_iter()
            .map(|status| {
                let seen = status.seen || previous.iter().any(|p| p.id == status.id && p.seen);
                StatusItem { seen, ..status }
            })
            .collect();
    }

    fn show_status(&mut self, status_id: Option<Arc<str>>) {
        let newly_seen = self
            .statuses
            .iter_mut()
            // Media cannot be shown here yet, so its author must not be told it was viewed.
            .find(|status| {
                Some(&status.id) == status_id.as_ref() && !status.seen && !status.has_media
            })
            .map(|status| {
                status.seen = true;
                (status.id.clone(), status.author_jid.clone())
            });
        if let Some((status_id, author_jid)) = newly_seen {
            self.send_backend(BackendCommand::MarkStatusSeen {
                status_id,
                author_jid,
            });
        }
        self.active_status_id = status_id;
        self.status_elapsed_ms = 0;
        self.status_reply.clear();
    }

    /// The status `step` places away from the one on screen, if there is one.
    pub fn adjacent_status(&self, step: isize) -> Option<Arc<str>> {
        let current = self.active_status_id.as_ref()?;
        let index = self.statuses.iter().position(|s| &s.id == current)?;
        self.statuses
            .get(index.checked_add_signed(step)?)
            .map(|status| status.id.clone())
    }

    pub fn status_progress(&self) -> f32 {
        self.status_elapsed_ms as f32 / STATUS_DURATION_MS as f32
    }

    /// Whether something that takes keyboard input sits above the conversation.
    fn has_modal(&self) -> bool {
        self.popup != Popup::None || self.has_non_popup_modal()
    }

    fn has_non_popup_modal(&self) -> bool {
        self.confirm.is_some()
            || self.selection.is_some()
            || self.forward.is_some()
            || self.edit_draft.is_some()
            || self.drafts.poll.is_some()
            || self.drafts.event.is_some()
            || self.drafts.contacts.is_some()
            || self.drafts.contact_form.is_some()
            || self.status_compose.is_some()
            || self.library.dialog.is_some()
            || self.camera != CameraState::Idle
            || self.media_viewer.is_some()
            || self.video.is_some()
            || self.active_status_id.is_some()
            || self.library.media_hub.is_some()
    }

    fn dismiss_topmost(&mut self) -> Task<Message> {
        if self.popup != Popup::None {
            let restore_composer = self.popup == Popup::EmojiPanel && self.active_chat_id.is_some();
            self.popup = Popup::None;
            return if restore_composer {
                iced::widget::operation::focus(COMPOSER_ID)
            } else {
                Task::none()
            };
        }
        if self.media_viewer.is_none() && self.video.is_none() && self.library.media_hub.is_some() {
            self.dismiss_media_hub();
        } else if self.confirm.is_some() {
            self.confirm = None;
        } else if self.dismiss_group_layer() || self.dismiss_demo_invite_qr() {
        } else if let Some(selection) = self.selection.as_mut().filter(|s| s.confirm_delete) {
            selection.confirm_delete = false;
        } else if self.library.dialog.is_some() {
            self.library.dialog = None;
        } else if self.forward.is_some() {
            self.forward = None;
        } else if self.edit_draft.is_some() {
            if self.active_chat_id.is_some() {
                return self.handle_edit(EditAction::Cancel);
            }
            self.edit_draft = None;
        } else if self.drafts.contacts.is_some()
            && self.drafts.contact_form.is_none()
            && self.active_chat_id.is_some()
        {
            return self.handle_compose(ComposeAction::Cancel);
        } else if self.drafts.poll.is_some()
            || self.drafts.event.is_some()
            || self.drafts.contacts.is_some()
            || self.drafts.contact_form.is_some()
        {
            self.drafts = Drafts::default();
        } else if self.status_compose.is_some() {
            self.status_compose = None;
        } else if self.camera != CameraState::Idle {
            self.release_capture();
        } else if self.dismiss_attach_preview() {
        } else if self.has_voice_draft() {
            self.cancel_voice();
        } else if self.selection.is_some() {
            self.selection = None;
        } else if self.dismiss_media_viewer() {
        } else if self.video.is_some() {
            self.close_video();
        } else if self.active_status_id.is_some() {
            self.show_status(None);
        } else if self.library.channel_preview.is_some() {
            self.library.channel_preview = None;
        } else if self.nav_tab == NavTab::Channels && self.library.channel_feed.is_some() {
            self.library.channel_feed = None;
        } else if self.dismiss_demo_offchat_unstar() {
            // The inline demo disclosure is above the underlying conversation.
        } else if matches!(self.composer_mode, ComposerMode::ReplyingTo(_)) {
            self.composer_mode = ComposerMode::Normal;
        } else if self.right_drawer == RightDrawerMode::SearchInChat {
            self.handle_toggle_right_drawer(RightDrawerMode::SearchInChat);
        } else if self.right_drawer != RightDrawerMode::Closed {
            self.set_right_drawer(RightDrawerMode::Closed);
        } else if self.active_chat_id.is_some() {
            self.handle_close_active_chat();
        }
        Task::none()
    }

    /// Drops state that belongs to the conversation being left.
    fn reset_chat_scoped_features(&mut self) {
        self.rotate_playback_rate_claim();
        self.voice_sequence.disarm();
        self.selection = None;
        self.forward = None;
        self.edit_draft = None;
        self.drafts = Drafts::default();
        self.library.media_index = None;
        self.close_group_layers();
        if matches!(
            self.right_drawer,
            RightDrawerMode::Media
                | RightDrawerMode::Encryption
                | RightDrawerMode::Disappearing
                | RightDrawerMode::GroupInvite
                | RightDrawerMode::GroupPermissions
        ) {
            self.set_right_drawer(RightDrawerMode::ChatInfo);
        }
        self.release_capture();
        self.close_video();
    }

    pub fn is_peer_typing(&self) -> bool {
        self.active_chat()
            .is_some_and(|chat| matches!(chat.presence, PresenceState::Typing { .. }))
    }

    fn handle_mark_all_read(&mut self) {
        let unread: Vec<ChatId> = self
            .chats
            .iter()
            .filter(|chat| chat.unread_count > 0)
            .map(|chat| chat.id.clone())
            .collect();
        for chat_id in unread {
            self.handle_toggle_mark_unread(chat_id);
        }
    }

    fn self_sender(&self) -> (Arc<str>, Arc<str>) {
        match &self.auth {
            AuthState::Connected {
                self_jid,
                self_name,
                ..
            } => (Arc::clone(self_jid), Arc::from(self_name.as_str())),
            _ => (Arc::from("me"), Arc::from("You")),
        }
    }

    fn handle_select_nav_tab(&mut self, tab: NavTab) {
        if tab != self.nav_tab {
            self.voice_sequence.disarm();
        }
        self.retire_offchat_starred_projection();
        self.nav_tab = tab;
        self.popup = Popup::None;
        self.settings_page = SettingsPage::Root;
        self.new_chat_query.clear();
        if matches!(
            tab,
            NavTab::Calls
                | NavTab::Status
                | NavTab::Channels
                | NavTab::Communities
                | NavTab::Settings
        ) {
            self.set_right_drawer(RightDrawerMode::Closed);
        }
        self.reconcile_search_drawer_visibility();
        match tab {
            NavTab::Chats | NavTab::Archived => self.request_live_chats(),
            NavTab::Starred => {
                if let Some(store) = &self.demo_store {
                    self.starred_messages = store.collect_starred(&self.chats);
                } else {
                    self.send_backend(BackendCommand::LoadStarredMessages);
                }
            }
            NavTab::Channels => {
                self.send_backend(BackendCommand::LoadChannels);
            }
            NavTab::Communities => {
                self.send_backend(BackendCommand::LoadCommunities);
            }
            NavTab::Settings => {
                self.refresh_local_memory_stats();
                self.send_backend(BackendCommand::RequestMemoryStats);
            }
            NavTab::NewChat => {
                self.groups.new_group = None;
                self.load_contacts();
            }
            NavTab::Status => self.expire_cached_statuses(wacore::time::now_secs()),
            NavTab::Calls => {}
        }
    }

    fn handle_select_chat(&mut self, chat_id: ChatId) {
        // The hub shows every chat, so what was opened from it must not outlive it:
        // the viewer would offer to reply into the chat being selected.
        if self.library.media_hub.take().is_some() {
            self.media_viewer = None;
            self.close_video();
        }
        self.notifier.close_chat(&chat_id);
        let same_chat = self.active_chat_id.as_ref() == Some(&chat_id);
        self.stop_typing_if_needed();

        if !same_chat {
            self.keep_draft();
            self.stash_open_chat();
            self.reset_chat_scoped_features();
            self.with_chat_window(|win| win.switch_chat(Some(chat_id.clone())));
            self.show_warm_chat(&chat_id);
            self.restore_draft(&chat_id);
            self.composer_mode = ComposerMode::Normal;
            self.popup = Popup::None;
            self.confirm = None;
            self.reset_timeline_for_new_chat();
            self.clear_search_in_chat();
            self.active_details = None;
            self.media_viewer = None;
        }

        let unread = self
            .chats
            .iter_mut()
            .find(|c| c.id == chat_id)
            .map_or(0, |chat| {
                if chat.is_archived && !matches!(self.nav_tab, NavTab::Archived) {
                    self.nav_tab = NavTab::Archived;
                } else if !chat.is_archived
                    && !matches!(self.nav_tab, NavTab::Chats | NavTab::Archived)
                {
                    self.nav_tab = NavTab::Chats;
                }
                std::mem::take(&mut chat.unread_count)
            });
        self.recompute_chat_counters();
        self.note_chat_opened(&chat_id, unread);

        if let Some(store) = &self.demo_store {
            let (page, has_more) = store.initial_page(&chat_id);
            let details = store.details_by_chat.get(&chat_id).cloned();
            self.with_chat_window(|win| {
                win.load_page(&chat_id, page, has_more, false);
            });
            self.active_details = details;
            self.report_unread_on_open(chat_id);
            self.refresh_local_memory_stats();
            return;
        }

        self.send_backend(BackendCommand::LoadMessages {
            chat_id: chat_id.clone(),
            before: None,
            limit: ACTIVE_MESSAGE_WINDOW_LIMIT,
        });
        self.send_backend(BackendCommand::LoadChatDetails {
            chat_id: chat_id.clone(),
        });
        self.request_current_block(chat_id.clone());
        self.send_backend(BackendCommand::SubscribePresence {
            chat_id: chat_id.clone(),
        });
        if unread > 0 {
            self.send_backend(BackendCommand::MarkChatRead {
                chat_id,
                message_ids: Vec::new(),
            });
        }
        self.refresh_local_memory_stats();
    }

    fn handle_close_active_chat(&mut self) {
        self.stop_typing_if_needed();
        self.keep_draft();
        self.stash_open_chat();
        self.reset_chat_scoped_features();
        self.with_chat_window(|win| win.switch_chat(None));
        self.composer.clear();
        self.composer_mode = ComposerMode::Normal;
        self.popup = Popup::None;
        self.confirm = None;
        self.reset_timeline_for_new_chat();
        self.set_right_drawer(RightDrawerMode::Closed);
        self.active_details = None;
        self.clear_search_in_chat();
        self.media_viewer = None;
        self.refresh_local_memory_stats();
    }

    fn handle_load_older_messages(&mut self) {
        if self.loading_older_messages {
            return;
        }
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        let oldest = self.messages.first().map(MessagePageCursor::from);

        if let Some(store) = &self.demo_store {
            let Some(oldest) = oldest else {
                return;
            };
            let (older, has_more) = store.older_page(&chat_id, &oldest, OLDER_HISTORY_PAGE_SIZE);
            self.with_chat_window(|win| {
                win.load_page(&chat_id, older, has_more, true);
            });
            self.refresh_local_memory_stats();
            return;
        }

        self.loading_older_messages = true;
        self.older_history_deadline = None;
        if self.has_more_local_messages {
            self.send_backend(BackendCommand::LoadMessages {
                chat_id,
                before: oldest,
                limit: OLDER_HISTORY_PAGE_SIZE,
            });
        } else if let Some(oldest) = oldest {
            self.older_history_deadline = Some(Instant::now() + OLDER_HISTORY_TIMEOUT);
            self.send_backend(BackendCommand::FetchOlderHistory {
                chat_id,
                oldest_msg_id: oldest.message_id,
                oldest_ts: oldest.timestamp,
                count: OLDER_HISTORY_PAGE_SIZE as u32,
            });
        } else {
            self.loading_older_messages = false;
        }
    }

    pub fn can_ask_phone_for_older_messages(&self) -> bool {
        !self.is_demo_mode() && !self.messages.is_empty()
    }

    fn handle_spinner_tick(&mut self, now: Instant) {
        self.spinner_frame = self.spinner_frame.wrapping_add(1);
        if self
            .older_history_deadline
            .is_some_and(|deadline| now >= deadline)
        {
            self.older_history_deadline = None;
            self.loading_older_messages = false;
        }
    }

    fn sync_typing_state(&mut self) {
        if self.is_demo_mode() {
            return;
        }
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        let is_typing = !self.composer.text().trim().is_empty();
        if is_typing && self.typing_sent_for.as_ref() != Some(&chat_id) {
            self.stop_typing_if_needed();
            self.typing_sent_for = Some(chat_id.clone());
            self.send_backend(BackendCommand::SendChatState {
                chat_id,
                composing: true,
            });
        } else if !is_typing && self.typing_sent_for.as_ref() == Some(&chat_id) {
            self.stop_typing_if_needed();
        }
    }

    fn handle_send_composer_message(&mut self) {
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        let text = self.composer.text().trim().to_string();
        if text.is_empty() {
            return;
        }

        let reply_to = match std::mem::take(&mut self.composer_mode) {
            ComposerMode::ReplyingTo(quoted) => Some(quoted),
            ComposerMode::Normal => None,
        };
        self.composer.clear();
        self.keep_draft();
        self.popup = Popup::None;
        self.stop_typing_if_needed();
        self.send_text_message(chat_id, text, reply_to);
    }

    fn send_text_message(
        &mut self,
        chat_id: ChatId,
        text: String,
        reply_to: Option<QuotedMessage>,
    ) {
        let (sender_jid, sender_name) = self.self_sender();

        let is_demo = self.demo_store.is_some();
        let msg_id = if let Some(store) = &mut self.demo_store {
            store.next_message_id()
        } else {
            self.next_optimistic_id()
        };
        let now = wacore::time::now_secs();
        let receipt = if is_demo {
            ReceiptStatus::Delivered
        } else {
            ReceiptStatus::Pending
        };

        let ui_msg = UiMessage {
            id: Arc::clone(&msg_id),
            chat_id: chat_id.clone(),
            sender_color_idx: avatar_color_index_for(sender_jid.as_ref()),
            sender_jid,
            sender_name,
            from_me: true,
            timestamp: now,
            content: MessageContent::Text(text.clone()),
            receipt,
            is_edited: false,
            is_starred: false,
            is_forwarded: false,
            quoted: reply_to.clone(),
            reactions: Vec::new(),
        };

        self.with_chat_window(|win| {
            win.upsert_message(ui_msg.clone());
        });

        if let Some(store) = &mut self.demo_store {
            store
                .messages_by_chat
                .entry(chat_id.clone())
                .or_default()
                .push(ui_msg);
        }

        self.list_unlisted_chat(&chat_id);
        if let Some(chat) = self.chats.iter_mut().find(|c| c.id == chat_id) {
            chat.last_message_preview = if chat.is_group {
                format!("You: {text}")
            } else {
                text.clone()
            };
            chat.last_message_ts = now;
            chat.last_message_from_me = true;
            chat.last_message_receipt = Some(receipt);
            chat.last_message_media_tag = None;
        }
        sort_chats(&mut self.chats);
        self.refresh_local_memory_stats();

        if !is_demo {
            self.send_backend(BackendCommand::SendText {
                chat_id,
                text,
                reply_to,
                temp_id: msg_id,
            });
        }
    }

    fn handle_send_reaction(&mut self, message_id: Arc<str>, emoji: String) {
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        let target_meta = self
            .messages
            .iter()
            .find(|m| m.id == message_id)
            .map(|m| (Arc::clone(&m.sender_jid), m.from_me));

        self.change_reactions(&message_id, |win| {
            win.toggle_local_reaction(&chat_id, message_id.as_ref(), &emoji);
        });

        if let Some(store) = &mut self.demo_store {
            if let Some(list) = store.messages_by_chat.get_mut(&chat_id)
                && let Some(msg) = list.iter_mut().find(|m| m.id == message_id)
            {
                apply_local_reaction(&mut msg.reactions, &emoji);
            }
            self.sync_demo_starred();
            return;
        }

        if let Some((sender_jid, from_me)) = target_meta {
            self.send_backend(BackendCommand::SendReaction {
                chat_id,
                message_id,
                sender_jid,
                from_me,
                emoji,
            });
        }
    }

    fn handle_revoke_message(&mut self, message_id: Arc<str>) {
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        let target_meta = self
            .messages
            .iter()
            .find(|m| m.id == message_id)
            .map(|m| (Arc::clone(&m.sender_jid), m.from_me));

        self.stop_mini_voice_in(&chat_id, Some(&message_id));
        self.with_chat_window(|win| {
            win.patch_revoke(&chat_id, message_id.as_ref());
        });

        if let Some(store) = &mut self.demo_store {
            if let Some(list) = store.messages_by_chat.get_mut(&chat_id)
                && let Some(msg) = list.iter_mut().find(|m| m.id == message_id)
            {
                msg.content = MessageContent::Revoked;
                msg.reactions.clear();
                msg.quoted = None;
                msg.is_edited = false;
                msg.is_starred = false;
            }
            self.sync_demo_chat_summary_from_tail(&chat_id);
            self.sync_demo_starred();
            return;
        }

        if let Some((sender_jid, from_me)) = target_meta {
            self.send_backend(BackendCommand::RevokeMessage {
                chat_id,
                message_id,
                sender_jid,
                from_me,
            });
        }
    }

    fn handle_delete_message_for_me(&mut self, message_id: Arc<str>) {
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        let Some((sender_jid, from_me)) = self
            .messages
            .iter()
            .find(|m| m.id == message_id)
            .map(|m| (Arc::clone(&m.sender_jid), m.from_me))
        else {
            return;
        };

        self.stop_mini_voice_in(&chat_id, Some(&message_id));
        self.with_chat_window(|win| {
            win.remove_message(&chat_id, message_id.as_ref());
        });
        self.refresh_local_memory_stats();

        if let Some(store) = &mut self.demo_store {
            if let Some(list) = store.messages_by_chat.get_mut(&chat_id) {
                list.retain(|m| m.id != message_id);
            }
            self.sync_demo_chat_summary_from_tail(&chat_id);
            self.sync_demo_starred();
            return;
        }

        self.send_backend(BackendCommand::DeleteMessageForMe {
            chat_id,
            message_id,
            from_me,
            sender_jid,
        });
    }

    fn handle_toggle_star_message(&mut self, message_id: Arc<str>) {
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        let Some((sender_jid, from_me, next_starred)) = self
            .messages
            .iter()
            .find(|m| m.id == message_id)
            .map(|m| (Arc::clone(&m.sender_jid), m.from_me, !m.is_starred))
        else {
            return;
        };

        self.with_chat_window(|win| {
            win.patch_star(&chat_id, message_id.as_ref(), next_starred);
        });

        if let Some(store) = &mut self.demo_store {
            if let Some(list) = store.messages_by_chat.get_mut(&chat_id)
                && let Some(msg) = list.iter_mut().find(|m| m.id == message_id)
            {
                msg.is_starred = next_starred;
            }
            let starred_count = store.messages_by_chat.get(&chat_id).map_or(0, |msgs| {
                msgs.iter().filter(|m| m.is_starred).count() as u32
            });
            if let Some(details) = store.details_by_chat.get_mut(&chat_id) {
                details.starred_count = starred_count;
            }
            if let Some(details) = &mut self.active_details
                && details.chat_id == chat_id
            {
                details.starred_count = starred_count;
            }
            self.sync_demo_starred();
            return;
        }

        self.send_backend(BackendCommand::ToggleStar {
            chat_id,
            message_id,
            sender_jid,
            from_me,
            starred: next_starred,
        });
    }

    fn handle_download_media(&mut self, chat_id: ChatId, message_id: Arc<str>) {
        if let Some(store) = &mut self.demo_store {
            if let Some(msg) = self
                .messages
                .iter_mut()
                .find(|m| m.chat_id == chat_id && m.id == message_id)
                && let MessageContent::Media { attachment, .. } = &mut msg.content
            {
                attachment.download_state = MediaDownloadState::Ready;
            }
            if let Some(list) = store.messages_by_chat.get_mut(&chat_id)
                && let Some(msg) = list.iter_mut().find(|m| m.id == message_id)
                && let MessageContent::Media { attachment, .. } = &mut msg.content
            {
                attachment.download_state = MediaDownloadState::Ready;
            }
            return;
        }

        let command = BackendCommand::DownloadMedia {
            chat_id: chat_id.clone(),
            message_id: Arc::clone(&message_id),
        };
        // A command rejected before reaching the bridge cannot produce MediaFailed.
        if !self
            .backend
            .as_ref()
            .is_some_and(|backend| backend.try_send(command))
        {
            let error = "Couldn't start the download. Try again.";
            self.media_hub_download_failed(&chat_id, message_id.as_ref(), error);
            self.toast_error = Some(error.into());
            return;
        }
        self.with_chat_window(|win| {
            win.patch_media_downloading(&chat_id, message_id.as_ref());
        });
    }

    fn clear_search_in_chat(&mut self) {
        self.search_in_chat_query.clear();
        self.chat_search.clear();
    }

    fn search_has_visible_pane(&self) -> bool {
        use crate::views::geometry::{ShellBreakpoint, breakpoint_for_width};

        breakpoint_for_width(self.window_width) != ShellBreakpoint::Narrow
            || self.shows_narrow_conversation()
    }

    fn reconcile_search_drawer_visibility(&mut self) {
        if self.right_drawer == RightDrawerMode::SearchInChat && !self.search_has_visible_pane() {
            self.set_right_drawer(RightDrawerMode::Closed);
        }
    }

    fn set_right_drawer(&mut self, mode: RightDrawerMode) {
        if mode == RightDrawerMode::SearchInChat && !self.search_has_visible_pane() {
            return;
        }
        if self.right_drawer == RightDrawerMode::SearchInChat
            && mode != RightDrawerMode::SearchInChat
        {
            self.clear_search_in_chat();
        }
        self.right_drawer = mode;
    }

    fn handle_toggle_right_drawer(&mut self, mode: RightDrawerMode) {
        if self.right_drawer == mode {
            self.set_right_drawer(RightDrawerMode::Closed);
            return;
        }
        self.set_right_drawer(mode);
        if mode == RightDrawerMode::ChatInfo
            && let Some(chat) = self.active_chat_id.clone()
        {
            self.request_current_block(chat);
        }
        if matches!(mode, RightDrawerMode::Encryption) {
            self.request_security_code();
        }
        if matches!(mode, RightDrawerMode::ChatInfo)
            && self.active_details.is_none()
            && let Some(chat_id) = self.active_chat_id.clone()
        {
            if let Some(store) = &self.demo_store {
                self.active_details = store.details_by_chat.get(&chat_id).cloned();
            } else {
                self.send_backend(BackendCommand::LoadChatDetails { chat_id });
            }
        }
    }

    fn handle_search_in_chat_changed(&mut self, query: String) {
        if !self.search_in_chat_accepts_input() {
            return;
        }
        self.search_in_chat_query = query;
        self.chat_search
            .retain_query(self.active_chat_id.as_ref(), &self.search_in_chat_query);
        if self.demo_store.is_some() {
            self.handle_submit_search_in_chat();
        }
    }

    fn handle_submit_search_in_chat(&mut self) {
        if !self.search_in_chat_accepts_input() {
            return;
        }
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        const LIMIT: usize = 50;
        let Some(key) = self.chat_search.start(chat_id, &self.search_in_chat_query) else {
            return;
        };
        if let Some(store) = &self.demo_store {
            let results = store.search_in_chat(&key.chat_id, &key.query, LIMIT);
            self.chat_search.finish(&key, Ok(results));
        } else if !self.backend.as_ref().is_some_and(|backend| {
            backend.try_send(BackendCommand::SearchMessagesInChat {
                key: key.clone(),
                limit: LIMIT,
            })
        }) {
            self.chat_search.finish(&key, Err(()));
        }
    }

    fn search_in_chat_accepts_input(&self) -> bool {
        self.right_drawer == RightDrawerMode::SearchInChat
            && self.search_has_visible_pane()
            && !matches!(
                self.auth,
                AuthState::LoggedOut { .. } | AuthState::NeedsPairing { .. }
            )
    }

    pub(crate) fn search_in_chat_status(&self) -> &chat_search::SearchStatus {
        self.chat_search
            .status(self.active_chat_id.as_ref(), &self.search_in_chat_query)
    }

    fn reset_chat_pin_quota(&mut self) {
        self.confirmed_active_pins = None;
        self.chat_pin_account = None;
        self.chat_pin_revision = 0;
        self.chat_pin_requests.clear();
    }

    fn is_current_pin_scope(&self, scope: &Arc<()>) -> bool {
        let owner = self.self_identity().map(|(owner, _, _)| owner);
        self.backend
            .as_ref()
            .is_some_and(|backend| backend.account_session.matches_pin_scope(scope, owner))
    }

    fn install_pin_observation(
        &mut self,
        stamp: &crate::model::ChatPinStamp,
        active_pinned_chat_ids: Option<Vec<ChatId>>,
    ) -> bool {
        if !self.is_current_pin_scope(&stamp.scope) {
            return false;
        }
        if !self
            .chat_pin_account
            .as_ref()
            .is_some_and(|known| Arc::ptr_eq(known, &stamp.scope))
        {
            self.reset_chat_pin_quota();
            self.chat_pin_account = Some(Arc::clone(&stamp.scope));
        }
        if stamp.revision <= self.chat_pin_revision {
            return false;
        }
        // Failed reads leave quota unknown but are not an authoritative
        // watermark that can supersede a delayed, complete cache observation.
        if active_pinned_chat_ids.is_some() {
            self.chat_pin_revision = stamp.revision;
        }
        self.confirmed_active_pins = active_pinned_chat_ids.map(|ids| ids.into_iter().collect());
        true
    }

    fn project_active_pin(
        chat: &mut ChatSummary,
        confirmed: Option<&HashSet<ChatId>>,
        requests: &HashMap<ChatId, ChatPinRequest>,
    ) {
        if chat.in_active_chat_pin_scope()
            && let Some(confirmed) = confirmed
        {
            chat.is_pinned = confirmed.contains(&chat.id)
                && !requests
                    .get(&chat.id)
                    .is_some_and(|request| !request.pinned);
        }
    }

    fn refresh_visible_chat_pins(&mut self) {
        for chat in &mut self.chats {
            Self::project_active_pin(
                chat,
                self.confirmed_active_pins.as_ref(),
                &self.chat_pin_requests,
            );
        }
        if let Some(details) = &mut self.active_details
            && let Some(chat) = self.chats.iter().find(|chat| chat.id == details.chat_id)
        {
            details.is_pinned = chat.is_pinned;
        }
        sort_chats(&mut self.chats);
    }

    fn request_local_chat_pin(
        &mut self,
        chat_id: ChatId,
        pinned: bool,
        reserves_slot: bool,
    ) -> Option<Task<Message>> {
        let scope = self
            .chat_pin_account
            .as_ref()
            .filter(|scope| self.is_current_pin_scope(scope))?;
        let ticket = crate::model::ChatPinTicket::new(scope);
        let (reply, completion) = async_channel::bounded(1);
        if !self.backend.as_ref()?.try_send(BackendCommand::TogglePin {
            chat_id: chat_id.clone(),
            pinned,
            ticket: ticket.clone(),
            reply,
        }) {
            return None;
        }
        self.chat_pin_requests.insert(
            chat_id.clone(),
            ChatPinRequest {
                pinned,
                reserves_slot,
                ticket: ticket.clone(),
            },
        );
        Some(Task::perform(
            async move {
                completion
                    .recv()
                    .await
                    .unwrap_or_else(|_| crate::model::ChatPinReply {
                        stamp: None,
                        active_pinned_chat_ids: None,
                        target_pinned: None,
                        error: Some(crate::model::AppError::Backend(
                            "Couldn't confirm this chat pin change. Try again.".into(),
                        )),
                    })
            },
            move |reply| {
                Message::BackendEvent(Box::new(BackendEvent::ChatPinSettled {
                    chat_id,
                    pinned,
                    ticket,
                    reply,
                }))
            },
        ))
    }

    fn handle_toggle_pin_chat(&mut self, chat_id: ChatId) -> Task<Message> {
        use crate::model::{ACTIVE_CHAT_PIN_LIMIT, CHAT_PIN_LIMIT_NOTICE, CHAT_PIN_SYNC_NOTICE};

        let Some(index) = self.chats.iter().position(|c| c.id == chat_id) else {
            return Task::none();
        };
        let chat = &self.chats[index];
        let pinned = !chat.is_pinned;
        if !self.is_demo_mode()
            && !self
                .chat_pin_account
                .as_ref()
                .is_some_and(|scope| self.is_current_pin_scope(scope))
        {
            self.toast_error = Some(CHAT_PIN_SYNC_NOTICE.into());
            return Task::none();
        }
        if pinned && chat.in_active_chat_pin_scope() {
            if self.is_demo_mode() {
                // Demo owns its full fixture, even when the view filters the list.
                if self
                    .chats
                    .iter()
                    .filter(|c| c.in_active_chat_pin_scope() && c.is_pinned)
                    .count()
                    >= ACTIVE_CHAT_PIN_LIMIT
                {
                    self.toast_error = Some(CHAT_PIN_LIMIT_NOTICE.into());
                    return Task::none();
                }
            } else {
                let Some(confirmed) = &self.confirmed_active_pins else {
                    self.toast_error = Some(CHAT_PIN_SYNC_NOTICE.into());
                    return Task::none();
                };
                if confirmed.contains(&chat_id)
                    || self
                        .chat_pin_requests
                        .get(&chat_id)
                        .is_some_and(|request| request.reserves_slot)
                {
                    // Await the authoritative row, without double-enqueuing.
                    return Task::none();
                }
                let reserved = self
                    .chat_pin_requests
                    .iter()
                    .filter(|(id, request)| request.reserves_slot && !confirmed.contains(*id))
                    .count();
                let used = confirmed.len() + reserved;
                if used >= ACTIVE_CHAT_PIN_LIMIT {
                    self.toast_error = Some(CHAT_PIN_LIMIT_NOTICE.into());
                    return Task::none();
                }
                // Avoid reordering on guessed or stale capacity; the actor's
                // acknowledgement will present an accepted pin.
                return self
                    .request_local_chat_pin(chat_id, true, true)
                    .unwrap_or_else(|| {
                        self.toast_error = Some("Couldn't pin this chat. Try again.".into());
                        Task::none()
                    });
            }
        }

        let task = if self.is_demo_mode() {
            Task::none()
        } else {
            let Some(task) = self.request_local_chat_pin(chat_id.clone(), pinned, false) else {
                self.toast_error = Some(
                    if pinned {
                        "Couldn't pin this chat. Try again."
                    } else {
                        "Couldn't unpin this chat. Try again."
                    }
                    .into(),
                );
                return Task::none();
            };
            task
        };
        self.chats[index].is_pinned = pinned;
        sort_chats(&mut self.chats);

        if let Some(details) = &mut self.active_details
            && details.chat_id == chat_id
        {
            details.is_pinned = pinned;
        }
        if let Some(store) = &mut self.demo_store
            && let Some(details) = store.details_by_chat.get_mut(&chat_id)
        {
            details.is_pinned = pinned;
        }
        task
    }

    fn handle_toggle_archive_chat(&mut self, chat_id: ChatId) {
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == chat_id) else {
            return;
        };
        chat.is_archived = !chat.is_archived;
        let archived = chat.is_archived;
        if archived {
            chat.is_pinned = false;
        }
        self.recompute_chat_counters();

        if let Some(details) = &mut self.active_details
            && details.chat_id == chat_id
        {
            details.is_archived = archived;
            if archived {
                details.is_pinned = false;
            }
        }
        if let Some(store) = &mut self.demo_store
            && let Some(details) = store.details_by_chat.get_mut(&chat_id)
        {
            details.is_archived = archived;
            if archived {
                details.is_pinned = false;
            }
        }
        if !self.is_demo_mode() {
            self.send_backend(BackendCommand::ToggleArchive { chat_id, archived });
        }
    }

    fn handle_toggle_block_chat(&mut self, chat_id: ChatId) {
        if !self.is_demo_mode() {
            let Some(current) = self.observed_current_block(&chat_id) else {
                self.disarm_blocked_voice_sequence(&chat_id);
                self.request_current_block(chat_id);
                self.toast_error =
                    Some("Check the current block status before trying again".into());
                return;
            };
            self.set_blocked(chat_id, !current);
            return;
        }
        let next_blocked = self
            .active_details
            .as_ref()
            .filter(|d| d.chat_id == chat_id)
            .map(|d| !d.is_blocked)
            .or_else(|| {
                self.demo_store
                    .as_ref()
                    .and_then(|s| s.details_by_chat.get(&chat_id))
                    .map(|d| !d.is_blocked)
            })
            .unwrap_or(true);
        self.set_blocked(chat_id, next_blocked);
    }

    fn set_blocked(&mut self, chat_id: ChatId, next_blocked: bool) {
        self.set_blocked_scoped(chat_id, next_blocked, self.connected_block_scope());
    }

    fn set_blocked_scoped(
        &mut self,
        chat_id: ChatId,
        next_blocked: bool,
        session: Option<crate::backend::account_session::AccountSession>,
    ) {
        if next_blocked {
            self.disarm_blocked_voice_sequence(&chat_id);
        }
        if !self.is_demo_mode() {
            let Some(session) =
                session.filter(|s| self.connected_block_scope().as_ref() == Some(s))
            else {
                self.toast_error = Some("Reconnect before changing blocked contacts".into());
                return;
            };
            let Some(epoch) = self.begin_block_change(&session) else {
                return;
            };
            // Positive Block must revoke an already queued chain even when the
            // settings row uses a different PN/LID spelling than the playing chat.
            if next_blocked {
                self.voice_sequence.disarm();
            }
            let sent = self.backend.as_ref().is_some_and(|b| {
                b.try_send(BackendCommand::ToggleBlock {
                    chat_id: chat_id.clone(),
                    blocked: next_blocked,
                    session: session.clone(),
                    epoch,
                })
            });
            if !sent {
                self.accept_block_check(
                    session,
                    chat_id,
                    None,
                    crate::backend::api::BlockObservation::Mutation(epoch),
                );
            }
            return;
        }
        if let Some(details) = &mut self.active_details
            && details.chat_id == chat_id
        {
            details.is_blocked = next_blocked;
        }
        if let Some(store) = &mut self.demo_store
            && let Some(details) = store.details_by_chat.get_mut(&chat_id)
        {
            details.is_blocked = next_blocked;
        }
    }

    fn handle_toggle_mark_unread(&mut self, chat_id: ChatId) {
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == chat_id) else {
            return;
        };
        let mark_read = chat.unread_count > 0;
        chat.unread_count = if mark_read { 0 } else { 1 };
        self.recompute_chat_counters();

        if self.is_demo_mode() {
            return;
        }
        if mark_read {
            self.send_backend(BackendCommand::MarkChatRead {
                chat_id,
                message_ids: Vec::new(),
            });
        } else {
            self.send_feature(FeatureCommand::MarkUnread { chat_id });
        }
    }

    fn handle_toggle_favorite_chat(&mut self, chat_id: ChatId) {
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == chat_id) else {
            return;
        };
        chat.is_favorite = !chat.is_favorite;
        let favorite = chat.is_favorite;
        if !self.is_demo_mode() {
            self.send_feature(FeatureCommand::SetFavorite { chat_id, favorite });
        }
    }

    fn handle_clear_chat(&mut self, chat_id: ChatId) {
        self.stop_mini_voice_in(&chat_id, None);
        if self.active_chat_id.as_ref() == Some(&chat_id) {
            self.with_chat_window(ChatWindow::clear);
            self.chat_search.clear();
        }
        if let Some(chat) = self.chats.iter_mut().find(|c| c.id == chat_id) {
            chat.last_message_preview.clear();
            chat.last_message_media_tag = None;
            chat.last_message_receipt = None;
            chat.unread_count = 0;
        }
        self.recompute_chat_counters();

        if let Some(store) = &mut self.demo_store {
            if let Some(list) = store.messages_by_chat.get_mut(&chat_id) {
                list.clear();
            }
            if let Some(details) = store.details_by_chat.get_mut(&chat_id) {
                details.starred_count = 0;
                details.shared_media_thumbs.clear();
                details.shared_media_count = 0;
            }
            if let Some(details) = &mut self.active_details
                && details.chat_id == chat_id
            {
                details.starred_count = 0;
                details.shared_media_thumbs.clear();
                details.shared_media_count = 0;
            }
            self.sync_demo_starred();
        } else {
            self.send_backend(BackendCommand::ClearChat { chat_id });
        }
        self.refresh_local_memory_stats();
    }

    fn handle_delete_chat(&mut self, chat_id: ChatId) {
        self.stop_mini_voice_in(&chat_id, None);
        if self.active_chat_id.as_ref() == Some(&chat_id) {
            self.handle_close_active_chat();
        }
        self.forget_attach_preview(&chat_id);
        self.drop_draft(&chat_id);
        self.chats.retain(|c| c.id != chat_id);
        self.warm.remove(&chat_id);
        self.recompute_chat_counters();

        if let Some(store) = &mut self.demo_store {
            store.messages_by_chat.remove(&chat_id);
            store.details_by_chat.remove(&chat_id);
            self.sync_demo_starred();
        } else {
            self.send_backend(BackendCommand::DeleteChat { chat_id });
        }
        self.refresh_local_memory_stats();
    }

    fn handle_leave_group(&mut self, chat_id: ChatId) {
        if let Some(store) = &mut self.demo_store {
            if let Some(details) = store.details_by_chat.get_mut(&chat_id) {
                details
                    .participants
                    .retain(|p| p.jid.as_ref() != demo_seed::DEMO_SELF_JID);
                details.subtitle = format!("Group · {} participants", details.participants.len());
            }
            if let Some(details) = &mut self.active_details
                && details.chat_id == chat_id
            {
                details
                    .participants
                    .retain(|p| p.jid.as_ref() != demo_seed::DEMO_SELF_JID);
                details.subtitle = format!("Group · {} participants", details.participants.len());
            }
            let sys_id = store.next_message_id();
            let now = wacore::time::now_secs();
            let notice = UiMessage {
                id: sys_id,
                chat_id: chat_id.clone(),
                sender_jid: Arc::from("system"),
                sender_name: Arc::from("System"),
                sender_color_idx: 10,
                from_me: false,
                timestamp: now,
                content: MessageContent::System("You left the group".to_string()),
                receipt: ReceiptStatus::Read,
                is_edited: false,
                is_starred: false,
                is_forwarded: false,
                quoted: None,
                reactions: Vec::new(),
            };
            store
                .messages_by_chat
                .entry(chat_id.clone())
                .or_default()
                .push(notice.clone());
            self.with_chat_window(|win| {
                win.upsert_message(notice);
            });
            self.sync_demo_chat_summary_from_tail(&chat_id);
            return;
        }

        self.send_backend(BackendCommand::LeaveGroup { chat_id });
    }

    fn handle_select_pairing_tab(&mut self, tab: PairingTab) {
        if self.pairing_tab == PairingTab::PhoneNumber
            && tab == PairingTab::QrCode
            && !self.is_demo_mode()
        {
            self.send_backend(BackendCommand::CancelPairCode);
        }
        self.pairing_tab = tab;
        self.clear_phone_error();
    }

    fn clear_phone_error(&mut self) {
        if let AuthState::NeedsPairing { phone_error, .. } = &mut self.auth {
            *phone_error = None;
        }
    }

    fn handle_submit_phone_pair(&mut self) {
        let digits: String = format!("{}{}", self.country_code, self.phone_input)
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        if digits.len() < 7 {
            if let AuthState::NeedsPairing { phone_error, .. } = &mut self.auth {
                *phone_error = Some("Enter a valid phone number with country code.".to_string());
            } else {
                self.toast_error =
                    Some("Enter a valid phone number with country code.".to_string());
            }
            return;
        }

        if self.is_demo_mode() {
            let code = demo_pair_code_for_phone(&digits);
            if let AuthState::NeedsPairing {
                pairing_code,
                pairing_code_expires_in_secs,
                phone_error,
                ..
            } = &mut self.auth
            {
                *pairing_code = Some(code);
                *pairing_code_expires_in_secs = Some(180);
                *phone_error = None;
            }
            return;
        }

        self.clear_phone_error();
        self.send_backend(BackendCommand::RequestPairCode {
            phone_number: digits,
        });
    }

    fn handle_refresh_qr_code(&mut self) {
        if let Some(store) = &mut self.demo_store {
            store.qr_refresh_nonce = store.qr_refresh_nonce.saturating_add(1);
            let nonce = store.qr_refresh_nonce;
            let stay = match &self.auth {
                AuthState::NeedsPairing { stay_logged_in, .. } => *stay_logged_in,
                _ => true,
            };
            let mut next = demo_pairing_auth(nonce);
            if let AuthState::NeedsPairing { stay_logged_in, .. } = &mut next {
                *stay_logged_in = stay;
            }
            self.auth = next;
            return;
        }

        self.send_backend(BackendCommand::StartSession);
    }

    fn handle_save_profile_name(&mut self) {
        let trimmed = self.profile_name_draft.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        self.profile_name_draft = trimmed.clone();
        if let AuthState::Connected { self_name, .. } = &mut self.auth {
            *self_name = trimmed.clone();
        }
        if !self.is_demo_mode() {
            self.send_backend(BackendCommand::UpdatePushName { name: trimmed });
        }
    }

    fn handle_save_profile_about(&mut self) {
        let trimmed = self.profile_about_draft.trim().to_string();
        self.profile_about_draft = trimmed.clone();
        if let AuthState::Connected { self_about, .. } = &mut self.auth {
            *self_about = trimmed.clone();
        }
        if !self.is_demo_mode() {
            self.send_backend(BackendCommand::UpdateAboutText { text: trimmed });
        }
    }

    fn handle_logout(&mut self) {
        self.notifier.invalidate_send_tones();
        self.handle_close_active_chat();
        self.stop_playback();
        self.played_notes.clear();
        self.resume_positions.clear();
        self.warm.clear();
        self.reset_calls();
        if let Some(store) = &mut self.demo_store {
            store.qr_refresh_nonce = store.qr_refresh_nonce.saturating_add(1);
            let nonce = store.qr_refresh_nonce;
            self.auth = demo_pairing_auth(nonce);
            self.pairing_tab = PairingTab::QrCode;
            return;
        }
        self.send_backend(BackendCommand::Logout);
    }

    fn sync_demo_starred(&mut self) {
        self.retire_offchat_starred_projection();
        if let Some(store) = &self.demo_store {
            self.starred_messages = store.collect_starred(&self.chats);
        }
    }

    fn sync_demo_chat_summary_from_tail(&mut self, chat_id: &ChatId) {
        let tail = self
            .demo_store
            .as_ref()
            .and_then(|store| store.messages_by_chat.get(chat_id))
            .and_then(|list| list.last())
            .cloned();

        let Some(chat) = self.chats.iter_mut().find(|c| &c.id == chat_id) else {
            return;
        };

        if let Some(last) = tail {
            let (preview, badge) = summarize_message_content(&last.content);
            chat.last_message_preview =
                if chat.is_group && !matches!(last.content, MessageContent::System(_)) {
                    let prefix = if last.from_me {
                        "You"
                    } else {
                        last.sender_name.as_ref()
                    };
                    format!("{prefix}: {preview}")
                } else {
                    preview
                };
            chat.last_message_ts = last.timestamp;
            chat.last_message_from_me = last.from_me;
            chat.last_message_receipt = if last.from_me {
                Some(last.receipt)
            } else {
                None
            };
            chat.last_message_media_tag = badge;
        } else {
            chat.last_message_preview.clear();
            chat.last_message_from_me = false;
            chat.last_message_receipt = None;
            chat.last_message_media_tag = None;
        }
    }

    fn handle_backend_event(&mut self, event: BackendEvent) -> Task<Message> {
        match event {
            BackendEvent::AuthChanged(auth) => {
                let next_owner = match &auth {
                    AuthState::Connected { self_jid, .. } => Some(self_jid.as_ref()),
                    _ => None,
                };
                let owner_changed = self.self_identity().map(|(owner, _, _)| owner) != next_owner;
                if owner_changed {
                    self.retire_media_hub_owner();
                    self.playback_rate_claim = None;
                    self.reset_chat_pin_quota();
                }
                self.mini_voice_auth_changed(&auth);
                if let AuthState::Connected {
                    self_jid: current, ..
                } = &self.auth
                    && !matches!(&auth, AuthState::Connected { self_jid: next, .. } if current == next)
                {
                    self.notifier.invalidate_send_tones();
                    self.voice_sequence.disarm();
                }
                let became_connected = matches!(auth, AuthState::Connected { .. })
                    && !matches!(self.auth, AuthState::Connected { .. });
                if let AuthState::Connected {
                    self_name,
                    self_about,
                    ..
                } = &auth
                {
                    if self.profile_name_draft.is_empty() {
                        self.profile_name_draft = self_name.clone();
                    }
                    if self.profile_about_draft.is_empty() {
                        self.profile_about_draft = self_about.clone();
                    }
                }
                if matches!(
                    auth,
                    AuthState::LoggedOut { .. } | AuthState::NeedsPairing { .. }
                ) {
                    if self.right_drawer == RightDrawerMode::SearchInChat {
                        self.set_right_drawer(RightDrawerMode::Closed);
                    }
                    self.reset_chat_scoped_features();
                    self.forget_attach_previews();
                    self.drop_all_drafts();
                    self.warm.clear();
                }
                if !matches!(auth, AuthState::Connected { .. })
                    || matches!((&self.auth,&auth),(AuthState::Connected{self_jid:old,..},AuthState::Connected{self_jid:new,..}) if old!=new)
                {
                    self.account.forget_block_observations();
                }
                self.update_blocked_session(&auth);
                self.auth = auth;
                if matches!(self.auth, AuthState::Connected { .. })
                    && (became_connected
                        || self.account.block_scope != self.connected_block_scope())
                {
                    self.reload_visible_blocklist();
                    if let Some(chat) = self.active_chat_id.clone() {
                        self.request_current_block(chat);
                    }
                }
                if owner_changed && matches!(self.auth, AuthState::Connected { .. }) {
                    self.request_live_chats();
                }
                if became_connected {
                    self.send_backend(BackendCommand::LoadStarredMessages);
                    self.send_backend(BackendCommand::LoadChannels);
                    self.send_backend(BackendCommand::LoadCommunities);
                    self.send_backend(BackendCommand::RequestMemoryStats);
                    self.send_feature(FeatureCommand::LoadStickers);
                    self.send_feature(FeatureCommand::LoadContacts);
                    self.send_feature(FeatureCommand::LoadLists);
                }
            }
            BackendEvent::ChatsLoaded {
                mut chats,
                archived_count,
                total_unread,
                active_pinned_chat_ids,
                pin_stamp,
            } => {
                if let Some(stamp) = pin_stamp {
                    if !self.is_current_pin_scope(&stamp.scope) {
                        return Task::none();
                    }
                    self.install_pin_observation(&stamp, active_pinned_chat_ids);
                }
                let open_chat = self
                    .active_chat()
                    .filter(|open| chats.iter().all(|c| c.id != open.id))
                    .cloned();
                chats.extend(open_chat);
                self.chats = chats;
                self.refresh_visible_chat_pins();
                self.stop_locked_mini_voice();
                self.archived_count = archived_count;
                self.total_unread = total_unread;
                self.refresh_local_memory_stats();
                self.request_list_chats();
                self.preload_listed_chats();
            }
            BackendEvent::ChatPinFacts {
                active_pinned_chat_ids,
                removed_chat,
                stamp,
            } => {
                if self.install_pin_observation(&stamp, Some(active_pinned_chat_ids)) {
                    if let Some(chat_id) = removed_chat {
                        self.chat_pin_requests.remove(&chat_id);
                    }
                    self.refresh_visible_chat_pins();
                }
            }
            BackendEvent::ChatPinSettled {
                chat_id,
                pinned,
                ticket,
                reply,
            } => {
                let current = self.chat_pin_account.as_ref().is_some_and(|scope| {
                    self.is_current_pin_scope(scope) && ticket.in_account(scope)
                }) && self.chat_pin_requests.get(&chat_id).is_some_and(|request| {
                    request.pinned == pinned && request.ticket.same_request(&ticket)
                });
                if current {
                    self.chat_pin_requests.remove(&chat_id);
                    let newer = reply.stamp.as_ref().is_some_and(|stamp| {
                        self.install_pin_observation(stamp, reply.active_pinned_chat_ids)
                    });
                    if newer || reply.stamp.is_none() {
                        if let Some(confirmed) = reply
                            .target_pinned
                            .or_else(|| reply.error.as_ref().map(|_| !pinned))
                        {
                            if let Some(chat) = self.chats.iter_mut().find(|c| c.id == chat_id) {
                                chat.is_pinned = confirmed;
                            }
                            if let Some(details) = &mut self.active_details
                                && details.chat_id == chat_id
                            {
                                details.is_pinned = confirmed;
                            }
                        }
                        if reply.stamp.is_none() {
                            self.confirmed_active_pins = None;
                        }
                    }
                    self.refresh_visible_chat_pins();
                    if let Some(error) = reply.error {
                        self.toast_error = Some(error.to_string());
                    }
                }
            }
            BackendEvent::ChatUpserted(chat) => {
                let mut incoming = *chat;
                Self::project_active_pin(
                    &mut incoming,
                    self.confirmed_active_pins.as_ref(),
                    &self.chat_pin_requests,
                );
                if let Some(details) = &mut self.active_details
                    && details.chat_id == incoming.id
                {
                    details.is_pinned = incoming.is_pinned;
                }
                if let Some(existing) = self.chats.iter_mut().find(|c| c.id == incoming.id) {
                    *existing = incoming;
                } else {
                    self.chats.push(incoming);
                }
                self.stop_locked_mini_voice();
                sort_chats(&mut self.chats);
                self.recompute_chat_counters();
                self.refresh_local_memory_stats();
                self.media_hub_outdated();
            }
            BackendEvent::ChatRemoved(chat_id) => {
                self.stop_mini_voice_in(&chat_id, None);
                self.media_hub_outdated();
                if self.active_chat_id.as_ref() == Some(&chat_id) {
                    self.handle_close_active_chat();
                }
                self.forget_attach_preview(&chat_id);
                self.drop_draft(&chat_id);
                self.chats.retain(|c| c.id != chat_id);
                self.warm.remove(&chat_id);
                self.recompute_chat_counters();
                self.refresh_local_memory_stats();
            }
            BackendEvent::MessagesPreloaded(pages) => {
                for page in pages {
                    self.keep_warm(page.chat_id, page.messages, page.has_more_local);
                }
            }
            BackendEvent::MessagesLoaded {
                chat_id,
                messages,
                has_more_local,
                prepend,
            } => {
                if !prepend {
                    self.keep_warm(chat_id.clone(), messages.clone(), has_more_local);
                }
                let loaded = self.with_chat_window(|win| {
                    win.load_page(&chat_id, messages, has_more_local, prepend)
                });
                if loaded {
                    self.refresh_local_memory_stats();
                }
                if loaded && !prepend {
                    self.report_unread_on_open(chat_id.clone());
                }
                if loaded && prepend {
                    self.continue_quote_jump();
                } else if loaded {
                    self.quote_jump_chat_opened();
                }
                if loaded {
                    self.ask_group_sender_photos(&chat_id);
                }
            }
            BackendEvent::MessageUpserted(msg) => {
                let incoming = *msg;
                let chat_id = incoming.chat_id.clone();
                self.mini_voice_did_replace(&chat_id, &incoming.id, &incoming.content);
                let is_active = self.active_chat_id.as_ref() == Some(&chat_id);
                let (preview, badge) = summarize_message_content(&incoming.content);

                if let Some(kept) = self.warm.get_mut(&chat_id) {
                    kept.upsert_message(incoming.clone());
                }
                let newly_held =
                    is_active && !incoming.from_me && self.hold_unseen(&chat_id, &incoming.id);
                if is_active {
                    self.with_chat_window(|win| {
                        win.upsert_message(incoming.clone());
                    });
                    if chat_id.is_group() && !incoming.from_me {
                        self.ask_photos([incoming.sender_jid.as_ref()]);
                    }
                }

                if let Some(chat) = self.chats.iter_mut().find(|c| c.id == chat_id)
                    && incoming.timestamp >= chat.last_message_ts
                {
                    chat.last_message_preview = if chat.is_group
                        && !matches!(incoming.content, MessageContent::System(_))
                    {
                        let prefix = if incoming.from_me {
                            "You"
                        } else {
                            incoming.sender_name.as_ref()
                        };
                        format!("{prefix}: {preview}")
                    } else {
                        preview
                    };
                    chat.last_message_ts = incoming.timestamp;
                    chat.last_message_from_me = incoming.from_me;
                    chat.last_message_receipt = if incoming.from_me {
                        Some(incoming.receipt)
                    } else {
                        None
                    };
                    chat.last_message_media_tag = badge;
                    if (!is_active || newly_held) && !incoming.from_me {
                        chat.unread_count = chat.unread_count.saturating_add(1);
                    }
                }
                sort_chats(&mut self.chats);
                self.recompute_chat_counters();
                self.refresh_local_memory_stats();
            }
            BackendEvent::LiveMessageReceived {
                message,
                mentions_me,
            } => {
                if mentions_me {
                    self.note_held_mention(&message.chat_id, &message.id);
                }
                self.notify_incoming(&message);
            }
            BackendEvent::LiveReactionReceived(reaction) => self.notify_reaction(&reaction),
            BackendEvent::OutgoingMessageSent { owner } => {
                if self.account.notifications.outgoing_sounds
                    && matches!(&self.auth, AuthState::Connected { self_jid, .. } if *self_jid == owner)
                {
                    self.notifier.play_send_tone();
                }
            }
            BackendEvent::AccountKindLoaded(kind) => self.account_kind = kind,
            BackendEvent::AccountRemoved => self.forget_account(),
            BackendEvent::StatusRemoved(status_id) => {
                if self.active_status_id.as_ref() == Some(&status_id) {
                    self.show_status(None);
                }
                self.statuses.retain(|status| status.id != status_id);
            }
            BackendEvent::MessageSentConfirmed {
                chat_id,
                temp_id,
                server_id,
                receipt,
            } => {
                self.with_chat_window(|win| {
                    win.reconcile_optimistic(&chat_id, temp_id.as_ref(), server_id, receipt);
                });
                if let Some(chat) = self.chats.iter_mut().find(|c| c.id == chat_id)
                    && chat.last_message_from_me
                {
                    chat.last_message_receipt = Some(
                        chat.last_message_receipt
                            .map_or(receipt, |cur| upgrade_receipt(cur, receipt)),
                    );
                }
            }
            BackendEvent::MessageSendFailed {
                chat_id,
                temp_id,
                error,
            } => {
                self.with_chat_window(|win| {
                    win.mark_send_failed(&chat_id, temp_id.as_ref());
                });
                self.toast_error = Some(error);
            }
            BackendEvent::MessageReceiptUpdated {
                chat_id,
                message_id,
                receipt,
            } => {
                let is_newest = self
                    .messages
                    .last()
                    .is_some_and(|m| m.chat_id == chat_id && m.id == message_id);
                self.with_chat_window(|win| {
                    win.patch_receipt(&chat_id, message_id.as_ref(), receipt);
                });
                if is_newest
                    && let Some(chat) = self.chats.iter_mut().find(|c| c.id == chat_id)
                    && chat.last_message_from_me
                {
                    chat.last_message_receipt = Some(
                        chat.last_message_receipt
                            .map_or(receipt, |cur| upgrade_receipt(cur, receipt)),
                    );
                }
            }
            BackendEvent::MessageReactionUpdated {
                chat_id,
                message_id,
                reactions,
            } => {
                self.change_reactions(&message_id, |win| {
                    win.set_reactions(&chat_id, message_id.as_ref(), reactions);
                });
            }
            BackendEvent::MessageEdited {
                chat_id,
                message_id,
                new_text,
            } => {
                self.with_chat_window(|win| {
                    win.patch_edit(&chat_id, message_id.as_ref(), new_text);
                });
                self.media_hub_outdated();
            }
            BackendEvent::MessageRevoked {
                chat_id,
                message_id,
            } => {
                self.stop_mini_voice_in(&chat_id, Some(&message_id));
                self.with_chat_window(|win| {
                    win.patch_revoke(&chat_id, message_id.as_ref());
                });
                self.media_hub_outdated();
            }
            BackendEvent::MessageStarred {
                chat_id,
                message_id,
                starred,
            } => {
                self.with_chat_window(|win| {
                    win.patch_star(&chat_id, message_id.as_ref(), starred);
                });
                if matches!(self.nav_tab, NavTab::Starred) {
                    self.send_backend(BackendCommand::LoadStarredMessages);
                }
            }
            BackendEvent::SearchResults { key, outcome } => {
                self.chat_search.finish(
                    &key,
                    outcome.map_err(|err| {
                        log::warn!("chat search failed: {err}");
                    }),
                );
            }
            BackendEvent::ChatDetailsLoaded(details) => {
                let mut details = *details;
                if let Some(current) = self.observed_current_block(&details.chat_id) {
                    details.is_blocked = current;
                }
                if details.is_blocked
                    && (self.is_demo_mode()
                        || details.chat_id.is_group()
                        || self.observed_current_block(&details.chat_id) == Some(true))
                {
                    self.disarm_blocked_voice_sequence(&details.chat_id);
                }
                if self.active_chat_id.as_ref() == Some(&details.chat_id) {
                    self.ask_photos(
                        details
                            .participants
                            .iter()
                            .map(|member| member.jid.as_ref()),
                    );
                    self.active_details = Some(details);
                }
            }
            BackendEvent::StarredMessagesLoaded(items) => {
                self.retire_offchat_starred_projection();
                self.starred_messages = items;
            }
            BackendEvent::StatusesLoaded(items) => {
                self.ask_photos(items.iter().map(|status| status.author_jid.as_ref()));
                self.replace_statuses(items);
            }
            BackendEvent::StatusUpserted(status) => {
                self.ask_photos([status.author_jid.as_ref()]);
                self.upsert_status(*status);
            }
            BackendEvent::ChannelsLoaded(items) => {
                self.channels = items;
            }
            BackendEvent::CommunitiesLoaded(items) => {
                self.communities = items;
            }
            BackendEvent::PresenceUpdated { chat_id, presence } => {
                if let Some(chat) = self.chats.iter_mut().find(|c| c.id == chat_id) {
                    chat.presence = presence;
                }
            }
            BackendEvent::MediaReady {
                chat_id,
                message_id,
                local_path,
                thumb_path,
            } => {
                self.patch_media_index(
                    &chat_id,
                    message_id.as_ref(),
                    &local_path,
                    thumb_path.as_deref(),
                );
                self.media_hub_downloaded(
                    &chat_id,
                    message_id.as_ref(),
                    &local_path,
                    thumb_path.as_deref(),
                );
                self.with_chat_window(|win| {
                    win.patch_media_ready(&chat_id, message_id.as_ref(), local_path, thumb_path);
                });
            }
            BackendEvent::MediaFailed {
                chat_id,
                message_id,
                error,
            } => {
                self.media_hub_download_failed(&chat_id, message_id.as_ref(), &error);
                self.with_chat_window(|win| {
                    win.patch_media_failed(&chat_id, message_id.as_ref(), error.clone());
                });
                self.toast_error = Some(error);
            }
            BackendEvent::AvatarReady { chat_id, path } => self.note_photo(&chat_id, path),
            BackendEvent::MemoryStatsUpdated(mut stats) => {
                stats.ui_cached_messages = self.messages.len();
                stats.ui_cached_chats = self.chats.len();
                if stats.vm_rss_kib == 0 {
                    let (vm_rss, rss_anon, rss_file) = sample_process_memory();
                    stats.vm_rss_kib = vm_rss;
                    stats.rss_anon_kib = rss_anon;
                    stats.rss_file_kib = rss_file;
                }
                self.memory_stats = stats;
            }
            BackendEvent::ToastError(err) => {
                self.toast_error = Some(err.to_string());
            }
            BackendEvent::Feature(event) => return self.handle_feature_event(*event),
            BackendEvent::Call(event) => {
                let ringing = matches!(*event, crate::backend::calls::CallEvent::Incoming(_));
                self.apply_call_event(*event);
                if ringing {
                    self.notify_incoming_call();
                }
            }
        }
        Task::none()
    }
}

fn sort_chats(chats: &mut [ChatSummary]) {
    chats.sort_by(|a, b| {
        b.is_pinned
            .cmp(&a.is_pinned)
            .then_with(|| b.last_message_ts.cmp(&a.last_message_ts))
            .then_with(|| a.id.cmp(&b.id))
    });
}

fn local_date_separator(unix_secs: i64, now_secs: i64) -> String {
    timefmt::date_separator(
        timefmt::wall_clock(unix_secs),
        timefmt::wall_clock(now_secs),
    )
}

fn local_last_seen(unix_secs: i64, now_secs: i64) -> String {
    timefmt::last_seen(
        timefmt::wall_clock(unix_secs),
        timefmt::wall_clock(now_secs),
    )
}

fn can_group_consecutive(prev: &UiMessage, curr: &UiMessage) -> bool {
    if matches!(prev.content, MessageContent::System(_))
        || matches!(curr.content, MessageContent::System(_))
    {
        return false;
    }
    if timefmt::wall_clock(prev.timestamp).date() != timefmt::wall_clock(curr.timestamp).date() {
        return false;
    }
    if prev.from_me != curr.from_me || prev.sender_jid != curr.sender_jid {
        return false;
    }
    curr.timestamp.saturating_sub(prev.timestamp).abs() <= GROUP_WINDOW_SECS
}

fn summarize_message_content(content: &MessageContent) -> (String, Option<MediaBadge>) {
    match content {
        MessageContent::Text(body) | MessageContent::Link { text: body, .. } => {
            (body.clone(), None)
        }
        MessageContent::Media {
            attachment,
            caption,
        } => {
            let (badge, fallback) = match attachment.kind {
                crate::model::MediaKind::Image => (MediaBadge::Image, "Photo".to_string()),
                crate::model::MediaKind::Video => (MediaBadge::Video, "Video".to_string()),
                crate::model::MediaKind::Audio => (MediaBadge::Audio, "Audio".to_string()),
                crate::model::MediaKind::VoiceNote => {
                    let dur = attachment.duration_secs.unwrap_or(0);
                    (
                        MediaBadge::VoiceNote,
                        format!("Voice message ({}:{:02})", dur / 60, dur % 60),
                    )
                }
                crate::model::MediaKind::Document => (
                    MediaBadge::Document,
                    attachment
                        .file_name
                        .clone()
                        .unwrap_or_else(|| "Document".to_string()),
                ),
                crate::model::MediaKind::Sticker => (MediaBadge::Sticker, "Sticker".to_string()),
            };
            let text = caption
                .as_ref()
                .filter(|c| !c.trim().is_empty())
                .cloned()
                .unwrap_or(fallback);
            (text, Some(badge))
        }
        MessageContent::Poll { question, .. } => (question.clone(), Some(MediaBadge::Poll)),
        MessageContent::System(text) => (text.clone(), None),
        MessageContent::Revoked => (
            "This message was deleted".to_string(),
            Some(MediaBadge::Deleted),
        ),
        MessageContent::Unsupported(label) => (label.clone(), None),
        MessageContent::ReceivedEvent(card) => (card.label.clone(), None),
        MessageContent::Withheld(reason) => (reason.label().to_string(), reason.badge()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::demo_seed::{CHAT_MAYA, CHAT_RUST_CORE};

    fn demo_config(mode: DemoMode) -> AppConfig {
        AppConfig {
            data_dir: PathBuf::from("/tmp/wa-desktop-test-data"),
            cache_dir: PathBuf::from("/tmp/wa-desktop-test-cache"),
            demo_mode: mode,
            initial_theme: ThemeMode::Dark,
            phone_pair: None,
        }
    }

    #[test]
    fn demo_boot_populates_chats_details_secondary_tabs_and_respects_filters() {
        let (mut state, _) = AppState::boot(demo_config(DemoMode::DemoChats));
        assert!(matches!(state.auth, AuthState::Connected { .. }));
        assert!(state.chats.len() >= 12);
        assert!(state.archived_count >= 2);
        assert!(state.total_unread > 0);
        assert!(state.active_chat_id.is_some());
        assert!(!state.messages.is_empty());
        assert!(state.messages.len() <= ACTIVE_MESSAGE_WINDOW_LIMIT);
        assert!(state.active_details.is_some());
        assert!(!state.statuses.is_empty());
        assert!(!state.channels.is_empty());
        assert!(!state.communities.is_empty());
        assert!(!state.starred_messages.is_empty());

        let all_active = state.visible_chats();
        assert!(all_active.len() >= 12);
        assert!(all_active.iter().all(|c| !c.is_archived));
        // Pinned chats sort first.
        assert!(all_active[0].is_pinned);

        let _ = state.update(Message::SelectChatFilter(ChatFilter::Unread));
        let unread = state.visible_chats();
        assert!(!unread.is_empty());
        assert!(unread.iter().all(|c| c.unread_count > 0));

        let _ = state.update(Message::SelectChatFilter(ChatFilter::Favorites));
        let favs = state.visible_chats();
        assert!(!favs.is_empty());
        assert!(favs.iter().all(|c| c.is_favorite));

        let _ = state.update(Message::SelectChatFilter(ChatFilter::Groups));
        let groups = state.visible_chats();
        assert!(!groups.is_empty());
        assert!(groups.iter().all(|c| c.is_group));

        // Search filters by chat title / preview.
        let _ = state.update(Message::SelectChatFilter(ChatFilter::All));
        let _ = state.update(Message::SearchChatsChanged("cycling".to_string()));
        let searched = state.visible_chats();
        assert_eq!(searched.len(), 1);
        assert_eq!(searched[0].title.as_ref(), "Weekend Cycling");

        // Archived nav tab shows only archived chats.
        let _ = state.update(Message::SearchChatsChanged(String::new()));
        let _ = state.update(Message::SelectNavTab(NavTab::Archived));
        let archived = state.visible_chats();
        assert_eq!(archived.len(), state.archived_count as usize);
        assert!(archived.iter().all(|c| c.is_archived));
    }

    #[test]
    fn demo_send_reply_edit_react_star_delete_and_search_in_chat() {
        let (mut state, _) = AppState::boot(demo_config(DemoMode::DemoChats));
        let initial_len = state.messages.len();

        // Send with reply quote.
        let _ = state.update(Message::StartReply(QuotedMessage {
            message_id: Arc::from("rc-t-01"),
            sender_name: Arc::from("Maya Lin"),
            sender_color_idx: 2,
            preview: "WDS dark palette".to_string(),
            media_badge: None,
            sender_jid: None,
            origin_chat: None,
        }));
        state.type_draft("Testing demo reply bubble");
        let _ = state.update(Message::SendComposerMessage);

        assert_eq!(state.messages.len(), initial_len + 1);
        assert!(state.composer.is_empty());
        assert_eq!(state.composer_mode, ComposerMode::Normal);
        let sent_id = Arc::clone(&state.messages.last().expect("sent msg").id);
        assert!(state.messages.last().expect("sent msg").quoted.is_some());

        // Edit the sent message.
        let _ = state.update(Message::Edit(EditAction::Open(Arc::clone(&sent_id))));
        state.type_edit("Edited demo reply bubble");
        let _ = state.update(Message::Edit(EditAction::Save));
        let edited = state
            .messages
            .iter()
            .find(|m| m.id == sent_id)
            .expect("edited msg");
        assert!(edited.is_edited);
        assert_eq!(
            edited.content,
            MessageContent::Text("Edited demo reply bubble".to_string())
        );

        // React and star.
        let _ = state.update(Message::SendReaction {
            message_id: Arc::clone(&sent_id),
            emoji: "🎯".to_string(),
        });
        let _ = state.update(Message::ToggleStarMessage(Arc::clone(&sent_id)));
        assert!(
            state
                .starred_messages
                .iter()
                .any(|item| item.message.id == sent_id)
        );

        // Search in chat finds the edited message.
        let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::SearchInChat));
        let _ = state.update(Message::SearchInChatChanged("Edited demo".to_string()));
        assert!(
            matches!(state.search_in_chat_status(), chat_search::SearchStatus::Complete(rows) if rows.iter().any(|m| m.id == sent_id))
        );

        // Switch chats -> previous messages are cleared & new chat loads -> switch back preserves edits.
        let maya = ChatId::from(CHAT_MAYA);
        let rust_core = ChatId::from(CHAT_RUST_CORE);
        let _ = state.update(Message::SelectChat(maya.clone()));
        assert_eq!(state.active_chat_id, Some(maya));
        assert!(
            state
                .messages
                .iter()
                .all(|m| m.chat_id == ChatId::from(CHAT_MAYA))
        );
        let _ = state.update(Message::SelectChat(rust_core));
        assert!(
            state
                .messages
                .iter()
                .any(|m| m.id == sent_id && m.is_starred)
        );

        // Revoke then delete for me.
        let _ = state.update(Message::RevokeMessage(Arc::clone(&sent_id)));
        assert_eq!(
            state
                .messages
                .iter()
                .find(|m| m.id == sent_id)
                .map(|m| &m.content),
            Some(&MessageContent::Revoked)
        );
        let _ = state.update(Message::DeleteMessageForMe(Arc::clone(&sent_id)));
        assert!(!state.messages.iter().any(|m| m.id == sent_id));
    }

    #[test]
    fn clearing_a_chat_only_happens_after_confirmation() {
        let (mut state, _) = AppState::boot(demo_config(DemoMode::DemoChats));
        let chat_id = state.active_chat_id.clone().expect("demo opens a chat");
        let before = state.messages.len();
        assert!(before > 0);

        let confirmation = Confirmation::ClearChat(chat_id);
        let _ = state.update(Message::RequestConfirm(confirmation.clone()));
        assert_eq!(state.messages.len(), before);
        let _ = state.update(Message::CancelConfirm);
        let _ = state.update(Message::Confirm);
        assert_eq!(state.messages.len(), before);

        let _ = state.update(Message::RequestConfirm(confirmation));
        let _ = state.update(Message::Confirm);
        assert_eq!(state.confirm, None);
        assert!(state.messages.is_empty());
    }

    #[test]
    fn chat_menu_and_clear_prompt_do_not_follow_to_another_chat() {
        let (mut state, _) = AppState::boot(demo_config(DemoMode::DemoChats));
        let rust_core = ChatId::from(CHAT_RUST_CORE);
        let maya = ChatId::from(CHAT_MAYA);
        let _ = state.update(Message::SelectChat(rust_core.clone()));
        let pinned = state
            .chats
            .iter()
            .find(|c| c.id == rust_core)
            .map(|c| c.is_pinned);

        let _ = state.update(Message::TogglePopup(Popup::ChatMenu));
        assert_eq!(state.popup, Popup::ChatMenu);
        let _ = state.update(Message::PopupAction(Box::new(Message::TogglePinChat(
            rust_core.clone(),
        ))));
        assert_eq!(state.popup, Popup::None);
        assert_ne!(
            state
                .chats
                .iter()
                .find(|c| c.id == rust_core)
                .map(|c| c.is_pinned),
            pinned
        );

        let _ = state.update(Message::TogglePopup(Popup::ChatMenu));
        let _ = state.update(Message::RequestConfirm(Confirmation::ClearChat(rust_core)));
        let _ = state.update(Message::SelectChat(maya));
        assert_eq!(state.popup, Popup::None);
        assert_eq!(state.confirm, None);
    }

    #[test]
    fn files_picked_for_a_chat_left_meanwhile_wait_in_its_preview() {
        let (mut state, _) = AppState::boot(demo_config(DemoMode::DemoChats));
        let rust_core = ChatId::from(CHAT_RUST_CORE);
        let maya = ChatId::from(CHAT_MAYA);
        let _ = state.update(Message::SelectChat(maya.clone()));
        let maya_len = state.messages.len();

        let _ = state.update(Message::AttachPreview(
            attach_preview::PreviewAction::Loaded {
                chat_id: rust_core.clone(),
                send_as: SendAs::Detect,
                items: attach_preview::read_items(
                    vec![PathBuf::from("/tmp/holiday.png")],
                    SendAs::Detect,
                ),
            },
        ));
        assert_eq!(state.messages.len(), maya_len);
        assert!(state.active_attach_preview().is_none());

        let _ = state.update(Message::SelectChat(rust_core));
        assert!(state.active_attach_preview().is_some());
        let _ = state.update(Message::AttachPreview(attach_preview::PreviewAction::Send));
        let sent = state.messages.last().expect("attachment message");
        assert!(sent.from_me);
        assert!(matches!(
            &sent.content,
            MessageContent::Media { attachment, .. }
                if attachment.kind == crate::model::MediaKind::Image
                    && attachment.file_name.as_deref() == Some("holiday.png")
        ));
    }

    #[test]
    fn theme_toggle_and_responsive_breakpoints_work() {
        let (mut state, _) = AppState::boot(demo_config(DemoMode::DemoChats));
        assert_eq!(state.theme_mode, ThemeMode::Dark);
        let _ = state.update(Message::ToggleTheme);
        assert_eq!(state.theme_mode, ThemeMode::Light);

        let _ = state.update(Message::WindowResized(1400.0, 900.0));
        assert_eq!(state.layout_breakpoint(), LayoutBreakpoint::Wide);
        assert!(!state.is_right_drawer_overlay());
        assert!(!state.is_narrow_single_pane());

        let _ = state.update(Message::WindowResized(1200.0, 800.0));
        assert_eq!(state.layout_breakpoint(), LayoutBreakpoint::Medium);
        assert!(state.is_right_drawer_overlay());
        assert!(!state.is_narrow_single_pane());

        let _ = state.update(Message::WindowResized(820.0, 760.0));
        assert_eq!(state.layout_breakpoint(), LayoutBreakpoint::Compact);
        assert!(state.is_right_drawer_overlay());
        assert!(!state.is_narrow_single_pane());

        let _ = state.update(Message::WindowResized(640.0, 720.0));
        assert_eq!(state.layout_breakpoint(), LayoutBreakpoint::Narrow);
        assert!(state.is_right_drawer_overlay());
        assert!(state.is_narrow_single_pane());
    }

    #[test]
    fn demo_pairing_supports_qr_refresh_and_phone_pair_code() {
        let (mut state, _) = AppState::boot(demo_config(DemoMode::DemoPairing));
        let initial_qr = match &state.auth {
            AuthState::NeedsPairing { qr_code, .. } => qr_code.clone(),
            other => panic!("expected NeedsPairing, got {other:?}"),
        };
        assert!(initial_qr.is_some());

        let _ = state.update(Message::RefreshQrCode);
        let refreshed_qr = match &state.auth {
            AuthState::NeedsPairing { qr_code, .. } => qr_code.clone(),
            _ => None,
        };
        assert_ne!(initial_qr, refreshed_qr);

        let _ = state.update(Message::SelectPairingTab(PairingTab::PhoneNumber));
        let _ = state.update(Message::CountryCodeChanged("+1".to_string()));
        let _ = state.update(Message::PhoneNumberChanged("5550100199".to_string()));
        let _ = state.update(Message::SubmitPhonePair);

        let code = match &state.auth {
            AuthState::NeedsPairing { pairing_code, .. } => pairing_code.clone(),
            _ => None,
        }
        .expect("pair code generated");
        assert_eq!(code.len(), 9);
        assert_eq!(&code[4..5], "-");
    }

    #[test]
    fn demo_load_older_messages_prepends_history_and_grouped_messages_emits_separators() {
        let (mut state, _) = AppState::boot(demo_config(DemoMode::DemoChats));
        assert!(state.has_more_local_messages);
        let before = state.messages.len();
        let _ = state.update(Message::LoadOlderMessages);
        assert!(state.messages.len() > before);
        assert!(state.messages.len() <= ACTIVE_MESSAGE_WINDOW_LIMIT);

        let grouped = state.grouped_messages();
        assert_eq!(grouped.len(), state.messages.len());
        assert!(
            grouped
                .iter()
                .any(|g| g.date_separator.as_deref() == Some("Today"))
        );
        assert!(
            grouped
                .iter()
                .any(|g| g.date_separator.as_deref() == Some("Yesterday"))
        );
        // Consecutive same-sender messages exist and get grouped.
        assert!(grouped.iter().any(|g| !g.is_first_in_group));
    }
}

#[cfg(test)]
mod parked_draft_order_tests;

#[cfg(test)]
mod starred_offchat_tests;
