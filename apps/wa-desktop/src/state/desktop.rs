//! The window lives and dies inside an `iced::daemon`: winit cannot hide a Wayland
//! window, so hiding to the tray closes it and showing opens a fresh one.

use super::chats::ChatsAction;
use super::{AppState, Message};
use crate::desktop::link::{LaunchRequest, PhoneLink};
use crate::desktop::tray::{self, TrayEvent, TrayHandle, TrayModel};
use crate::desktop::window_prefs::{WindowPrefs, ZoomLevel};
use crate::desktop::window_settings;
use crate::model::{AppConfig, NavTab};
use iced::{Point, Size, Subscription, Task, window};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct DesktopLaunch {
    pub start_hidden: bool,
    pub request: LaunchRequest,
    pub later_requests: async_channel::Receiver<LaunchRequest>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum TrayHost {
    #[default]
    Starting,
    Present,
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowShortcut {
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Close,
    Quit,
}

#[derive(Debug, Clone, Copy)]
pub enum WindowChange {
    Resized(Size),
    Moved,
    CloseRequested,
    Closed,
}

#[derive(Debug, Clone)]
pub enum DesktopAction {
    TrayStarted(Option<TrayHandle>),
    Tray(TrayEvent),
    Launched(LaunchRequest),
    Window(window::Id, WindowChange),
    Placed {
        maximized: bool,
        position: Option<Point>,
    },
}

#[derive(Debug, Default)]
pub struct DesktopShell {
    window: Option<window::Id>,
    prefs: WindowPrefs,
    /// Size from the last resize, kept once the window proves not to be maximized.
    pending_size: Option<Size>,
    host: TrayHost,
    tray: Option<TrayHandle>,
    shown: Option<TrayModel>,
    revision: u64,
    start_hidden: bool,
    /// A chat link that arrived before the chat list did.
    pending_link: Option<PhoneLink>,
    /// `None` keeps tests and previews from writing window settings.
    data_dir: Option<PathBuf>,
    tray_events: Option<async_channel::Receiver<TrayEvent>>,
    later_requests: Option<async_channel::Receiver<LaunchRequest>>,
}

/// The daemon's update: every change may load the chats a parked link waits for, and
/// may move the unread count or window visibility the tray shows.
pub fn update(state: &mut AppState, message: Message) -> Task<Message> {
    let task = state.update(message);
    let link = state.open_pending_link();
    Task::batch([task, link, state.sync_tray()])
}

struct TrayFeed(async_channel::Receiver<TrayEvent>);

impl Hash for TrayFeed {
    fn hash<H: Hasher>(&self, state: &mut H) {
        "tray-events".hash(state);
    }
}

fn tray_stream(feed: &TrayFeed) -> impl futures::Stream<Item = Message> + Send + use<> {
    futures::stream::unfold(feed.0.clone(), |rx| async move {
        let event = rx.recv().await.ok()?;
        Some((Message::Desktop(DesktopAction::Tray(event)), rx))
    })
}

struct LaunchFeed(async_channel::Receiver<LaunchRequest>);

impl Hash for LaunchFeed {
    fn hash<H: Hasher>(&self, state: &mut H) {
        "launch-requests".hash(state);
    }
}

fn launch_stream(feed: &LaunchFeed) -> impl futures::Stream<Item = Message> + Send + use<> {
    futures::stream::unfold(feed.0.clone(), |rx| async move {
        let request = rx.recv().await.ok()?;
        Some((Message::Desktop(DesktopAction::Launched(request)), rx))
    })
}

fn window_event(
    event: iced::Event,
    _status: iced::event::Status,
    id: window::Id,
) -> Option<Message> {
    let iced::Event::Window(event) = event else {
        return None;
    };
    let change = match event {
        window::Event::Opened { size, .. } | window::Event::Resized(size) => {
            WindowChange::Resized(size)
        }
        window::Event::Moved(_) => WindowChange::Moved,
        window::Event::CloseRequested => WindowChange::CloseRequested,
        window::Event::Closed => WindowChange::Closed,
        _ => return None,
    };
    Some(Message::Desktop(DesktopAction::Window(id, change)))
}

impl AppState {
    pub fn boot_desktop(
        config: AppConfig,
        launch: DesktopLaunch,
        theme_override: Option<crate::model::ThemeMode>,
    ) -> (Self, Task<Message>) {
        let data_dir = config.data_dir.clone();
        let (mut state, boot) = Self::boot_with_theme_override(config, theme_override);
        let (tray_tx, tray_rx) = async_channel::unbounded();
        state.desktop = DesktopShell {
            prefs: WindowPrefs::load(&data_dir),
            data_dir: Some(data_dir),
            start_hidden: launch.start_hidden,
            tray_events: Some(tray_rx),
            later_requests: Some(launch.later_requests),
            ..DesktopShell::default()
        };
        let open = state.desktop.prefs.open_size();
        state.window_width = open.width;
        state.window_height = open.height;
        let tray = Task::perform(tray::spawn(state.tray_model(), tray_tx), |handle| {
            Message::Desktop(DesktopAction::TrayStarted(handle))
        });
        let window = match (launch.request, launch.start_hidden) {
            (LaunchRequest::Show, true) => Task::none(),
            (LaunchRequest::Show, false) => state.show_window(),
            (LaunchRequest::OpenChat(phone), _) => state.open_link(phone),
        };
        (state, Task::batch([boot, tray, window]))
    }

    pub fn window_scale(&self, _window: window::Id) -> f32 {
        self.desktop.prefs.zoom.factor()
    }

    pub(super) fn desktop_subscriptions(&self) -> impl Iterator<Item = Subscription<Message>> {
        let tray = self
            .desktop
            .tray_events
            .clone()
            .map(|rx| Subscription::run_with(TrayFeed(rx), tray_stream));
        let launches = self
            .desktop
            .later_requests
            .clone()
            .map(|rx| Subscription::run_with(LaunchFeed(rx), launch_stream));
        [Some(iced::event::listen_with(window_event)), tray, launches]
            .into_iter()
            .flatten()
    }

    pub(super) fn handle_desktop(&mut self, action: DesktopAction) -> Task<Message> {
        match action {
            DesktopAction::TrayStarted(handle) => {
                self.desktop.host = if handle.is_some() {
                    TrayHost::Present
                } else {
                    TrayHost::Missing
                };
                self.desktop.tray = handle;
                self.desktop.shown = None;
                if self.desktop.host == TrayHost::Missing && self.desktop.start_hidden {
                    return self.show_window();
                }
                Task::none()
            }
            DesktopAction::Tray(TrayEvent::HostAvailable(present)) => {
                self.desktop.host = if present {
                    TrayHost::Present
                } else {
                    TrayHost::Missing
                };
                Task::none()
            }
            DesktopAction::Tray(TrayEvent::Show) | DesktopAction::Launched(LaunchRequest::Show) => {
                self.show_window()
            }
            DesktopAction::Tray(TrayEvent::ToggleWindow) => match self.desktop.window {
                Some(_) => self.hide_window(),
                None => self.show_window(),
            },
            DesktopAction::Tray(TrayEvent::Quit) => self.quit(),
            DesktopAction::Launched(LaunchRequest::OpenChat(phone)) => self.open_link(phone),
            DesktopAction::Window(id, change) => self.handle_window_change(id, change),
            DesktopAction::Placed {
                maximized,
                position,
            } => {
                let prefs = match (maximized, self.desktop.pending_size) {
                    (false, Some(size)) => self.desktop.prefs.with_bounds(size, position),
                    _ => self.desktop.prefs,
                };
                self.desktop.prefs = WindowPrefs { maximized, ..prefs };
                Task::none()
            }
        }
    }

    pub(super) fn handle_window_shortcut(&mut self, shortcut: WindowShortcut) -> Task<Message> {
        let zoom = self.desktop.prefs.zoom;
        match shortcut {
            WindowShortcut::ZoomIn => self.set_zoom(zoom.zoom_in()),
            WindowShortcut::ZoomOut => self.set_zoom(zoom.zoom_out()),
            WindowShortcut::ZoomReset => self.set_zoom(ZoomLevel::default()),
            WindowShortcut::Close => self.close_window(),
            WindowShortcut::Quit => self.quit(),
        }
    }

    /// Notification clicks and later launches bring the window back, like `window.show()`.
    pub(super) fn show_window(&mut self) -> Task<Message> {
        if let Some(id) = self.desktop.window {
            return window::gain_focus(id);
        }
        let (id, opened) = window::open(window_settings(&self.desktop.prefs));
        self.desktop.window = Some(id);
        self.desktop.pending_size = None;
        opened.discard()
    }

    fn open_link(&mut self, phone: PhoneLink) -> Task<Message> {
        let shown = self.show_window();
        self.desktop.pending_link = Some(phone);
        Task::batch([shown, self.open_pending_link()])
    }

    /// A known chat opens directly; any other number starts a new contact with it filled in.
    fn open_pending_link(&mut self) -> Task<Message> {
        if self.chats.is_empty() {
            return Task::none();
        }
        let Some(phone) = self.desktop.pending_link.take() else {
            return Task::none();
        };
        let number = phone.chat_id();
        let chat_id = self.chat_of_person(number.clone());
        if self.chats.iter().any(|chat| chat.id == chat_id) {
            return self.update(Message::SelectChat(chat_id));
        }
        if chat_id != number {
            let title = std::sync::Arc::from(crate::phone::format_digits(phone.digits()));
            return self.open_chat_with(chat_id, title);
        }
        let tab = self.update(Message::SelectNavTab(NavTab::NewChat));
        let form = self.update(Message::Chats(ChatsAction::OpenContactForm(None)));
        let number = crate::phone::format_digits(phone.digits());
        let filled = self.update(Message::Chats(ChatsAction::ContactPhoneChanged(number)));
        Task::batch([tab, form, filled])
    }

    fn handle_window_change(&mut self, id: window::Id, change: WindowChange) -> Task<Message> {
        if self.desktop.window != Some(id) {
            return Task::none();
        }
        match change {
            WindowChange::Resized(size) => {
                self.desktop.pending_size = Some(size);
                query_placement(id)
            }
            WindowChange::Moved => query_placement(id),
            WindowChange::CloseRequested => self.close_window(),
            WindowChange::Closed => {
                self.cancel_demo_delete();
                self.desktop.window = None;
                self.handle_window_focus(false);
                match self.desktop.host {
                    TrayHost::Present => Task::none(),
                    TrayHost::Starting | TrayHost::Missing => self.quit(),
                }
            }
        }
    }

    /// Without a tray host a hidden window could never come back, so closing quits.
    fn close_window(&mut self) -> Task<Message> {
        match self.desktop.host {
            TrayHost::Present => self.hide_window(),
            TrayHost::Starting | TrayHost::Missing => self.quit(),
        }
    }

    fn hide_window(&mut self) -> Task<Message> {
        self.cancel_demo_delete();
        let Some(id) = self.desktop.window.take() else {
            return Task::none();
        };
        self.save_window_prefs();
        self.handle_window_focus(false);
        window::close(id)
    }

    fn quit(&mut self) -> Task<Message> {
        self.cancel_demo_delete();
        self.save_window_prefs();
        self.save_drafts_now();
        iced::exit()
    }

    fn set_zoom(&mut self, zoom: ZoomLevel) -> Task<Message> {
        if zoom == self.desktop.prefs.zoom {
            return Task::none();
        }
        let ratio = self.desktop.prefs.zoom.factor() / zoom.factor();
        // iced reports no resize when only the scale changes, so the layout width is rescaled here.
        self.window_width *= ratio;
        self.window_height *= ratio;
        self.desktop.pending_size = self.desktop.pending_size.map(|size| size * ratio);
        self.desktop.prefs.zoom = zoom;
        self.save_window_prefs();
        Task::none()
    }

    fn save_window_prefs(&self) {
        if let Some(dir) = &self.desktop.data_dir
            && let Err(e) = self.desktop.prefs.save(dir)
        {
            log::warn!("{e}");
        }
    }

    fn tray_model(&self) -> TrayModel {
        TrayModel {
            unread_chats: self.total_unread,
            window_visible: self.desktop.window.is_some(),
        }
    }

    fn sync_tray(&mut self) -> Task<Message> {
        let model = self.tray_model();
        let Some(handle) = self.desktop.tray.clone() else {
            return Task::none();
        };
        if self.desktop.shown == Some(model) {
            return Task::none();
        }
        self.desktop.shown = Some(model);
        self.desktop.revision += 1;
        Task::future(handle.show(model, self.desktop.revision)).discard()
    }
}

/// Positions come from `window::position` rather than the event, which reports them zoomed.
fn query_placement(id: window::Id) -> Task<Message> {
    window::is_maximized(id).then(move |maximized| {
        window::position(id).map(move |position| {
            Message::Desktop(DesktopAction::Placed {
                maximized,
                position,
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::test_support::temp_dir;
    use crate::desktop::link::parse_link;
    use crate::model::{ChatId, DemoMode, ThemeMode};
    use crate::state::demo_seed::CHAT_MAYA;
    use crate::state::shortcuts::Shortcut;

    fn config(data_dir: PathBuf) -> AppConfig {
        AppConfig {
            cache_dir: data_dir.join("cache"),
            data_dir,
            demo_mode: DemoMode::DemoChats,
            initial_theme: ThemeMode::Dark,
            phone_pair: None,
        }
    }

    fn boot(data_dir: PathBuf, start_hidden: bool, request: LaunchRequest) -> AppState {
        let launch = DesktopLaunch {
            start_hidden,
            request,
            later_requests: async_channel::unbounded().1,
        };
        AppState::boot_desktop(config(data_dir), launch, None).0
    }

    fn launch(data_dir: PathBuf, start_hidden: bool) -> AppState {
        boot(data_dir, start_hidden, LaunchRequest::Show)
    }

    fn link(arg: &str) -> LaunchRequest {
        LaunchRequest::OpenChat(parse_link(arg).expect("link parses"))
    }

    fn act(state: &mut AppState, action: DesktopAction) {
        let _ = update(state, Message::Desktop(action));
    }

    fn press(state: &mut AppState, shortcut: WindowShortcut) {
        let _ = update(state, Message::Shortcut(Shortcut::Window(shortcut)));
    }

    fn visible(state: &AppState) -> bool {
        state.tray_model().window_visible
    }

    #[test]
    fn closing_hides_into_the_tray_and_the_tray_or_a_notification_brings_it_back() {
        let dir = temp_dir("desktop_hide");
        let mut state = launch(dir.clone(), false);
        act(
            &mut state,
            DesktopAction::Tray(TrayEvent::HostAvailable(true)),
        );
        assert!(visible(&state));
        press(&mut state, WindowShortcut::Close);
        assert!(!visible(&state));
        act(&mut state, DesktopAction::Tray(TrayEvent::ToggleWindow));
        assert!(visible(&state));
        let id = state.desktop.window.expect("window");
        act(
            &mut state,
            DesktopAction::Window(id, WindowChange::CloseRequested),
        );
        assert!(!visible(&state));
        act(&mut state, DesktopAction::Tray(TrayEvent::Show));
        assert!(visible(&state));
        act(&mut state, DesktopAction::Tray(TrayEvent::Show));
        assert!(visible(&state));
        press(&mut state, WindowShortcut::Close);
        let _ = update(
            &mut state,
            Message::NotificationClicked(ChatId::from(CHAT_MAYA)),
        );
        assert!(visible(&state));
        press(&mut state, WindowShortcut::Close);
        act(&mut state, DesktopAction::Launched(LaunchRequest::Show));
        assert!(visible(&state));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn demo_delete_pending_timer_aborts_on_tray_hide_close_and_closed_events() {
        use crate::model::MessageContent;
        use crate::state::demo_delete::tests::{BODY, abort_probe, click_delete, row, seed, tick};
        use crate::views::test_support::shows_label;

        for scenario in ["tray-toggle", "close-request", "closed-event"] {
            let dir = temp_dir(scenario);
            let mut state = launch(dir, false);
            act(
                &mut state,
                DesktopAction::Tray(TrayEvent::HostAvailable(true)),
            );
            let _ = update(&mut state, Message::SelectChat(ChatId::from(CHAT_MAYA)));
            let (chat, id) = seed(&mut state);
            let ticket = click_delete(&mut state, &id);
            let probe = abort_probe(&state);
            assert!(visible(&state), "{scenario}");
            assert!(!probe.is_aborted(), "{scenario}");
            let id_window = state.desktop.window.expect("fake window");
            let action = match scenario {
                "tray-toggle" => DesktopAction::Tray(TrayEvent::ToggleWindow),
                "close-request" => DesktopAction::Window(id_window, WindowChange::CloseRequested),
                _ => DesktopAction::Window(id_window, WindowChange::Closed),
            };
            act(&mut state, action);
            assert!(!visible(&state), "{scenario}");
            assert!(!shows_label(&state, "Undo"), "{scenario}");
            assert!(probe.is_aborted(), "{scenario}");

            act(&mut state, DesktopAction::Tray(TrayEvent::Show));
            let _ = update(&mut state, Message::SelectChat(chat.clone()));
            assert!(visible(&state), "{scenario}");
            assert!(!shows_label(&state, "Undo"), "{scenario}");
            tick(&mut state, &ticket, 5_000);
            assert_eq!(
                row(&state, &chat, &id),
                Some(&MessageContent::Text(BODY.into())),
                "{scenario}"
            );
        }
    }

    #[test]
    fn without_a_tray_host_the_window_is_never_hidden() {
        let dir = temp_dir("desktop_no_tray");
        let mut hidden_start = launch(dir.clone(), true);
        assert!(!visible(&hidden_start));
        act(&mut hidden_start, DesktopAction::TrayStarted(None));
        assert!(visible(&hidden_start));
        press(&mut hidden_start, WindowShortcut::Close);
        assert!(visible(&hidden_start));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn restored_bounds_skip_maximized_sizes() {
        let dir = temp_dir("desktop_bounds");
        let mut state = launch(dir.clone(), false);
        act(
            &mut state,
            DesktopAction::Tray(TrayEvent::HostAvailable(true)),
        );
        let id = state.desktop.window.expect("window");
        let resize = |width, height| {
            DesktopAction::Window(id, WindowChange::Resized(Size::new(width, height)))
        };
        let placed = |maximized, x, y| DesktopAction::Placed {
            maximized,
            position: Some(Point::new(x, y)),
        };
        act(&mut state, resize(900.0, 600.0));
        act(&mut state, placed(false, 120.0, 80.0));
        act(&mut state, resize(1920.0, 1080.0));
        act(&mut state, placed(true, 0.0, 0.0));
        press(&mut state, WindowShortcut::Close);
        let saved = WindowPrefs::load(&dir);
        assert_eq!(
            (saved.width, saved.height, saved.maximized),
            (900.0, 600.0, true)
        );
        assert_eq!(saved.position.map(|at| (at.x, at.y)), Some((120.0, 80.0)));
        let reopened = launch(dir.clone(), false);
        assert_eq!(reopened.window_width, 900.0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn zoom_rescales_the_layout_and_survives_a_restart() {
        let dir = temp_dir("desktop_zoom");
        let mut state = launch(dir.clone(), false);
        let width = state.window_width;
        let id = state.desktop.window.expect("window");
        press(&mut state, WindowShortcut::ZoomIn);
        assert!((state.window_scale(id) - 1.2).abs() < 1e-6);
        assert!((state.window_width - width / 1.2).abs() < 1e-3);
        assert_eq!(WindowPrefs::load(&dir).zoom, ZoomLevel::from(1));
        let restarted = launch(dir.clone(), false);
        assert!((restarted.window_width - width / 1.2).abs() < 1e-3);
        press(&mut state, WindowShortcut::ZoomReset);
        assert!((state.window_width - width).abs() < 1e-3);
        for _ in 0..20 {
            press(&mut state, WindowShortcut::ZoomOut);
        }
        assert!(state.window_scale(id) > 0.4 && state.window_scale(id) <= 0.5);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_link_to_a_known_chat_opens_it_even_from_a_hidden_start() {
        let dir = temp_dir("desktop_link_known");
        let state = boot(dir.clone(), true, link("https://wa.me/15550100101"));
        assert!(visible(&state));
        assert_eq!(state.active_chat_id, Some(ChatId::from(CHAT_MAYA)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_link_to_an_unknown_number_waits_for_chats_then_offers_a_new_contact() {
        let dir = temp_dir("desktop_link_new");
        let mut state = launch(dir.clone(), true);
        let chats = std::mem::take(&mut state.chats);
        act(
            &mut state,
            DesktopAction::Launched(link("whatsapp://send?phone=15550109876")),
        );
        assert!(visible(&state));
        assert!(state.drafts.contact_form.is_none());
        state.chats = chats;
        let _ = update(&mut state, Message::WindowFocusChanged(true));
        assert_eq!(state.nav_tab, NavTab::NewChat);
        let form = state.drafts.contact_form.as_ref().expect("contact form");
        assert_eq!(form.jid, None);
        assert_eq!(form.phone, crate::phone::format_digits("15550109876"));
        assert_eq!(state.desktop.pending_link, None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
