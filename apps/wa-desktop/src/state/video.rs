use super::AppState;
use crate::backend::playback::{PlaybackError, PlaybackSpeed};
use crate::backend::video::{
    VideoError, VideoEvent, VideoEvents, VideoFrame, VideoInfo, VideoPlayback, VideoRequest,
};
use crate::model::{ChatId, MediaKind, MessageContent, UiMessage};
use crate::theme::{layout, spacing};
use iced::widget::image;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum VideoAction {
    Open(Arc<str>),
    Close,
    TogglePlay,
    ToggleMute,
    Event(VideoEvent),
}

#[derive(Debug, Clone)]
pub struct VideoPicture {
    pub handle: image::Handle,
    pub width: u32,
    pub height: u32,
}

pub struct VideoViewer {
    pub message_id: Arc<str>,
    pub chat_id: ChatId,
    pub title: Arc<str>,
    pub from_me: bool,
    pub timestamp: i64,
    pub path: PathBuf,
    pub info: Option<VideoInfo>,
    pub picture: Option<VideoPicture>,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub playing: bool,
    pub muted: bool,
    session: u64,
    player: Option<VideoPlayback>,
    audio_session: Option<u64>,
}

impl VideoViewer {
    pub fn progress(&self) -> f32 {
        if self.duration_ms == 0 {
            return 0.0;
        }
        (self.position_ms as f64 / self.duration_ms as f64).clamp(0.0, 1.0) as f32
    }

    fn has_audio(&self) -> bool {
        self.info.is_some_and(|info| info.has_audio)
    }

    #[cfg(test)]
    pub fn preview(title: &str, picture: VideoPicture, position_ms: u64, duration_ms: u64) -> Self {
        Self {
            message_id: Arc::from("video-preview"),
            chat_id: ChatId::from("15550100106@s.whatsapp.net"),
            title: Arc::from(title),
            from_me: false,
            timestamp: wacore::time::now_secs(),
            path: PathBuf::from("/tmp/wa-video-preview.mp4"),
            info: None,
            picture: Some(picture),
            position_ms,
            duration_ms,
            playing: true,
            muted: false,
            session: 0,
            player: None,
            audio_session: None,
        }
    }

    #[cfg(test)]
    pub fn sent_by_me(self) -> Self {
        Self {
            from_me: true,
            ..self
        }
    }
}

const VIEWER_CHROME_HEIGHT: f32 = layout::HEADER_HEIGHT + 3.0 * spacing::LG;

impl AppState {
    pub fn video_events(&self) -> Option<VideoEvents> {
        self.video
            .as_ref()?
            .player
            .as_ref()
            .map(VideoPlayback::events)
    }

    pub(super) fn video_audio_active(&self) -> bool {
        self.video
            .as_ref()
            .is_some_and(|viewer| viewer.audio_session.is_some())
    }

    pub(super) fn handle_video(&mut self, action: VideoAction) {
        match action {
            VideoAction::Open(message_id) => self.open_video(message_id),
            VideoAction::Close => self.close_video(),
            VideoAction::TogglePlay => self.toggle_video_play(),
            VideoAction::ToggleMute => self.toggle_video_mute(),
            VideoAction::Event(event) => self.handle_video_event(event),
        }
    }

    pub(super) fn close_video(&mut self) {
        if let Some(viewer) = self.video.take()
            && viewer.audio_session.is_some()
        {
            self.playback_engine.stop();
        }
    }

    /// Returns whether the audio event belonged to the open video, which keeps it away from
    /// voice note state.
    pub(super) fn video_audio_progress(&mut self, session: u64, position_ms: u64) -> bool {
        let Some(viewer) = self.video_with_audio(session) else {
            return false;
        };
        if let Some(player) = &viewer.player {
            player.sync(position_ms);
        }
        true
    }

    pub(super) fn video_audio_ended(
        &mut self,
        session: u64,
        error: Option<&PlaybackError>,
    ) -> bool {
        let Some(viewer) = self.video_with_audio(session) else {
            return false;
        };
        viewer.audio_session = None;
        if let Some(error) = error {
            log::warn!("video audio stopped, the picture keeps playing: {error}");
        }
        true
    }

    fn video_with_audio(&mut self, session: u64) -> Option<&mut VideoViewer> {
        self.video
            .as_mut()
            .filter(|viewer| viewer.audio_session == Some(session))
    }

    fn open_video(&mut self, message_id: Arc<str>) {
        let Some(message) = self.messages.iter().find(|m| m.id == message_id).cloned() else {
            return;
        };
        self.open_video_message(&message);
    }

    pub(super) fn open_video_message(&mut self, message: &UiMessage) {
        let MessageContent::Media { attachment, .. } = &message.content else {
            return;
        };
        if attachment.kind != MediaKind::Video {
            return;
        }
        let (message_id, chat_id) = (Arc::clone(&message.id), message.chat_id.clone());
        let Some(path) = attachment.local_path.clone() else {
            self.handle_download_media(chat_id, message_id);
            return;
        };
        let viewer = VideoViewer {
            message_id,
            chat_id,
            title: if message.from_me {
                Arc::from("You")
            } else {
                Arc::clone(&message.sender_name)
            },
            from_me: message.from_me,
            timestamp: message.timestamp,
            path,
            info: None,
            picture: None,
            position_ms: 0,
            duration_ms: u64::from(attachment.duration_secs.unwrap_or(0)) * 1_000,
            playing: false,
            muted: false,
            session: 0,
            player: None,
            audio_session: None,
        };
        self.stop_playback();
        self.close_video();
        self.video = Some(viewer);
        self.start_video();
    }

    /// Room for the picture inside the viewer chrome, in logical pixels.
    pub fn video_bounds(&self) -> (u32, u32) {
        let width = self.window_width - 2.0 * spacing::LG;
        let height = self.window_height - VIEWER_CHROME_HEIGHT;
        (width.max(1.0) as u32, height.max(1.0) as u32)
    }

    fn start_video(&mut self) {
        self.video_sessions += 1;
        let (session, bounds, decoder) =
            (self.video_sessions, self.video_bounds(), self.video_decoder);
        let Some(viewer) = self.video.as_mut() else {
            return;
        };
        viewer.player = Some(VideoPlayback::open(
            decoder,
            VideoRequest {
                session,
                path: viewer.path.clone(),
                bounds,
                start_ms: 0,
            },
        ));
        viewer.session = session;
        viewer.position_ms = 0;
        viewer.playing = true;
    }

    fn start_video_audio(&mut self) {
        let Some(viewer) = self.video.as_mut().filter(|viewer| !viewer.muted) else {
            return;
        };
        match self
            .playback_engine
            .play(&viewer.path, viewer.position_ms, PlaybackSpeed::X1)
        {
            Ok(()) => viewer.audio_session = Some(self.playback_engine.session()),
            Err(error) => log::warn!("could not play the video audio: {error}"),
        }
    }

    fn stop_video_audio(&mut self) {
        if let Some(viewer) = self.video.as_mut()
            && viewer.audio_session.take().is_some()
        {
            self.playback_engine.stop();
        }
    }

    fn toggle_video_play(&mut self) {
        let Some(viewer) = self.video.as_mut() else {
            return;
        };
        let Some(player) = &viewer.player else {
            return self.start_video();
        };
        if viewer.playing {
            player.pause();
            viewer.playing = false;
            return self.stop_video_audio();
        }
        player.resume(viewer.position_ms);
        viewer.playing = true;
        if viewer.has_audio() {
            self.start_video_audio();
        }
    }

    fn toggle_video_mute(&mut self) {
        let Some(viewer) = self.video.as_mut() else {
            return;
        };
        viewer.muted = !viewer.muted;
        if viewer.muted {
            return self.stop_video_audio();
        }
        if viewer.playing && viewer.player.is_some() && viewer.has_audio() {
            self.start_video_audio();
        }
    }

    fn handle_video_event(&mut self, event: VideoEvent) {
        let Some(viewer) = self
            .video
            .as_mut()
            .filter(|viewer| viewer.session == event.session())
        else {
            return;
        };
        match event {
            VideoEvent::Ready { info, .. } => {
                viewer.info = Some(info);
                if info.duration_ms > 0 {
                    viewer.duration_ms = info.duration_ms;
                }
                if viewer.playing && info.has_audio {
                    self.start_video_audio();
                }
            }
            VideoEvent::FrameReady { .. } => {
                if let Some(frame) = viewer.player.as_ref().and_then(VideoPlayback::take_frame) {
                    viewer.position_ms = frame.position_ms;
                    viewer.picture = Some(VideoPicture::from(frame));
                }
            }
            VideoEvent::Ended { .. } => {
                viewer.player = None;
                viewer.playing = false;
                self.stop_video_audio();
            }
            VideoEvent::Failed { error, .. } => {
                let (chat_id, message_id) =
                    (viewer.chat_id.clone(), Arc::clone(&viewer.message_id));
                self.close_video();
                if error == VideoError::FileMissing {
                    return self.handle_download_media(chat_id, message_id);
                }
                self.toast_error = Some(error.to_string());
            }
        }
    }
}

impl From<VideoFrame> for VideoPicture {
    fn from(frame: VideoFrame) -> Self {
        Self {
            handle: image::Handle::from_rgba(frame.width, frame.height, frame.rgba),
            width: frame.width,
            height: frame.height,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::playback::fake::{FakeDecoder, engine, wait_until};
    use crate::backend::video::VideoDecoder;
    use crate::model::MediaDownloadState;
    use crate::state::Message;
    use crate::state::demo_seed::{CHAT_CLARA, CHAT_MAYA, CHAT_RUST_CORE};
    use crate::views::test_support::demo_state;
    use bytes::Bytes;

    const VIDEO: &str = "cl-2";
    const VOICE: &str = "rc-t-04";

    fn with_fake_engine(label: &str) -> (AppState, FakeDecoder) {
        let mut state = demo_state(label);
        let decoder = FakeDecoder::default();
        state.set_playback_engine(engine(&decoder));
        state.video_decoder = VideoDecoder::missing();
        (state, decoder)
    }

    fn set_file(state: &mut AppState, message_id: &str, path: &std::path::Path) {
        let message = state
            .messages
            .iter_mut()
            .find(|m| m.id.as_ref() == message_id)
            .expect("message in the open chat");
        let MessageContent::Media { attachment, .. } = &mut message.content else {
            panic!("expected media");
        };
        attachment.local_path = Some(path.to_path_buf());
        attachment.download_state = MediaDownloadState::Ready;
    }

    fn give_file(state: &mut AppState, message_id: &str, extension: &str) -> PathBuf {
        let path = PathBuf::from(format!("/tmp/wa-video-{message_id}.{extension}"));
        set_file(state, message_id, &path);
        path
    }

    fn open_chat(state: &mut AppState, chat: &str) {
        let _ = state.update(Message::SelectChat(ChatId::from(chat)));
    }

    fn video(state: &mut AppState, action: VideoAction) {
        let _ = state.update(Message::Video(action));
    }

    fn open_video(state: &mut AppState) -> PathBuf {
        open_chat(state, CHAT_CLARA);
        let path = give_file(state, VIDEO, "mp4");
        video(state, VideoAction::Open(Arc::from(VIDEO)));
        path
    }

    fn session(state: &AppState) -> u64 {
        state.video.as_ref().expect("viewer").session
    }

    fn ready(state: &mut AppState, has_audio: bool) {
        let session = session(state);
        video(
            state,
            VideoAction::Event(VideoEvent::Ready {
                session,
                info: VideoInfo {
                    width: 640,
                    height: 360,
                    fps: 25.0,
                    duration_ms: 3_000,
                    has_audio,
                },
            }),
        );
    }

    fn frame(state: &mut AppState, position_ms: u64) {
        let viewer = state.video.as_ref().expect("viewer");
        let player = viewer.player.as_ref().expect("player");
        player.offer_frame(VideoFrame {
            width: 2,
            height: 2,
            rgba: Bytes::from(vec![255; 16]),
            position_ms,
        });
        let session = viewer.session;
        video(
            state,
            VideoAction::Event(VideoEvent::FrameReady { session }),
        );
    }

    fn audio_progress(state: &mut AppState, position_ms: u64) {
        let session = state.playback_engine.session();
        let _ = state.update(Message::PlaybackProgress {
            session,
            position_ms,
        });
    }

    fn playing_video_with_audio(state: &mut AppState, decoder: &FakeDecoder) -> PathBuf {
        let path = open_video(state);
        ready(state, true);
        assert!(wait_until(|| decoder.live_paths() == [path.clone()]));
        path
    }

    #[test]
    fn opening_a_downloaded_video_shows_the_viewer_for_that_message() {
        let (mut state, _decoder) = with_fake_engine("video_open");
        let path = open_video(&mut state);

        let viewer = state.video.as_ref().expect("viewer");
        assert_eq!(viewer.message_id.as_ref(), VIDEO);
        assert_eq!(viewer.chat_id, ChatId::from(CHAT_CLARA));
        assert_eq!(viewer.path, path);
        assert_eq!(viewer.duration_ms, 29_000);
        assert!(viewer.playing);
        assert!(state.video_events().is_some());
    }

    #[test]
    fn opening_a_video_that_is_not_downloaded_downloads_it_instead() {
        let (mut state, _decoder) = with_fake_engine("video_open_remote");
        open_chat(&mut state, CHAT_CLARA);

        video(&mut state, VideoAction::Open(Arc::from(VIDEO)));

        assert!(state.video.is_none());
        let downloaded = state.messages.iter().find(|m| m.id.as_ref() == VIDEO);
        assert!(matches!(
            downloaded.map(|m| &m.content),
            Some(MessageContent::Media { attachment, .. })
                if attachment.download_state == MediaDownloadState::Ready
        ));
    }

    #[test]
    fn the_video_audio_plays_through_the_shared_engine_from_the_start() {
        let (mut state, decoder) = with_fake_engine("video_audio");
        let path = playing_video_with_audio(&mut state, &decoder);

        assert_eq!(decoder.opened(), [(path, 0, PlaybackSpeed::X1)]);
        assert!(state.video_audio_active());
    }

    #[test]
    fn a_silent_video_does_not_start_audio() {
        let (mut state, decoder) = with_fake_engine("video_silent");
        open_video(&mut state);

        ready(&mut state, false);

        assert!(decoder.opened().is_empty());
        assert!(!state.video_audio_active());
    }

    #[test]
    fn opening_a_video_stops_a_playing_voice_note() {
        let (mut state, decoder) = with_fake_engine("video_stops_voice");
        open_chat(&mut state, CHAT_RUST_CORE);
        let voice = give_file(&mut state, VOICE, "ogg");
        let _ = state.update(Message::TogglePlayback(Arc::from(VOICE)));
        assert!(wait_until(|| decoder.live_paths() == [voice.clone()]));

        open_video(&mut state);

        assert!(state.playback.is_none());
        assert!(wait_until(|| decoder.live_paths().is_empty()));
    }

    #[test]
    fn video_audio_progress_is_not_a_played_voice_note() {
        let (mut state, decoder) = with_fake_engine("video_not_a_note");
        playing_video_with_audio(&mut state, &decoder);

        audio_progress(&mut state, 1_200);

        assert!(state.playback.is_none());
        assert!(!state.note_playback(VIDEO).played);
        assert!(state.video.is_some());
    }

    #[test]
    fn frames_replace_the_picture_and_advance_the_position() {
        let (mut state, _decoder) = with_fake_engine("video_frames");
        open_video(&mut state);

        frame(&mut state, 40);
        frame(&mut state, 80);

        let viewer = state.video.as_ref().expect("viewer");
        assert_eq!(viewer.position_ms, 80);
        let picture = viewer.picture.as_ref().expect("picture");
        assert_eq!((picture.width, picture.height), (2, 2));
    }

    #[test]
    fn events_from_an_earlier_video_are_ignored() {
        let (mut state, _decoder) = with_fake_engine("video_stale");
        open_video(&mut state);
        let stale = session(&state);
        video(&mut state, VideoAction::Close);
        video(&mut state, VideoAction::Open(Arc::from(VIDEO)));
        let viewer = state.video.as_ref().expect("viewer");
        viewer
            .player
            .as_ref()
            .expect("player")
            .offer_frame(VideoFrame {
                width: 2,
                height: 2,
                rgba: Bytes::from(vec![255; 16]),
                position_ms: 2_000,
            });

        video(
            &mut state,
            VideoAction::Event(VideoEvent::FrameReady { session: stale }),
        );
        video(
            &mut state,
            VideoAction::Event(VideoEvent::Ended { session: stale }),
        );

        let viewer = state.video.as_ref().expect("viewer");
        assert_eq!(viewer.position_ms, 0);
        assert!(viewer.picture.is_none());
        assert!(viewer.playing);
    }

    #[test]
    fn pausing_stops_the_audio_and_resuming_restarts_it_at_the_position() {
        let (mut state, decoder) = with_fake_engine("video_pause");
        let path = playing_video_with_audio(&mut state, &decoder);
        frame(&mut state, 1_520);

        video(&mut state, VideoAction::TogglePlay);
        assert!(!state.video.as_ref().expect("viewer").playing);
        assert!(wait_until(|| decoder.live_paths().is_empty()));

        video(&mut state, VideoAction::TogglePlay);
        assert!(state.video.as_ref().expect("viewer").playing);
        assert!(wait_until(|| decoder.opened().len() == 2));
        assert_eq!(decoder.opened()[1], (path, 1_520, PlaybackSpeed::X1));
    }

    #[test]
    fn muting_stops_the_audio_and_unmuting_restarts_it() {
        let (mut state, decoder) = with_fake_engine("video_mute");
        let path = playing_video_with_audio(&mut state, &decoder);
        frame(&mut state, 600);

        video(&mut state, VideoAction::ToggleMute);
        assert!(wait_until(|| decoder.live_paths().is_empty()));
        assert!(state.video.as_ref().expect("viewer").playing);

        video(&mut state, VideoAction::ToggleMute);
        assert!(wait_until(|| decoder.opened().len() == 2));
        assert_eq!(decoder.opened()[1], (path, 600, PlaybackSpeed::X1));
    }

    #[test]
    fn closing_the_viewer_stops_video_and_audio() {
        let (mut state, decoder) = with_fake_engine("video_close");
        playing_video_with_audio(&mut state, &decoder);

        video(&mut state, VideoAction::Close);

        assert!(state.video.is_none());
        assert!(state.video_events().is_none());
        assert!(wait_until(|| decoder.live_paths().is_empty()));
    }

    #[test]
    fn escape_and_switching_chats_close_the_viewer() {
        let (mut state, decoder) = with_fake_engine("video_escape");
        playing_video_with_audio(&mut state, &decoder);
        let _ = state.update(Message::EscapePressed);
        assert!(state.video.is_none());
        assert!(wait_until(|| decoder.live_paths().is_empty()));

        open_video(&mut state);
        open_chat(&mut state, CHAT_MAYA);
        assert!(state.video.is_none());
    }

    #[test]
    fn the_end_of_the_video_stops_and_playing_again_restarts_from_the_start() {
        let (mut state, _decoder) = with_fake_engine("video_ended");
        open_video(&mut state);
        let first = session(&state);
        frame(&mut state, 2_960);
        video(
            &mut state,
            VideoAction::Event(VideoEvent::Ended { session: first }),
        );

        let viewer = state.video.as_ref().expect("viewer");
        assert!(!viewer.playing);
        assert!(viewer.picture.is_some());
        assert!(state.video_events().is_none());

        video(&mut state, VideoAction::TogglePlay);
        let viewer = state.video.as_ref().expect("viewer");
        assert!(viewer.playing);
        assert_eq!(viewer.position_ms, 0);
        assert_ne!(session(&state), first);
    }

    #[test]
    fn replaying_a_video_starts_its_audio_once() {
        let (mut state, decoder) = with_fake_engine("video_replay_audio");
        playing_video_with_audio(&mut state, &decoder);
        let first = session(&state);
        video(
            &mut state,
            VideoAction::Event(VideoEvent::Ended { session: first }),
        );

        let sessions_before = state.playback_engine.session();
        video(&mut state, VideoAction::TogglePlay);
        ready(&mut state, true);

        assert_eq!(state.playback_engine.session(), sessions_before + 1);
    }

    #[test]
    fn a_failed_video_audio_keeps_the_picture_playing() {
        let (mut state, decoder) = with_fake_engine("video_audio_failed");
        playing_video_with_audio(&mut state, &decoder);
        let session = state.playback_engine.session();

        let _ = state.update(Message::PlaybackFailed {
            session,
            error: PlaybackError::Device("unplugged".to_string()),
        });

        let viewer = state.video.as_ref().expect("viewer");
        assert!(viewer.playing);
        assert!(!state.video_audio_active());
        assert_eq!(state.toast_error, None);
    }

    #[test]
    fn a_missing_ffmpeg_closes_the_viewer_with_a_toast() {
        let (mut state, _decoder) = with_fake_engine("video_missing_ffmpeg");
        open_chat(&mut state, CHAT_CLARA);
        let existing = std::env::current_exe().expect("test binary path");
        set_file(&mut state, VIDEO, &existing);
        video(&mut state, VideoAction::Open(Arc::from(VIDEO)));

        let events = state.video_events().expect("events");
        let mut event = None;
        assert!(wait_until(|| {
            event = events.try_recv();
            event.is_some()
        }));
        video(&mut state, VideoAction::Event(event.expect("video event")));

        assert!(state.video.is_none());
        assert_eq!(
            state.toast_error.as_deref(),
            Some(VideoError::MissingFfmpeg.to_string().as_str())
        );
    }

    #[test]
    fn a_video_file_missing_on_disk_falls_back_to_downloading() {
        let (mut state, _decoder) = with_fake_engine("video_file_missing");
        open_video(&mut state);
        let session = session(&state);
        let MessageContent::Media { attachment, .. } = &mut state
            .messages
            .iter_mut()
            .find(|m| m.id.as_ref() == VIDEO)
            .expect("video")
            .content
        else {
            panic!("expected media");
        };
        attachment.download_state = MediaDownloadState::RemoteAvailable;

        video(
            &mut state,
            VideoAction::Event(VideoEvent::Failed {
                session,
                error: VideoError::FileMissing,
            }),
        );

        assert!(state.video.is_none());
        assert_eq!(state.toast_error, None);
        assert!(matches!(
            state.messages.iter().find(|m| m.id.as_ref() == VIDEO).map(|m| &m.content),
            Some(MessageContent::Media { attachment, .. })
                if attachment.download_state == MediaDownloadState::Ready
        ));
    }
}
