use super::AppState;
use crate::backend::api::{FeatureCommand, VoicePair};
use crate::backend::playback::{PlaybackEngine, PlaybackError, PlaybackSpeed};
use crate::model::{ChatId, MessageContent};
use crate::model::{MediaDownloadState, MediaKind, NavTab, UiMessage};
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
    /// Keep speed inheritance scoped to the same playback class.
    pub(crate) ordinary_voice: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotePlayback<'a> {
    pub active: Option<&'a PlaybackState>,
    pub played: bool,
    /// Where the next Play of a note that is not `active` starts.
    pub resume_ms: u64,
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

/// Where Play starts after a seek made while not playing. A seek to the very end
/// rewinds, as in WA Web, so that Play is never silent.
fn resume_position(duration_ms: u64, fraction: f32) -> u64 {
    match seek_position(duration_ms, fraction) {
        end if end >= duration_ms => 0,
        position_ms => position_ms,
    }
}

#[derive(Debug, Default)]
pub(super) struct VoiceSequence {
    armed: bool,
    pending: Option<VoicePair>,
    // FileMissing from a chained start must never enter the manual download flow.
    automatic: bool,
}

impl VoiceSequence {
    pub(super) fn disarm(&mut self) {
        self.armed = false;
        self.pending = None;
    }
}

fn ready_received_note<'a>(message: &'a UiMessage, chat: &ChatId) -> Option<&'a std::path::Path> {
    let MessageContent::Media { attachment, .. } = &message.content else {
        return None;
    };
    if &message.chat_id != chat
        || message.from_me
        || attachment.kind != MediaKind::VoiceNote
        || attachment.download_state != MediaDownloadState::Ready
    {
        return None;
    }
    attachment.local_path.as_deref()
}

impl AppState {
    fn voice_pair(&self, session: u64) -> Option<VoicePair> {
        let p = self.playback.as_ref()?;
        let chat = self.active_chat()?;
        let account = if self.is_demo_mode() {
            None
        } else {
            let scope = self.connected_block_scope()?;
            if chat.id.is_newsletter()
                || (!chat.id.is_group() && self.observed_current_block(&chat.id) != Some(false))
            {
                return None;
            }
            Some(scope)
        };
        if p.from_me
            || p.chat_id != chat.id
            || chat.is_locked
            || ((account.is_none() || chat.id.is_group())
                && self
                    .active_details
                    .as_ref()
                    .is_some_and(|details| details.chat_id == chat.id && details.is_blocked))
            || !matches!(self.nav_tab, NavTab::Chats | NavTab::Archived)
            || self.playback_engine.session() != session
        {
            return None;
        }
        let pair = self.messages.windows(2).find(|w| w[0].id == p.message_id)?;
        let first = ready_received_note(&pair[0], &chat.id)?;
        let second = ready_received_note(&pair[1], &chat.id)?;
        if first != p.path || pair[1].id == pair[0].id || self.played_notes.contains(&pair[1].id) {
            return None;
        }
        Some(VoicePair {
            senders: [pair[0].sender_jid.clone(), pair[1].sender_jid.clone()],
            account,
            block_epoch: self.block_epoch()?,
            session,
            owner: Arc::from(self.self_identity()?.0),
            chat: chat.id.clone(),
            ids: [pair[0].id.clone(), pair[1].id.clone()],
            paths: [first.to_owned(), second.to_owned()],
        })
    }

    pub(super) fn voice_pair_checked(&mut self, pair: VoicePair, allowed: bool) {
        if self.voice_sequence.pending.as_ref() != Some(&pair) {
            return;
        }
        self.voice_sequence.pending = None;
        if !allowed || self.voice_pair(pair.session).as_ref() != Some(&pair) {
            return;
        }
        let next = &pair.ids[1];
        let Some(MessageContent::Media { attachment, .. }) = self
            .messages
            .iter()
            .find(|m| &m.id == next)
            .map(|m| &m.content)
        else {
            return;
        };
        let duration_ms = u64::from(attachment.duration_secs.unwrap_or(0)) * 1_000;
        let path = &pair.paths[1];
        let speed = self.playback.as_ref().expect("checked voice pair").speed;
        self.resume_positions.remove(next);
        self.playback = Some(PlaybackState {
            message_id: next.clone(),
            chat_id: pair.chat,
            from_me: false,
            path: path.clone(),
            position_ms: 0,
            duration_ms,
            speed,
            playing: false,
            ordinary_voice: true,
        });
        self.track_mini_voice();
        self.voice_sequence.automatic = true;
        self.voice_sequence.armed = true;
        self.start_playback(path, 0, speed);
    }

    /// Block revokes consent for this uninterrupted run even if immediately
    /// undone. Do not change the already playing note or manual Play.
    pub(super) fn disarm_blocked_voice_sequence(&mut self, chat: &ChatId) {
        if self
            .playback
            .as_ref()
            .is_some_and(|playing| &playing.chat_id == chat)
        {
            self.voice_sequence.disarm();
        }
    }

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
            resume_ms: self.resume_positions.get(message_id).copied().unwrap_or(0),
        }
    }

    pub(super) fn stop_playback(&mut self) {
        self.playback_engine.stop();
        self.release_playback();
    }

    /// Empties the playback slot, keeping where its note was.
    fn release_playback(&mut self) {
        self.mini_voice = None;
        self.voice_sequence = VoiceSequence::default();
        if let Some(outgoing) = self.playback.take()
            && outgoing.position_ms > 0
        {
            self.resume_positions
                .insert(outgoing.message_id, outgoing.position_ms);
        }
    }

    fn ordinary_voice_row(&self, row: &UiMessage, path: &std::path::Path) -> bool {
        self.active_chat()
            .is_some_and(|chat| !chat.is_locked && chat.id == row.chat_id)
            && matches!(&row.content, MessageContent::Media { attachment, .. }
                if attachment.kind == MediaKind::VoiceNote
                    && attachment.download_state == MediaDownloadState::Ready
                    && attachment.local_path.as_deref() == Some(path))
    }

    pub(super) fn speed_for_new_playback(&self, ordinary_voice: bool) -> PlaybackSpeed {
        match &self.playback {
            Some(playback) if playback.ordinary_voice == ordinary_voice => playback.speed,
            _ if ordinary_voice => self.account.voice_speed,
            _ => PlaybackSpeed::X1,
        }
    }

    pub(super) fn handle_toggle_playback(&mut self, message_id: Arc<str>) {
        self.voice_sequence.disarm();
        if let Some(playback) = self.playback.as_mut()
            && playback.message_id == message_id
            && self.active_chat_id.as_ref() == Some(&playback.chat_id)
        {
            if playback.playing {
                self.playback_engine.pause();
                playback.playing = false;
                return;
            }
            let (path, position_ms, speed) =
                (playback.path.clone(), playback.position_ms, playback.speed);
            self.voice_sequence.armed = true;
            self.voice_sequence.automatic = false;
            // Terminal playback reports clear the footer but keep the replay
            // slot. Revalidate the retained message, chat and owner on Play.
            self.track_mini_voice();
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
                MessageContent::Media { attachment, .. } => {
                    attachment.local_path.clone().map(|path| {
                        let ordinary_voice = self.ordinary_voice_row(m, &path);
                        (path, attachment.duration_secs, m.from_me, ordinary_voice)
                    })
                }
                _ => None,
            });
        let Some((path, duration_secs, from_me, ordinary_voice)) = file else {
            self.handle_download_media(chat_id, message_id);
            return;
        };
        let speed = self.speed_for_new_playback(ordinary_voice);
        self.release_playback();
        self.voice_sequence.armed = true;
        let position_ms = self.resume_positions.remove(&message_id).unwrap_or(0);
        self.playback = Some(PlaybackState {
            message_id,
            chat_id,
            from_me,
            path: path.clone(),
            position_ms,
            duration_ms: u64::from(duration_secs.unwrap_or(0)) * 1_000,
            speed,
            playing: false,
            ordinary_voice,
        });
        self.track_mini_voice();
        self.start_playback(&path, position_ms, speed);
    }

    /// Seeks a downloaded note without starting or stopping anything.
    pub(super) fn seek_voice_note(&mut self, message_id: Arc<str>, fraction: f32) {
        if self.voice_sequence.pending.is_some() {
            self.voice_sequence.disarm();
        }
        if self.playback_of(&message_id).is_some() {
            self.seek_playback(&message_id, fraction);
            return;
        }
        let duration_ms = self
            .messages
            .iter()
            .find(|m| m.id == message_id)
            .and_then(|m| match &m.content {
                MessageContent::Media { attachment, .. } if attachment.local_path.is_some() => {
                    attachment.duration_secs
                }
                _ => None,
            })
            .map_or(0, |secs| u64::from(secs) * 1_000);
        match resume_position(duration_ms, fraction) {
            0 => self.resume_positions.remove(&message_id),
            position_ms => self.resume_positions.insert(message_id, position_ms),
        };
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
                self.mini_voice = None;
                self.toast_error = Some(error.to_string());
            }
        }
    }

    // This is a resume of the already selected note, not a lookup in the new
    // chat's timeline, and must not fall through into a background download.
    pub(super) fn toggle_mini_voice_playback(&mut self) {
        self.voice_sequence.disarm();
        let Some(playback) = self.playback.as_mut() else {
            return;
        };
        if playback.playing {
            self.playback_engine.pause();
            playback.playing = false;
        } else {
            let (path, position_ms, speed) =
                (playback.path.clone(), playback.position_ms, playback.speed);
            self.voice_sequence.automatic = true;
            self.start_playback(&path, position_ms, speed);
        }
    }

    pub(super) fn handle_cycle_playback_speed(&mut self) {
        let ordinary = self.playback.as_ref().is_some_and(|p| {
            p.ordinary_voice
                && self.messages.iter().any(|row| {
                    row.id == p.message_id
                        && row.chat_id == p.chat_id
                        && self.ordinary_voice_row(row, &p.path)
                })
        });
        let Some(playback) = self.playback.as_mut() else {
            return;
        };
        let speed = playback.speed.next();
        playback.speed = speed;
        if playback.playing {
            let (path, position_ms) = (playback.path.clone(), playback.position_ms);
            self.start_playback(&path, position_ms, speed);
        }
        if ordinary && self.account.voice_speed != speed {
            self.account.voice_speed = speed;
            self.save_preferences();
        }
    }

    pub(super) fn seek_playback(&mut self, message_id: &str, fraction: f32) {
        let Some(playback) = self.playback.as_mut().filter(|playback| {
            playback.message_id.as_ref() == message_id && playback.duration_ms > 0
        }) else {
            return;
        };
        if !playback.playing {
            playback.position_ms = resume_position(playback.duration_ms, fraction);
            self.playback_engine.retire_session();
            return;
        }
        playback.position_ms = seek_position(playback.duration_ms, fraction);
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
        if !playback.playing {
            return;
        }
        playback.playing = false;
        playback.position_ms = 0;
        self.mini_voice = None;
        if std::mem::take(&mut self.voice_sequence.armed)
            && let Some(pair) = self.voice_pair(session)
        {
            self.voice_sequence.pending = Some(pair.clone());
            self.send_feature(FeatureCommand::CheckVoicePair(Box::new(pair)));
        }
    }

    pub(super) fn handle_playback_failed(&mut self, session: u64, error: PlaybackError) {
        if self.video_audio_ended(session, Some(&error)) {
            return;
        }
        if self.current_playback(session).is_none() {
            return;
        }
        let automatic = self.voice_sequence.automatic;
        self.mini_voice = None;
        self.voice_sequence.disarm();
        let Some(playback) = self.playback.as_mut() else {
            return;
        };
        if error == PlaybackError::FileMissing && !automatic {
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
    use crate::backend::api::FeatureEvent;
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

    fn pair_playing(
        label: &str,
    ) -> (
        AppState,
        FakeDecoder,
        async_channel::Receiver<BackendCommand>,
    ) {
        let (mut state, decoder) = with_fake_engine(label);
        playing_note(&mut state, &decoder);
        let mut note = state
            .messages
            .iter()
            .find(|m| m.id.as_ref() == RUST_CORE_VOICE)
            .expect("first voice")
            .clone();
        let MessageContent::Media { attachment, .. } = &mut note.content else {
            panic!("voice")
        };
        attachment.download_state = MediaDownloadState::Ready;
        let mut second = note.clone();
        second.id = Arc::from("second-voice");
        let MessageContent::Media { attachment, .. } = &mut second.content else {
            panic!("voice")
        };
        attachment.local_path = Some(PathBuf::from("second.ogg"));
        state.messages = vec![note, second];
        let (backend, commands) =
            BackendHandle::with_command_receiver(&temp_dir(label)).expect("backend");
        state.backend = Some(backend);
        (state, decoder, commands)
    }

    fn request_pair(
        state: &mut AppState,
        commands: &async_channel::Receiver<BackendCommand>,
    ) -> Box<VoicePair> {
        let session = state.playback_engine.session();
        let _ = state.update(Message::PlaybackFinished { session });
        let BackendCommand::Feature(command) = commands.try_recv().expect("local check") else {
            panic!("wrong command")
        };
        let FeatureCommand::CheckVoicePair(pair) = *command else {
            panic!("wrong feature")
        };
        pair
    }

    fn approve_pair(state: &mut AppState, pair: Box<VoicePair>) {
        let _ = state.update(Message::BackendEvent(Box::new(
            crate::model::BackendEvent::Feature(Box::new(FeatureEvent::VoicePairChecked {
                pair,
                allowed: true,
            })),
        )));
    }

    #[test]
    fn consecutive_received_notes_advance_once_without_downloading_if_evicted() {
        let (mut state, decoder, commands) = pair_playing("chain-once");
        let pair = request_pair(&mut state, &commands);
        let stale = pair.session;
        approve_pair(&mut state, pair.clone());
        approve_pair(&mut state, pair);
        let _ = state.update(Message::PlaybackFinished { session: stale });
        assert!(wait_until(|| decoder.opened().len() == 2));
        assert!(state.playback_of("second-voice").expect("chained").playing);
        let session = state.playback_engine.session();
        let _ = state.update(Message::PlaybackFailed {
            session,
            error: PlaybackError::FileMissing,
        });
        assert!(!state.playback_of("second-voice").expect("stopped").playing);
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn paused_or_replaced_or_locked_notes_never_start_from_a_late_reply() {
        let (mut state, _, commands) = pair_playing("chain-pause");
        let old = state.playback_engine.session();
        toggle(&mut state, RUST_CORE_VOICE);
        let _ = state.update(Message::PlaybackFinished { session: old });
        assert!(commands.try_recv().is_err());

        toggle(&mut state, RUST_CORE_VOICE);
        let pair = request_pair(&mut state, &commands);
        let id = state.active_chat_id.clone().unwrap();
        state
            .chats
            .iter_mut()
            .find(|c| c.id == id)
            .unwrap()
            .is_locked = true;
        approve_pair(&mut state, pair);
        assert!(state.playback_of("second-voice").is_none());

        let (mut state, _, commands) = pair_playing("chain-replaced");
        let pair = request_pair(&mut state, &commands);
        state.messages[1].content = MessageContent::Withheld(crate::model::Withheld::ViewOnce);
        approve_pair(&mut state, pair);
        assert!(state.playback_of("second-voice").is_none());
    }

    #[test]
    fn blocking_after_local_voice_approval_will_not_autoplay_even_if_unblocked_again() {
        for remote in [false, true] {
            let (mut state, _, commands) =
                pair_playing(&format!("chain-block-before-reply-{remote}"));
            let chat = state.active_chat_id.clone().expect("source chat");
            let pair = request_pair(&mut state, &commands);
            if remote {
                let mut details = state.active_details.clone().expect("details");
                details.is_blocked = true;
                let _ = state.update(Message::BackendEvent(Box::new(
                    crate::model::BackendEvent::ChatDetailsLoaded(Box::new(details.clone())),
                )));
                details.is_blocked = false;
                let _ = state.update(Message::BackendEvent(Box::new(
                    crate::model::BackendEvent::ChatDetailsLoaded(Box::new(details)),
                )));
            } else {
                state.set_blocked(chat.clone(), true);
                state.set_blocked(chat, false);
            }
            approve_pair(&mut state, pair);
            assert!(state.playback_of("second-voice").is_none());
            // Blocking must not change the existing explicit manual Play behavior.
            toggle(&mut state, RUST_CORE_VOICE);
            assert!(
                state
                    .playback_of(RUST_CORE_VOICE)
                    .expect("manual replay")
                    .playing
            );
        }
    }

    #[test]
    fn live_direct_approval_ignores_legacy_positive_but_not_an_expired_receipt() {
        use crate::backend::api::BlockObservation;
        use crate::model::DemoMode;
        let (mut state, _, commands) = pair_playing("voice-scope-reconnect");
        state.config.demo_mode = DemoMode::Live;
        state.demo_store = None;
        let owner: Arc<str> = Arc::from(state.self_identity().unwrap().0);
        let b = state.backend.clone().unwrap();
        b.account_session.fixture(owner.clone(), 1);
        let direct = ChatId::from(CHAT_MAYA);
        state.active_chat_id = Some(direct.clone());
        state.playback.as_mut().unwrap().chat_id = direct.clone();
        state.active_details.as_mut().unwrap().chat_id = direct.clone();
        for m in &mut state.messages {
            m.chat_id = direct.clone();
        }
        let playback = state.playback_engine.session();
        assert!(state.voice_pair(playback).is_none());
        state.request_current_block(direct.clone());
        let BackendCommand::Feature(c) = commands.try_recv().unwrap() else {
            panic!("read")
        };
        let FeatureCommand::CheckBlockState { session, epoch, .. } = *c else {
            panic!("scoped read")
        };
        assert!(state.voice_pair(playback).is_none());
        state.accept_block_check(
            session.clone(),
            direct.clone(),
            Some(false),
            BlockObservation::Read(epoch),
        );
        state.active_details.as_mut().unwrap().is_blocked = true; // stale SQLite value
        let pair = request_pair(&mut state, &commands);
        assert_eq!(pair.account.as_ref(), Some(&session));
        b.account_session.fixture(owner, 2);
        approve_pair(&mut state, pair);
        assert!(state.playback_of("second-voice").is_none());
        toggle(&mut state, RUST_CORE_VOICE);
        assert!(state.playback_of(RUST_CORE_VOICE).unwrap().playing);
    }

    #[test]
    fn a_known_blocked_source_does_not_request_automatic_voice_playback() {
        let (mut state, _, commands) = pair_playing("chain-already-blocked");
        state.active_details.as_mut().expect("details").is_blocked = true;
        let session = state.playback_engine.session();
        assert!(
            state
                .playback_of(RUST_CORE_VOICE)
                .expect("manual playback")
                .playing
        );
        let _ = state.update(Message::PlaybackFinished { session });
        assert!(commands.try_recv().is_err());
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
    fn explicit_speed_survives_close_and_reopening_local_profile_without_autoplay() {
        use crate::model::DemoMode;
        use crate::state::account::AccountState;
        use crate::state::mini_voice::MiniVoiceAction;
        use crate::state::preferences::Preferences;

        let (mut state, decoder) = with_fake_engine("voice_speed_persist");
        let first = playing_note(&mut state, &decoder);

        // Use the normal preference writer inside an already-seeded state.
        // Neither initializing a live backend nor using audio hardware is needed.
        state.config.demo_mode = DemoMode::Live;
        let _ = state.update(Message::CyclePlaybackSpeed);
        state.config.demo_mode = DemoMode::DemoChats;
        assert!(wait_until(|| decoder.opened().len() == 2));
        assert_eq!(decoder.opened()[1], (first, 0, PlaybackSpeed::X1_5));
        let dir = state.config.data_dir.clone();
        assert_eq!(Preferences::load(&dir).voice_speed, PlaybackSpeed::X1_5);

        open(&mut state, CHAT_OWEN);
        let session = state.mini_voice_player().expect("mini player").session;
        let _ = state.update(Message::MiniVoice(MiniVoiceAction::Close(session)));
        assert!(state.playback.is_none());
        assert!(wait_until(|| decoder.live_paths().is_empty()));
        assert_eq!(decoder.opened().len(), 2);
        let second = give_file(&mut state, OWEN_VOICE);
        toggle(&mut state, OWEN_VOICE);
        assert!(wait_until(|| decoder.opened().len() == 3));
        assert_eq!(decoder.opened()[2], (second, 0, PlaybackSpeed::X1_5));
        assert_eq!(
            state.playback_of(OWEN_VOICE).expect("active").speed.label(),
            "1.5×"
        );

        let (mut reopened, fresh_decoder) = with_fake_engine("voice_speed_reopen");
        reopened.account = AccountState::from_preferences(Preferences::load(&dir));
        assert!(reopened.playback.is_none());
        assert!(fresh_decoder.opened().is_empty());
        open(&mut reopened, CHAT_RUST_CORE);
        let path = give_file(&mut reopened, RUST_CORE_VOICE);
        toggle(&mut reopened, RUST_CORE_VOICE);
        assert!(wait_until(|| fresh_decoder.opened().len() == 1));
        assert_eq!(fresh_decoder.opened(), [(path, 0, PlaybackSpeed::X1_5)]);
    }

    #[test]
    fn switching_between_audio_and_voice_keeps_their_rates_separate() {
        let (mut state, decoder) = with_fake_engine("voice_speed_class_transition");
        state.account.voice_speed = PlaybackSpeed::X2;

        open(&mut state, CHAT_RUST_CORE);
        let audio = give_file(&mut state, RUST_CORE_VOICE);
        attachment_of(&mut state, RUST_CORE_VOICE).kind = MediaKind::Audio;
        toggle(&mut state, RUST_CORE_VOICE);
        assert!(wait_until(|| decoder.opened().len() == 1));
        assert_eq!(decoder.opened()[0], (audio.clone(), 0, PlaybackSpeed::X1));
        let _ = state.update(Message::CyclePlaybackSpeed);
        assert!(wait_until(|| decoder.opened().len() == 2));
        assert_eq!(decoder.opened()[1], (audio.clone(), 0, PlaybackSpeed::X1_5));

        open(&mut state, CHAT_OWEN);
        let voice = give_file(&mut state, OWEN_VOICE);
        toggle(&mut state, OWEN_VOICE);
        assert!(wait_until(|| decoder.opened().len() == 3));
        assert_eq!(decoder.opened()[2], (voice, 0, PlaybackSpeed::X2));

        open(&mut state, CHAT_RUST_CORE);
        give_file(&mut state, RUST_CORE_VOICE);
        attachment_of(&mut state, RUST_CORE_VOICE).kind = MediaKind::Audio;
        toggle(&mut state, RUST_CORE_VOICE);
        assert!(wait_until(|| decoder.opened().len() == 4));
        assert_eq!(decoder.opened()[3], (audio, 0, PlaybackSpeed::X1));
    }

    #[test]
    fn approved_consecutive_voice_keeps_the_active_rate() {
        let (mut state, decoder, commands) = pair_playing("chain-rate");
        let _ = state.update(Message::CyclePlaybackSpeed);
        assert!(wait_until(|| decoder.opened().len() == 2));
        state.account.voice_speed = PlaybackSpeed::X2;

        let pair = request_pair(&mut state, &commands);
        approve_pair(&mut state, pair);
        assert!(wait_until(|| decoder.opened().len() == 3));
        assert_eq!(
            decoder.opened()[2],
            (PathBuf::from("second.ogg"), 0, PlaybackSpeed::X1_5)
        );
        assert_eq!(state.account.voice_speed, PlaybackSpeed::X2);
    }

    #[test]
    fn unrelated_media_neither_uses_nor_overwrites_the_voice_rate() {
        let (mut state, decoder) = with_fake_engine("voice_speed_other_media");
        open(&mut state, CHAT_RUST_CORE);
        let path = give_file(&mut state, RUST_CORE_VOICE);
        attachment_of(&mut state, RUST_CORE_VOICE).kind = MediaKind::Audio;
        state.account.voice_speed = PlaybackSpeed::X2;
        toggle(&mut state, RUST_CORE_VOICE);
        assert!(wait_until(|| decoder.opened().len() == 1));
        assert_eq!(decoder.opened(), [(path, 0, PlaybackSpeed::X1)]);
        let _ = state.update(Message::CyclePlaybackSpeed);
        assert_eq!(state.account.voice_speed, PlaybackSpeed::X2);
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
    fn a_cold_voice_note_can_retry_when_the_download_command_is_rejected() {
        let label = "playback_cold_voice_retry";
        let (mut state, decoder) = with_fake_engine(label);
        open(&mut state, CHAT_RUST_CORE);
        let chat = state.active_chat_id.clone().expect("open chat");
        let attachment = attachment_of(&mut state, RUST_CORE_VOICE);
        attachment.local_path = None;
        attachment.download_state = MediaDownloadState::RemoteAvailable;

        state.demo_store = None;
        let (backend, commands) =
            BackendHandle::with_command_receiver(&temp_dir(label)).expect("backend");
        drop(commands);
        state.backend = Some(backend);

        toggle(&mut state, RUST_CORE_VOICE);
        assert_eq!(
            attachment_of(&mut state, RUST_CORE_VOICE).download_state,
            MediaDownloadState::RemoteAvailable
        );
        assert!(state.toast_error.is_some());
        assert!(state.playback.is_none());
        assert!(!state.note_playback(RUST_CORE_VOICE).played);
        assert!(decoder.opened().is_empty());

        let (backend, commands) =
            BackendHandle::with_command_receiver(&temp_dir(label)).expect("backend");
        state.backend = Some(backend);
        toggle(&mut state, RUST_CORE_VOICE);

        assert!(matches!(
            commands.try_recv(),
            Ok(BackendCommand::DownloadMedia { chat_id, message_id })
                if chat_id == chat && message_id.as_ref() == RUST_CORE_VOICE
        ));
        assert_eq!(
            attachment_of(&mut state, RUST_CORE_VOICE).download_state,
            MediaDownloadState::Downloading
        );
        assert!(!state.note_playback(RUST_CORE_VOICE).played);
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

    fn seek(state: &mut AppState, message_id: &str, fraction: f32) {
        let _ = state.update(Message::SeekVoiceNote(Arc::from(message_id), fraction));
    }

    fn started_at(decoder: &FakeDecoder, count: usize) -> u64 {
        assert!(wait_until(|| decoder.opened().len() == count));
        decoder.opened()[count - 1].1
    }

    #[test]
    fn seeking_the_playing_note_keeps_it_playing_from_there() {
        let (mut state, decoder) = with_fake_engine("seek_playing");
        playing_note(&mut state, &decoder);
        progress(&mut state, 3_000);

        seek(&mut state, RUST_CORE_VOICE, 0.5);

        assert!(state.playback.as_ref().expect("playback").playing);
        assert_eq!(started_at(&decoder, 2), 21_000);
    }

    #[test]
    fn seeking_a_paused_note_stays_paused_and_play_starts_there() {
        let (mut state, decoder) = with_fake_engine("seek_paused");
        playing_note(&mut state, &decoder);
        progress(&mut state, 3_000);
        toggle(&mut state, RUST_CORE_VOICE);

        seek(&mut state, RUST_CORE_VOICE, 0.5);

        let playback = state.playback.as_ref().expect("playback");
        assert!(!playback.playing);
        assert_eq!(playback.position_ms, 21_000);

        toggle(&mut state, RUST_CORE_VOICE);
        assert_eq!(started_at(&decoder, 2), 21_000);
    }

    #[test]
    fn seeking_a_note_that_never_played_makes_its_first_play_start_there() {
        let (mut state, decoder) = with_fake_engine("seek_idle");
        open(&mut state, CHAT_RUST_CORE);
        give_file(&mut state, RUST_CORE_VOICE);

        seek(&mut state, RUST_CORE_VOICE, 0.5);
        assert!(state.playback.is_none());
        toggle(&mut state, RUST_CORE_VOICE);

        assert_eq!(started_at(&decoder, 1), 21_000);
    }

    #[test]
    fn seeking_another_note_does_not_interrupt_the_one_playing() {
        let (mut state, decoder) = with_fake_engine("seek_other");
        let first = playing_note(&mut state, &decoder);
        open(&mut state, CHAT_OWEN);
        give_file(&mut state, OWEN_VOICE);

        seek(&mut state, OWEN_VOICE, 0.5);

        assert_eq!(decoder.live_paths(), [first]);
        assert!(state.playback_of(RUST_CORE_VOICE).expect("first").playing);
        toggle(&mut state, OWEN_VOICE);
        assert_eq!(started_at(&decoder, 2), 18_500);
    }

    #[test]
    fn a_note_keeps_its_position_while_another_one_plays() {
        let (mut state, decoder) = with_fake_engine("seek_kept");
        playing_note(&mut state, &decoder);
        toggle(&mut state, RUST_CORE_VOICE);
        seek(&mut state, RUST_CORE_VOICE, 0.5);

        open(&mut state, CHAT_OWEN);
        give_file(&mut state, OWEN_VOICE);
        toggle(&mut state, OWEN_VOICE);
        assert_eq!(started_at(&decoder, 2), 0);
        assert_eq!(state.note_playback(RUST_CORE_VOICE).resume_ms, 21_000);

        open(&mut state, CHAT_RUST_CORE);
        give_file(&mut state, RUST_CORE_VOICE);
        toggle(&mut state, RUST_CORE_VOICE);
        assert_eq!(started_at(&decoder, 3), 21_000);
    }

    #[test]
    fn a_note_that_is_not_downloaded_ignores_the_seek() {
        let (mut state, decoder) = with_fake_engine("seek_remote");
        open(&mut state, CHAT_RUST_CORE);
        let (backend, commands) =
            BackendHandle::with_command_receiver(&temp_dir("seek_remote")).expect("backend");
        state.demo_store = None;
        state.backend = Some(backend);

        seek(&mut state, RUST_CORE_VOICE, 0.5);

        assert!(commands.try_recv().is_err());
        give_file(&mut state, RUST_CORE_VOICE);
        toggle(&mut state, RUST_CORE_VOICE);
        assert_eq!(started_at(&decoder, 1), 0);
    }

    #[test]
    fn seeking_to_the_very_end_of_an_idle_note_rewinds_it() {
        let (mut state, decoder) = with_fake_engine("seek_end");
        playing_note(&mut state, &decoder);
        progress(&mut state, 3_000);
        toggle(&mut state, RUST_CORE_VOICE);

        seek(&mut state, RUST_CORE_VOICE, 1.0);
        toggle(&mut state, RUST_CORE_VOICE);

        assert_eq!(started_at(&decoder, 2), 0);
    }

    #[test]
    fn seeking_a_note_of_unknown_duration_does_not_restart_it() {
        let (mut state, decoder) = with_fake_engine("seek_unknown_duration");
        open(&mut state, CHAT_RUST_CORE);
        give_file(&mut state, RUST_CORE_VOICE);
        attachment_of(&mut state, RUST_CORE_VOICE).duration_secs = None;
        toggle(&mut state, RUST_CORE_VOICE);
        assert!(wait_until(|| decoder.opened().len() == 1));
        progress(&mut state, 7_000);

        seek(&mut state, RUST_CORE_VOICE, 0.5);

        let playback = state.playback.as_ref().expect("playback");
        assert_eq!(playback.position_ms, 7_000);
        toggle(&mut state, RUST_CORE_VOICE);
        toggle(&mut state, RUST_CORE_VOICE);
        assert_eq!(started_at(&decoder, 2), 7_000);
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
