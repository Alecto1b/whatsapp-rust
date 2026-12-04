pub mod chat_window;
pub mod demo_seed;

use crate::backend::{BackendHandle, baseline_memory_stats, sample_process_memory};
use crate::model::{
    ACTIVE_MESSAGE_WINDOW_LIMIT, AppConfig, AuthState, BackendCommand, BackendEvent,
    CHAT_PAGE_SIZE, ChannelSummary, ChatDetails, ChatFilter, ChatId, ChatSummary, CommunitySummary,
    ComposerMode, DemoMode, MediaBadge, MediaDownloadState, MemoryStats, MessageContent, NavTab,
    PairingTab, PresenceState, QuotedMessage, ReceiptStatus, RightDrawerMode, StarredMessageItem,
    StatusItem, ThemeMode, UiMessage, avatar_color_index_for,
};
use crate::state::chat_window::{ChatWindow, apply_local_reaction, upgrade_receipt};
use crate::state::demo_seed::{DemoStore, demo_pair_code_for_phone, demo_pairing_auth};
use crate::theme;
use crate::timefmt;
use iced::{Subscription, Task, Theme};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const GROUP_WINDOW_SECS: i64 = 300;
const OLDER_HISTORY_PAGE_SIZE: usize = 40;
const MEMORY_POLL_INTERVAL_SECS: u64 = 5;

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
    ToggleMarkUnread(ChatId),
    ToggleFavoriteChat(ChatId),
    ToggleChatMenu,
    ChatMenuAction(Box<Message>),
    RequestClearChat(ChatId),
    CancelClearChat,
    ToggleDeveloperPanel,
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
    pub chat_menu_open: bool,
    pub clear_chat_prompt: Option<ChatId>,
    pub developer_panel_open: bool,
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
    demo_store: Option<DemoStore>,
    backend_session_id: u64,
    next_temp_id: u64,
    typing_sent_for: Option<ChatId>,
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

impl AppState {
    pub fn boot(config: AppConfig) -> (Self, Task<Message>) {
        let theme_mode = config.initial_theme;
        let initial_phone = config.phone_pair.clone().unwrap_or_default();
        let initial_pairing_tab = if config.phone_pair.is_some() {
            PairingTab::PhoneNumber
        } else {
            PairingTab::QrCode
        };

        let mut toast_error = None;
        let backend = match config.demo_mode {
            DemoMode::Live => match BackendHandle::spawn(config.clone()) {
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

        let mut state = Self {
            config,
            backend,
            theme_mode,
            window_width: 1360.0,
            window_height: 840.0,
            auth: AuthState::Initializing,
            pairing_tab: initial_pairing_tab,
            country_code: "+1".to_string(),
            phone_input: initial_phone,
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
            chat_menu_open: false,
            clear_chat_prompt: None,
            developer_panel_open: false,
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
            memory_stats: baseline_memory_stats(0, 0),
            toast_error,
            demo_store: None,
            backend_session_id: 1,
            next_temp_id: 1,
            typing_sent_for: None,
        };

        match state.config.demo_mode {
            DemoMode::DemoChats => state.init_demo_chats(),
            DemoMode::DemoPairing => state.init_demo_pairing(),
            DemoMode::Live => {}
        }

        state.refresh_local_memory_stats();
        (state, Task::none())
    }

    fn init_demo_chats(&mut self) {
        let dataset = demo_seed::build_demo_dataset();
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

    pub fn active_chat(&self) -> Option<&ChatSummary> {
        let active = self.active_chat_id.as_ref()?;
        self.chats.iter().find(|c| &c.id == active)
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

    /// Returns chats filtered for the current nav tab (`Chats` vs `Archived`),
    /// active filter pill (`All` / `Unread` / `Favorites` / `Groups`), and search query.
    pub fn visible_chats(&self) -> Vec<&ChatSummary> {
        let show_archived = matches!(self.nav_tab, NavTab::Archived);
        let query = self.search_query.trim().to_lowercase();

        self.chats
            .iter()
            .filter(|chat| chat.is_archived == show_archived)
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
            .collect()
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
        match message {
            Message::BackendEvent(event) => self.handle_backend_event(*event),
            Message::WindowResized(width, height) => {
                self.window_width = width;
                self.window_height = height;
            }
            Message::ToggleTheme => {
                self.theme_mode = self.theme_mode.toggled();
            }
            Message::SelectNavTab(tab) => self.handle_select_nav_tab(tab),
            Message::SelectChatFilter(filter) => {
                self.chat_filter = filter;
                self.request_live_chats();
            }
            Message::SearchChatsChanged(query) => {
                self.search_query = query;
                self.request_live_chats();
            }
            Message::SelectChat(chat_id) => self.handle_select_chat(chat_id),
            Message::CloseActiveChat => self.handle_close_active_chat(),
            Message::LoadOlderMessages => self.handle_load_older_messages(),
            Message::ComposerInputChanged(value) => self.handle_composer_input_changed(value),
            Message::SendComposerMessage => self.handle_send_composer_message(),
            Message::StartReply(quoted) => {
                self.composer_mode = ComposerMode::ReplyingTo(quoted);
            }
            Message::StartEdit {
                message_id,
                original_text,
            } => {
                self.composer_text = original_text.clone();
                self.composer_mode = ComposerMode::Editing {
                    message_id,
                    original_text,
                };
            }
            Message::CancelComposerMode => {
                if matches!(self.composer_mode, ComposerMode::Editing { .. }) {
                    self.composer_text.clear();
                }
                self.composer_mode = ComposerMode::Normal;
            }
            Message::ToggleEmojiPicker => {
                self.emoji_picker_open = !self.emoji_picker_open;
            }
            Message::InsertEmoji(emoji) => {
                self.composer_text.push_str(&emoji);
            }
            Message::SendReaction { message_id, emoji } => {
                self.handle_send_reaction(message_id, emoji);
            }
            Message::RevokeMessage(message_id) => self.handle_revoke_message(message_id),
            Message::DeleteMessageForMe(message_id) => {
                self.handle_delete_message_for_me(message_id)
            }
            Message::ToggleStarMessage(message_id) => self.handle_toggle_star_message(message_id),
            Message::DownloadMedia(message_id) => self.handle_download_media(message_id),
            Message::OpenLightbox(path) => {
                self.lightbox_image = Some(path);
            }
            Message::CloseLightbox => {
                self.lightbox_image = None;
            }
            Message::ToggleRightDrawer(mode) => self.handle_toggle_right_drawer(mode),
            Message::SearchInChatChanged(query) => self.handle_search_in_chat_changed(query),
            Message::SubmitSearchInChat => self.handle_submit_search_in_chat(),
            Message::TogglePinChat(chat_id) => self.handle_toggle_pin_chat(chat_id),
            Message::ToggleMuteChat(chat_id) => self.handle_toggle_mute_chat(chat_id),
            Message::ToggleArchiveChat(chat_id) => self.handle_toggle_archive_chat(chat_id),
            Message::ToggleBlockChat(chat_id) => self.handle_toggle_block_chat(chat_id),
            Message::ToggleMarkUnread(chat_id) => self.handle_toggle_mark_unread(chat_id),
            Message::ToggleFavoriteChat(chat_id) => self.handle_toggle_favorite_chat(chat_id),
            Message::ToggleChatMenu => {
                self.chat_menu_open = !self.chat_menu_open;
            }
            Message::ChatMenuAction(action) => {
                self.chat_menu_open = false;
                return self.update(*action);
            }
            Message::RequestClearChat(chat_id) => {
                self.clear_chat_prompt = Some(chat_id);
            }
            Message::CancelClearChat => {
                self.clear_chat_prompt = None;
            }
            Message::ToggleDeveloperPanel => {
                self.developer_panel_open = !self.developer_panel_open;
            }
            Message::ClearChat(chat_id) => {
                self.clear_chat_prompt = None;
                self.handle_clear_chat(chat_id);
            }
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
            Message::SelectStatus(status_id) => {
                if let Some(status) = self.statuses.iter_mut().find(|s| s.id == status_id) {
                    status.seen = true;
                }
                self.active_status_id = Some(status_id);
            }
            Message::CloseStatusViewer => {
                self.active_status_id = None;
            }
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
        }
        Task::none()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subs = Vec::with_capacity(3);
        subs.push(
            iced::window::resize_events()
                .map(|(_id, size)| Message::WindowResized(size.width, size.height)),
        );
        subs.push(
            iced::time::every(Duration::from_secs(MEMORY_POLL_INTERVAL_SECS))
                .map(|_| Message::RefreshMemoryStats),
        );
        if let Some(backend) = &self.backend {
            let feed = BackendEventFeed {
                session_id: self.backend_session_id,
                receiver: backend.event_receiver(),
            };
            subs.push(Subscription::run_with(feed, backend_event_stream));
        }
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
            } else {
                unread = unread.saturating_add(chat.unread_count);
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
        Arc::from(format!("local-tmp-{}", self.next_temp_id))
    }

    fn handle_select_nav_tab(&mut self, tab: NavTab) {
        self.nav_tab = tab;
        self.chat_menu_open = false;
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
            NavTab::Status => {}
        }
    }

    fn handle_select_chat(&mut self, chat_id: ChatId) {
        let same_chat = self.active_chat_id.as_ref() == Some(&chat_id);
        self.stop_typing_if_needed();

        if !same_chat {
            self.with_chat_window(|win| win.switch_chat(Some(chat_id.clone())));
            self.composer_text.clear();
            self.composer_mode = ComposerMode::Normal;
            self.emoji_picker_open = false;
            self.chat_menu_open = false;
            self.clear_chat_prompt = None;
            self.search_in_chat_query.clear();
            self.search_in_chat_results.clear();
            self.active_details = None;
            self.lightbox_image = None;
        }

        if let Some(chat) = self.chats.iter_mut().find(|c| c.id == chat_id) {
            if chat.is_archived && !matches!(self.nav_tab, NavTab::Archived) {
                self.nav_tab = NavTab::Archived;
            } else if !chat.is_archived && !matches!(self.nav_tab, NavTab::Chats | NavTab::Archived)
            {
                self.nav_tab = NavTab::Chats;
            }
            chat.unread_count = 0;
        }
        self.recompute_chat_counters();

        if let Some(store) = &self.demo_store {
            let (page, has_more) = store.initial_page(&chat_id);
            let details = store.details_by_chat.get(&chat_id).cloned();
            self.with_chat_window(|win| {
                win.load_page(&chat_id, page, has_more, false);
            });
            self.active_details = details;
            self.refresh_local_memory_stats();
            return;
        }

        self.send_backend(BackendCommand::LoadMessages {
            chat_id: chat_id.clone(),
            before_ts: None,
            limit: ACTIVE_MESSAGE_WINDOW_LIMIT,
        });
        self.send_backend(BackendCommand::LoadChatDetails {
            chat_id: chat_id.clone(),
        });
        self.send_backend(BackendCommand::SubscribePresence {
            chat_id: chat_id.clone(),
        });
        self.send_backend(BackendCommand::MarkChatRead {
            chat_id,
            message_ids: Vec::new(),
        });
        self.refresh_local_memory_stats();
    }

    fn handle_close_active_chat(&mut self) {
        self.stop_typing_if_needed();
        self.with_chat_window(|win| win.switch_chat(None));
        self.composer_text.clear();
        self.composer_mode = ComposerMode::Normal;
        self.emoji_picker_open = false;
        self.chat_menu_open = false;
        self.clear_chat_prompt = None;
        self.right_drawer = RightDrawerMode::Closed;
        self.active_details = None;
        self.search_in_chat_query.clear();
        self.search_in_chat_results.clear();
        self.lightbox_image = None;
        self.refresh_local_memory_stats();
    }

    fn handle_load_older_messages(&mut self) {
        if self.loading_older_messages {
            return;
        }
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        let oldest = self
            .messages
            .first()
            .map(|msg| (Arc::clone(&msg.id), msg.timestamp));

        if let Some(store) = &self.demo_store {
            let Some((_, oldest_ts)) = oldest else {
                return;
            };
            let (older, has_more) = store.older_page(&chat_id, oldest_ts, OLDER_HISTORY_PAGE_SIZE);
            self.with_chat_window(|win| {
                win.load_page(&chat_id, older, has_more, true);
            });
            self.refresh_local_memory_stats();
            return;
        }

        self.loading_older_messages = true;
        if self.has_more_local_messages {
            self.send_backend(BackendCommand::LoadMessages {
                chat_id,
                before_ts: oldest.map(|(_, ts)| ts),
                limit: OLDER_HISTORY_PAGE_SIZE,
            });
        } else if let Some((oldest_msg_id, oldest_ts)) = oldest {
            self.send_backend(BackendCommand::FetchOlderHistory {
                chat_id,
                oldest_msg_id,
                oldest_ts,
                count: OLDER_HISTORY_PAGE_SIZE as u32,
            });
        } else {
            self.loading_older_messages = false;
        }
    }

    fn handle_composer_input_changed(&mut self, value: String) {
        self.composer_text = value;
        if self.is_demo_mode() {
            return;
        }
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        let is_typing = !self.composer_text.trim().is_empty();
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
        let text = self.composer_text.trim().to_string();
        if text.is_empty() {
            return;
        }

        let mode = std::mem::take(&mut self.composer_mode);
        self.composer_text.clear();
        self.emoji_picker_open = false;
        self.stop_typing_if_needed();

        if let ComposerMode::Editing { message_id, .. } = mode {
            self.with_chat_window(|win| {
                win.patch_edit(&chat_id, message_id.as_ref(), text.clone());
            });
            if let Some(store) = &mut self.demo_store {
                if let Some(list) = store.messages_by_chat.get_mut(&chat_id)
                    && let Some(msg) = list.iter_mut().find(|m| m.id == message_id)
                {
                    match &mut msg.content {
                        MessageContent::Text(body) => *body = text.clone(),
                        MessageContent::Media { caption, .. } => *caption = Some(text.clone()),
                        _ => {}
                    }
                    msg.is_edited = true;
                }
                self.sync_demo_chat_summary_from_tail(&chat_id);
                self.sync_demo_starred();
            } else {
                self.send_backend(BackendCommand::EditMessage {
                    chat_id,
                    message_id,
                    new_text: text,
                });
            }
            return;
        }

        let reply_to = match mode {
            ComposerMode::ReplyingTo(quoted) => Some(quoted),
            ComposerMode::Normal | ComposerMode::Editing { .. } => None,
        };

        let (sender_jid, sender_name) = match &self.auth {
            AuthState::Connected {
                self_jid,
                self_name,
                ..
            } => (Arc::clone(self_jid), Arc::from(self_name.as_str())),
            _ => (Arc::from("me"), Arc::from("You")),
        };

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

        self.with_chat_window(|win| {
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
        let from_me = self
            .messages
            .iter()
            .find(|m| m.id == message_id)
            .is_some_and(|m| m.from_me);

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

    fn handle_download_media(&mut self, message_id: Arc<str>) {
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        if let Some(store) = &mut self.demo_store {
            if let Some(msg) = self.messages.iter_mut().find(|m| m.id == message_id)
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

        self.with_chat_window(|win| {
            win.patch_media_downloading(&chat_id, message_id.as_ref());
        });
        self.send_backend(BackendCommand::DownloadMedia {
            chat_id,
            message_id,
        });
    }

    fn handle_toggle_right_drawer(&mut self, mode: RightDrawerMode) {
        if self.right_drawer == mode {
            self.right_drawer = RightDrawerMode::Closed;
            if matches!(mode, RightDrawerMode::SearchInChat) {
                self.search_in_chat_query.clear();
                self.search_in_chat_results.clear();
            }
            return;
        }
        self.right_drawer = mode;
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
        self.search_in_chat_query = query;
        if self.search_in_chat_query.trim().is_empty() {
            self.search_in_chat_results.clear();
            return;
        }
        if let Some(store) = &self.demo_store
            && let Some(chat_id) = &self.active_chat_id
        {
            self.search_in_chat_results =
                store.search_in_chat(chat_id, &self.search_in_chat_query, 50);
        }
    }

    fn handle_submit_search_in_chat(&mut self) {
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        let query = self.search_in_chat_query.trim().to_string();
        if query.is_empty() {
            self.search_in_chat_results.clear();
            return;
        }
        if let Some(store) = &self.demo_store {
            self.search_in_chat_results = store.search_in_chat(&chat_id, &query, 50);
            return;
        }
        self.send_backend(BackendCommand::SearchMessagesInChat {
            chat_id,
            query,
            limit: 50,
        });
    }

    fn handle_toggle_pin_chat(&mut self, chat_id: ChatId) {
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == chat_id) else {
            return;
        };
        chat.is_pinned = !chat.is_pinned;
        let pinned = chat.is_pinned;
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
        if !self.is_demo_mode() {
            self.send_backend(BackendCommand::TogglePin { chat_id, pinned });
        }
    }

    fn handle_toggle_mute_chat(&mut self, chat_id: ChatId) {
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == chat_id) else {
            return;
        };
        chat.is_muted = !chat.is_muted;
        let muted = chat.is_muted;

        if let Some(details) = &mut self.active_details
            && details.chat_id == chat_id
        {
            details.is_muted = muted;
        }
        if let Some(store) = &mut self.demo_store
            && let Some(details) = store.details_by_chat.get_mut(&chat_id)
        {
            details.is_muted = muted;
        }
        if !self.is_demo_mode() {
            self.send_backend(BackendCommand::ToggleMute { chat_id, muted });
        }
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
        if !self.is_demo_mode() {
            self.send_backend(BackendCommand::ToggleBlock {
                chat_id,
                blocked: next_blocked,
            });
        }
    }

    fn handle_toggle_mark_unread(&mut self, chat_id: ChatId) {
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == chat_id) else {
            return;
        };
        let mark_read = chat.unread_count > 0;
        chat.unread_count = if mark_read { 0 } else { 1 };
        self.recompute_chat_counters();

        if mark_read && !self.is_demo_mode() {
            self.send_backend(BackendCommand::MarkChatRead {
                chat_id,
                message_ids: Vec::new(),
            });
        }
    }

    fn handle_toggle_favorite_chat(&mut self, chat_id: ChatId) {
        if let Some(chat) = self.chats.iter_mut().find(|c| c.id == chat_id) {
            chat.is_favorite = !chat.is_favorite;
        }
    }

    fn handle_clear_chat(&mut self, chat_id: ChatId) {
        if self.active_chat_id.as_ref() == Some(&chat_id) {
            self.with_chat_window(ChatWindow::clear);
            self.search_in_chat_results.clear();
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
        if self.active_chat_id.as_ref() == Some(&chat_id) {
            self.handle_close_active_chat();
        }
        self.chats.retain(|c| c.id != chat_id);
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
        self.handle_close_active_chat();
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

    fn handle_backend_event(&mut self, event: BackendEvent) {
        match event {
            BackendEvent::AuthChanged(auth) => {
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
                self.auth = auth;
                if became_connected {
                    self.request_live_chats();
                    self.send_backend(BackendCommand::LoadStarredMessages);
                    self.send_backend(BackendCommand::LoadChannels);
                    self.send_backend(BackendCommand::LoadCommunities);
                    self.send_backend(BackendCommand::RequestMemoryStats);
                }
            }
            BackendEvent::ChatsLoaded {
                mut chats,
                archived_count,
                total_unread,
            } => {
                sort_chats(&mut chats);
                self.chats = chats;
                self.archived_count = archived_count;
                self.total_unread = total_unread;
                self.refresh_local_memory_stats();
            }
            BackendEvent::ChatUpserted(chat) => {
                let incoming = *chat;
                if let Some(existing) = self.chats.iter_mut().find(|c| c.id == incoming.id) {
                    *existing = incoming;
                } else {
                    self.chats.push(incoming);
                }
                sort_chats(&mut self.chats);
                self.recompute_chat_counters();
                self.refresh_local_memory_stats();
            }
            BackendEvent::ChatRemoved(chat_id) => {
                if self.active_chat_id.as_ref() == Some(&chat_id) {
                    self.handle_close_active_chat();
                }
                self.chats.retain(|c| c.id != chat_id);
                self.recompute_chat_counters();
                self.refresh_local_memory_stats();
            }
            BackendEvent::MessagesLoaded {
                chat_id,
                messages,
                has_more_local,
                prepend,
            } => {
                let loaded = self.with_chat_window(|win| {
                    win.load_page(&chat_id, messages, has_more_local, prepend)
                });
                if loaded {
                    self.refresh_local_memory_stats();
                    if !prepend {
                        let unread_ids: Vec<Arc<str>> = self
                            .messages
                            .iter()
                            .filter(|m| !m.from_me)
                            .rev()
                            .take(20)
                            .map(|m| Arc::clone(&m.id))
                            .collect();
                        if !unread_ids.is_empty() {
                            self.send_backend(BackendCommand::MarkChatRead {
                                chat_id,
                                message_ids: unread_ids,
                            });
                        }
                    }
                }
            }
            BackendEvent::MessageUpserted(msg) => {
                let incoming = *msg;
                let chat_id = incoming.chat_id.clone();
                let is_active = self.active_chat_id.as_ref() == Some(&chat_id);
                let (preview, badge) = summarize_message_content(&incoming.content);

                if is_active {
                    self.with_chat_window(|win| {
                        win.upsert_message(incoming.clone());
                    });
                    if !incoming.from_me {
                        self.send_backend(BackendCommand::MarkChatRead {
                            chat_id: chat_id.clone(),
                            message_ids: vec![Arc::clone(&incoming.id)],
                        });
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
                    if !is_active && !incoming.from_me {
                        chat.unread_count = chat.unread_count.saturating_add(1);
                    }
                }
                sort_chats(&mut self.chats);
                self.recompute_chat_counters();
                self.refresh_local_memory_stats();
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
                self.with_chat_window(|win| {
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
            }
            BackendEvent::MessageRevoked {
                chat_id,
                message_id,
            } => {
                self.with_chat_window(|win| {
                    win.patch_revoke(&chat_id, message_id.as_ref());
                });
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
            BackendEvent::SearchResults {
                chat_id,
                query,
                results,
            } => {
                if self.active_chat_id.as_ref() == Some(&chat_id)
                    && self.search_in_chat_query.trim() == query.trim()
                {
                    self.search_in_chat_results = results;
                }
            }
            BackendEvent::ChatDetailsLoaded(details) => {
                let details = *details;
                if self.active_chat_id.as_ref() == Some(&details.chat_id) {
                    self.active_details = Some(details);
                }
            }
            BackendEvent::StarredMessagesLoaded(items) => {
                self.starred_messages = items;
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
                self.with_chat_window(|win| {
                    win.patch_media_ready(&chat_id, message_id.as_ref(), local_path, thumb_path);
                });
            }
            BackendEvent::MediaFailed {
                chat_id,
                message_id,
                error,
            } => {
                self.with_chat_window(|win| {
                    win.patch_media_failed(&chat_id, message_id.as_ref(), error.clone());
                });
                self.toast_error = Some(error);
            }
            BackendEvent::AvatarReady { chat_id, path } => {
                if let Some(chat) = self.chats.iter_mut().find(|c| c.id == chat_id) {
                    chat.avatar_path = Some(path);
                }
            }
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
        }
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
        MessageContent::Text(body) => (body.clone(), None),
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
        }));
        let _ = state.update(Message::ComposerInputChanged(
            "Testing demo reply bubble".to_string(),
        ));
        let _ = state.update(Message::SendComposerMessage);

        assert_eq!(state.messages.len(), initial_len + 1);
        assert!(state.composer_text.is_empty());
        assert_eq!(state.composer_mode, ComposerMode::Normal);
        let sent_id = Arc::clone(&state.messages.last().expect("sent msg").id);
        assert!(state.messages.last().expect("sent msg").quoted.is_some());

        // Edit the sent message.
        let _ = state.update(Message::StartEdit {
            message_id: Arc::clone(&sent_id),
            original_text: "Testing demo reply bubble".to_string(),
        });
        let _ = state.update(Message::ComposerInputChanged(
            "Edited demo reply bubble".to_string(),
        ));
        let _ = state.update(Message::SendComposerMessage);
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
        assert!(state.search_in_chat_results.iter().any(|m| m.id == sent_id));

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

        let _ = state.update(Message::RequestClearChat(chat_id.clone()));
        assert_eq!(state.messages.len(), before);
        let _ = state.update(Message::CancelClearChat);
        assert_eq!(state.clear_chat_prompt, None);
        assert_eq!(state.messages.len(), before);

        let _ = state.update(Message::RequestClearChat(chat_id.clone()));
        let _ = state.update(Message::ClearChat(chat_id));
        assert_eq!(state.clear_chat_prompt, None);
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

        let _ = state.update(Message::ToggleChatMenu);
        assert!(state.chat_menu_open);
        let _ = state.update(Message::ChatMenuAction(Box::new(Message::TogglePinChat(
            rust_core.clone(),
        ))));
        assert!(!state.chat_menu_open);
        assert_ne!(
            state
                .chats
                .iter()
                .find(|c| c.id == rust_core)
                .map(|c| c.is_pinned),
            pinned
        );

        let _ = state.update(Message::ToggleChatMenu);
        let _ = state.update(Message::RequestClearChat(rust_core));
        let _ = state.update(Message::SelectChat(maya));
        assert!(!state.chat_menu_open);
        assert_eq!(state.clear_chat_prompt, None);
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
