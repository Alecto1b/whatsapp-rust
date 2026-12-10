use super::*;
use crate::backend::BackendHandle;
use crate::backend::notifier::Notifier;
use crate::backend::test_support::temp_dir;
use crate::model::{
    AuthState, BackendCommand, BackendEvent, ChatId, DemoMode, MessageContent, ThemeMode, UiMessage,
};
use crate::state::demo_seed::{CHAT_MAYA, CHAT_OWEN};
use crate::state::notifications::NotificationRequest;
use crate::state::shortcuts::shortcut_for;
use crate::views::test_support::{apply as drive, demo_state_with, finish, shows_label};
use iced::keyboard::key::{Code, Physical};
use iced::keyboard::{Key, Modifiers};
use std::path::Path;
use std::sync::{Arc, Mutex};

const PASSWORD: &str = "open sesame 7";
const LOCKED_TEXT: &str = "App lock is on. Enter your password to use WhatsApp Web.";
const T0: i64 = 1_700_000_000_000;
const SECOND: i64 = 1_000;
const MINUTE: i64 = 60 * SECOND;

#[derive(Default)]
struct Alerts {
    shown: Mutex<Vec<NotificationRequest>>,
    closed: Mutex<Vec<ChatId>>,
}

impl Notifier for Alerts {
    fn show(&self, request: NotificationRequest) {
        self.shown.lock().expect("shown").push(request);
    }

    fn close_chat(&self, chat_id: &ChatId) {
        self.closed.lock().expect("closed").push(chat_id.clone());
    }

    fn clicks(&self) -> async_channel::Receiver<ChatId> {
        async_channel::bounded(1).1
    }
}

fn act(state: &mut AppState, action: AppLockAction) {
    drive(state, Message::AppLock(action));
}

fn secret(text: &str) -> Secret {
    Secret::new(text.to_string())
}

/// A demo account whose lock is kept in `dir`, with a cheap key derivation.
fn state_in(dir: &Path) -> AppState {
    let mut state = demo_state_with("app_lock", ThemeMode::Dark, true);
    state.app_lock.iterations = 2;
    drop(state.open_app_lock(dir.to_path_buf()));
    state
}

fn turn_on(state: &mut AppState, password: &str) {
    act(state, AppLockAction::Toggle);
    act(state, AppLockAction::TypePassword(secret(password)));
    act(state, AppLockAction::TypeConfirm(secret(password)));
    act(state, AppLockAction::Submit);
    assert!(state.app_lock.is_enabled(), "lock was not turned on");
}

fn enabled(label: &str) -> (AppState, PathBuf) {
    let dir = temp_dir(label);
    let mut state = state_in(&dir);
    turn_on(&mut state, PASSWORD);
    (state, dir)
}

fn unlock_with(state: &mut AppState, password: &str) {
    act(state, AppLockAction::TypePassword(secret(password)));
    act(state, AppLockAction::Submit);
}

/// Swaps the demo account for a live one whose commands can be read.
fn go_live(state: &mut AppState) -> async_channel::Receiver<BackendCommand> {
    let (backend, commands) =
        BackendHandle::with_command_receiver(&temp_dir("app_lock_backend")).expect("backend");
    state.backend = Some(backend);
    state.demo_store = None;
    state.config.demo_mode = DemoMode::Live;
    commands
}

fn sent(commands: &async_channel::Receiver<BackendCommand>) -> Vec<BackendCommand> {
    std::iter::from_fn(|| commands.try_recv().ok()).collect()
}

fn event(state: &mut AppState, event: BackendEvent) {
    drive(state, Message::BackendEvent(Box::new(event)));
}

fn incoming(state: &AppState, chat_id: &str, content: &str) -> BackendEvent {
    let chat = state
        .chats
        .iter()
        .find(|chat| chat.id.as_str() == chat_id)
        .expect("chat");
    BackendEvent::LiveMessageReceived {
        message: Box::new(UiMessage {
            id: "3EB0A1".into(),
            chat_id: chat.id.clone(),
            sender_jid: "15550100199@s.whatsapp.net".into(),
            sender_name: "Owen".into(),
            sender_color_idx: 0,
            from_me: false,
            timestamp: T0 / SECOND,
            content: MessageContent::Text(content.to_string()),
            receipt: ReceiptStatus::Delivered,
            is_edited: false,
            is_starred: false,
            is_forwarded: false,
            quoted: None,
            reactions: Vec::new(),
        }),
        mentions_me: false,
    }
}

fn chord(letter: &str, modifiers: Modifiers) -> Message {
    let key = Key::Character(letter.into());
    Message::Shortcut(
        shortcut_for(&key, Physical::Code(Code::KeyL), modifiers).expect("a shortcut"),
    )
}

#[test]
fn turning_it_on_needs_the_password_twice_and_never_stores_it() {
    let dir = temp_dir("app_lock_setup");
    let mut state = state_in(&dir);
    act(&mut state, AppLockAction::Toggle);
    act(&mut state, AppLockAction::TypePassword(secret(PASSWORD)));
    act(
        &mut state,
        AppLockAction::TypeConfirm(secret("open sesame 8")),
    );

    act(&mut state, AppLockAction::Submit);

    assert!(!state.app_lock.is_enabled());
    assert!(shows_label(&state, "Passwords must match."));
    act(&mut state, AppLockAction::TypeConfirm(secret(PASSWORD)));
    act(&mut state, AppLockAction::Submit);

    assert!(state.app_lock.is_enabled());
    assert!(!state.app_lock.is_locked());
    assert_eq!(state.app_lock.auto_lock(), Some(AutoLock::FifteenMinutes));
    assert!(state.app_lock.dialog().is_none());
    let file = std::fs::read(dir.join("app_lock.json")).expect("lock file");
    assert!(!String::from_utf8_lossy(&file).contains(PASSWORD));
}

#[test]
fn a_password_outside_the_rules_cannot_turn_it_on() {
    let mut state = state_in(&temp_dir("app_lock_rules"));
    for (password, error) in [
        ("short", "Password must be 6-128 characters."),
        (
            "contrase\u{f1}a",
            "Password can only contain letters, numbers and common punctuation.",
        ),
    ] {
        act(&mut state, AppLockAction::Toggle);
        act(&mut state, AppLockAction::TypePassword(secret(password)));
        act(&mut state, AppLockAction::TypeConfirm(secret(password)));

        assert!(shows_label(&state, error), "{error}");
        act(&mut state, AppLockAction::Submit);

        assert!(!state.app_lock.is_enabled());
        act(&mut state, AppLockAction::Cancel);
    }
}

#[test]
fn nothing_of_the_account_is_visible_while_locked() {
    let (mut state, _) = enabled("app_lock_leaks");
    let alerts = Arc::new(Alerts::default());
    state.set_notifier(alerts.clone());
    drive(&mut state, Message::WindowFocusChanged(false));
    let alerted = incoming(&state, CHAT_OWEN, "meet me at the usual place");
    event(&mut state, alerted);
    assert_eq!(alerts.shown.lock().expect("shown").len(), 1);
    let titles: Vec<String> = state
        .chats
        .iter()
        .map(|chat| chat.title.to_string())
        .collect();
    let on_screen: Vec<&String> = titles
        .iter()
        .filter(|title| shows_label(&state, title))
        .collect();
    assert!(!on_screen.is_empty(), "the chat list renders titles");
    assert!(state.title().starts_with('('));
    assert!(state.tray_model().unread_chats > 0);

    act(&mut state, AppLockAction::LockNow);

    assert!(state.app_lock.is_locked());
    assert!(shows_label(&state, LOCKED_TEXT));
    for title in &titles {
        assert!(!shows_label(&state, title), "{title} is still on screen");
    }
    assert!(!shows_label(&state, "meet me at the usual place"));
    assert!(state.active_chat_id.is_none());
    assert!(state.messages.is_empty());
    assert_eq!(state.title(), "WhatsApp");
    assert_eq!(state.tray_model().unread_chats, 0);
    assert_eq!(
        *alerts.closed.lock().expect("closed"),
        [ChatId::from(CHAT_OWEN)]
    );

    let while_locked = incoming(&state, CHAT_OWEN, "and bring the keys");
    event(&mut state, while_locked);

    assert_eq!(alerts.shown.lock().expect("shown").len(), 1);
    assert_eq!(state.title(), "WhatsApp");
}

#[test]
fn input_cannot_open_read_or_send_anything_while_locked() {
    let (mut state, _) = enabled("app_lock_input");
    state.type_draft("half written");
    let commands = go_live(&mut state);
    act(&mut state, AppLockAction::LockNow);
    drop(sent(&commands));

    for message in [
        Message::SelectChat(ChatId::from(CHAT_MAYA)),
        Message::NotificationClicked(ChatId::from(CHAT_MAYA)),
        Message::SendComposerMessage,
        Message::MarkAllRead,
        Message::SelectNavTab(NavTab::Settings),
        Message::Logout,
        Message::PopupAction(Box::new(Message::Logout)),
        Message::Confirm,
        Message::WindowFocusChanged(true),
        chord(",", Modifiers::CTRL | Modifiers::ALT),
        chord("n", Modifiers::CTRL | Modifiers::ALT),
        chord("f", Modifiers::CTRL | Modifiers::SHIFT),
        Message::AppLock(AppLockAction::Toggle),
        Message::AppLock(AppLockAction::SetAutoLock(AutoLock::EightHours)),
    ] {
        drive(&mut state, message);
    }

    assert!(state.app_lock.is_locked());
    assert!(state.active_chat_id.is_none());
    assert_eq!(state.nav_tab, NavTab::Chats);
    assert!(state.app_lock.dialog().is_none());
    assert_eq!(state.app_lock.auto_lock(), Some(AutoLock::FifteenMinutes));
    let commands = sent(&commands);
    assert!(commands.is_empty(), "{commands:?}");
}

#[test]
fn the_lock_survives_a_restart_and_only_the_password_opens_it() {
    let (_, dir) = enabled("app_lock_restart");

    let mut state = state_in(&dir);

    assert!(state.app_lock.is_locked());
    assert!(shows_label(&state, LOCKED_TEXT));
    unlock_with(&mut state, "open sesame 8");
    assert!(state.app_lock.is_locked());
    assert!(shows_label(&state, "Incorrect password. Try again."));

    unlock_with(&mut state, PASSWORD);

    assert!(!state.app_lock.is_locked());
    assert!(!shows_label(&state, LOCKED_TEXT));
    assert!(state_in(&dir).app_lock.is_locked());
}

#[test]
fn a_damaged_lock_file_keeps_the_app_closed_until_logout() {
    let dir = temp_dir("app_lock_broken");
    std::fs::write(dir.join("app_lock.json"), b"not json").expect("write");

    let mut state = state_in(&dir);
    unlock_with(&mut state, PASSWORD);

    assert!(state.app_lock.is_locked());
    act(&mut state, AppLockAction::ForgotPassword);
    assert!(!state.app_lock.is_locked());
    assert!(!dir.join("app_lock.json").exists());
}

#[test]
fn the_tenth_wrong_password_logs_out_even_across_restarts() {
    let (_, dir) = enabled("app_lock_attempts");
    let mut state = state_in(&dir);
    unlock_with(&mut state, "");
    assert!(shows_label(&state, "Empty password. Try again."));
    for _ in 0..8 {
        unlock_with(&mut state, "wrong password");
    }

    let mut state = state_in(&dir);
    let commands = go_live(&mut state);
    unlock_with(&mut state, "wrong password");
    assert!(sent(&commands).is_empty());
    let mut state = state_in(&dir);
    let commands = go_live(&mut state);
    assert!(shows_label(
        &state,
        "Retry limit reached. You will be logged out if your next attempt fails."
    ));
    unlock_with(&mut state, "wrong password");

    assert!(state.app_lock.is_locked());
    assert!(matches!(sent(&commands)[..], [BackendCommand::Logout]));
    assert!(shows_label(
        &state,
        "Incorrect password entered too many times. Please log out."
    ));
    unlock_with(&mut state, PASSWORD);
    assert!(state.app_lock.is_locked(), "no further tries");

    let mut state = state_in(&dir);
    let commands = go_live(&mut state);
    state.auth = AuthState::Initializing;
    event(
        &mut state,
        BackendEvent::AuthChanged(AuthState::Connected {
            self_jid: "15550100001@s.whatsapp.net".into(),
            self_name: "Me".into(),
            self_about: String::new(),
        }),
    );
    assert!(
        sent(&commands)
            .iter()
            .any(|command| matches!(command, BackendCommand::Logout))
    );
}

#[test]
fn a_right_password_resets_the_attempts() {
    let (_, dir) = enabled("app_lock_reset");
    let mut state = state_in(&dir);
    for _ in 0..9 {
        unlock_with(&mut state, "wrong password");
    }
    unlock_with(&mut state, PASSWORD);

    let mut state = state_in(&dir);
    unlock_with(&mut state, "wrong password");

    assert!(shows_label(&state, "Incorrect password. Try again."));
}

#[test]
fn forgetting_the_password_logs_out_and_stays_locked_until_the_account_is_gone() {
    let (_, dir) = enabled("app_lock_forgot");
    let mut state = state_in(&dir);
    let commands = go_live(&mut state);

    act(&mut state, AppLockAction::ForgotPassword);

    assert!(matches!(sent(&commands)[..], [BackendCommand::Logout]));
    assert!(state.app_lock.is_locked());
    // A logout that fails leaves the account in place, and so the lock.
    event(
        &mut state,
        BackendEvent::AuthChanged(AuthState::Initializing),
    );
    assert!(state.app_lock.is_locked());

    event(&mut state, BackendEvent::AccountRemoved);

    assert!(!state.app_lock.is_locked());
    assert!(!state.app_lock.is_enabled());
    assert!(!dir.join("app_lock.json").exists());
}

#[test]
fn turning_it_off_asks_for_the_existing_password() {
    let (mut state, dir) = enabled("app_lock_off");
    act(&mut state, AppLockAction::Toggle);
    unlock_with(&mut state, "wrong password");
    assert!(state.app_lock.is_enabled());
    assert!(shows_label(&state, "Incorrect password. Try again."));

    unlock_with(&mut state, PASSWORD);

    assert!(!state.app_lock.is_enabled());
    assert!(state.app_lock.dialog().is_none());
    assert!(!dir.join("app_lock.json").exists());
}

#[test]
fn a_cancelled_removal_keeps_the_lock_when_the_check_finishes_later() {
    let (mut state, _) = enabled("app_lock_cancel");
    act(&mut state, AppLockAction::Toggle);
    act(&mut state, AppLockAction::TypePassword(secret(PASSWORD)));
    let check = state.update(Message::AppLock(AppLockAction::Submit));
    act(&mut state, AppLockAction::Cancel);

    finish(&mut state, check);

    assert!(state.app_lock.is_enabled());
}

fn timed(label: &str) -> AppState {
    let (mut state, _) = enabled(label);
    act(&mut state, AppLockAction::SetAutoLock(AutoLock::OneMinute));
    state.app_lock.last_input_ms = T0;
    state
}

#[test]
fn it_locks_after_the_chosen_time_without_input() {
    let mut state = timed("app_lock_idle");

    act(&mut state, AppLockAction::IdleCheck(T0 + 149 * SECOND));
    assert!(!state.app_lock.is_locked());
    act(&mut state, AppLockAction::Activity(T0 + 149 * SECOND));
    act(&mut state, AppLockAction::IdleCheck(T0 + 298 * SECOND));
    assert!(!state.app_lock.is_locked(), "input restarts the wait");

    act(&mut state, AppLockAction::IdleCheck(T0 + 299 * SECOND));

    assert!(state.app_lock.is_locked());
}

#[test]
fn it_locks_sooner_when_the_window_is_left() {
    let mut state = timed("app_lock_blur");
    drop(state.note_app_focus(false, T0));

    act(&mut state, AppLockAction::IdleCheck(T0 + 74 * SECOND));
    assert!(!state.app_lock.is_locked());
    act(&mut state, AppLockAction::IdleCheck(T0 + 75 * SECOND));

    assert!(state.app_lock.is_locked());

    let mut state = timed("app_lock_return");
    drop(state.note_app_focus(false, T0));
    drop(state.note_app_focus(true, T0 + 30 * SECOND));
    act(&mut state, AppLockAction::IdleCheck(T0 + 100 * SECOND));
    assert!(!state.app_lock.is_locked(), "coming back cancels the wait");
}

#[test]
fn input_after_the_deadline_locks_instead_of_postponing() {
    let mut state = timed("app_lock_suspend");

    act(&mut state, AppLockAction::Activity(T0 + 60 * MINUTE));

    assert!(state.app_lock.is_locked());
}

#[test]
fn it_never_locks_by_itself_during_a_call() {
    let mut state = timed("app_lock_call");
    drive(
        &mut state,
        Message::Calls(CallsMessage::Place(ChatId::from(CHAT_MAYA))),
    );

    act(&mut state, AppLockAction::IdleCheck(T0 + 60 * MINUTE));
    assert!(!state.app_lock.is_locked());
    drive(&mut state, chord("l", Modifiers::CTRL | Modifiers::ALT));

    assert!(!state.app_lock.is_locked());
    assert!(shows_label(&state, "You can't lock the app during a call"));
}

#[test]
fn the_shortcut_locks_or_offers_to_set_the_lock_up() {
    let mut state = state_in(&temp_dir("app_lock_shortcut"));
    drive(&mut state, chord("l", Modifiers::CTRL | Modifiers::ALT));
    assert_eq!(state.nav_tab, NavTab::Settings);
    assert_eq!(state.settings_page, SettingsPage::AppLock);
    assert!(shows_label(&state, "Use App lock for privacy"));
    turn_on(&mut state, PASSWORD);

    drive(&mut state, chord("l", Modifiers::CTRL | Modifiers::ALT));

    assert!(state.app_lock.is_locked());
}

#[test]
fn locking_from_the_menu_asks_first_while_a_message_is_sending() {
    let (mut state, _) = enabled("app_lock_sending");
    let message = state.messages.iter_mut().find(|message| message.from_me);
    message.expect("own message").receipt = ReceiptStatus::Pending;

    act(&mut state, AppLockAction::Open(LockTrigger::Menu));

    assert!(!state.app_lock.is_locked());
    assert!(shows_label(
        &state,
        "Some of your messages are still sending."
    ));
    drive(&mut state, Message::Confirm);
    assert!(state.app_lock.is_locked());
}
