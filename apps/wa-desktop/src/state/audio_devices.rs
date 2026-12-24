//! The microphone and speaker pickers of a call and of the settings.

use super::calls::CallState;
use super::{AppState, Message};
use crate::backend::audio_devices::system::SystemCatalog;
use crate::backend::audio_devices::{
    AudioRouter, DeviceId, DeviceKind, DeviceList, SwitchOutcome, SwitchResult,
};
use crate::model::{DemoMode, NavTab, Popup, SettingsPage};
use iced::{Subscription, Task};
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

const DEVICE_REFRESH: Duration = Duration::from_secs(1);

/// The revisions of the choices made during a call that the audio has not
/// answered yet.
#[derive(Debug, Default)]
struct Unconfirmed {
    microphone: Option<u64>,
    speaker: Option<u64>,
}

impl Unconfirmed {
    fn of(&mut self, kind: DeviceKind) -> &mut Option<u64> {
        match kind {
            DeviceKind::Microphone => &mut self.microphone,
            DeviceKind::Speaker => &mut self.speaker,
        }
    }
}

#[derive(Debug)]
pub struct AudioDevices {
    router: AudioRouter,
    listed: DeviceList,
    unconfirmed: Unconfirmed,
}

impl AudioDevices {
    /// Only live sessions remember the choice.
    pub fn system(mode: DemoMode, data_dir: &Path) -> Self {
        let catalog = Arc::new(SystemCatalog);
        Self::new(match mode {
            DemoMode::Live => AudioRouter::persistent(catalog, data_dir),
            DemoMode::DemoChats | DemoMode::DemoPairing => AudioRouter::new(catalog),
        })
    }

    pub(super) fn new(router: AudioRouter) -> Self {
        Self {
            router,
            listed: DeviceList::default(),
            unconfirmed: Unconfirmed::default(),
        }
    }

    pub fn router(&self) -> &AudioRouter {
        &self.router
    }

    pub fn listed(&self) -> &DeviceList {
        &self.listed
    }
}

#[derive(Debug, Clone)]
pub enum AudioDeviceAction {
    ToggleCallMenu,
    OpenSettings,
    Refresh,
    Listed(DeviceList),
    Choose(DeviceKind, Option<DeviceId>),
    Switch(SwitchOutcome),
}

fn switch_failure(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Microphone => "Could not switch microphone device. Please try again.",
        DeviceKind::Speaker => "Could not switch speaker device. Please try again.",
    }
}

struct SwitchFeed(async_channel::Receiver<SwitchOutcome>);

impl Hash for SwitchFeed {
    fn hash<H: Hasher>(&self, state: &mut H) {
        "audio-switches".hash(state);
    }
}

fn switch_stream(feed: &SwitchFeed) -> impl futures::Stream<Item = Message> + Send + use<> {
    futures::stream::unfold(feed.0.clone(), |rx| async move {
        let outcome = rx.recv().await.ok()?;
        Some((
            Message::AudioDevices(AudioDeviceAction::Switch(outcome)),
            rx,
        ))
    })
}

impl AppState {
    pub fn set_audio_router(&mut self, router: AudioRouter) {
        self.audio = AudioDevices::new(router);
    }

    /// Whether the call holds a microphone that can be changed.
    fn call_uses_devices(&self) -> bool {
        matches!(
            self.calls.state(),
            CallState::Dialing { .. } | CallState::Answering { .. } | CallState::Active { .. }
        )
    }

    /// Once the call holds no microphone, its menu closes and a choice it never
    /// confirmed stands.
    pub(super) fn release_call_devices(&mut self) {
        if self.call_uses_devices() {
            return;
        }
        if self.popup == Popup::CallAudio {
            self.popup = Popup::None;
        }
        self.audio.unconfirmed = Unconfirmed::default();
    }

    fn picker_visible(&self) -> bool {
        self.popup == Popup::CallAudio
            || (self.nav_tab == NavTab::Settings
                && self.settings_page == SettingsPage::AudioDevices)
    }

    pub(super) fn audio_device_subscriptions(&self) -> impl Iterator<Item = Subscription<Message>> {
        let refresh = self.picker_visible().then(|| {
            iced::time::every(DEVICE_REFRESH)
                .map(|_| Message::AudioDevices(AudioDeviceAction::Refresh))
        });
        let switches = self.call_uses_devices().then(|| {
            Subscription::run_with(SwitchFeed(self.audio.router.outcomes()), switch_stream)
        });
        [refresh, switches].into_iter().flatten()
    }

    fn list_devices(&self) -> Task<Message> {
        let router = self.audio.router.clone();
        Task::perform(
            async move { tokio::task::spawn_blocking(move || router.devices()).await },
            |listed| Message::AudioDevices(AudioDeviceAction::Listed(listed.unwrap_or_default())),
        )
    }

    pub(super) fn handle_audio_devices(&mut self, action: AudioDeviceAction) -> Task<Message> {
        match action {
            AudioDeviceAction::ToggleCallMenu => {
                let toggled = self.update(Message::TogglePopup(Popup::CallAudio));
                return Task::batch([toggled, self.list_devices()]);
            }
            AudioDeviceAction::OpenSettings => {
                let opened = self.update(Message::OpenSettingsPage(SettingsPage::AudioDevices));
                return Task::batch([opened, self.list_devices()]);
            }
            AudioDeviceAction::Refresh => return self.list_devices(),
            AudioDeviceAction::Listed(listed) => self.audio.listed = listed,
            AudioDeviceAction::Choose(kind, id) => self.choose_device(kind, id),
            AudioDeviceAction::Switch(outcome) => self.confirm_switch(outcome),
        }
        Task::none()
    }

    fn choose_device(&mut self, kind: DeviceKind, id: Option<DeviceId>) {
        if self.popup == Popup::CallAudio {
            self.popup = Popup::None;
        }
        if self.audio.router.choice().get(kind) == id.as_ref() {
            return;
        }
        if let Err(err) = self.audio.router.choose(kind, id) {
            self.toast_error = Some(err.to_string());
        }
        let revision = self.audio.router.revision(kind);
        *self.audio.unconfirmed.of(kind) = self.call_uses_devices().then_some(revision);
    }

    /// Only the outcome of the choice still awaited counts. One about an earlier
    /// choice says nothing about what is selected now.
    fn confirm_switch(&mut self, outcome: SwitchOutcome) {
        let kind = outcome.kind;
        let awaited = self.audio.unconfirmed.of(kind);
        if *awaited != Some(outcome.revision) {
            return;
        }
        *awaited = None;
        let SwitchResult::Failed { working } = outcome.result else {
            return;
        };
        self.toast_error = Some(switch_failure(kind).to_string());
        if let Err(err) = self.audio.router.choose(kind, working) {
            log::warn!("{err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::audio_devices::fake::FakeCatalog;
    use crate::backend::audio_devices::follow::{Pumped, follow};
    use crate::backend::calls::{CallEvent, EndReason};
    use crate::backend::capture::CommandSpec;
    use crate::backend::capture::fake::FakeLauncher;
    use crate::model::BackendEvent;
    use crate::state::calls::CallsMessage;
    use crate::state::demo_seed::CHAT_MAYA;
    use crate::state::recording::CaptureAction;
    use crate::views::test_support::demo_state;
    use futures::StreamExt;
    use std::cell::{Cell, RefCell};
    use std::sync::Mutex;

    fn plug_in(state: &mut AppState) -> (Arc<FakeCatalog>, AudioRouter) {
        let catalog = Arc::new(FakeCatalog::new(&["usb"], &["hdmi"]));
        let router = AudioRouter::new(catalog.clone());
        state.set_audio_router(router.clone());
        (catalog, router)
    }

    fn fake_devices(state: &mut AppState) -> AudioRouter {
        plug_in(state).1
    }

    fn fake_recorder(state: &mut AppState) -> Arc<Mutex<Vec<CommandSpec>>> {
        let launcher = FakeLauncher::default();
        let spawned = Arc::clone(&launcher.spawned);
        state.set_process_launcher(Arc::new(launcher));
        spawned
    }

    /// Delivers whatever the task's work answers with.
    async fn finish(state: &mut AppState, task: Task<Message>) {
        let Some(mut actions) = iced_test::runtime::task::into_stream(task) else {
            return;
        };
        while let Some(action) = actions.next().await {
            if let iced_test::runtime::Action::Output(message) = action {
                let _ = state.update(message);
            }
        }
    }

    fn hung_up_on(state: &mut AppState) {
        let key = state.calls.state().info().expect("a call").key.clone();
        let ended = CallEvent::Ended {
            key,
            reason: EndReason::RemoteHangUp,
        };
        let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::Call(
            Box::new(ended),
        ))));
    }

    fn deliver(state: &mut AppState, outcome: SwitchOutcome) {
        let _ = state.update(Message::AudioDevices(AudioDeviceAction::Switch(outcome)));
    }

    /// The outcome of the latest choice of `kind`.
    fn switched(router: &AudioRouter, kind: DeviceKind) -> SwitchOutcome {
        SwitchOutcome {
            kind,
            revision: router.revision(kind),
            result: SwitchResult::Switched,
        }
    }

    fn failed(router: &AudioRouter, kind: DeviceKind) -> SwitchOutcome {
        SwitchOutcome {
            result: SwitchResult::Failed { working: None },
            ..switched(router, kind)
        }
    }

    /// A speaker call in which "hdmi" is picked, then "jack" while "hdmi" is still
    /// opening, run through the real follow loop on fake streams. Returns the device
    /// the call ends up on.
    fn pick_again_while_opening(
        state: &mut AppState,
        router: &AudioRouter,
        broken: &str,
    ) -> String {
        let ui = RefCell::new(state);
        let clock = Cell::new(Duration::ZERO);
        let turns = Cell::new(0);
        let playing = RefCell::new(String::new());
        follow(
            router,
            DeviceKind::Speaker,
            Duration::from_secs(1),
            || clock.get(),
            |target| {
                let name = target.map_or("default", DeviceId::as_str).to_string();
                if name == "hdmi" {
                    choose(&mut ui.borrow_mut(), DeviceKind::Speaker, "jack");
                }
                if name == broken {
                    Err("broken")
                } else {
                    Ok(name)
                }
            },
            |_| {},
            |name| {
                playing.replace(name.clone());
                clock.set(clock.get() + Duration::from_secs(1));
                if turns.replace(turns.get() + 1) == 0 {
                    choose(&mut ui.borrow_mut(), DeviceKind::Speaker, "hdmi");
                }
                if turns.get() < 6 {
                    Pumped::Streaming
                } else {
                    Pumped::Done
                }
            },
        );
        let state = ui.into_inner();
        while let Ok(outcome) = router.outcomes().try_recv() {
            deliver(state, outcome);
        }
        playing.into_inner()
    }

    #[test]
    fn a_device_that_opens_late_does_not_confirm_the_one_picked_after_it() {
        let mut state = demo_state("audio_late_success");
        let (catalog, router) = plug_in(&mut state);
        catalog.set(&["usb"], &["hdmi", "jack"]);
        start_call(&mut state);

        let playing = pick_again_while_opening(&mut state, &router, "jack");

        assert_eq!(playing, "hdmi");
        assert_eq!(
            router.choice().get(DeviceKind::Speaker),
            Some(&DeviceId::new("hdmi"))
        );
        assert_eq!(
            state.toast_error.as_deref(),
            Some("Could not switch speaker device. Please try again.")
        );
    }

    #[test]
    fn a_device_that_fails_late_does_not_undo_the_one_picked_after_it() {
        let mut state = demo_state("audio_late_failure");
        let (catalog, router) = plug_in(&mut state);
        catalog.set(&["usb"], &["hdmi", "jack"]);
        start_call(&mut state);

        let playing = pick_again_while_opening(&mut state, &router, "hdmi");

        assert_eq!(playing, "jack");
        assert_eq!(
            router.choice().get(DeviceKind::Speaker),
            Some(&DeviceId::new("jack"))
        );
        assert_eq!(state.toast_error, None);
    }

    #[test]
    fn picks_of_the_microphone_and_the_speaker_are_judged_apart() {
        let mut state = demo_state("audio_both_kinds");
        let router = fake_devices(&mut state);
        start_call(&mut state);

        choose(&mut state, DeviceKind::Microphone, "usb");
        choose(&mut state, DeviceKind::Speaker, "hdmi");
        let speaker = switched(&router, DeviceKind::Speaker);
        let microphone = failed(&router, DeviceKind::Microphone);
        deliver(&mut state, speaker);
        deliver(&mut state, microphone);

        assert_eq!(router.choice().get(DeviceKind::Microphone), None);
        assert_eq!(
            router.choice().get(DeviceKind::Speaker),
            Some(&DeviceId::new("hdmi"))
        );
        assert_eq!(
            state.toast_error.as_deref(),
            Some("Could not switch microphone device. Please try again.")
        );
    }

    fn choose(state: &mut AppState, kind: DeviceKind, id: &str) {
        let _ = state.update(Message::AudioDevices(AudioDeviceAction::Choose(
            kind,
            Some(DeviceId::new(id)),
        )));
    }

    fn start_call(state: &mut AppState) {
        let _ = state.update(Message::Calls(CallsMessage::SimulateIncoming(
            CHAT_MAYA.into(),
        )));
        let _ = state.update(Message::Calls(CallsMessage::Accept));
    }

    #[tokio::test]
    async fn a_voice_note_is_recorded_from_the_chosen_microphone_found_off_the_ui_thread() {
        let mut state = demo_state("audio_voice_note");
        let (catalog, _) = plug_in(&mut state);
        let spawned = fake_recorder(&mut state);

        choose(&mut state, DeviceKind::Microphone, "usb");
        let starting = state.update(Message::Capture(CaptureAction::StartVoice));
        assert_eq!(
            catalog.queries(),
            0,
            "the update waited for the sound server"
        );
        finish(&mut state, starting).await;

        assert!(state.is_recording_voice());
        let spawned = spawned.lock().expect("spawned");
        assert!(
            spawned[0]
                .args
                .windows(2)
                .any(|pair| pair == ["--target", "usb"]),
            "{:?}",
            spawned[0]
        );
    }

    #[test]
    fn a_failed_switch_during_a_call_puts_the_old_device_back() {
        let mut state = demo_state("audio_switch_failed");
        let router = fake_devices(&mut state);
        start_call(&mut state);

        choose(&mut state, DeviceKind::Speaker, "hdmi");
        deliver(&mut state, failed(&router, DeviceKind::Speaker));

        assert_eq!(router.choice().get(DeviceKind::Speaker), None);
        assert_eq!(
            state.toast_error.as_deref(),
            Some("Could not switch speaker device. Please try again.")
        );
    }

    #[test]
    fn a_confirmed_switch_is_kept_when_a_later_one_fails_on_its_own() {
        let mut state = demo_state("audio_switch_kept");
        let router = fake_devices(&mut state);
        start_call(&mut state);

        choose(&mut state, DeviceKind::Microphone, "usb");
        for outcome in [
            switched(&router, DeviceKind::Microphone),
            failed(&router, DeviceKind::Microphone),
        ] {
            deliver(&mut state, outcome);
        }

        assert_eq!(
            router.choice().get(DeviceKind::Microphone),
            Some(&DeviceId::new("usb"))
        );
        assert_eq!(state.toast_error, None);
    }

    #[tokio::test]
    async fn leaving_the_chat_before_the_microphone_is_found_records_nothing() {
        let mut state = demo_state("audio_voice_left");
        fake_devices(&mut state);
        let spawned = fake_recorder(&mut state);

        choose(&mut state, DeviceKind::Microphone, "usb");
        let starting = state.update(Message::Capture(CaptureAction::StartVoice));
        let _ = state.update(Message::CloseActiveChat);
        finish(&mut state, starting).await;

        assert!(!state.is_recording_voice());
        assert!(spawned.lock().expect("spawned").is_empty());
    }

    #[test]
    fn a_remote_hang_up_closes_the_device_menu() {
        let mut state = demo_state("audio_menu_remote");
        fake_devices(&mut state);
        start_call(&mut state);
        let _ = state.update(Message::AudioDevices(AudioDeviceAction::ToggleCallMenu));

        hung_up_on(&mut state);

        assert_eq!(state.popup, Popup::None);
    }

    #[test]
    fn a_choice_left_unconfirmed_by_one_call_is_not_rolled_back_by_the_next() {
        for ending in [
            (|state: &mut AppState| {
                let _ = state.update(Message::Calls(CallsMessage::HangUp));
            }) as fn(&mut AppState),
            hung_up_on,
        ] {
            let mut state = demo_state("audio_unconfirmed");
            let router = fake_devices(&mut state);
            start_call(&mut state);
            choose(&mut state, DeviceKind::Speaker, "hdmi");
            let late = failed(&router, DeviceKind::Speaker);

            ending(&mut state);
            start_call(&mut state);
            deliver(&mut state, late);

            assert_eq!(
                router.choice().get(DeviceKind::Speaker),
                Some(&DeviceId::new("hdmi"))
            );
        }
    }

    #[test]
    fn a_report_left_over_from_before_does_not_judge_a_new_choice() {
        let mut state = demo_state("audio_stale_report");
        let router = fake_devices(&mut state);
        start_call(&mut state);
        router.report(failed(&router, DeviceKind::Speaker));

        choose(&mut state, DeviceKind::Speaker, "hdmi");
        while let Ok(outcome) = router.outcomes().try_recv() {
            deliver(&mut state, outcome);
        }

        assert_eq!(
            router.choice().get(DeviceKind::Speaker),
            Some(&DeviceId::new("hdmi"))
        );
    }

    #[test]
    fn ending_the_call_closes_its_device_menu() {
        let mut state = demo_state("audio_menu_closes");
        fake_devices(&mut state);
        start_call(&mut state);
        let _ = state.update(Message::AudioDevices(AudioDeviceAction::ToggleCallMenu));
        assert_eq!(state.popup, Popup::CallAudio);

        let _ = state.update(Message::Calls(CallsMessage::HangUp));

        assert_eq!(state.popup, Popup::None);
    }
}
