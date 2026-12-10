use super::AppState;
use crate::backend::playback::{PlaybackEngine, PlaybackError, PlaybackSpeed};
use crate::model::{ChatId, MessageContent};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybackState {
    pub message_id: Arc<str>,
    pub chat_id: ChatId,
    pub from_me: bool,
    pub path: PathBuf,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub speed: PlaybackSpeed,
    pub playing: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotePlayback<'a> {
    pub active: Option<&'a PlaybackState>,
    pub played: bool,
}

pub fn played_bars(position_ms: u64, duration_ms: u64, bar_count: usize) -> usize {
    if duration_ms == 0 {
        return 0;
    }
    let played =
        u128::from(position_ms.min(duration_ms)) * bar_count as u128 / u128::from(duration_ms);
    usize::try_from(played).unwrap_or(bar_count)
}

fn seek_position(duration_ms: u64, fraction: f32) -> u64 {
    let fraction = f64::from(fraction.clamp(0.0, 1.0));
    (duration_ms as f64 * fraction).round() as u64
}

impl AppState {
    pub fn set_playback_engine(&mut self, engine: PlaybackEngine) {
        self.playback_engine = engine;
    }

    pub fn playback_of(&self, message_id: &str) -> Option<&PlaybackState> {
        self.playback
            .as_ref()
            .filter(|playback| playback.message_id.as_ref() == message_id)
    }

    pub fn note_playback(&self, message_id: &str) -> NotePlayback<'_> {
        let active = self.playback_of(message_id);
        NotePlayback {
            active,
            played: self.played_notes.contains(message_id),
        }
    }

    pub(super) fn stop_playback(&mut self) {
        self.playback_engine.stop();
        self.playback = None;
    }

    pub(super) fn handle_toggle_playback(&mut self, message_id: Arc<str>) {
        if let Some(playback) = self.playback.as_mut()
            && playback.message_id == message_id
        {
            if playback.playing {
                self.playback_engine.pause();
                playback.playing = false;
                return;
            }
            let (path, position_ms, speed) =
                (playback.path.clone(), playback.position_ms, playback.speed);
            self.start_playback(&path, position_ms, speed);
            return;
        }
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        let file = self
            .messages
            .iter()
            .find(|m| m.id == message_id)
            .and_then(|m| match &m.content {
                MessageContent::Media { attachment, .. } => attachment
                    .local_path
                    .clone()
                    .map(|path| (path, attachment.duration_secs, m.from_me)),
                _ => None,
            });
        let Some((path, duration_secs, from_me)) = file else {
            self.handle_download_media(chat_id, message_id);
            return;
        };
        let speed = self
            .playback
            .as_ref()
            .map_or(PlaybackSpeed::X1, |playback| playback.speed);
        self.playback = Some(PlaybackState {
            message_id,
            chat_id,
            from_me,
            path: path.clone(),
            position_ms: 0,
            duration_ms: u64::from(duration_secs.unwrap_or(0)) * 1_000,
            speed,
            playing: false,
        });
        self.start_playback(&path, 0, speed);
    }

    fn start_playback(&mut self, path: &std::path::Path, position_ms: u64, speed: PlaybackSpeed) {
        let started = self.playback_engine.play(path, position_ms, speed);
        let Some(playback) = self.playback.as_mut() else {
            return;
        };
        match started {
            Ok(()) => playback.playing = true,
            Err(error) => {
                playback.playing = false;
                self.toast_error = Some(error.to_string());
            }
        }
    }

    pub(super) fn handle_cycle_playback_speed(&mut self) {
        let Some(playback) = self.playback.as_mut() else {
            return;
        };
        playback.speed = playback.speed.next();
        if !playback.playing {
            return;
        }
        let (path, position_ms, speed) =
            (playback.path.clone(), playback.position_ms, playback.speed);
        self.start_playback(&path, position_ms, speed);
    }

    pub(super) fn seek_playback(&mut self, message_id: &str, fraction: f32) {
        let Some(playback) = self
            .playback
            .as_mut()
            .filter(|playback| playback.message_id.as_ref() == message_id)
        else {
            return;
        };
        playback.position_ms = seek_position(playback.duration_ms, fraction);
        if !playback.playing {
            self.playback_engine.retire_session();
            return;
        }
        let (path, position_ms, speed) =
            (playback.path.clone(), playback.position_ms, playback.speed);
        self.start_playback(&path, position_ms, speed);
    }

    fn current_playback(&mut self, session: u64) -> Option<&mut PlaybackState> {
        if session != self.playback_engine.session() {
            return None;
        }
        self.playback.as_mut()
    }

    pub(super) fn handle_playback_progress(&mut self, session: u64, position_ms: u64) {
        if self.video_audio_progress(session, position_ms) {
            return;
        }
        let Some(playback) = self.current_playback(session) else {
            return;
        };
        playback.position_ms = position_ms;
        if !playback.from_me {
            let message_id = Arc::clone(&playback.message_id);
            self.played_notes.insert(message_id);
        }
    }

    pub(super) fn handle_playback_finished(&mut self, session: u64) {
        if self.video_audio_ended(session, None) {
            return;
        }
        let Some(playback) = self.current_playback(session) else {
            return;
        };
        playback.playing = false;
        playback.position_ms = 0;
    }

    pub(super) fn handle_playback_failed(&mut self, session: u64, error: PlaybackError) {
        if self.video_audio_ended(session, Some(&error)) {
            return;
        }
        let Some(playback) = self.current_playback(session) else {
            return;
        };
        if error == PlaybackError::FileMissing {
            let (chat_id, message_id) =
                (playback.chat_id.clone(), Arc::clone(&playback.message_id));
            self.playback = None;
            self.handle_download_media(chat_id, message_id);
            return;
        }
        playback.playing = false;
        self.toast_error = Some(error.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::super::playback_message;
    use super::*;
    use crate::backend::BackendHandle;
    use crate::backend::playback::fake::{FakeDecoder, engine, wait_until};
    use crate::backend::test_support::temp_dir;
    use crate::model::{BackendCommand, ChatId, MediaAttachment, MediaDownloadState};
    use crate::state::Message;
    use crate::state::demo_seed::{CHAT_MAYA, CHAT_OWEN, CHAT_RUST_CORE};
    use crate::views::test_support::demo_state;

    const RUST_CORE_VOICE: &str = "rc-t-04";
    const OWEN_VOICE: &str = "ow-2";

    fn with_fake_engine(label: &str) -> (AppState, FakeDecoder) {
        let mut state = demo_state(label);
        let decoder = FakeDecoder::default();
        state.set_playback_engine(engine(&decoder));
        (state, decoder)
    }

    fn open(state: &mut AppState, chat: &str) {
        let _ = state.update(Message::SelectChat(ChatId::from(chat)));
    }

    fn give_file(state: &mut AppState, message_id: &str) -> PathBuf {
        let path = PathBuf::from(format!("/tmp/wa-playback-{message_id}.ogg"));
        let message = state
            .messages
            .iter_mut()
            .find(|m| m.id.as_ref() == message_id)
            .expect("voice note in the open chat");
        let MessageContent::Media { attachment, .. } = &mut message.content else {
            panic!("expected a voice note");
        };
        attachment.local_path = Some(path.clone());
        path
    }

    fn toggle(state: &mut AppState, message_id: &str) {
        let _ = state.update(Message::TogglePlayback(Arc::from(message_id)));
    }

    fn progress(state: &mut AppState, position_ms: u64) {
        let session = state.playback_engine.session();
        let _ = state.update(Message::PlaybackProgress {
            session,
            position_ms,
        });
    }

    fn playing_note(state: &mut AppState, decoder: &FakeDecoder) -> PathBuf {
        open(state, CHAT_RUST_CORE);
        let path = give_file(state, RUST_CORE_VOICE);
        toggle(state, RUST_CORE_VOICE);
        assert!(wait_until(|| decoder.live_paths() == [path.clone()]));
        path
    }

    #[test]
    fn played_bars_follow_the_position_and_clamp() {
        assert_eq!(played_bars(0, 10_000, 40), 0);
        assert_eq!(played_bars(5_000, 0, 40), 0);
        assert_eq!(played_bars(5_000, 10_000, 40), 20);
        assert_eq!(played_bars(10_000, 10_000, 40), 40);
        assert_eq!(played_bars(25_000, 10_000, 40), 40);
    }

    #[test]
    fn a_seek_position_is_the_fraction_of_the_duration_clamped_to_it() {
        assert_eq!(seek_position(10_000, 0.25), 2_500);
        assert_eq!(seek_position(10_000, -0.5), 0);
        assert_eq!(seek_position(10_000, 1.5), 10_000);
        assert_eq!(seek_position(0, 0.5), 0);
    }

    #[test]
    fn playing_a_second_note_stops_the_first() {
        let (mut state, decoder) = with_fake_engine("playback_second");
        playing_note(&mut state, &decoder);

        open(&mut state, CHAT_OWEN);
        let second = give_file(&mut state, OWEN_VOICE);
        toggle(&mut state, OWEN_VOICE);

        assert!(wait_until(|| decoder.live_paths() == [second.clone()]));
        let playback = state.playback.as_ref().expect("playback");
        assert_eq!(playback.message_id.as_ref(), OWEN_VOICE);
        assert!(playback.playing);
        assert!(state.playback_of(RUST_CORE_VOICE).is_none());
    }

    #[test]
    fn toggling_the_playing_note_pauses_and_resumes_at_the_position() {
        let (mut state, decoder) = with_fake_engine("playback_pause");
        let path = playing_note(&mut state, &decoder);
        progress(&mut state, 7_500);

        toggle(&mut state, RUST_CORE_VOICE);
        assert!(!state.playback.as_ref().expect("playback").playing);
        assert!(wait_until(|| decoder.live_paths().is_empty()));

        toggle(&mut state, RUST_CORE_VOICE);
        assert!(state.playback.as_ref().expect("playback").playing);
        assert!(wait_until(|| decoder.opened().len() == 2));
        assert_eq!(decoder.opened()[1], (path, 7_500, PlaybackSpeed::X1));
    }

    /// The engine answers a pause on its own thread, so its last report can arrive late.
    fn paused_with_a_late_report(
        label: &str,
        seek_to: Option<f32>,
        late_position_ms: u64,
    ) -> (u64, u64) {
        let (mut state, decoder) = with_fake_engine(label);
        playing_note(&mut state, &decoder);
        progress(&mut state, 3_000);
        let session = state.playback_engine.session();
        toggle(&mut state, RUST_CORE_VOICE);
        let duration_ms = state.playback.as_ref().expect("playback").duration_ms;
        if let Some(fraction) = seek_to {
            state.seek_playback(RUST_CORE_VOICE, fraction);
        }

        let _ = state.update(Message::PlaybackProgress {
            session,
            position_ms: late_position_ms,
        });
        toggle(&mut state, RUST_CORE_VOICE);

        assert!(wait_until(|| decoder.opened().len() == 2));
        (decoder.opened()[1].1, duration_ms)
    }

    #[test]
    fn a_late_report_from_the_paused_playback_does_not_undo_a_seek() {
        let (resumed_at, duration_ms) =
            paused_with_a_late_report("playback_seek_late", Some(0.5), 3_100);

        assert_eq!(resumed_at, duration_ms / 2);
    }

    #[test]
    fn the_final_report_of_a_pause_is_kept_when_nothing_was_sought() {
        let (resumed_at, _) = paused_with_a_late_report("playback_pause_late", None, 3_100);

        assert_eq!(resumed_at, 3_100);
    }

    #[test]
    fn finishing_resets_to_not_playing_at_the_start() {
        let (mut state, decoder) = with_fake_engine("playback_finished");
        playing_note(&mut state, &decoder);
        progress(&mut state, 30_000);

        let session = state.playback_engine.session();
        let _ = state.update(Message::PlaybackFinished { session });

        let playback = state.playback.as_ref().expect("playback");
        assert!(!playback.playing);
        assert_eq!(playback.position_ms, 0);
    }

    #[test]
    fn events_from_an_earlier_playback_are_ignored() {
        let (mut state, decoder) = with_fake_engine("playback_stale");
        playing_note(&mut state, &decoder);
        let stale = state.playback_engine.session();
        open(&mut state, CHAT_OWEN);
        give_file(&mut state, OWEN_VOICE);
        toggle(&mut state, OWEN_VOICE);

        let _ = state.update(Message::PlaybackFinished { session: stale });
        let _ = state.update(Message::PlaybackProgress {
            session: stale,
            position_ms: 9_000,
        });

        let playback = state.playback.as_ref().expect("playback");
        assert!(playback.playing);
        assert_eq!(playback.position_ms, 0);
    }

    #[test]
    fn leaving_the_chat_keeps_playing_and_returning_shows_the_live_position() {
        let (mut state, decoder) = with_fake_engine("playback_switch");
        let path = playing_note(&mut state, &decoder);

        open(&mut state, CHAT_MAYA);
        progress(&mut state, 12_000);
        assert_eq!(decoder.live_paths(), [path]);
        open(&mut state, CHAT_RUST_CORE);

        let playback = state.playback_of(RUST_CORE_VOICE).expect("still playing");
        assert!(playback.playing);
        assert_eq!(playback.position_ms, 12_000);
    }

    #[test]
    fn changing_speed_restarts_decoding_at_the_current_position() {
        let (mut state, decoder) = with_fake_engine("playback_speed");
        let path = playing_note(&mut state, &decoder);
        progress(&mut state, 3_000);

        let _ = state.update(Message::CyclePlaybackSpeed);

        assert_eq!(
            state.playback.as_ref().expect("playback").speed,
            PlaybackSpeed::X1_5
        );
        assert!(wait_until(|| decoder.opened().len() == 2));
        assert_eq!(decoder.opened()[1], (path, 3_000, PlaybackSpeed::X1_5));
    }

    fn attachment_of<'a>(state: &'a mut AppState, message_id: &str) -> &'a mut MediaAttachment {
        let message = state
            .messages
            .iter_mut()
            .find(|m| m.id.as_ref() == message_id)
            .expect("voice note in the open chat");
        let MessageContent::Media { attachment, .. } = &mut message.content else {
            panic!("expected a voice note");
        };
        attachment
    }

    #[test]
    fn a_note_stays_played_after_another_note_starts() {
        let (mut state, decoder) = with_fake_engine("playback_played");
        playing_note(&mut state, &decoder);
        progress(&mut state, 500);
        assert!(!state.note_playback(OWEN_VOICE).played);

        open(&mut state, CHAT_OWEN);
        give_file(&mut state, OWEN_VOICE);
        toggle(&mut state, OWEN_VOICE);
        progress(&mut state, 500);

        let first = state.note_playback(RUST_CORE_VOICE);
        assert!(first.active.is_none());
        assert!(first.played);
        assert!(state.note_playback(OWEN_VOICE).played);
        assert!(!state.note_playback("ow-1").played);
    }

    #[test]
    fn progress_past_the_rounded_duration_keeps_the_real_elapsed_time() {
        let (mut state, decoder) = with_fake_engine("playback_overrun");
        playing_note(&mut state, &decoder);
        let rounded_ms = state.playback.as_ref().expect("playback").duration_ms;

        progress(&mut state, rounded_ms + 400);

        let playback = state.playback.as_ref().expect("playback");
        assert_eq!(playback.position_ms, rounded_ms + 400);
        assert_eq!(
            played_bars(playback.position_ms, playback.duration_ms, 40),
            40
        );
    }

    #[test]
    fn a_note_with_an_unknown_duration_still_tracks_elapsed_time() {
        let (mut state, decoder) = with_fake_engine("playback_unknown_duration");
        open(&mut state, CHAT_RUST_CORE);
        give_file(&mut state, RUST_CORE_VOICE);
        attachment_of(&mut state, RUST_CORE_VOICE).duration_secs = None;
        toggle(&mut state, RUST_CORE_VOICE);
        assert!(wait_until(|| decoder.live_paths().len() == 1));

        progress(&mut state, 65_000);

        let playback = state.playback.as_ref().expect("playback");
        assert_eq!(playback.duration_ms, 0);
        assert_eq!(playback.position_ms, 65_000);
    }

    #[test]
    fn a_file_missing_on_disk_falls_back_to_downloading_instead_of_an_error() {
        let mut state = demo_state("playback_missing_file");
        let decoder = FakeDecoder {
            missing: true,
            ..FakeDecoder::default()
        };
        state.set_playback_engine(engine(&decoder));
        open(&mut state, CHAT_RUST_CORE);
        give_file(&mut state, RUST_CORE_VOICE);
        attachment_of(&mut state, RUST_CORE_VOICE).download_state =
            MediaDownloadState::RemoteAvailable;
        toggle(&mut state, RUST_CORE_VOICE);

        let events = state.playback_engine.events();
        let mut event = None;
        assert!(wait_until(|| {
            event = events.try_recv().ok();
            event.is_some()
        }));
        let _ = state.update(playback_message(event.expect("engine event")));

        assert!(state.playback.is_none());
        assert_eq!(state.toast_error, None);
        assert_eq!(
            attachment_of(&mut state, RUST_CORE_VOICE).download_state,
            MediaDownloadState::Ready
        );
    }

    #[test]
    fn playing_your_own_note_does_not_mark_it_played() {
        let (mut state, decoder) = with_fake_engine("playback_own_note");
        open(&mut state, CHAT_RUST_CORE);
        give_file(&mut state, RUST_CORE_VOICE);
        state
            .messages
            .iter_mut()
            .find(|m| m.id.as_ref() == RUST_CORE_VOICE)
            .expect("voice note")
            .from_me = true;
        toggle(&mut state, RUST_CORE_VOICE);
        assert!(wait_until(|| decoder.live_paths().len() == 1));
        progress(&mut state, 2_000);
        let _ = state.update(Message::PlaybackFinished {
            session: state.playback_engine.session(),
        });

        assert!(!state.note_playback(RUST_CORE_VOICE).played);
    }

    #[test]
    fn a_note_only_counts_as_played_once_playback_makes_progress() {
        let (mut state, decoder) = with_fake_engine("playback_first_progress");
        playing_note(&mut state, &decoder);
        assert!(!state.note_playback(RUST_CORE_VOICE).played);

        progress(&mut state, 500);

        assert!(state.note_playback(RUST_CORE_VOICE).played);
    }

    #[test]
    fn a_note_that_fails_to_play_is_not_marked_played() {
        let (mut state, decoder) = with_fake_engine("playback_failed_unplayed");
        playing_note(&mut state, &decoder);
        let session = state.playback_engine.session();

        let _ = state.update(Message::PlaybackFailed {
            session,
            error: PlaybackError::MissingFfmpeg,
        });

        assert!(!state.note_playback(RUST_CORE_VOICE).played);
    }

    #[test]
    fn a_missing_file_does_not_mark_the_note_played() {
        let (state, _commands, _chat) = state_with_missing_file("playback_missing_unplayed");

        assert!(!state.note_playback(RUST_CORE_VOICE).played);
    }

    fn state_with_missing_file(
        label: &str,
    ) -> (AppState, async_channel::Receiver<BackendCommand>, ChatId) {
        let mut state = demo_state(label);
        let decoder = FakeDecoder {
            missing: true,
            ..FakeDecoder::default()
        };
        state.set_playback_engine(engine(&decoder));
        open(&mut state, CHAT_RUST_CORE);
        give_file(&mut state, RUST_CORE_VOICE);
        toggle(&mut state, RUST_CORE_VOICE);
        let chat = state.active_chat_id.clone().expect("open chat");

        state.demo_store = None;
        let (backend, commands) =
            BackendHandle::with_command_receiver(&temp_dir(label)).expect("backend");
        state.backend = Some(backend);
        open(&mut state, CHAT_OWEN);

        let events = state.playback_engine.events();
        let mut event = None;
        assert!(wait_until(|| {
            event = events.try_recv().ok();
            event.is_some()
        }));
        let _ = state.update(playback_message(event.expect("engine event")));
        (state, commands, chat)
    }

    #[test]
    fn a_missing_file_downloads_in_the_chat_the_note_belongs_to() {
        let (_state, commands, chat) = state_with_missing_file("playback_missing_chat");

        let downloads: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok())
            .filter_map(|command| match command {
                BackendCommand::DownloadMedia {
                    chat_id,
                    message_id,
                } => Some((chat_id, message_id)),
                _ => None,
            })
            .collect();
        assert_eq!(downloads, [(chat, Arc::from(RUST_CORE_VOICE))]);
    }

    #[test]
    fn a_playback_failure_stops_and_shows_a_toast() {
        let (mut state, decoder) = with_fake_engine("playback_failed");
        playing_note(&mut state, &decoder);
        let session = state.playback_engine.session();

        let _ = state.update(Message::PlaybackFailed {
            session,
            error: PlaybackError::MissingFfmpeg,
        });

        assert!(!state.playback.as_ref().expect("playback").playing);
        assert_eq!(
            state.toast_error.as_deref(),
            Some(PlaybackError::MissingFfmpeg.to_string().as_str())
        );
    }
}
