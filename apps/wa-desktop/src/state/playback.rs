use super::AppState;
use crate::backend::playback::{PlaybackEngine, PlaybackError, PlaybackSpeed};
use crate::model::MessageContent;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybackState {
    pub message_id: Arc<str>,
    pub path: PathBuf,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub speed: PlaybackSpeed,
    pub playing: bool,
}

pub fn played_bars(position_ms: u64, duration_ms: u64, bar_count: usize) -> usize {
    if duration_ms == 0 {
        return 0;
    }
    let played =
        u128::from(position_ms.min(duration_ms)) * bar_count as u128 / u128::from(duration_ms);
    usize::try_from(played).unwrap_or(bar_count)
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
        let file = self
            .messages
            .iter()
            .find(|m| m.id == message_id)
            .and_then(|m| match &m.content {
                MessageContent::Media { attachment, .. } => attachment
                    .local_path
                    .clone()
                    .map(|path| (path, attachment.duration_secs)),
                _ => None,
            });
        let Some((path, duration_secs)) = file else {
            self.handle_download_media(message_id);
            return;
        };
        let speed = self
            .playback
            .as_ref()
            .map_or(PlaybackSpeed::X1, |playback| playback.speed);
        self.playback = Some(PlaybackState {
            message_id,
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

    fn current_playback(&mut self, session: u64) -> Option<&mut PlaybackState> {
        if session != self.playback_engine.session() {
            return None;
        }
        self.playback.as_mut()
    }

    pub(super) fn handle_playback_progress(&mut self, session: u64, position_ms: u64) {
        let Some(playback) = self.current_playback(session) else {
            return;
        };
        playback.position_ms = match playback.duration_ms {
            0 => position_ms,
            duration_ms => position_ms.min(duration_ms),
        };
    }

    pub(super) fn handle_playback_finished(&mut self, session: u64) {
        let Some(playback) = self.current_playback(session) else {
            return;
        };
        playback.playing = false;
        playback.position_ms = 0;
    }

    pub(super) fn handle_playback_failed(&mut self, session: u64, error: PlaybackError) {
        let Some(playback) = self.current_playback(session) else {
            return;
        };
        playback.playing = false;
        self.toast_error = Some(error.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::playback::fake::{FakeDecoder, engine, wait_until};
    use crate::model::ChatId;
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
