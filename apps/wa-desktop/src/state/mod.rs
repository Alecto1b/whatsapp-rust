use crate::backend::{BackendHandle, baseline_memory_stats};
use crate::model::{
    AppConfig, AuthState, BackendCommand, BackendEvent, ChannelSummary, ChatDetails, ChatFilter,
    ChatId, ChatSummary, CommunitySummary, ComposerMode, DemoMode, MemoryStats, NavTab, PairingTab,
    QuotedMessage, RightDrawerMode, StarredMessageItem, StatusItem, ThemeMode, UiMessage,
};
use crate::theme;
use iced::{Subscription, Task, Theme};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum Message {
    BackendEvent(Box<BackendEvent>),
    WindowResized(f32, f32),
    ToggleTheme,
    SelectNavTab(NavTab),
    SelectChatFilter(ChatFilter),
    SearchChatsChanged(String),
    SelectChat(ChatId),
    CloseActiveChat,
    LoadOlderMessages,
    ComposerInputChanged(String),
    SendComposerMessage,
    StartReply(QuotedMessage),
    StartEdit {
        message_id: Arc<str>,
        original_text: String,
    },
    CancelComposerMode,
    ToggleEmojiPicker,
    InsertEmoji(String),
    SendReaction {
        message_id: Arc<str>,
        emoji: String,
    },
    RevokeMessage(Arc<str>),
    DeleteMessageForMe(Arc<str>),
    ToggleStarMessage(Arc<str>),
    DownloadMedia(Arc<str>),
    OpenLightbox(PathBuf),
    CloseLightbox,
    ToggleRightDrawer(RightDrawerMode),
    SearchInChatChanged(String),
    SubmitSearchInChat,
    TogglePinChat(ChatId),
    ToggleMuteChat(ChatId),
    ToggleArchiveChat(ChatId),
    ToggleBlockChat(ChatId),
    ClearChat(ChatId),
    DeleteChat(ChatId),
    LeaveGroup(ChatId),
    SelectPairingTab(PairingTab),
    CountryCodeChanged(String),
    PhoneNumberChanged(String),
    ToggleStayLoggedIn(bool),
    SubmitPhonePair,
    RefreshQrCode,
    SelectStatus(Arc<str>),
    CloseStatusViewer,
    UpdateProfileNameInput(String),
    SaveProfileName,
    UpdateProfileAboutInput(String),
    SaveProfileAbout,
    RefreshMemoryStats,
    DismissToast,
    Logout,
}

pub struct AppState {
    pub config: AppConfig,
    pub backend: Option<BackendHandle>,
    pub theme_mode: ThemeMode,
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
    pub archived_count: u32,
    pub total_unread: u32,
    pub active_chat_id: Option<ChatId>,
    pub messages: Vec<UiMessage>,
    pub has_more_local_messages: bool,
    pub loading_older_messages: bool,
    pub composer_text: String,
    pub composer_mode: ComposerMode,
    pub emoji_picker_open: bool,
    pub right_drawer: RightDrawerMode,
    pub active_details: Option<ChatDetails>,
    pub search_in_chat_query: String,
    pub search_in_chat_results: Vec<UiMessage>,
    pub statuses: Vec<StatusItem>,
    pub active_status_id: Option<Arc<str>>,
    pub channels: Vec<ChannelSummary>,
    pub communities: Vec<CommunitySummary>,
    pub starred_messages: Vec<StarredMessageItem>,
    pub profile_name_draft: String,
    pub profile_about_draft: String,
    pub lightbox_image: Option<PathBuf>,
    pub memory_stats: MemoryStats,
    pub toast_error: Option<String>,
}

impl AppState {
    pub fn boot(config: AppConfig) -> (Self, Task<Message>) {
        let theme_mode = config.initial_theme;
        let backend = match config.demo_mode {
            DemoMode::Live => match BackendHandle::spawn(config.clone()) {
                Ok(handle) => {
                    handle.send(BackendCommand::StartSession);
                    Some(handle)
                }
                Err(err) => {
                    log::error!("failed to start backend: {err}");
                    None
                }
            },
            DemoMode::DemoChats | DemoMode::DemoPairing => None,
        };
        let memory_stats = baseline_memory_stats(0, 0);
        let state = Self {
            config,
            backend,
            theme_mode,
            window_width: 1360.0,
            window_height: 840.0,
            auth: AuthState::Initializing,
            pairing_tab: PairingTab::QrCode,
            country_code: "+1".to_string(),
            phone_input: String::new(),
            nav_tab: NavTab::Chats,
            chat_filter: ChatFilter::All,
            search_query: String::new(),
            chats: Vec::new(),
            archived_count: 0,
            total_unread: 0,
            active_chat_id: None,
            messages: Vec::new(),
            has_more_local_messages: false,
            loading_older_messages: false,
            composer_text: String::new(),
            composer_mode: ComposerMode::Normal,
            emoji_picker_open: false,
            right_drawer: RightDrawerMode::Closed,
            active_details: None,
            search_in_chat_query: String::new(),
            search_in_chat_results: Vec::new(),
            statuses: Vec::new(),
            active_status_id: None,
            channels: Vec::new(),
            communities: Vec::new(),
            starred_messages: Vec::new(),
            profile_name_draft: String::new(),
            profile_about_draft: String::new(),
            lightbox_image: None,
            memory_stats,
            toast_error: None,
        };
        (state, Task::none())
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

    pub fn active_chat(&self) -> Option<&ChatSummary> {
        let active = self.active_chat_id.as_ref()?;
        self.chats.iter().find(|c| &c.id == active)
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::ToggleTheme => {
                self.theme_mode = self.theme_mode.toggled();
            }
            Message::WindowResized(width, height) => {
                self.window_width = width;
                self.window_height = height;
            }
            Message::SelectNavTab(tab) => {
                self.nav_tab = tab;
            }
            Message::SelectChatFilter(filter) => {
                self.chat_filter = filter;
            }
            Message::SearchChatsChanged(query) => {
                self.search_query = query;
            }
            Message::SelectChat(chat_id) => {
                self.active_chat_id = Some(chat_id);
            }
            Message::CloseActiveChat => {
                self.active_chat_id = None;
                self.messages.clear();
            }
            Message::ComposerInputChanged(value) => {
                self.composer_text = value;
            }
            Message::ToggleRightDrawer(mode) => {
                self.right_drawer = if self.right_drawer == mode {
                    RightDrawerMode::Closed
                } else {
                    mode
                };
            }
            Message::SelectPairingTab(tab) => {
                self.pairing_tab = tab;
            }
            Message::RefreshMemoryStats => {
                self.memory_stats = baseline_memory_stats(self.messages.len(), self.chats.len());
            }
            Message::DismissToast => {
                self.toast_error = None;
            }
            _ => {}
        }
        Task::none()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::none()
    }
}
