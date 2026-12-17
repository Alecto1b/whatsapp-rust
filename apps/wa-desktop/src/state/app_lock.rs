//! The screen lock: when it engages, what stays reachable while it does and the password
//! prompts. Behaviour follows WhatsApp Web (`WAWebScreenLock*`, `WAWebLockScreen`,
//! `WAWebStreamModel`).

use super::attach_preview::PreviewAction;
use super::calls::CallsMessage;
use super::desktop::WindowShortcut;
use super::recording::{CameraState, CaptureAction};
use super::shortcuts::Shortcut;
use super::{AppState, Message};
use crate::backend::app_lock::{
    self, AutoLock, ITERATIONS, LockRecord, MAX_ATTEMPTS, PasswordRule, Secret, Verifier,
    check_password,
};
use crate::model::{Confirmation, NavTab, ReceiptStatus, SettingsPage};
use iced::advanced::subscription::{Event, EventStream, Hasher, Recipe, from_recipe};
use iced::futures::future;
use iced::futures::stream::{BoxStream, StreamExt};
use iced::{Subscription, Task};
use std::hash::Hash;
use std::path::PathBuf;
use std::time::Duration;
use wacore::time::{Instant, now_millis};

pub const PASSWORD_ID: &str = "app-lock-password";
pub const CONFIRM_ID: &str = "app-lock-confirm";

/// `WAWebConversation` marks the user away this long after the window loses focus.
const BLUR_GRACE: Duration = Duration::from_secs(15);
/// `WAWebMain` waits 60 s after an input and another 30 s before calling the user away.
const IDLE_GRACE: Duration = Duration::from_secs(90);
const IDLE_CHECK: Duration = Duration::from_secs(5);
const ACTIVITY_GRAIN: Duration = Duration::from_secs(5);

#[derive(Debug, Default)]
enum Protection {
    #[default]
    Off,
    On(LockRecord),
    /// A record that exists but cannot be read keeps the app locked; logging out is
    /// the only way past it.
    Unreadable,
}

/// What the password field held the last time it was submitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Entry {
    #[default]
    Untouched,
    Empty,
    Rejected,
}

#[derive(Debug, Default)]
pub struct PasswordEntry {
    pub input: Secret,
    pub entry: Entry,
    pub shown: bool,
}

#[derive(Debug, Default)]
pub struct SetupForm {
    pub password: Secret,
    pub confirm: Secret,
    submitted: bool,
}

impl SetupForm {
    /// Shown once the second field has something in it; a mismatch only after a submit,
    /// so it does not flash while the second password is still being typed.
    pub fn error(&self) -> Option<PasswordRule> {
        if self.password.is_empty() || self.confirm.is_empty() {
            return None;
        }
        check_password(self.password.as_str()).err().or_else(|| {
            (self.submitted && self.password != self.confirm).then_some(PasswordRule::Mismatch)
        })
    }

    pub fn can_submit(&self) -> bool {
        !self.confirm.is_empty() && check_password(self.password.as_str()).is_ok()
    }
}

#[derive(Debug)]
pub enum LockDialog {
    Setup(SetupForm),
    Removal(PasswordEntry),
    ActiveCall,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Unlock,
    Disable,
    Enable,
}

/// The one key derivation in flight; a result carrying another ticket is stale.
#[derive(Debug, Clone, Copy)]
struct Pending {
    ticket: u64,
    purpose: Purpose,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockTrigger {
    Menu,
    Keyboard,
}

#[derive(Debug, Clone)]
pub enum AppLockAction {
    /// The "App lock" / "Lock app" menu entry or its shortcut.
    Open(LockTrigger),
    LockNow,
    Toggle,
    SetAutoLock(AutoLock),
    TypePassword(Secret),
    TypeConfirm(Secret),
    ToggleShown,
    NextField,
    Submit,
    Cancel,
    ForgotPassword,
    Derived(u64, Option<Verifier>),
    Checked(u64, bool),
    Activity(i64),
    IdleCheck(i64),
}

impl AppLockAction {
    /// Opening, configuring or removing the lock has to wait for the password.
    fn works_on_lock_screen(&self) -> bool {
        matches!(
            self,
            Self::TypePassword(_)
                | Self::ToggleShown
                | Self::Submit
                | Self::ForgotPassword
                | Self::Checked(..)
                | Self::Activity(_)
                | Self::IdleCheck(_)
        )
    }
}

#[derive(Debug)]
pub struct AppLock {
    /// `None` keeps the lock in memory, so previews never lock the real app.
    store: Option<PathBuf>,
    protection: Protection,
    screen: Option<PasswordEntry>,
    dialog: Option<LockDialog>,
    pending: Option<Pending>,
    last_ticket: u64,
    pub(crate) iterations: u32,
    last_input_ms: i64,
    unfocused_since_ms: Option<i64>,
    logging_out: bool,
}

impl Default for AppLock {
    fn default() -> Self {
        Self {
            store: None,
            protection: Protection::Off,
            screen: None,
            dialog: None,
            pending: None,
            last_ticket: 0,
            iterations: ITERATIONS,
            last_input_ms: now_millis(),
            unfocused_since_ms: None,
            logging_out: false,
        }
    }
}

impl AppLock {
    pub fn is_enabled(&self) -> bool {
        !matches!(self.protection, Protection::Off)
    }

    pub fn is_locked(&self) -> bool {
        self.screen.is_some()
    }

    pub fn is_busy(&self) -> bool {
        self.pending.is_some()
    }

    pub fn is_logging_out(&self) -> bool {
        self.logging_out
    }

    pub fn screen(&self) -> Option<&PasswordEntry> {
        self.screen.as_ref()
    }

    pub fn dialog(&self) -> Option<&LockDialog> {
        self.dialog.as_ref()
    }

    pub fn auto_lock(&self) -> Option<AutoLock> {
        match &self.protection {
            Protection::On(record) => Some(record.auto_lock),
            Protection::Off | Protection::Unreadable => None,
        }
    }

    pub fn summary(&self) -> &'static str {
        self.auto_lock()
            .map_or("Require password to unlock WhatsApp", AutoLock::label)
    }

    fn failed_attempts(&self) -> u32 {
        match &self.protection {
            Protection::On(record) => record.failed_attempts,
            Protection::Off | Protection::Unreadable => 0,
        }
    }

    pub fn exhausted(&self) -> bool {
        self.failed_attempts() >= MAX_ATTEMPTS
    }

    /// `WAWebScreenLockErrorMessages`.
    pub fn error_message(&self, entry: Entry) -> Option<&'static str> {
        let failed = self.failed_attempts();
        if failed >= MAX_ATTEMPTS {
            return Some("Incorrect password entered too many times. Please log out.");
        }
        let last_try = failed + 1 == MAX_ATTEMPTS;
        match (last_try, entry) {
            (true, Entry::Untouched) => {
                Some("Retry limit reached. You will be logged out if your next attempt fails.")
            }
            (true, Entry::Empty) => {
                Some("Empty password. You will be logged out if your next attempt fails.")
            }
            (true, Entry::Rejected) => {
                Some("Incorrect password. You will be logged out if your next attempt fails.")
            }
            (false, Entry::Untouched) => None,
            (false, Entry::Empty) => Some("Empty password. Try again."),
            (false, Entry::Rejected) => Some("Incorrect password. Try again."),
        }
    }

    fn entry_mut(&mut self) -> Option<&mut PasswordEntry> {
        if self.screen.is_some() {
            return self.screen.as_mut();
        }
        match &mut self.dialog {
            Some(LockDialog::Removal(entry)) => Some(entry),
            _ => None,
        }
    }

    fn begin(&mut self, purpose: Purpose) -> u64 {
        self.last_ticket += 1;
        self.pending = Some(Pending {
            ticket: self.last_ticket,
            purpose,
        });
        self.last_ticket
    }

    fn finish(&mut self, ticket: u64) -> Option<Purpose> {
        let pending = self.pending.filter(|pending| pending.ticket == ticket)?;
        self.pending = None;
        Some(pending.purpose)
    }

    fn restart_idle_clock(&mut self) {
        self.last_input_ms = now_millis();
        self.unfocused_since_ms = None;
    }

    fn is_due(&self, now_ms: i64) -> bool {
        let Some(auto_lock) = self.auto_lock() else {
            return false;
        };
        let idle = self.last_input_ms + millis(IDLE_GRACE);
        let away_since = self
            .unfocused_since_ms
            .map_or(idle, |since| idle.min(since + millis(BLUR_GRACE)));
        !self.is_locked() && now_ms - away_since >= millis(auto_lock.duration())
    }
}

fn millis(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

/// Everything else is dropped while locked, so no input can open, read or send anything.
/// Work started before the lock still has to finish, or its state stays stuck. The
/// other file dialog results send what was picked, so they are dropped.
pub(super) fn works_while_locked(message: &Message) -> bool {
    matches!(
        message,
        Message::AppLock(_)
            | Message::ChatSettings(super::chat_settings::ChatSettingsAction::SystemTheme(_))
            | Message::Capture(
                CaptureAction::VoiceEncoded(..)
                    | CaptureAction::VoicePaused(..)
                    | CaptureAction::PhotoTaken(..)
            )
            | Message::AttachmentPicked(..)
            | Message::AttachPreview(PreviewAction::Loaded { .. } | PreviewAction::Added { .. })
            | Message::ImagePasted(..)
            | Message::NumberLookupDue(_)
            | Message::DismissToast
            | Message::BackendEvent(_)
            | Message::WindowResized(..)
            | Message::WindowFocusChanged(_)
            | Message::Desktop(_)
            | Message::Motion(_)
            | Message::Calls(CallsMessage::Tick)
            | Message::SpinnerTick
            | Message::RefreshMemoryStats
            | Message::Shortcut(Shortcut::Window(
                WindowShortcut::ZoomIn
                    | WindowShortcut::ZoomOut
                    | WindowShortcut::ZoomReset
                    | WindowShortcut::Close
                    | WindowShortcut::Quit
            ))
    )
}

async fn off_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|err| log::error!("password check did not finish: {err}"))
        .ok()
}

struct InputActivity;

fn is_input(event: &Event) -> bool {
    let Event::Interaction { event, .. } = event else {
        return false;
    };
    matches!(
        event,
        iced::Event::Mouse(
            iced::mouse::Event::CursorMoved { .. }
                | iced::mouse::Event::ButtonPressed(_)
                | iced::mouse::Event::WheelScrolled { .. }
        ) | iced::Event::Keyboard(iced::keyboard::Event::KeyPressed { .. })
            | iced::Event::Touch(_)
    )
}

impl Recipe for InputActivity {
    type Output = Message;

    fn hash(&self, state: &mut Hasher) {
        "app-lock-activity".hash(state);
    }

    /// One message per [`ACTIVITY_GRAIN`] at most, so moving the pointer does not
    /// rebuild the view on every pixel.
    fn stream(self: Box<Self>, input: EventStream) -> BoxStream<'static, Message> {
        input
            .filter(|event| future::ready(is_input(event)))
            .scan(None::<Instant>, |last, _| {
                let due = last.is_none_or(|at| at.elapsed() >= ACTIVITY_GRAIN);
                if due {
                    *last = Some(Instant::now());
                }
                future::ready(Some(due))
            })
            .filter_map(|due| {
                future::ready(due.then(|| Message::AppLock(AppLockAction::Activity(now_millis()))))
            })
            .boxed()
    }
}

impl AppState {
    /// Loads the lock kept in `data_dir` and starts locked if there is one.
    pub(crate) fn open_app_lock(&mut self, data_dir: PathBuf) -> Task<Message> {
        let protection = match app_lock::load(&data_dir) {
            Ok(Some(record)) => Protection::On(record),
            Ok(None) => Protection::Off,
            Err(err) => {
                log::error!("{err}");
                Protection::Unreadable
            }
        };
        self.app_lock.store = Some(data_dir);
        self.app_lock.protection = protection;
        self.lock_app()
    }

    pub(super) fn app_lock_subscriptions(&self) -> impl Iterator<Item = Subscription<Message>> {
        let watching = self.app_lock.is_enabled() && !self.app_lock.is_locked();
        watching
            .then(|| {
                [
                    from_recipe(InputActivity),
                    iced::time::every(IDLE_CHECK)
                        .map(|_| Message::AppLock(AppLockAction::IdleCheck(now_millis()))),
                ]
            })
            .into_iter()
            .flatten()
    }

    pub(super) fn handle_app_lock(&mut self, action: AppLockAction) -> Task<Message> {
        if self.app_lock.is_locked() && !action.works_on_lock_screen() {
            return Task::none();
        }
        match action {
            AppLockAction::TypePassword(text) => {
                if let Some(entry) = self.app_lock.entry_mut() {
                    entry.input = text;
                } else if let Some(LockDialog::Setup(form)) = &mut self.app_lock.dialog {
                    form.password = text;
                }
            }
            AppLockAction::ToggleShown => {
                if let Some(entry) = self.app_lock.entry_mut() {
                    entry.shown = !entry.shown;
                }
            }
            AppLockAction::Submit => return self.submit_password(),
            AppLockAction::ForgotPassword => {
                if self.app_lock.is_locked() {
                    self.log_out_from_lock();
                }
            }
            AppLockAction::Checked(ticket, matched) => {
                return self.password_checked(ticket, matched);
            }
            AppLockAction::Activity(at_ms) => return self.note_input(at_ms),
            AppLockAction::IdleCheck(at_ms) => return self.enforce_auto_lock(at_ms),
            AppLockAction::Open(trigger) => return self.open_or_lock(trigger),
            AppLockAction::LockNow => return self.lock_unless_in_call(),
            AppLockAction::Toggle => {
                self.app_lock.dialog = Some(if self.app_lock.is_enabled() {
                    LockDialog::Removal(PasswordEntry::default())
                } else {
                    LockDialog::Setup(SetupForm::default())
                });
                return iced::widget::operation::focus(PASSWORD_ID);
            }
            AppLockAction::SetAutoLock(choice) => {
                if let Protection::On(record) = &mut self.app_lock.protection {
                    record.auto_lock = choice;
                    let record = record.clone();
                    self.save_lock(&record);
                }
            }
            AppLockAction::TypeConfirm(text) => {
                if let Some(LockDialog::Setup(form)) = &mut self.app_lock.dialog {
                    form.confirm = text;
                }
            }
            AppLockAction::NextField => return iced::widget::operation::focus(CONFIRM_ID),
            AppLockAction::Cancel => self.close_lock_dialog(),
            AppLockAction::Derived(ticket, verifier) => self.password_derived(ticket, verifier),
        }
        Task::none()
    }

    fn submit_password(&mut self) -> Task<Message> {
        if self.app_lock.is_busy() {
            return Task::none();
        }
        if self.app_lock.is_locked() {
            return self.check_entry(Purpose::Unlock);
        }
        match &mut self.app_lock.dialog {
            Some(LockDialog::Removal(_)) => return self.check_entry(Purpose::Disable),
            Some(LockDialog::Setup(form)) => {
                form.submitted = true;
                if !form.can_submit() || form.password != form.confirm {
                    return Task::none();
                }
                let password = form.password.clone();
                let iterations = self.app_lock.iterations;
                let ticket = self.app_lock.begin(Purpose::Enable);
                return Task::perform(
                    off_thread(move || Verifier::derive(&password, iterations)),
                    move |verifier| Message::AppLock(AppLockAction::Derived(ticket, verifier)),
                );
            }
            Some(LockDialog::ActiveCall) => self.app_lock.dialog = None,
            None => {}
        }
        Task::none()
    }

    fn check_entry(&mut self, purpose: Purpose) -> Task<Message> {
        if self.app_lock.exhausted() {
            return Task::none();
        }
        let Some(entry) = self.app_lock.entry_mut() else {
            return Task::none();
        };
        if entry.input.is_empty() {
            entry.entry = Entry::Empty;
            return Task::none();
        }
        let password = entry.input.clone();
        let record = match &self.app_lock.protection {
            Protection::On(record) => record.clone(),
            // Nothing to check against, so every password is refused.
            Protection::Unreadable => {
                if let Some(entry) = self.app_lock.entry_mut() {
                    entry.entry = Entry::Rejected;
                }
                return Task::none();
            }
            Protection::Off => return Task::none(),
        };
        // Counted on disk before the check, so closing the app does not buy a free try.
        if !self.save_lock(&LockRecord {
            failed_attempts: record.failed_attempts + 1,
            ..record.clone()
        }) {
            return Task::none();
        }
        let ticket = self.app_lock.begin(purpose);
        Task::perform(
            off_thread(move || record.verifier.matches(&password)),
            move |matched| Message::AppLock(AppLockAction::Checked(ticket, matched == Some(true))),
        )
    }

    /// A removal check still has to settle the attempt count, but a new password must
    /// not take effect once its form is gone.
    fn close_lock_dialog(&mut self) {
        self.app_lock.dialog = None;
        if self
            .app_lock
            .pending
            .is_some_and(|pending| pending.purpose == Purpose::Enable)
        {
            self.app_lock.pending = None;
        }
    }

    fn password_checked(&mut self, ticket: u64, matched: bool) -> Task<Message> {
        let Some(purpose) = self.app_lock.finish(ticket) else {
            return Task::none();
        };
        let Protection::On(record) = &self.app_lock.protection else {
            return Task::none();
        };
        let next = LockRecord {
            failed_attempts: if matched {
                0
            } else {
                record.failed_attempts + 1
            },
            ..record.clone()
        };
        // A wrong attempt was already reserved on disk. A successful check must
        // durably clear that reservation before it opens or removes the lock.
        if !self.save_lock(&next) && matched {
            return Task::none();
        }
        self.app_lock.protection = Protection::On(next);
        let asked_here = (purpose == Purpose::Unlock) == self.app_lock.is_locked();
        if !matched {
            if asked_here && let Some(entry) = self.app_lock.entry_mut() {
                entry.entry = Entry::Rejected;
            }
            // The logout can fail, so a try from the removal dialog locks first.
            let covered = if self.app_lock.exhausted() {
                self.lock_app()
            } else {
                Task::none()
            };
            self.log_out_if_exhausted();
            return covered;
        }
        match purpose {
            Purpose::Unlock => {
                self.app_lock.screen = None;
                self.app_lock.restart_idle_clock();
                // Only the logout error was on the lock screen; later ones are still unread.
                if std::mem::take(&mut self.app_lock.logging_out) {
                    self.toast_error = None;
                }
            }
            Purpose::Disable => {
                if matches!(self.app_lock.dialog, Some(LockDialog::Removal(_))) {
                    self.remove_app_lock();
                }
            }
            Purpose::Enable => {}
        }
        Task::none()
    }

    fn password_derived(&mut self, ticket: u64, verifier: Option<Verifier>) {
        if self.app_lock.finish(ticket).is_none()
            || !matches!(self.app_lock.dialog, Some(LockDialog::Setup(_)))
        {
            return;
        }
        let Some(verifier) = verifier else {
            return;
        };
        let record = LockRecord {
            verifier,
            auto_lock: AutoLock::default(),
            failed_attempts: 0,
        };
        // A lock that would be gone after a restart is not turned on at all.
        if self.save_lock(&record) {
            self.app_lock.protection = Protection::On(record);
            self.app_lock.dialog = None;
            self.app_lock.restart_idle_clock();
        }
    }

    fn save_lock(&mut self, record: &LockRecord) -> bool {
        let Some(dir) = &self.app_lock.store else {
            return true;
        };
        match app_lock::save(dir, record) {
            Ok(()) => true,
            Err(err) => {
                log::error!("{err}");
                self.toast_error = Some(err.to_string());
                false
            }
        }
    }

    /// Logging out turns the lock off.
    pub(super) fn remove_app_lock(&mut self) {
        if let Some(dir) = &self.app_lock.store
            && let Err(err) = app_lock::delete(dir)
        {
            log::error!("{err}");
            self.toast_error = Some(err.to_string());
        }
        self.app_lock.protection = Protection::Off;
        self.app_lock.screen = None;
        self.app_lock.dialog = None;
        self.app_lock.pending = None;
        self.app_lock.logging_out = false;
    }

    /// The lock stays until the account is gone, so a failed logout reveals nothing.
    fn log_out_from_lock(&mut self) {
        self.app_lock.logging_out = true;
        self.toast_error = None;
        self.handle_logout();
    }

    pub(super) fn log_out_if_exhausted(&mut self) {
        if self.app_lock.exhausted() {
            self.log_out_from_lock();
        }
    }

    fn open_or_lock(&mut self, trigger: LockTrigger) -> Task<Message> {
        if !crate::views::shows_shell(&self.auth, !self.chats.is_empty()) {
            return Task::none();
        }
        if !self.app_lock.is_enabled() {
            self.handle_select_nav_tab(NavTab::Settings);
            self.settings_page = SettingsPage::AppLock;
            return Task::none();
        }
        if trigger == LockTrigger::Menu
            && !self.calls.state().is_busy()
            && self.has_unsent_messages()
        {
            self.confirm = Some(Confirmation::LockApp);
            return Task::none();
        }
        self.lock_unless_in_call()
    }

    fn lock_unless_in_call(&mut self) -> Task<Message> {
        if self.calls.state().is_busy() {
            self.app_lock.dialog = Some(LockDialog::ActiveCall);
            return Task::none();
        }
        self.lock_app()
    }

    fn has_unsent_messages(&self) -> bool {
        let in_chat = self
            .messages
            .iter()
            .any(|message| message.from_me && message.receipt == ReceiptStatus::Pending);
        in_chat
            || self.chats.iter().any(|chat| {
                chat.last_message_from_me
                    && chat.last_message_receipt == Some(ReceiptStatus::Pending)
            })
    }

    /// Closes everything that shows, plays or records content before covering it.
    fn lock_app(&mut self) -> Task<Message> {
        if !self.app_lock.is_enabled() || self.app_lock.is_locked() {
            return Task::none();
        }
        self.handle_close_active_chat();
        self.stop_playback();
        self.close_video();
        self.media_viewer = None;
        self.library.media_hub = None;
        self.show_status(None);
        self.status_compose = None;
        self.library.dialog = None;
        self.reaction_details = None;
        self.toast_error = None;
        self.notifier.invalidate_send_tones();
        self.close_alerts();
        self.app_lock.dialog = None;
        self.app_lock.screen = Some(PasswordEntry::default());
        iced::widget::operation::focus(PASSWORD_ID)
    }

    /// Locking now would drop a call, or lose what is being recorded or photographed.
    fn defers_auto_lock(&self) -> bool {
        self.calls.state().is_busy()
            || self.is_recording_voice()
            || self.camera != CameraState::Idle
    }

    fn enforce_auto_lock(&mut self, now_ms: i64) -> Task<Message> {
        if !self.app_lock.is_due(now_ms) || self.defers_auto_lock() {
            return Task::none();
        }
        self.lock_app()
    }

    /// An overdue lock stays due even while it is held back, so neither the first
    /// input after a suspend nor one during a ringing call postpones it.
    fn note_input(&mut self, at_ms: i64) -> Task<Message> {
        if self.app_lock.is_due(at_ms) {
            return self.enforce_auto_lock(at_ms);
        }
        self.app_lock.last_input_ms = at_ms;
        Task::none()
    }

    pub(super) fn note_app_focus(&mut self, focused: bool, at_ms: i64) -> Task<Message> {
        if self.app_lock.is_due(at_ms) {
            return self.enforce_auto_lock(at_ms);
        }
        if focused {
            self.app_lock.unfocused_since_ms = None;
            self.app_lock.last_input_ms = at_ms;
        } else {
            self.app_lock.unfocused_since_ms.get_or_insert(at_ms);
        }
        Task::none()
    }

    pub(super) fn dismiss_toast(&mut self) {
        self.toast_error = None;
        self.app_lock.logging_out = false;
    }
}

#[cfg(test)]
#[path = "app_lock_tests.rs"]
mod tests;
