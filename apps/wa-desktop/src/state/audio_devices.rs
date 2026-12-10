//! The microphone and speaker pickers of a call and of the settings.

use super::calls::CallState;
use super::{AppState, Message};
use crate::backend::audio_devices::system::SystemCatalog;
use crate::backend::audio_devices::{AudioRouter, DeviceId, DeviceKind, DeviceList, SwitchOutcome};
use crate::model::{DemoMode, NavTab, Popup, SettingsPage};
use iced::{Subscription, Task};
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

const DEVICE_REFRESH: Duration = Duration::from_secs(1);

/// A choice made during a call that the audio has not confirmed yet.
#[derive(Debug, Clone)]
struct Unconfirmed {
    kind: DeviceKind,
    previous: Option<DeviceId>,
}

#[derive(Debug)]
pub struct AudioDevices {
    router: AudioRouter,
    listed: DeviceList,
    unconfirmed: Option<Unconfirmed>,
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

    fn new(router: AudioRouter) -> Self {
        Self {
            router,
            listed: DeviceList::default(),
            unconfirmed: None,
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

    pub(super) fn close_stale_call_menu(&mut self) {
        if self.popup == Popup::CallAudio && !self.call_uses_devices() {
            self.popup = Popup::None;
        }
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
        let previous = self.audio.router.choice().get(kind).cloned();
        if previous == id {
            return;
        }
        self.audio.unconfirmed = self
            .call_uses_devices()
            .then_some(Unconfirmed { kind, previous });
        if let Err(err) = self.audio.router.choose(kind, id) {
            self.toast_error = Some(err.to_string());
        }
    }

    fn confirm_switch(&mut self, outcome: SwitchOutcome) {
        let (SwitchOutcome::Switched(kind) | SwitchOutcome::Failed(kind)) = outcome;
        let Some(unconfirmed) = self.audio.unconfirmed.take_if(|choice| choice.kind == kind) else {
            return;
        };
        if matches!(outcome, SwitchOutcome::Switched(_)) {
            return;
        }
        self.toast_error = Some(switch_failure(kind).to_string());
        if let Err(err) = self.audio.router.choose(kind, unconfirmed.previous) {
            log::warn!("{err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::audio_devices::fake::FakeCatalog;
    use crate::backend::capture::fake::FakeLauncher;
    use crate::state::calls::CallsMessage;
    use crate::state::demo_seed::CHAT_MAYA;
    use crate::state::recording::CaptureAction;
    use crate::views::test_support::demo_state;

    fn fake_devices(state: &mut AppState) -> AudioRouter {
        let catalog = Arc::new(FakeCatalog::new(&["usb"], &["hdmi"]));
        let router = AudioRouter::new(catalog);
        state.set_audio_router(router.clone());
        router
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

    #[test]
    fn a_voice_note_is_recorded_from_the_chosen_microphone() {
        let mut state = demo_state("audio_voice_note");
        fake_devices(&mut state);
        let launcher = FakeLauncher::default();
        let spawned = Arc::clone(&launcher.spawned);
        state.set_process_launcher(Arc::new(launcher));

        choose(&mut state, DeviceKind::Microphone, "usb");
        let _ = state.update(Message::Capture(CaptureAction::StartVoice));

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
        let _ = state.update(Message::AudioDevices(AudioDeviceAction::Switch(
            SwitchOutcome::Failed(DeviceKind::Speaker),
        )));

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
            SwitchOutcome::Switched(DeviceKind::Microphone),
            SwitchOutcome::Failed(DeviceKind::Microphone),
        ] {
            let _ = state.update(Message::AudioDevices(AudioDeviceAction::Switch(outcome)));
        }

        assert_eq!(
            router.choice().get(DeviceKind::Microphone),
            Some(&DeviceId::new("usb"))
        );
        assert_eq!(state.toast_error, None);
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
