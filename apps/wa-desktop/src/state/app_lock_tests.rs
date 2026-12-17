use super::*;
use crate::backend::BackendHandle;
use crate::backend::api::{FeatureCommand, FeatureEvent, GroupControls, GroupEvent, VoiceClip};
use crate::backend::calls::{CallEvent, CallKey, IncomingOffer};
use crate::backend::capture::CaptureError;
use crate::backend::capture::fake::FakeLauncher;
use crate::backend::notifier::Notifier;
use crate::backend::test_support::temp_dir;
use crate::model::{
    AppError, AuthState, BackendCommand, BackendEvent, ChatId, DemoMode, MessageContent, SendAs,
    ThemeMode, UiMessage,
};
use crate::state::attach_preview::{PreviewAction, read_items};
use crate::state::demo_seed::{CHAT_CYCLING, CHAT_MAYA, CHAT_OWEN, DEMO_SELF_JID};
use crate::state::notifications::NotificationRequest;
use crate::state::recording::{CameraState, CaptureAction, VoiceState};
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
    let BackendEvent::LiveMessageReceived { mut message, .. } =
        incoming(&state, CHAT_OWEN, "private")
    else {
        unreachable!()
    };
    message.from_me = true;
    event(
        &mut state,
        BackendEvent::LiveReactionReceived(crate::model::ReactionAlert {
            target: message,
            reactor: "Owen".into(),
            emoji: "❤️".to_string(),
        }),
    );
    event(
        &mut state,
        BackendEvent::Call(Box::new(CallEvent::Incoming(IncomingOffer {
            key: CallKey::new("CALL-2"),
            peer: ChatId::from(CHAT_OWEN),
            name_hint: None,
            video: false,
            group: false,
        }))),
    );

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
fn an_unavailable_lock_store_never_starts_a_password_check() {
    let (mut settings, dir) = enabled("app_lock_reservation");
    let mut locked = state_in(&dir);
    act(&mut settings, AppLockAction::Toggle);

    for state in [&mut settings, &mut locked] {
        // Point only the synthetic state's store at a regular file, not a directory.
        state.app_lock.store = Some(dir.join("app_lock.json"));
        act(state, AppLockAction::TypePassword(secret(PASSWORD)));
        let last_ticket = state.app_lock.last_ticket;
        drop(state.handle_app_lock(AppLockAction::Submit));
        assert_eq!(state.app_lock.last_ticket, last_ticket);
        assert!(state.app_lock.pending.is_none());
        assert!(state.toast_error.is_some());
        assert!(state.app_lock.is_enabled());
    }

    assert!(locked.app_lock.is_locked());
    assert!(matches!(
        settings.app_lock.dialog(),
        Some(LockDialog::Removal(_))
    ));
    locked.app_lock.store = Some(dir);
    unlock_with(&mut locked, PASSWORD);
    assert!(!locked.app_lock.is_locked());
}

#[test]
fn unlock_waits_for_the_successful_counter_reset_to_be_saved() {
    let (_, dir) = enabled("app_lock_settlement");
    let mut state = state_in(&dir);
    act(&mut state, AppLockAction::TypePassword(secret(PASSWORD)));
    let task = state.handle_app_lock(AppLockAction::Submit);
    let ticket = state.app_lock.pending.expect("reserved attempt").ticket;
    drop(task);
    state.app_lock.store = Some(dir.join("app_lock.json"));

    act(&mut state, AppLockAction::Checked(ticket, true));

    assert!(state.app_lock.is_locked());
    assert!(state.toast_error.is_some());
    assert_eq!(
        app_lock::load(&dir)
            .expect("read")
            .expect("record")
            .failed_attempts,
        1
    );
    state.app_lock.store = Some(dir.clone());
    unlock_with(&mut state, PASSWORD);
    assert!(!state.app_lock.is_locked());
    assert_eq!(
        app_lock::load(&dir)
            .expect("read")
            .expect("record")
            .failed_attempts,
        0
    );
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

fn open_maya(state: &mut AppState) {
    drive(state, Message::SelectChat(ChatId::from(CHAT_MAYA)));
}

fn use_fake_devices(state: &mut AppState) {
    state.set_process_launcher(Arc::new(FakeLauncher {
        pcm: vec![0; 32_000],
        ..Default::default()
    }));
}

fn temp_file(label: &str, name: &str) -> PathBuf {
    let path = temp_dir(label).join(name);
    std::fs::write(&path, b"bytes").expect("file");
    path
}

fn capture(state: &mut AppState, action: CaptureAction) {
    drive(state, Message::Capture(action));
}

/// Starts a recording and sends it, leaving the encoder unfinished.
fn record_and_send(state: &mut AppState) {
    capture(state, CaptureAction::StartVoice);
    assert!(state.is_recording_voice());
    drop(state.update(Message::Capture(CaptureAction::SendVoice)));
}

fn encoded(result: Result<VoiceClip, CaptureError>) -> Message {
    Message::Capture(CaptureAction::VoiceEncoded(ChatId::from(CHAT_MAYA), result))
}

#[test]
fn a_voice_note_still_encoding_when_the_app_locks_is_sent() {
    let (mut state, _) = enabled("app_lock_voice");
    open_maya(&mut state);
    use_fake_devices(&mut state);
    let commands = go_live(&mut state);
    record_and_send(&mut state);
    act(&mut state, AppLockAction::LockNow);
    drop(sent(&commands));

    let clip = VoiceClip {
        path: temp_file("app_lock_voice_clip", "clip.ogg"),
        duration_secs: 3,
        waveform: vec![10; 64],
    };
    drive(&mut state, encoded(Ok(clip)));

    assert!(sent(&commands).iter().any(|command| matches!(
        command,
        BackendCommand::Feature(feature)
            if matches!(**feature, FeatureCommand::SendVoiceNote { .. })
    )));
    assert!(matches!(state.voice, VoiceState::Idle));
}

#[test]
fn losing_group_write_access_while_locked_stops_an_inflight_voice_note() {
    let (mut state, _) = enabled("app_lock_group_voice");
    let group = ChatId::from(CHAT_CYCLING);
    drive(&mut state, Message::SelectChat(group.clone()));
    let commands = go_live(&mut state);
    set_group_writing(&mut state, &group, false);
    state.voice = VoiceState::Encoding {
        chat_id: group.clone(),
    };
    act(&mut state, AppLockAction::LockNow);
    assert!(state.app_lock.is_locked());
    drop(sent(&commands));

    set_group_writing(&mut state, &group, true);
    assert!(state.compose_block_in(&group).is_some());
    let path = temp_file("app_lock_group_voice_clip", "clip.ogg");
    capture(
        &mut state,
        CaptureAction::VoiceEncoded(
            group,
            Ok(VoiceClip {
                path: path.clone(),
                duration_secs: 1,
                waveform: vec![1],
            }),
        ),
    );

    assert!(matches!(state.voice, VoiceState::Idle));
    assert!(!path.exists());
    assert!(!sent(&commands).iter().any(|command| matches!(
        command,
        BackendCommand::Feature(feature)
            if matches!(**feature, FeatureCommand::SendVoiceNote { .. })
    )));
    assert!(state.app_lock.is_locked());
}

#[test]
fn a_group_photo_arriving_after_lock_and_role_change_is_not_sent_or_kept() {
    let (mut state, _) = enabled("app_lock_group_camera");
    let group = ChatId::from(CHAT_CYCLING);
    drive(&mut state, Message::SelectChat(group.clone()));
    let commands = go_live(&mut state);
    set_group_writing(&mut state, &group, false);
    state.camera = CameraState::Capturing {
        chat_id: group.clone(),
    };
    act(&mut state, AppLockAction::LockNow);
    assert_eq!(state.camera, CameraState::Idle);
    drop(sent(&commands));

    set_group_writing(&mut state, &group, true);
    assert!(state.compose_block_in(&group).is_some());
    let frame = temp_file("app_lock_group_frame", "frame.jpg");
    capture(
        &mut state,
        CaptureAction::PhotoTaken(group, Ok(frame.clone())),
    );
    capture(&mut state, CaptureAction::SendPhoto);

    assert_eq!(state.camera, CameraState::Idle);
    assert!(!frame.exists());
    assert!(
        !sent(&commands)
            .iter()
            .any(|command| matches!(command, BackendCommand::SendMediaFile { .. }))
    );
    assert!(state.app_lock.is_locked());
}

fn set_group_writing(state: &mut AppState, group: &ChatId, admins_only: bool) {
    event(
        state,
        BackendEvent::Feature(Box::new(FeatureEvent::Group(GroupEvent::Controls {
            chat_id: group.clone(),
            controls: GroupControls {
                me: Some(Arc::from(DEMO_SELF_JID)),
                announce: admins_only,
                i_am_admin: false,
                ..GroupControls::default()
            },
        }))),
    );
}

#[test]
fn a_recording_that_failed_while_locked_is_reported_after_unlocking() {
    let (mut state, _) = enabled("app_lock_voice_failed");
    open_maya(&mut state);
    use_fake_devices(&mut state);
    record_and_send(&mut state);
    act(&mut state, AppLockAction::LockNow);

    drive(&mut state, encoded(Err(CaptureError::Encoder)));
    unlock_with(&mut state, PASSWORD);

    assert_eq!(state.toast_error, Some(CaptureError::Encoder.to_string()));
}

#[test]
fn cache_files_that_arrive_while_locked_are_removed() {
    let (mut state, _) = enabled("app_lock_files");
    open_maya(&mut state);
    use_fake_devices(&mut state);
    drop(state.update(Message::Capture(CaptureAction::TakePhoto)));
    act(&mut state, AppLockAction::LockNow);
    let frame = temp_file("app_lock_frame", "frame.jpg");
    let pasted = temp_file("app_lock_pasted", "pasted.png");

    capture(
        &mut state,
        CaptureAction::PhotoTaken(ChatId::from(CHAT_MAYA), Ok(frame.clone())),
    );
    drive(
        &mut state,
        Message::ImagePasted(ChatId::from(CHAT_MAYA), Ok(Some(pasted.clone()))),
    );

    assert!(!frame.exists());
    assert!(!pasted.exists());
}

#[test]
fn files_picked_before_the_lock_wait_in_their_chat() {
    let (mut state, _) = enabled("app_lock_attach");
    open_maya(&mut state);
    let items = |name: &str| {
        read_items(
            vec![temp_file("app_lock_attach_file", name)],
            SendAs::Detect,
        )
    };
    drive(
        &mut state,
        Message::AttachPreview(PreviewAction::Loaded {
            chat_id: ChatId::from(CHAT_MAYA),
            send_as: SendAs::Detect,
            items: items("first.txt"),
        }),
    );
    drop(state.update(Message::AttachPreview(PreviewAction::AddMore)));
    act(&mut state, AppLockAction::LockNow);

    drive(
        &mut state,
        Message::AttachPreview(PreviewAction::Added {
            chat_id: ChatId::from(CHAT_MAYA),
            items: items("second.txt"),
        }),
    );
    drive(
        &mut state,
        Message::AttachmentPicked(
            ChatId::from(CHAT_MAYA),
            SendAs::Detect,
            vec![temp_file("app_lock_attach_file", "third.txt")],
        ),
    );
    assert!(state.active_attach_preview().is_none());
    unlock_with(&mut state, PASSWORD);
    open_maya(&mut state);

    let preview = state.active_attach_preview().expect("the picked files");
    assert_eq!(preview.items.len(), 3);
    let picker = state.update(Message::AttachPreview(PreviewAction::AddMore));
    assert_eq!(picker.units(), 1, "more files can be picked again");
}

#[test]
fn a_number_lookup_waiting_when_the_app_locks_still_runs() {
    let (mut state, _) = enabled("app_lock_lookup");
    let commands = go_live(&mut state);
    drop(state.new_chat_query_changed("15550100777".to_string()));
    act(&mut state, AppLockAction::LockNow);
    drop(sent(&commands));

    drive(
        &mut state,
        Message::NumberLookupDue("15550100777".to_string()),
    );

    assert!(sent(&commands).iter().any(|command| matches!(
        command,
        BackendCommand::Feature(feature)
            if matches!(**feature, FeatureCommand::LookUpNumber { .. })
    )));
}

#[test]
fn auto_lock_waits_for_a_recording_to_end() {
    let mut state = timed("app_lock_recording");
    open_maya(&mut state);
    use_fake_devices(&mut state);
    capture(&mut state, CaptureAction::StartVoice);

    act(&mut state, AppLockAction::IdleCheck(T0 + 60 * MINUTE));

    assert!(!state.app_lock.is_locked());
    assert!(state.is_recording_voice(), "the recording goes on");
    capture(&mut state, CaptureAction::CancelVoice);
    act(&mut state, AppLockAction::IdleCheck(T0 + 61 * MINUTE));
    assert!(state.app_lock.is_locked());
}

#[test]
fn auto_lock_waits_for_a_captured_photo_to_be_sent_or_dropped() {
    let mut state = timed("app_lock_camera");
    open_maya(&mut state);
    use_fake_devices(&mut state);
    drop(state.update(Message::Capture(CaptureAction::TakePhoto)));

    act(&mut state, AppLockAction::IdleCheck(T0 + 60 * MINUTE));
    assert!(!state.app_lock.is_locked(), "the frame is still coming");
    let frame = temp_file("app_lock_camera_frame", "frame.jpg");
    capture(
        &mut state,
        CaptureAction::PhotoTaken(ChatId::from(CHAT_MAYA), Ok(frame.clone())),
    );
    capture(
        &mut state,
        CaptureAction::PhotoCaptionChanged("at the beach".to_string()),
    );
    act(&mut state, AppLockAction::IdleCheck(T0 + 61 * MINUTE));

    assert!(!state.app_lock.is_locked());
    assert!(frame.exists());
    assert!(matches!(
        &state.camera,
        CameraState::Pending { caption, .. } if caption == "at the beach"
    ));
    capture(&mut state, CaptureAction::DiscardPhoto);
    act(&mut state, AppLockAction::IdleCheck(T0 + 62 * MINUTE));
    assert!(state.app_lock.is_locked());
}

#[test]
fn nothing_postpones_an_overdue_lock_that_a_ringing_call_holds_back() {
    let late = T0 + 60 * MINUTE;
    let by_input: fn(&mut AppState, i64) = |state, at| act(state, AppLockAction::Activity(at));
    let by_focus: fn(&mut AppState, i64) = |state, at| {
        drop(state.note_app_focus(false, T0));
        drop(state.note_app_focus(true, at));
    };
    for (label, comes_back) in [
        ("app_lock_ring_input", by_input),
        ("app_lock_ring_focus", by_focus),
    ] {
        let mut state = timed(label);
        event(
            &mut state,
            BackendEvent::Call(Box::new(CallEvent::Incoming(IncomingOffer {
                key: CallKey::new("CALL-1"),
                peer: ChatId::from(CHAT_OWEN),
                name_hint: None,
                video: false,
                group: false,
            }))),
        );
        assert!(state.calls.state().is_busy(), "ringing");

        comes_back(&mut state, late);
        assert!(!state.app_lock.is_locked(), "{label}");
        drive(&mut state, Message::Calls(CallsMessage::Decline));
        act(&mut state, AppLockAction::IdleCheck(late + SECOND));

        assert!(state.app_lock.is_locked(), "{label}");
        unlock_with(&mut state, PASSWORD);
        act(&mut state, AppLockAction::IdleCheck(now_millis()));
        assert!(
            !state.app_lock.is_locked(),
            "{label}: unlocking starts over"
        );
    }
}

#[test]
fn a_dismissed_logout_error_leaves_the_lock_screen_quiet() {
    let (_, dir) = enabled("app_lock_dismiss");
    let mut state = state_in(&dir);
    let _commands = go_live(&mut state);
    act(&mut state, AppLockAction::ForgotPassword);
    let offline = AppError::Protocol("Connect to the internet before logging out".to_string());
    let offline_text = offline.to_string();
    event(&mut state, BackendEvent::ToastError(offline));
    assert!(shows_label(&state, &offline_text));

    drive(&mut state, Message::DismissToast);
    assert!(!shows_label(&state, &offline_text));
    let unrelated = AppError::Database("Could not load chats".to_string());
    let unrelated_text = unrelated.to_string();
    event(&mut state, BackendEvent::ToastError(unrelated));

    assert!(!shows_label(&state, &unrelated_text));
}

#[test]
fn the_tenth_wrong_password_in_the_removal_dialog_locks_before_logging_out() {
    let (mut state, _) = enabled("app_lock_removal_exhausted");
    let commands = go_live(&mut state);
    act(&mut state, AppLockAction::Toggle);

    for _ in 0..10 {
        unlock_with(&mut state, "wrong password");
    }

    assert!(state.app_lock.is_locked());
    assert!(
        sent(&commands)
            .iter()
            .any(|command| matches!(command, BackendCommand::Logout))
    );
}

#[test]
fn a_cancelled_setup_cannot_be_switched_on_by_its_late_result() {
    let mut state = state_in(&temp_dir("app_lock_setup_cancel"));
    act(&mut state, AppLockAction::Toggle);
    act(&mut state, AppLockAction::TypePassword(secret(PASSWORD)));
    act(&mut state, AppLockAction::TypeConfirm(secret(PASSWORD)));
    let derivation = state.update(Message::AppLock(AppLockAction::Submit));
    act(&mut state, AppLockAction::Cancel);
    act(&mut state, AppLockAction::Toggle);

    finish(&mut state, derivation);

    assert!(!state.app_lock.is_enabled());
    turn_on(&mut state, "another phrase 9");
}

fn place_and_hang_up(state: &mut AppState) {
    drive(
        state,
        Message::Calls(CallsMessage::Place(ChatId::from(CHAT_MAYA))),
    );
    drive(state, Message::Calls(CallsMessage::HangUp));
    assert!(!state.calls.log().is_empty(), "a call to remember");
}

#[test]
fn call_history_is_cleared_only_once_the_account_is_removed() {
    let (mut state, _) = enabled("app_lock_history");
    place_and_hang_up(&mut state);
    act(&mut state, AppLockAction::LockNow);
    let _commands = go_live(&mut state);

    act(&mut state, AppLockAction::ForgotPassword);
    assert!(!state.calls.log().is_empty(), "the logout may still fail");
    event(&mut state, BackendEvent::AccountRemoved);

    assert!(state.calls.log().is_empty());

    let (mut demo, _) = enabled("app_lock_history_demo");
    place_and_hang_up(&mut demo);
    drive(&mut demo, Message::Logout);
    assert!(demo.calls.log().is_empty());
}
