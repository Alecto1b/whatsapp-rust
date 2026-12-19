use super::{CaptureAction, PauseTicket, VOICE_DRAFT_ID, VoiceState};
use crate::backend::BackendHandle;
use crate::backend::api::{FeatureCommand, VoiceClip};
use crate::backend::capture::fake::FakeLauncher;
use crate::backend::capture::{ProcessLauncher, RawVoice, VoiceRecording, encode_draft};
use crate::backend::playback::PlaybackSpeed;
use crate::backend::playback::fake::{FakeDecoder, engine, wait_until};
use crate::backend::test_support::temp_dir;
use crate::model::{BackendCommand, ChatId, DemoMode, MediaKind, MessageContent};
use crate::state::demo_seed::CHAT_RUST_CORE;
use crate::state::shortcuts::from_event;
use crate::state::{AppState, Message};
use crate::views::test_support::{demo_state, press};
use iced::keyboard::Modifiers;
use iced::keyboard::key::Named;
use std::path::Path;
use std::sync::{Arc, Mutex};

const SECOND_OF_AUDIO: usize = 32_000;

struct Recorder {
    state: AppState,
    launcher: Arc<dyn ProcessLauncher>,
    log: Arc<Mutex<Vec<String>>>,
    decoder: FakeDecoder,
}

fn recorder(label: &str) -> Recorder {
    let mut state = demo_state(label);
    let log = Arc::new(Mutex::new(Vec::new()));
    let launcher: Arc<dyn ProcessLauncher> = Arc::new(FakeLauncher {
        pcm: vec![1; SECOND_OF_AUDIO],
        log: Arc::clone(&log),
        ..FakeLauncher::default()
    });
    state.set_process_launcher(Arc::clone(&launcher));
    let decoder = FakeDecoder::default();
    state.set_playback_engine(engine(&decoder));
    Recorder {
        state,
        launcher,
        log,
        decoder,
    }
}

impl Recorder {
    fn capture(&mut self, action: CaptureAction) {
        let _ = self.state.update(Message::Capture(action));
    }

    /// Pauses and hands back the draft the background stop would have made.
    fn pause(&mut self, dir: &Path) -> (RawVoice, VoiceClip) {
        self.capture(CaptureAction::PauseVoice);
        let ticket = self.pausing();
        let (raw, draft) = self.stopped(dir, "draft");
        self.capture(CaptureAction::VoicePaused(
            ticket,
            Ok((raw.clone(), draft.clone())),
        ));
        (raw, draft)
    }

    fn pausing(&self) -> PauseTicket {
        let VoiceState::Pausing { ticket, .. } = &self.state.voice else {
            panic!("expected a pause in progress");
        };
        ticket.clone()
    }

    fn stopped(&self, dir: &Path, stem: &str) -> (RawVoice, VoiceClip) {
        let raw = VoiceRecording::start(self.launcher.as_ref(), dir, stem, None)
            .and_then(VoiceRecording::stop)
            .expect("capture");
        let draft = encode_draft(&self.launcher, &raw).expect("draft");
        (raw, draft)
    }

    fn recorders_started(&self) -> usize {
        self.log
            .lock()
            .expect("log")
            .iter()
            .filter(|entry| *entry == "pw-record")
            .count()
    }
}

#[test]
fn ctrl_enter_only_pauses_voice_and_explicit_send_dispatches_the_same_draft() {
    let dir = temp_dir("voice_pause_shortcut");
    let mut live = recorder("voice_pause_shortcut");
    let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("fake backend");
    live.state.config.demo_mode = DemoMode::Live;
    live.state.backend = Some(backend);
    let chat = live.state.active_chat_id.clone().expect("fictional chat");
    let initial_messages = live.state.messages.len();
    let voice_sends = || {
        std::iter::from_fn(|| commands.try_recv().ok())
            .filter_map(|command| match command {
                BackendCommand::Feature(command) => match *command {
                    FeatureCommand::SendVoiceNote { chat_id, clip } => Some((chat_id, clip)),
                    _ => None,
                },
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let shortcut = |live: &mut Recorder| {
        let [key] = press(Named::Enter, Modifiers::CTRL);
        let message = from_event(
            key,
            iced::event::Status::Ignored,
            iced::window::Id::unique(),
        )
        .expect("voice pause binding");
        let _ = live.state.update(message);
    };

    shortcut(&mut live);
    assert!(matches!(live.state.voice, VoiceState::Idle));
    assert!(voice_sends().is_empty());

    live.capture(CaptureAction::StartVoice);
    assert!(live.state.is_recording_voice());
    shortcut(&mut live);
    let ticket = live.pausing();
    shortcut(&mut live);
    assert_eq!(live.pausing(), ticket);
    assert!(voice_sends().is_empty());

    let (raw, draft) = live.stopped(&dir, "shortcut-draft");
    live.capture(CaptureAction::VoicePaused(ticket, Ok((raw, draft.clone()))));
    for _ in 0..2 {
        shortcut(&mut live);
        assert!(
            matches!(&live.state.voice, VoiceState::Paused { draft: held, .. } if held.path == draft.path)
        );
        assert!(draft.path.exists(), "the preview draft was not discarded");
        assert!(voice_sends().is_empty());
        assert_eq!(live.state.messages.len(), initial_messages);
    }

    // This is the action assigned to the recorder bar's explicit Send button.
    live.capture(CaptureAction::SendVoice);
    let sent = voice_sends();
    let [(target, clip)] = sent.as_slice() else {
        panic!("explicit Send should emit exactly one voice command");
    };
    assert_eq!(target, &chat);
    assert_eq!(clip.path, draft.path);
    assert!(matches!(live.state.voice, VoiceState::Idle));
    shortcut(&mut live);
    assert!(voice_sends().is_empty());
}

#[test]
fn a_paused_recording_is_sent_as_the_draft_that_was_previewed() {
    let dir = temp_dir("voice_paused_send");
    let mut live = recorder("voice_paused_send");
    live.capture(CaptureAction::StartVoice);
    let (_, draft) = live.pause(&dir);
    assert!(matches!(live.state.voice, VoiceState::Paused { .. }));

    live.capture(CaptureAction::SendVoice);

    assert!(matches!(live.state.voice, VoiceState::Idle));
    let MessageContent::Media { attachment, .. } =
        &live.state.messages.last().expect("message").content
    else {
        panic!("expected a voice note");
    };
    assert_eq!(attachment.kind, MediaKind::VoiceNote);
    assert_eq!(attachment.local_path.as_deref(), Some(draft.path.as_path()));
    assert_eq!(attachment.duration_secs, Some(1));
    assert!(!dir.join("draft.pcm").exists());
    assert!(draft.path.exists());
}

#[test]
fn resuming_records_on_after_what_was_captured_and_keeps_counting_the_time() {
    let dir = temp_dir("voice_resume");
    let mut live = recorder("voice_resume");
    live.capture(CaptureAction::StartVoice);
    let _ = live.pause(&dir);
    let paused_for = live.state.voice_elapsed_secs();

    live.capture(CaptureAction::ResumeVoice);

    assert!(live.state.is_recording_voice());
    assert!(live.state.voice_elapsed_secs() >= paused_for);
    assert_eq!(live.recorders_started(), 3);
    assert!(dir.join("draft.pcm.part").exists());
}

#[test]
fn deleting_a_paused_recording_removes_its_audio_and_a_late_draft_is_removed_too() {
    let dir = temp_dir("voice_paused_delete");
    let mut live = recorder("voice_paused_delete");
    live.capture(CaptureAction::StartVoice);
    let (_, draft) = live.pause(&dir);

    live.capture(CaptureAction::CancelVoice);

    assert!(matches!(live.state.voice, VoiceState::Idle));
    assert!(!dir.join("draft.pcm").exists());
    assert!(!draft.path.exists());

    let late_dir = temp_dir("voice_late_draft");
    live.capture(CaptureAction::StartVoice);
    live.capture(CaptureAction::PauseVoice);
    let ticket = live.pausing();
    live.capture(CaptureAction::CancelVoice);
    let (raw, late) = live.stopped(&late_dir, "late");
    live.capture(CaptureAction::VoicePaused(ticket, Ok((raw, late.clone()))));
    assert!(matches!(live.state.voice, VoiceState::Idle));
    assert!(!late.path.exists());
    assert!(!late_dir.join("late.pcm").exists());
}

#[test]
fn a_deleted_recording_that_stops_late_does_not_become_the_next_recordings_draft() {
    let dir = temp_dir("voice_stale_pause");
    let mut live = recorder("voice_stale_pause");
    live.capture(CaptureAction::StartVoice);
    live.capture(CaptureAction::PauseVoice);
    let first = live.pausing();
    live.capture(CaptureAction::CancelVoice);
    live.capture(CaptureAction::StartVoice);
    live.capture(CaptureAction::PauseVoice);
    let second = live.pausing();
    assert_eq!(first.chat_id, second.chat_id);

    let (stale_raw, stale) = live.stopped(&dir, "stale");
    live.capture(CaptureAction::VoicePaused(
        first,
        Ok((stale_raw, stale.clone())),
    ));

    assert_eq!(live.pausing(), second);
    assert!(!stale.path.exists());
    assert!(!dir.join("stale.pcm").exists());

    let (raw, draft) = live.stopped(&dir, "current");
    live.capture(CaptureAction::VoicePaused(second, Ok((raw, draft.clone()))));
    let VoiceState::Paused { draft: held, .. } = &live.state.voice else {
        panic!("expected the second recording to be paused");
    };
    assert_eq!(held.path, draft.path);
}

#[test]
fn the_paused_draft_plays_back_and_stops_when_recording_resumes() {
    let dir = temp_dir("voice_draft_play");
    let mut live = recorder("voice_draft_play");
    live.capture(CaptureAction::StartVoice);
    let (_, draft) = live.pause(&dir);

    live.capture(CaptureAction::ToggleDraftPlayback);

    assert!(wait_until(|| live.decoder.opened().len() == 1));
    assert_eq!(live.decoder.opened()[0].0, draft.path);
    assert!(
        live.state
            .playback_of(VOICE_DRAFT_ID)
            .is_some_and(|playback| playback.playing)
    );

    live.capture(CaptureAction::ResumeVoice);

    assert!(live.state.playback_of(VOICE_DRAFT_ID).is_none());
    assert!(wait_until(|| live.decoder.live_paths().is_empty()));
}

#[test]
fn previewing_a_draft_keeps_the_position_of_the_paused_note() {
    const NOTE: &str = "rc-t-04";
    let dir = temp_dir("voice_draft_keeps_note");
    let mut live = recorder("voice_draft_keeps_note");
    let _ = live
        .state
        .update(Message::SelectChat(ChatId::from(CHAT_RUST_CORE)));
    let note = live
        .state
        .messages
        .iter_mut()
        .find(|m| m.id.as_ref() == NOTE)
        .expect("voice note");
    let MessageContent::Media { attachment, .. } = &mut note.content else {
        panic!("expected a voice note");
    };
    attachment.local_path = Some(dir.join("note.ogg"));
    live.state.account.voice_speed = PlaybackSpeed::X2;
    let _ = live.state.update(Message::TogglePlayback(Arc::from(NOTE)));
    assert_eq!(
        live.state.playback_of(NOTE).unwrap().speed,
        PlaybackSpeed::X2
    );
    let _ = live.state.update(Message::TogglePlayback(Arc::from(NOTE)));
    let _ = live
        .state
        .update(Message::SeekVoiceNote(Arc::from(NOTE), 0.5));
    live.capture(CaptureAction::StartVoice);
    let _ = live.pause(&dir);

    live.capture(CaptureAction::ToggleDraftPlayback);

    assert_eq!(live.state.note_playback(NOTE).resume_ms, 21_000);
    assert_eq!(
        live.state.playback_of(VOICE_DRAFT_ID).unwrap().speed,
        PlaybackSpeed::X1
    );
    let _ = live.state.update(Message::TogglePlayback(Arc::from(NOTE)));
    assert_eq!(
        live.state.playback_of(NOTE).unwrap().speed,
        PlaybackSpeed::X2
    );
}

#[test]
fn seeking_the_playing_draft_keeps_playing_from_the_new_position() {
    let dir = temp_dir("voice_draft_seek_playing");
    let mut live = recorder("voice_draft_seek_playing");
    live.capture(CaptureAction::StartVoice);
    let (_, draft) = live.pause(&dir);
    live.capture(CaptureAction::ToggleDraftPlayback);
    assert!(wait_until(|| live.decoder.opened().len() == 1));

    live.capture(CaptureAction::SeekDraft(0.5));

    assert!(wait_until(|| live.decoder.opened().len() == 2));
    assert_eq!(
        live.decoder.opened()[1],
        (draft.path.clone(), 500, PlaybackSpeed::X1)
    );
    let playback = live
        .state
        .playback_of(VOICE_DRAFT_ID)
        .expect("draft playback");
    assert!(playback.playing);
    assert_eq!(playback.position_ms, 500);
}

#[test]
fn seeking_a_draft_that_is_not_playing_starts_the_next_play_there() {
    let dir = temp_dir("voice_draft_seek_paused");
    let mut live = recorder("voice_draft_seek_paused");
    live.capture(CaptureAction::StartVoice);
    let (_, draft) = live.pause(&dir);

    live.capture(CaptureAction::SeekDraft(0.25));

    let playback = live
        .state
        .playback_of(VOICE_DRAFT_ID)
        .expect("draft playback");
    assert!(!playback.playing);
    assert_eq!(playback.position_ms, 250);
    assert!(live.decoder.opened().is_empty());

    live.capture(CaptureAction::ToggleDraftPlayback);

    assert!(wait_until(|| live.decoder.opened().len() == 1));
    assert_eq!(
        live.decoder.opened()[0],
        (draft.path.clone(), 250, PlaybackSpeed::X1)
    );
}
