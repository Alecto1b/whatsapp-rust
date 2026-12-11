//! Entrance animations for transient UI. Each entrance follows a key derived from state: a new
//! key replays it, no key resets it. An entrance starts on the first frame after it was asked
//! for, so motion only ever reads time from `window::frames`, and frames are only requested
//! while an entrance runs.

use super::chat_window::ChatWindow;
use super::{AppState, Message};
use crate::model::{ChatId, ComposerMode, Popup, QUICK_REACTIONS, RightDrawerMode};
use crate::state::recording::CameraState;
use crate::theme::motion::{self as timing, Transition};
use iced::animation::Animation;
use iced::time::Instant;
use iced::{Subscription, Task};
use std::process::{Command, Stdio};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum MotionAction {
    Frame(Instant),
    SetReduced(bool),
    SystemReduced(Option<bool>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialog {
    Confirm,
    DeleteSelected,
    Forward,
    Edit,
    Poll,
    Event,
    Contacts,
    ContactForm,
    Library,
    Camera,
    StatusCompose,
    StatusViewers,
}

/// What is on screen right now, as far as motion cares.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shown {
    pub popup: Option<Popup>,
    pub drawer: bool,
    pub dialog: Option<Dialog>,
    pub selection: Option<ChatId>,
    pub reply: Option<Arc<str>>,
    pub typing: Option<ChatId>,
}

#[derive(Debug, Clone, Copy)]
enum Start {
    NextFrame,
    At(Instant),
}

#[derive(Debug, Clone, Copy)]
struct Run {
    transition: Transition,
    start: Start,
}

impl Run {
    const fn queued(transition: Transition) -> Self {
        Self {
            transition,
            start: Start::NextFrame,
        }
    }

    fn frame(&mut self, at: Instant) {
        if matches!(self.start, Start::NextFrame) {
            self.start = Start::At(at);
        }
    }

    fn animation(self) -> Option<Animation<bool>> {
        match self.start {
            Start::NextFrame => None,
            Start::At(at) => Some(self.transition.animation().go(true, at)),
        }
    }

    fn progress(self, now: Option<Instant>) -> f32 {
        match (self.animation(), now) {
            (Some(animation), Some(now)) => animation.interpolate(0.0, 1.0, now),
            (None, _) | (_, None) => 0.0,
        }
    }

    fn is_animating(self, now: Option<Instant>) -> bool {
        match (self.animation(), now) {
            (Some(animation), Some(now)) => animation.is_animating(now),
            (None, _) | (_, None) => true,
        }
    }

    fn delayed(self, delay: iced::time::Duration) -> Self {
        Self {
            transition: self.transition.delayed(delay),
            ..self
        }
    }
}

#[derive(Debug)]
struct Entrance<K> {
    key: Option<K>,
    run: Run,
}

impl<K: PartialEq> Entrance<K> {
    const fn new(transition: Transition) -> Self {
        Self {
            key: None,
            run: Run::queued(transition),
        }
    }

    fn follow(&mut self, key: Option<K>) {
        if self.key != key {
            self.run = Run::queued(self.run.transition);
            self.key = key;
        }
    }

    fn frame(&mut self, at: Instant) {
        if self.key.is_some() {
            self.run.frame(at);
        }
    }

    fn progress(&self, now: Option<Instant>) -> f32 {
        self.run.progress(now)
    }

    fn is_animating(&self, now: Option<Instant>) -> bool {
        self.key.is_some() && self.run.is_animating(now)
    }
}

#[derive(Debug)]
pub struct Motion {
    now: Option<Instant>,
    preference: Option<bool>,
    system: Option<bool>,
    menu: Entrance<Popup>,
    drawer_slide: Entrance<()>,
    drawer_push: Entrance<()>,
    backdrop: Entrance<Dialog>,
    card: Entrance<Dialog>,
    selection: Entrance<ChatId>,
    reply: Entrance<Arc<str>>,
    typing: Entrance<ChatId>,
    reactions: Vec<(Arc<str>, Run)>,
}

impl Motion {
    pub fn new(preference: Option<bool>) -> Self {
        Self {
            now: None,
            preference,
            system: None,
            menu: Entrance::new(timing::MENU),
            drawer_slide: Entrance::new(timing::DRAWER_SLIDE),
            drawer_push: Entrance::new(timing::DRAWER_PUSH),
            backdrop: Entrance::new(timing::MODAL_BACKDROP),
            card: Entrance::new(timing::MODAL_CARD),
            selection: Entrance::new(timing::SELECTION),
            reply: Entrance::new(timing::REPLY_BANNER),
            typing: Entrance::new(timing::TYPING_INDICATOR),
            reactions: Vec::new(),
        }
    }

    /// The user's choice wins; otherwise the desktop's, otherwise motion stays on.
    pub fn reduced(&self) -> bool {
        self.preference.or(self.system).unwrap_or(false)
    }

    pub fn preference(&self) -> Option<bool> {
        self.preference
    }

    pub fn apply(&mut self, action: MotionAction) {
        match action {
            MotionAction::Frame(at) => self.frame(at),
            MotionAction::SetReduced(reduced) => self.preference = Some(reduced),
            MotionAction::SystemReduced(reduced) => self.system = reduced,
        }
    }

    fn frame(&mut self, at: Instant) {
        let now = self.now.map_or(at, |now| now.max(at));
        self.now = Some(now);
        self.menu.frame(now);
        self.drawer_slide.frame(now);
        self.drawer_push.frame(now);
        self.backdrop.frame(now);
        self.card.frame(now);
        self.selection.frame(now);
        self.reply.frame(now);
        self.typing.frame(now);
        self.reactions
            .iter_mut()
            .for_each(|(_, run)| run.frame(now));
        self.reactions
            .retain(|(_, run)| run.is_animating(Some(now)));
    }

    pub fn follow(&mut self, shown: Shown) {
        let drawer = shown.drawer.then_some(());
        self.menu.follow(shown.popup);
        self.drawer_slide.follow(drawer);
        self.drawer_push.follow(drawer);
        self.backdrop.follow(shown.dialog);
        self.card.follow(shown.dialog);
        self.selection.follow(shown.selection);
        self.reply.follow(shown.reply);
        self.typing.follow(shown.typing);
    }

    pub fn pop_reaction(&mut self, message_id: Arc<str>) {
        if self.reduced() {
            return;
        }
        self.reactions.retain(|(id, _)| *id != message_id);
        self.reactions
            .push((message_id, Run::queued(timing::REACTION_PILL)));
    }

    pub fn wants_frames(&self) -> bool {
        let now = self.now;
        !self.reduced()
            && (self.menu.is_animating(now)
                || self.drawer_slide.is_animating(now)
                || self.drawer_push.is_animating(now)
                || self.backdrop.is_animating(now)
                || self.card.is_animating(now)
                || self.selection.is_animating(now)
                || self.reply.is_animating(now)
                || self.typing.is_animating(now)
                || self.tray_is_animating()
                || self.reactions.iter().any(|(_, run)| run.is_animating(now)))
    }

    fn finished_or(&self, progress: impl FnOnce() -> f32) -> f32 {
        if self.reduced() { 1.0 } else { progress() }
    }

    pub fn menu(&self) -> f32 {
        self.finished_or(|| self.menu.progress(self.now))
    }

    /// One quick reaction in the hover tray, `index` places after the first.
    pub fn tray_item(&self, index: usize) -> f32 {
        self.finished_or(|| self.tray_run(index).progress(self.now))
    }

    fn tray_run(&self, index: usize) -> Run {
        let stagger = timing::REACTION_TRAY_STAGGER * u32::try_from(index).unwrap_or(u32::MAX);
        Run {
            transition: timing::REACTION_TRAY,
            ..self.menu.run
        }
        .delayed(stagger)
    }

    fn tray_is_animating(&self) -> bool {
        matches!(self.menu.key, Some(Popup::MessageMenu(_)))
            && self.tray_run(QUICK_REACTIONS.len()).is_animating(self.now)
    }

    pub fn drawer_slide(&self) -> f32 {
        self.finished_or(|| self.drawer_slide.progress(self.now))
    }

    pub fn drawer_push(&self) -> f32 {
        self.finished_or(|| self.drawer_push.progress(self.now))
    }

    pub fn backdrop(&self) -> f32 {
        self.finished_or(|| self.backdrop.progress(self.now))
    }

    pub fn card(&self) -> f32 {
        self.finished_or(|| self.card.progress(self.now))
    }

    pub fn selection(&self) -> f32 {
        self.finished_or(|| self.selection.progress(self.now))
    }

    pub fn reply(&self) -> f32 {
        self.finished_or(|| self.reply.progress(self.now))
    }

    pub fn typing(&self) -> f32 {
        self.finished_or(|| self.typing.progress(self.now))
    }

    pub fn reaction(&self, message_id: &str) -> f32 {
        self.finished_or(|| {
            self.reactions
                .iter()
                .find(|(id, _)| id.as_ref() == message_id)
                .map_or(1.0, |(_, run)| run.progress(self.now))
        })
    }
}

impl AppState {
    pub(super) fn handle_motion(&mut self, action: MotionAction) {
        let persist = matches!(action, MotionAction::SetReduced(_));
        self.motion.apply(action);
        if persist {
            self.save_preferences();
        }
    }

    pub(super) fn motion_frames(&self) -> Option<Subscription<Message>> {
        self.motion
            .wants_frames()
            .then(|| iced::window::frames().map(|at| Message::Motion(MotionAction::Frame(at))))
    }

    /// Pops the message's reaction pill when `change` adds a reaction to it.
    pub(super) fn change_reactions(
        &mut self,
        message_id: &Arc<str>,
        change: impl FnOnce(&mut ChatWindow),
    ) {
        let before = self.reaction_total(message_id);
        self.with_chat_window(change);
        if self.reaction_total(message_id) > before {
            self.motion.pop_reaction(message_id.clone());
        }
    }

    fn reaction_total(&self, message_id: &str) -> u32 {
        self.messages
            .iter()
            .find(|message| message.id.as_ref() == message_id)
            .map_or(0, |message| {
                message
                    .reactions
                    .iter()
                    .map(|reaction| reaction.count)
                    .sum()
            })
    }

    pub(super) fn sync_motion(&mut self) {
        let shown = Shown {
            popup: Some(self.popup.clone()).filter(|popup| *popup != Popup::None),
            drawer: self.right_drawer != RightDrawerMode::Closed,
            dialog: self.dialog(),
            selection: self.selection.as_ref().map(|s| s.chat_id.clone()),
            reply: match &self.composer_mode {
                ComposerMode::ReplyingTo(quote) => Some(quote.message_id.clone()),
                _ => None,
            },
            typing: self
                .active_chat_id
                .clone()
                .filter(|_| self.is_peer_typing()),
        };
        self.motion.follow(shown);
    }

    fn dialog(&self) -> Option<Dialog> {
        let selection_delete = self.selection.as_ref().is_some_and(|s| s.confirm_delete);
        [
            (self.confirm.is_some(), Dialog::Confirm),
            (selection_delete, Dialog::DeleteSelected),
            (self.forward.is_some(), Dialog::Forward),
            (self.edit_draft.is_some(), Dialog::Edit),
            (self.drafts.poll.is_some(), Dialog::Poll),
            (self.drafts.event.is_some(), Dialog::Event),
            (self.drafts.contacts.is_some(), Dialog::Contacts),
            (self.drafts.contact_form.is_some(), Dialog::ContactForm),
            (self.library.dialog.is_some(), Dialog::Library),
            (self.camera != CameraState::Idle, Dialog::Camera),
            (self.status_compose.is_some(), Dialog::StatusCompose),
            (self.popup == Popup::StatusViewers, Dialog::StatusViewers),
        ]
        .into_iter()
        .find_map(|(open, dialog)| open.then_some(dialog))
    }
}

pub(super) fn read_desktop_setting() -> Task<Message> {
    Task::perform(
        async {
            tokio::task::spawn_blocking(desktop_reduces_motion)
                .await
                .ok()
                .flatten()
        },
        |reduced| Message::Motion(MotionAction::SystemReduced(reduced)),
    )
}

fn desktop_reduces_motion() -> Option<bool> {
    let output = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "enable-animations"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| reduced_from_gsettings(&String::from_utf8_lossy(&output.stdout)))
        .flatten()
}

fn reduced_from_gsettings(enable_animations: &str) -> Option<bool> {
    match enable_animations.trim() {
        "true" => Some(false),
        "false" => Some(true),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::test_support::demo_state;
    use iced::time::Duration;

    #[expect(
        clippy::disallowed_methods,
        reason = "iced animations run on std instants, and a test needs one to start from"
    )]
    fn origin() -> Instant {
        Instant::now()
    }

    fn at(start: Instant, millis: u64) -> Instant {
        start + Duration::from_millis(millis)
    }

    fn frame(motion: &mut Motion, at: Instant) {
        motion.apply(MotionAction::Frame(at));
    }

    fn menu_open() -> Shown {
        Shown {
            popup: Some(Popup::ChatMenu),
            ..Shown::default()
        }
    }

    #[test]
    fn opening_a_menu_scales_it_in_and_requests_frames_only_until_it_lands() {
        let start = origin();
        let mut motion = Motion::new(None);
        assert!(!motion.wants_frames());

        motion.follow(menu_open());
        assert!(motion.wants_frames());
        assert_eq!(motion.menu(), 0.0);
        frame(&mut motion, start);
        assert!(motion.menu() < 0.01);

        frame(&mut motion, at(start, 100));
        let early = motion.menu();
        assert!((early - 1.0 / 3.0).abs() < 0.01, "{early}");

        frame(&mut motion, at(start, 301));
        assert!((motion.menu() - 1.0).abs() < 1e-4);
        assert!(!motion.wants_frames());
    }

    #[test]
    fn opening_a_menu_in_the_app_asks_for_frames_and_reduced_motion_does_not() {
        let mut state = demo_state("motion_menu");
        let start = origin();
        let _ = state.update(Message::Motion(MotionAction::Frame(start)));
        let _ = state.update(Message::Motion(MotionAction::Frame(at(start, 5000))));
        assert!(state.motion_frames().is_none());
        let _ = state.update(Message::TogglePopup(Popup::ChatMenu));
        assert!(state.motion_frames().is_some());
        assert!(state.motion.menu() < 1.0);

        let _ = state.update(Message::ClosePopup);
        let _ = state.update(Message::Motion(MotionAction::SetReduced(true)));
        let _ = state.update(Message::TogglePopup(Popup::ChatMenu));
        assert!(state.motion_frames().is_none());
        assert_eq!(state.motion.menu(), 1.0);
    }

    #[test]
    fn reacting_pops_the_pill_but_taking_the_reaction_back_does_not() {
        let mut state = demo_state("motion_reaction");
        let id = state
            .messages
            .iter()
            .find(|message| message.reactions.is_empty())
            .map(|message| message.id.clone())
            .expect("a message without reactions");
        let react = || Message::SendReaction {
            message_id: id.clone(),
            emoji: "👍".to_string(),
        };
        let _ = state.update(react());
        assert!(state.motion.reaction(&id) < 1.0);

        let start = origin();
        let _ = state.update(Message::Motion(MotionAction::Frame(start)));
        let _ = state.update(Message::Motion(MotionAction::Frame(at(start, 521))));
        assert_eq!(state.motion.reaction(&id), 1.0);
        let _ = state.update(react());
        assert_eq!(state.motion.reaction(&id), 1.0);
    }

    #[test]
    fn the_same_menu_staying_open_does_not_replay_but_a_different_one_does() {
        let start = origin();
        let mut motion = Motion::new(None);
        motion.follow(menu_open());
        frame(&mut motion, start);
        frame(&mut motion, at(start, 400));
        motion.follow(menu_open());
        assert!(!motion.wants_frames());

        motion.follow(Shown {
            popup: Some(Popup::AttachMenu),
            ..Shown::default()
        });
        assert!(motion.wants_frames());
        assert_eq!(motion.menu(), 0.0);
    }

    #[test]
    fn reduced_motion_shows_every_end_state_at_once_without_frames() {
        let mut motion = Motion::new(Some(true));
        motion.follow(Shown {
            popup: Some(Popup::ChatMenu),
            drawer: true,
            dialog: Some(Dialog::Confirm),
            selection: Some(ChatId::new("a@s.whatsapp.net")),
            reply: Some(Arc::from("m1")),
            typing: Some(ChatId::new("a@s.whatsapp.net")),
        });
        motion.pop_reaction(Arc::from("m1"));
        assert!(!motion.wants_frames());
        for progress in [
            motion.menu(),
            motion.tray_item(5),
            motion.drawer_slide(),
            motion.drawer_push(),
            motion.backdrop(),
            motion.card(),
            motion.selection(),
            motion.reply(),
            motion.typing(),
            motion.reaction("m1"),
        ] {
            assert_eq!(progress, 1.0);
        }
    }

    #[test]
    fn gnome_disabling_animations_means_reduced_motion() {
        assert_eq!(reduced_from_gsettings("false\n"), Some(true));
        assert_eq!(reduced_from_gsettings("true\n"), Some(false));
        assert_eq!(reduced_from_gsettings(""), None);
    }

    #[test]
    fn the_user_choice_overrides_the_desktop_setting() {
        let mut motion = Motion::new(None);
        assert!(!motion.reduced());
        motion.apply(MotionAction::SystemReduced(Some(true)));
        assert!(motion.reduced());
        motion.apply(MotionAction::SetReduced(false));
        assert!(!motion.reduced());
    }

    #[test]
    fn quick_reactions_pop_one_after_another() {
        let start = origin();
        let mut motion = Motion::new(None);
        motion.follow(Shown {
            popup: Some(Popup::MessageMenu(Arc::from("m1"))),
            ..Shown::default()
        });
        frame(&mut motion, start);
        frame(&mut motion, at(start, 100));
        let tray_end = QUICK_REACTIONS.len();
        let (first, last) = (motion.tray_item(0), motion.tray_item(tray_end));
        assert!(first > last, "{first} {last}");
        assert_eq!(last, 0.0);

        frame(&mut motion, at(start, 600));
        assert!(motion.wants_frames());
        frame(&mut motion, at(start, 551 + 33 * tray_end as u64 + 1));
        assert!(!motion.wants_frames());
        assert_eq!(motion.tray_item(tray_end), 1.0);
    }

    #[test]
    fn a_new_reaction_pops_only_its_own_message() {
        let start = origin();
        let mut motion = Motion::new(None);
        motion.pop_reaction(Arc::from("m1"));
        assert!(motion.wants_frames());
        frame(&mut motion, start);
        assert!(motion.reaction("m1") < 0.01);
        assert_eq!(motion.reaction("m2"), 1.0);

        frame(&mut motion, at(start, 521));
        assert_eq!(motion.reaction("m1"), 1.0);
        assert!(!motion.wants_frames());
    }

    #[test]
    fn typing_indicator_grows_over_400_ms() {
        let start = origin();
        let mut motion = Motion::new(None);
        motion.follow(Shown {
            typing: Some(ChatId::new("a@s.whatsapp.net")),
            ..Shown::default()
        });
        frame(&mut motion, start);
        frame(&mut motion, at(start, 200));
        let mid = motion.typing();
        assert!(mid > 0.0 && mid < 1.0, "{mid}");
        frame(&mut motion, at(start, 401));
        assert_eq!(motion.typing(), 1.0);
        motion.follow(Shown::default());
        assert_eq!(motion.typing(), 0.0);
    }
}
