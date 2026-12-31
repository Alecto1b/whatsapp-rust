//! WhatsApp Web's keyboard table (`WAWebKeyboardShortcuts`), where the default
//! modifiers on Linux and Windows are Ctrl+Alt, plus the desktop wrapper's Ctrl window keys.

use super::compose::{ComposeAction, ExpressionTab};
use super::desktop::WindowShortcut;
use super::edit_draft::EditAction;
use super::groups::GroupAction;
use super::media_viewer::ViewerAction;
use super::new_chat::NEW_CHAT_SEARCH_ID;
use super::recording::{CaptureAction, VoiceState};
use super::selection::{ForwardAction, SelectionAction};
use super::{AppState, CHAT_SEARCH_ID, COMPOSER_ID, Message, SEARCH_IN_CHAT_ID};
use crate::model::{Confirmation, NavTab, Popup, RightDrawerMode, SettingsPage};
use iced::Task;
use iced::keyboard::key::{Named, Physical};
use iced::keyboard::{Key, Modifiers};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortcut {
    NewChat,
    NewGroup,
    SearchChats,
    SearchInChat,
    ArchiveChat,
    MuteChat,
    PinChat,
    MarkUnread,
    NextChat,
    PreviousChat,
    Settings,
    Profile,
    EmojiPanel,
    StickerPanel,
    ChatInfo,
    BlockContact,
    Attach,
    ToggleTheme,
    EditLastMessage,
    EditLastIfComposerEmpty,
    StartVoice,
    PauseVoice,
    ForwardSelection,
    StarSelection,
    Escape,
    MediaPrevious,
    MediaNext,
    Paste,
    Window(WindowShortcut),
}

impl Shortcut {
    /// Plain keys only count when no widget used them first.
    pub const fn is_plain(self) -> bool {
        matches!(
            self,
            Self::Escape | Self::EditLastIfComposerEmpty | Self::MediaPrevious | Self::MediaNext
        )
    }
}

pub fn shortcut_for(key: &Key, physical: Physical, modifiers: Modifiers) -> Option<Shortcut> {
    if modifiers.logo() {
        return None;
    }
    let (control, alt, shift) = (modifiers.control(), modifiers.alt(), modifiers.shift());
    if let Key::Named(named) = key {
        return match (named, control, alt, shift) {
            (Named::Escape, false, false, false) => Some(Shortcut::Escape),
            (Named::ArrowLeft, false, false, false) => Some(Shortcut::MediaPrevious),
            (Named::ArrowRight, false, false, false) => Some(Shortcut::MediaNext),
            (Named::Tab, true, true, false) => Some(Shortcut::NextChat),
            (Named::Tab, true, true, true) => Some(Shortcut::PreviousChat),
            (Named::ArrowUp, false, false, false) => Some(Shortcut::EditLastIfComposerEmpty),
            (Named::ArrowUp, true, false, false) => Some(Shortcut::EditLastMessage),
            (Named::Enter, true, false, false) => Some(Shortcut::PauseVoice),
            _ => None,
        };
    }
    let letter = key.to_latin(physical)?.to_ascii_lowercase();
    if control
        && !alt
        && let Some(window) = window_shortcut(letter)
    {
        return Some(Shortcut::Window(window));
    }
    match (control, alt, shift) {
        (true, false, false) => match letter {
            'v' => Some(Shortcut::Paste),
            ']' => Some(Shortcut::NextChat),
            '[' => Some(Shortcut::PreviousChat),
            _ => None,
        },
        (true, true, false) => match letter {
            'n' => Some(Shortcut::NewChat),
            '/' => Some(Shortcut::SearchChats),
            ',' => Some(Shortcut::Settings),
            'p' => Some(Shortcut::Profile),
            'e' => Some(Shortcut::EmojiPanel),
            's' => Some(Shortcut::StickerPanel),
            't' => Some(Shortcut::ToggleTheme),
            'd' => Some(Shortcut::ForwardSelection),
            _ => None,
        },
        (true, true, true) => match letter {
            'n' => Some(Shortcut::NewGroup),
            'e' => Some(Shortcut::ArchiveChat),
            'm' => Some(Shortcut::MuteChat),
            'p' => Some(Shortcut::PinChat),
            'u' => Some(Shortcut::MarkUnread),
            'f' => Some(Shortcut::SearchInChat),
            'r' => Some(Shortcut::StartVoice),
            ']' | '}' => Some(Shortcut::NextChat),
            '[' | '{' => Some(Shortcut::PreviousChat),
            _ => None,
        },
        (true, false, true) => match letter {
            'n' => Some(Shortcut::NewGroup),
            'f' => Some(Shortcut::SearchInChat),
            'b' => Some(Shortcut::BlockContact),
            _ => None,
        },
        (false, true, false) => match letter {
            's' => Some(Shortcut::Settings),
            'i' => Some(Shortcut::ChatInfo),
            'a' => Some(Shortcut::Attach),
            '8' => Some(Shortcut::StarSelection),
            _ => None,
        },
        _ => None,
    }
}

/// Shift is ignored like the wrapper does, since `+` needs Shift on most layouts.
const fn window_shortcut(letter: char) -> Option<WindowShortcut> {
    match letter {
        '+' | '=' => Some(WindowShortcut::ZoomIn),
        '-' => Some(WindowShortcut::ZoomOut),
        '0' => Some(WindowShortcut::ZoomReset),
        'w' => Some(WindowShortcut::Close),
        'q' => Some(WindowShortcut::Quit),
        _ => None,
    }
}

pub(super) fn from_event(
    event: iced::Event,
    status: iced::event::Status,
    _window: iced::window::Id,
) -> Option<Message> {
    let iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
        key,
        physical_key,
        modifiers,
        ..
    }) = event
    else {
        return None;
    };
    let shortcut = shortcut_for(&key, physical_key, modifiers)?;
    (!shortcut.is_plain() || status == iced::event::Status::Ignored)
        .then_some(Message::Shortcut(shortcut))
}

impl AppState {
    pub(super) fn handle_shortcut(&mut self, shortcut: Shortcut) -> Task<Message> {
        if let Shortcut::Window(window) = shortcut {
            return self.handle_window_shortcut(window);
        }
        if shortcut == Shortcut::Escape {
            return self.dismiss_topmost();
        }
        if let Some(step) = match shortcut {
            Shortcut::MediaPrevious => Some(-1),
            Shortcut::MediaNext => Some(1),
            _ => None,
        } {
            return self.handle_media_viewer(ViewerAction::Step(step));
        }
        if shortcut == Shortcut::Paste {
            return self.paste_copied_image();
        }
        if !crate::views::shows_shell(&self.auth, !self.chats.is_empty()) {
            return Task::none();
        }
        match shortcut {
            Shortcut::Escape | Shortcut::MediaPrevious | Shortcut::MediaNext | Shortcut::Paste => {
                Task::none()
            }
            Shortcut::NewChat => {
                // A compact or medium drawer still covers the new-chat panel
                // after navigation. At narrow widths the panel replaces the chat.
                // Do not move focus beneath a dialog (notably the Edit focus scope).
                if self.drawer_covers_navigation() || self.blocks_background_focus() {
                    return Task::none();
                }
                self.handle_select_nav_tab(NavTab::NewChat);
                iced::widget::operation::focus(NEW_CHAT_SEARCH_ID)
            }
            Shortcut::NewGroup => self.open_new_group_from_shortcut(),
            Shortcut::SearchChats => {
                if self.blocks_background_focus() {
                    return Task::none();
                }
                if !matches!(self.nav_tab, NavTab::Chats | NavTab::Archived) {
                    self.handle_select_nav_tab(NavTab::Chats);
                }
                iced::widget::operation::focus(CHAT_SEARCH_ID)
            }
            Shortcut::Settings => {
                // Keep this global chord out of foreground dialogs and drawer scrims.
                // On a narrow pane, the drawer is visible only over the conversation.
                let covered_drawer = self.is_right_drawer_overlay()
                    && self.right_drawer != RightDrawerMode::Closed
                    && (!self.is_narrow_single_pane() || self.shows_narrow_conversation());
                if covered_drawer
                    || self.blocks_background_focus()
                    || self.groups.confirm.is_some()
                    || self.groups.add_members.is_some()
                    || self.groups.editing.is_some()
                    || self.calls.state().info().is_some()
                    || self
                        .groups
                        .new_group
                        .as_ref()
                        .is_some_and(|draft| draft.creating || self.nav_tab == NavTab::NewChat)
                {
                    return Task::none();
                }
                self.update(Message::SelectNavTab(NavTab::Settings))
            }
            Shortcut::Profile => {
                self.handle_select_nav_tab(NavTab::Settings);
                self.update(Message::OpenSettingsPage(SettingsPage::Profile))
            }
            Shortcut::ToggleTheme => self.update(Message::ToggleTheme),
            Shortcut::NextChat => self.select_adjacent_chat(1),
            Shortcut::PreviousChat => self.select_adjacent_chat(-1),
            Shortcut::EditLastMessage => self.update(Message::Edit(EditAction::OpenLast)),
            Shortcut::EditLastIfComposerEmpty => {
                if !self.composer.is_empty() || self.has_modal() {
                    return Task::none();
                }
                self.handle_edit(EditAction::OpenLast)
            }
            Shortcut::PauseVoice => self.update(Message::Capture(CaptureAction::PauseVoice)),
            Shortcut::ForwardSelection => {
                let Some(ids) = self.selection.as_ref().map(|s| s.ids.clone()) else {
                    return Task::none();
                };
                self.handle_forward(ForwardAction::Open(ids))
            }
            Shortcut::StarSelection => self.update(Message::Selection(SelectionAction::Star)),
            chat_shortcut => self.handle_chat_shortcut(chat_shortcut),
        }
    }

    fn drawer_covers_navigation(&self) -> bool {
        self.is_right_drawer_overlay()
            && !self.is_narrow_single_pane()
            && self.right_drawer != RightDrawerMode::Closed
    }

    fn open_new_group_from_shortcut(&mut self) -> Task<Message> {
        if self.drawer_covers_navigation()
            || self.has_modal()
            || self.active_attach_preview().is_some()
            || self.calls.state().info().is_some()
            || self.groups.confirm.is_some()
            || self.groups.add_members.is_some()
            || self.groups.editing.is_some()
            || self
                .groups
                .new_group
                .as_ref()
                .is_some_and(|draft| draft.creating || self.nav_tab == NavTab::NewChat)
        {
            return Task::none();
        }
        if self.nav_tab != NavTab::NewChat {
            self.handle_select_nav_tab(NavTab::NewChat);
        }
        self.handle_group(GroupAction::StartNewGroup)
    }

    fn blocks_background_focus(&self) -> bool {
        self.has_modal()
            || self
                .active_attach_preview()
                .is_some_and(|preview| preview.prompt.is_some())
    }

    /// Shortcuts that act on the open conversation.
    fn handle_chat_shortcut(&mut self, shortcut: Shortcut) -> Task<Message> {
        let Some(chat_id) = self.active_chat_id.clone() else {
            return Task::none();
        };
        match shortcut {
            Shortcut::SearchInChat => {
                // Do not send typed input into a drawer beneath the active dialog.
                if self.blocks_background_focus() {
                    return Task::none();
                }
                if self.right_drawer != RightDrawerMode::SearchInChat {
                    self.handle_toggle_right_drawer(RightDrawerMode::SearchInChat);
                }
                iced::widget::operation::focus(SEARCH_IN_CHAT_ID)
            }
            Shortcut::ArchiveChat => self.update(Message::ToggleArchiveChat(chat_id)),
            Shortcut::MuteChat => self.update(Message::ToggleMuteChat(chat_id)),
            Shortcut::PinChat => self.update(Message::TogglePinChat(chat_id)),
            Shortcut::MarkUnread => self.update(Message::ToggleMarkUnread(chat_id)),
            Shortcut::EmojiPanel => {
                if self.popup == Popup::EmojiPanel && self.expression_tab == ExpressionTab::Sticker
                {
                    self.handle_compose(ComposeAction::ShowExpressions(ExpressionTab::Emoji))
                } else {
                    self.expression_tab = ExpressionTab::Emoji;
                    self.update(Message::TogglePopup(Popup::EmojiPanel))
                }
            }
            Shortcut::StickerPanel => {
                let covered_drawer =
                    self.is_right_drawer_overlay() && self.right_drawer != RightDrawerMode::Closed;
                let encoding_here =
                    matches!(&self.voice, VoiceState::Encoding { chat_id: id } if id == &chat_id);
                if self.active_chat().is_none()
                    || !matches!(self.nav_tab, NavTab::Chats | NavTab::Archived)
                    || covered_drawer
                    || self.has_non_popup_modal()
                    || self.active_attach_preview().is_some()
                    || self.groups.confirm.is_some()
                    || self.groups.add_members.is_some()
                    || self.groups.editing.is_some()
                    || self.calls.state().info().is_some()
                    || self.compose_block().is_some()
                    || self.has_voice_draft()
                    || encoding_here
                {
                    return Task::none();
                }
                match self.popup {
                    Popup::None => {
                        self.expression_tab = ExpressionTab::Sticker;
                        self.update(Message::TogglePopup(Popup::EmojiPanel))
                    }
                    Popup::EmojiPanel if self.expression_tab != ExpressionTab::Sticker => {
                        self.handle_compose(ComposeAction::ShowExpressions(ExpressionTab::Sticker))
                    }
                    _ => Task::none(),
                }
            }
            Shortcut::Attach => self.update(Message::TogglePopup(Popup::AttachMenu)),
            Shortcut::ChatInfo => {
                self.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo))
            }
            Shortcut::BlockContact => {
                if !chat_id.is_group() {
                    self.confirm = Some(Confirmation::BlockChat(chat_id));
                }
                Task::none()
            }
            Shortcut::StartVoice => self.update(Message::Capture(CaptureAction::StartVoice)),
            Shortcut::Escape
            | Shortcut::MediaPrevious
            | Shortcut::MediaNext
            | Shortcut::Paste
            | Shortcut::NewChat
            | Shortcut::NewGroup
            | Shortcut::SearchChats
            | Shortcut::NextChat
            | Shortcut::PreviousChat
            | Shortcut::Settings
            | Shortcut::Profile
            | Shortcut::ToggleTheme
            | Shortcut::EditLastMessage
            | Shortcut::EditLastIfComposerEmpty
            | Shortcut::PauseVoice
            | Shortcut::ForwardSelection
            | Shortcut::StarSelection
            | Shortcut::Window(_) => Task::none(),
        }
    }

    fn select_adjacent_chat(&mut self, step: isize) -> Task<Message> {
        // Switching chats would clear an unsaved Edit draft.
        if self.edit_draft.is_some() {
            return Task::none();
        }
        let ids: Vec<_> = self
            .visible_chats()
            .iter()
            .map(|chat| chat.id.clone())
            .collect();
        let current = self
            .active_chat_id
            .as_ref()
            .and_then(|active| ids.iter().position(|id| id == active));
        let next = match current {
            Some(index) => index.checked_add_signed(step),
            None => Some(0),
        };
        let Some(chat_id) = next.and_then(|index| ids.into_iter().nth(index)) else {
            return Task::none();
        };
        // Keep a pre-Send voice draft in its chat when navigation is accidental.
        if self.active_chat_id.as_ref() != Some(&chat_id) && self.has_voice_draft() {
            self.toast_error
                .get_or_insert_with(|| "Shortcut ignored to keep your voice draft.".into());
            return Task::none();
        }
        self.focus_composer_on(chat_id)
    }

    fn focus_composer_on(&mut self, chat_id: crate::model::ChatId) -> Task<Message> {
        self.handle_select_chat(chat_id);
        iced::widget::operation::focus(COMPOSER_ID)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::keyboard::key::Code;

    fn character(value: &str, modifiers: Modifiers) -> Option<Shortcut> {
        shortcut_for(
            &Key::Character(value.into()),
            Physical::Code(Code::KeyQ),
            modifiers,
        )
    }

    #[test]
    fn letters_resolve_by_modifier_combination() {
        let ctrl_alt = Modifiers::CTRL | Modifiers::ALT;
        let ctrl_alt_shift = ctrl_alt | Modifiers::SHIFT;
        assert_eq!(character("p", ctrl_alt), Some(Shortcut::Profile));
        assert_eq!(character("p", ctrl_alt_shift), Some(Shortcut::PinChat));
        assert_eq!(character("e", ctrl_alt_shift), Some(Shortcut::ArchiveChat));
        assert_eq!(character("n", ctrl_alt), Some(Shortcut::NewChat));
        assert_eq!(character("]", ctrl_alt_shift), Some(Shortcut::NextChat));
        assert_eq!(
            character("f", Modifiers::CTRL | Modifiers::SHIFT),
            Some(Shortcut::SearchInChat)
        );
        assert_eq!(character("i", Modifiers::ALT), Some(Shortcut::ChatInfo));
        assert_eq!(character("p", Modifiers::empty()), None);
        assert_eq!(character("p", ctrl_alt | Modifiers::LOGO), None);
    }

    #[test]
    fn ctrl_brackets_are_adjacent_chat_aliases_only_with_the_right_modifiers() {
        let ctrl = Modifiers::CTRL;
        for (key, shortcut) in [("]", Shortcut::NextChat), ("[", Shortcut::PreviousChat)] {
            assert_eq!(character(key, ctrl), Some(shortcut));
            assert_eq!(
                character(key, ctrl | Modifiers::ALT | Modifiers::SHIFT),
                Some(shortcut)
            );
            for modifiers in [
                Modifiers::empty(),
                ctrl | Modifiers::ALT,
                ctrl | Modifiers::SHIFT,
                ctrl | Modifiers::LOGO,
            ] {
                assert_eq!(character(key, modifiers), None);
            }
        }
    }

    #[test]
    fn web_search_shortcut_opens_the_chat_drawer_without_resetting_it() {
        use crate::model::{AppConfig, DemoMode, ThemeMode};
        use iced::keyboard::Location;

        let (mut state, _) = AppState::boot(AppConfig {
            data_dir: std::env::temp_dir().join("wa-shortcuts-demo-data"),
            cache_dir: std::env::temp_dir().join("wa-shortcuts-demo-cache"),
            demo_mode: DemoMode::DemoChats,
            initial_theme: ThemeMode::Dark,
            phone_pair: None,
        });
        let active = state.active_chat_id.clone();
        let event = || {
            let key = Key::Character("f".into());
            iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                key: key.clone(),
                modified_key: key,
                physical_key: Physical::Code(Code::KeyF),
                location: Location::Standard,
                modifiers: Modifiers::CTRL | Modifiers::ALT | Modifiers::SHIFT,
                repeat: false,
                text: None,
            })
        };
        let message = || {
            from_event(
                event(),
                iced::event::Status::Ignored,
                iced::window::Id::unique(),
            )
            .expect("documented WhatsApp Web search shortcut")
        };

        let _ = state.update(message());
        assert!(state.right_drawer == RightDrawerMode::SearchInChat);
        assert_eq!(state.active_chat_id, active);
        state.search_in_chat_query = "test query".to_string();

        let _ = state.update(message());
        assert!(state.right_drawer == RightDrawerMode::SearchInChat);
        assert_eq!(state.search_in_chat_query, "test query");
    }

    #[test]
    fn non_latin_layouts_fall_back_to_the_physical_key() {
        let shortcut = shortcut_for(
            &Key::Character("т".into()),
            Physical::Code(Code::KeyN),
            Modifiers::CTRL | Modifiers::ALT,
        );
        assert_eq!(shortcut, Some(Shortcut::NewChat));
    }

    #[test]
    fn named_keys_keep_their_modifier_meaning() {
        let named = |key, modifiers| {
            shortcut_for(&Key::Named(key), Physical::Code(Code::Escape), modifiers)
        };
        assert_eq!(
            named(Named::Escape, Modifiers::empty()),
            Some(Shortcut::Escape)
        );
        assert_eq!(
            named(Named::ArrowUp, Modifiers::empty()),
            Some(Shortcut::EditLastIfComposerEmpty)
        );
        assert_eq!(
            named(
                Named::Tab,
                Modifiers::CTRL | Modifiers::ALT | Modifiers::SHIFT
            ),
            Some(Shortcut::PreviousChat)
        );
        assert_eq!(named(Named::Tab, Modifiers::empty()), None);
        assert_eq!(named(Named::Enter, Modifiers::empty()), None);
    }

    #[test]
    fn ctrl_window_keys_ignore_shift_but_not_alt() {
        let window = |value, modifiers| {
            character(value, modifiers).and_then(|s| match s {
                Shortcut::Window(w) => Some(w),
                _ => None,
            })
        };
        let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
        assert_eq!(window("+", ctrl_shift), Some(WindowShortcut::ZoomIn));
        assert_eq!(window("=", Modifiers::CTRL), Some(WindowShortcut::ZoomIn));
        assert_eq!(window("-", Modifiers::CTRL), Some(WindowShortcut::ZoomOut));
        assert_eq!(
            window("0", Modifiers::CTRL),
            Some(WindowShortcut::ZoomReset)
        );
        assert_eq!(window("w", Modifiers::CTRL), Some(WindowShortcut::Close));
        assert_eq!(window("Q", ctrl_shift), Some(WindowShortcut::Quit));
        assert_eq!(window("w", Modifiers::CTRL | Modifiers::ALT), None);
        assert_eq!(window("q", Modifiers::empty()), None);
    }
}

#[cfg(test)]
#[path = "shortcut_keyboard_tests.rs"]
mod keyboard_tests;
