use super::{AppState, COMPOSER_ID, Message};
use crate::backend::api::{FeatureCommand, VoiceClip};
use crate::backend::audio_devices::{DeviceId, DeviceKind};
use crate::backend::capture::{
    CaptureError, ProcessLauncher, RawVoice, VoiceRecording, capture_photo, encode_draft,
    encode_voice,
};
use crate::backend::playback::PlaybackSpeed;
use crate::model::{
    ChatId, MediaAttachment, MediaDownloadState, MediaKind, MessageContent, Popup, SendAs,
};
use crate::state::playback::PlaybackState;
use iced::Task;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use wacore::time::Instant;

pub const PHOTO_CAPTION_ID: &str = "photo-caption";
/// The playback slot of a paused recording, which has no message id yet.
pub const VOICE_DRAFT_ID: &str = "voice-draft";

#[derive(Debug, Default)]
pub enum VoiceState {
    #[default]
    Idle,
    /// Waiting for the sound server to say whether the chosen microphone is there.
    Starting {
        chat_id: ChatId,
    },
    Recording {
        chat_id: ChatId,
        recording: VoiceRecording,
        started_at: Instant,
        before: Duration,
    },
    Pausing {
        ticket: PauseTicket,
        elapsed: Duration,
    },
    Paused {
        chat_id: ChatId,
        elapsed: Duration,
        raw: RawVoice,
        draft: VoiceClip,
    },
    Encoding {
        chat_id: ChatId,
    },
}

/// Names one pause, so a stop that finishes after its recording was deleted cannot become the
/// draft of a later recording in the same chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PauseTicket {
    pub chat_id: ChatId,
    pause: Arc<str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum CameraState {
    #[default]
    Idle,
    Capturing {
        chat_id: ChatId,
    },
    Pending {
        chat_id: ChatId,
        path: PathBuf,
        caption: String,
    },
}

#[derive(Debug, Clone)]
pub enum CaptureAction {
    StartVoice,
    MicrophoneFound(ChatId, Option<DeviceId>),
    CancelVoice,
    SendVoice,
    PauseVoice,
    ResumeVoice,
    VoicePaused(PauseTicket, Result<(RawVoice, VoiceClip), CaptureError>),
    ToggleDraftPlayback,
    /// Moves the draft's playhead to this fraction of its length.
    SeekDraft(f32),
    VoiceEncoded(ChatId, Result<VoiceClip, CaptureError>),
    /// Redraws the elapsed time while recording.
    Tick,
    TakePhoto,
    PhotoTaken(ChatId, Result<PathBuf, CaptureError>),
    PhotoCaptionChanged(String),
    SendPhoto,
    DiscardPhoto,
}

async fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, CaptureError> + Send + 'static,
) -> Result<T, CaptureError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| CaptureError::Io(e.to_string()))?
}

fn discard_file(path: &Path) {
    if let Err(err) = std::fs::remove_file(path) {
        log::debug!("could not remove a discarded capture: {err}");
    }
}

impl AppState {
    pub(crate) fn camera_visible(&self) -> bool {
        let (CameraState::Capturing { chat_id } | CameraState::Pending { chat_id, .. }) =
            &self.camera
        else {
            return false;
        };
        self.active_chat_id.as_ref() == Some(chat_id) && self.compose_block_in(chat_id).is_none()
    }

    pub(super) fn suspend_blocked_recording(&mut self, chat_id: &ChatId) -> Task<Message> {
        if self.compose_block_in(chat_id).is_some() {
            match &self.voice {
                VoiceState::Starting { chat_id: target } if target == chat_id => {
                    self.voice = VoiceState::Idle;
                }
                VoiceState::Recording {
                    chat_id: target, ..
                } if target == chat_id => {
                    return self.pause_voice();
                }
                _ => {}
            }
        }
        Task::none()
    }

    pub fn is_recording_voice(&self) -> bool {
        matches!(self.voice, VoiceState::Recording { .. })
    }

    /// A recording that is live or paused, which Escape and leaving the chat
    /// throw away.
    pub fn has_voice_draft(&self) -> bool {
        matches!(
            self.voice,
            VoiceState::Starting { .. }
                | VoiceState::Recording { .. }
                | VoiceState::Pausing { .. }
                | VoiceState::Paused { .. }
        )
    }

    pub fn voice_elapsed_secs(&self) -> Option<u64> {
        match &self.voice {
            VoiceState::Recording {
                started_at, before, ..
            } => Some((*before + started_at.elapsed()).as_secs()),
            VoiceState::Pausing { elapsed, .. } | VoiceState::Paused { elapsed, .. } => {
                Some(elapsed.as_secs())
            }
            VoiceState::Idle | VoiceState::Starting { .. } | VoiceState::Encoding { .. } => None,
        }
    }

    pub fn set_process_launcher(&mut self, launcher: Arc<dyn ProcessLauncher>) {
        self.launcher = launcher;
    }

    pub(super) fn handle_capture(&mut self, action: CaptureAction) -> Task<Message> {
        match action {
            CaptureAction::StartVoice => return self.start_voice(),
            CaptureAction::MicrophoneFound(chat_id, microphone) => {
                if matches!(&self.voice, VoiceState::Starting { chat_id: pending } if *pending == chat_id)
                {
                    self.record_voice(chat_id, microphone);
                }
            }
            CaptureAction::CancelVoice => {
                self.cancel_voice();
                return iced::widget::operation::focus(COMPOSER_ID);
            }
            CaptureAction::SendVoice => {
                return Task::batch([
                    self.finish_voice(),
                    iced::widget::operation::focus(COMPOSER_ID),
                ]);
            }
            CaptureAction::VoiceEncoded(chat_id, result) => self.deliver_voice(chat_id, result),
            CaptureAction::PauseVoice => return self.pause_voice(),
            CaptureAction::ResumeVoice => self.resume_voice(),
            CaptureAction::VoicePaused(ticket, result) => self.hold_voice_draft(ticket, result),
            CaptureAction::ToggleDraftPlayback => self.toggle_draft_playback(),
            CaptureAction::SeekDraft(fraction) => self.seek_draft(fraction),
            CaptureAction::Tick => {}
            CaptureAction::TakePhoto => return self.take_photo(),
            CaptureAction::PhotoTaken(chat_id, result) => {
                self.hold_photo(chat_id, result);
                if matches!(self.camera, CameraState::Pending { .. }) && self.camera_visible() {
                    return iced::widget::operation::focus(PHOTO_CAPTION_ID);
                }
            }
            CaptureAction::PhotoCaptionChanged(value) => {
                if let CameraState::Pending { caption, .. } = &mut self.camera {
                    *caption = value;
                }
            }
            CaptureAction::SendPhoto => {
                self.send_photo();
                return iced::widget::operation::focus(COMPOSER_ID);
            }
            CaptureAction::DiscardPhoto => {
                self.discard_photo();
                return iced::widget::operation::focus(COMPOSER_ID);
            }
        }
        Task::none()
    }

    fn capture_dir(&self) -> PathBuf {
        self.config.cache_dir.join("capture")
    }

    fn announce_recording(&self, chat_id: ChatId, recording: bool) {
        if !self.is_demo_mode() {
            self.send_feature(FeatureCommand::SetRecording { chat_id, recording });
        }
    }

    fn start_voice(&mut self) -> Task<Message> {
        if !matches!(self.voice, VoiceState::Idle) || self.compose_block().is_some() {
            return Task::none();
        }
        let Some(chat_id) = self.active_chat_id.clone() else {
            return Task::none();
        };
        self.popup = Popup::None;
        let router = self.audio.router().clone();
        if router.choice().get(DeviceKind::Microphone).is_none() {
            self.record_voice(chat_id, None);
            return Task::none();
        }
        self.voice = VoiceState::Starting {
            chat_id: chat_id.clone(),
        };
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || router.target(DeviceKind::Microphone)).await
            },
            move |found| {
                Message::Capture(CaptureAction::MicrophoneFound(
                    chat_id.clone(),
                    found.unwrap_or_default(),
                ))
            },
        )
    }

    fn record_voice(&mut self, chat_id: ChatId, microphone: Option<DeviceId>) {
        if self.compose_block_in(&chat_id).is_some() {
            self.voice = VoiceState::Idle;
            return;
        }
        let stem = format!("voice_{}", wacore::time::now_millis());
        match VoiceRecording::start(
            self.launcher.as_ref(),
            &self.capture_dir(),
            &stem,
            microphone.as_ref().map(DeviceId::as_str),
        ) {
            Ok(recording) => {
                self.stop_typing_if_needed();
                self.announce_recording(chat_id.clone(), true);
                self.voice = VoiceState::Recording {
                    chat_id,
                    recording,
                    started_at: Instant::now(),
                    before: Duration::ZERO,
                };
            }
            Err(err) => {
                self.voice = VoiceState::Idle;
                self.toast_error = Some(err.to_string());
            }
        }
    }

    fn pause_voice(&mut self) -> Task<Message> {
        if !self.is_recording_voice() {
            return Task::none();
        }
        let VoiceState::Recording {
            chat_id,
            recording,
            started_at,
            before,
        } = std::mem::take(&mut self.voice)
        else {
            return Task::none();
        };
        self.announce_recording(chat_id.clone(), false);
        let ticket = PauseTicket {
            chat_id,
            pause: self.next_optimistic_id(),
        };
        self.voice = VoiceState::Pausing {
            ticket: ticket.clone(),
            elapsed: before + started_at.elapsed(),
        };
        let launcher = Arc::clone(&self.launcher);
        Task::perform(
            off_thread(move || {
                let raw = recording.stop()?;
                match encode_draft(&launcher, &raw) {
                    Ok(draft) => Ok((raw, draft)),
                    Err(err) => {
                        raw.discard();
                        Err(err)
                    }
                }
            }),
            move |result| Message::Capture(CaptureAction::VoicePaused(ticket.clone(), result)),
        )
    }

    /// A draft that comes back after its recording was deleted is deleted too.
    fn hold_voice_draft(
        &mut self,
        ticket: PauseTicket,
        result: Result<(RawVoice, VoiceClip), CaptureError>,
    ) {
        let elapsed = match &self.voice {
            VoiceState::Pausing {
                ticket: pausing,
                elapsed,
            } if *pausing == ticket => *elapsed,
            _ => {
                if let Ok((raw, _)) = result {
                    raw.discard();
                }
                return;
            }
        };
        self.voice = match result {
            Ok((raw, draft)) => VoiceState::Paused {
                chat_id: ticket.chat_id,
                elapsed,
                raw,
                draft,
            },
            Err(err) => {
                self.toast_error = Some(err.to_string());
                VoiceState::Idle
            }
        };
    }

    fn resume_voice(&mut self) {
        let VoiceState::Paused { raw, chat_id, .. } = &self.voice else {
            return;
        };
        if self.compose_block_in(chat_id).is_some() {
            return;
        }
        match VoiceRecording::resume(self.launcher.as_ref(), raw.clone()) {
            Ok(recording) => {
                self.stop_draft_playback();
                let VoiceState::Paused {
                    chat_id, elapsed, ..
                } = std::mem::take(&mut self.voice)
                else {
                    return;
                };
                self.announce_recording(chat_id.clone(), true);
                self.voice = VoiceState::Recording {
                    chat_id,
                    recording,
                    started_at: Instant::now(),
                    before: elapsed,
                };
            }
            Err(err) => self.toast_error = Some(err.to_string()),
        }
    }

    fn toggle_draft_playback(&mut self) {
        if self.hold_draft_playback() {
            self.handle_toggle_playback(Arc::from(VOICE_DRAFT_ID));
        }
    }

    fn seek_draft(&mut self, fraction: f32) {
        if self.hold_draft_playback() {
            self.seek_playback(VOICE_DRAFT_ID, fraction);
        }
    }

    /// Makes the paused draft the current playback, not yet playing.
    fn hold_draft_playback(&mut self) -> bool {
        if self.playback_of(VOICE_DRAFT_ID).is_some() {
            return true;
        }
        let VoiceState::Paused { chat_id, draft, .. } = &self.voice else {
            return false;
        };
        let speed = self
            .playback
            .as_ref()
            .map_or(PlaybackSpeed::X1, |playback| playback.speed);
        let held = PlaybackState {
            message_id: Arc::from(VOICE_DRAFT_ID),
            chat_id: chat_id.clone(),
            from_me: true,
            path: draft.path.clone(),
            position_ms: 0,
            duration_ms: u64::from(draft.duration_secs) * 1_000,
            speed,
            playing: false,
        };
        self.stop_playback();
        self.playback = Some(held);
        true
    }

    fn stop_draft_playback(&mut self) {
        if self.playback_of(VOICE_DRAFT_ID).is_some() {
            self.stop_playback();
        }
    }

    pub(super) fn cancel_voice(&mut self) {
        self.stop_draft_playback();
        match std::mem::take(&mut self.voice) {
            VoiceState::Recording { chat_id, .. } => self.announce_recording(chat_id, false),
            VoiceState::Paused { raw, .. } => raw.discard(),
            VoiceState::Pausing { .. } | VoiceState::Starting { .. } | VoiceState::Idle => {}
            encoding @ VoiceState::Encoding { .. } => self.voice = encoding,
        }
    }

    fn finish_voice(&mut self) -> Task<Message> {
        if let VoiceState::Paused { chat_id, .. } | VoiceState::Recording { chat_id, .. } =
            &self.voice
            && self.compose_block_in(chat_id).is_some()
        {
            return Task::none();
        }
        if let VoiceState::Paused { .. } = self.voice {
            self.stop_draft_playback();
            let VoiceState::Paused {
                chat_id,
                raw,
                draft,
                ..
            } = std::mem::take(&mut self.voice)
            else {
                return Task::none();
            };
            raw.release_capture();
            self.voice = VoiceState::Encoding {
                chat_id: chat_id.clone(),
            };
            self.deliver_voice(chat_id, Ok(draft));
            return Task::none();
        }
        if !self.is_recording_voice() {
            return Task::none();
        }
        let VoiceState::Recording {
            chat_id, recording, ..
        } = std::mem::take(&mut self.voice)
        else {
            return Task::none();
        };
        self.announce_recording(chat_id.clone(), false);
        self.voice = VoiceState::Encoding {
            chat_id: chat_id.clone(),
        };
        let launcher = Arc::clone(&self.launcher);
        Task::perform(
            off_thread(move || {
                let raw = recording.stop()?;
                encode_voice(&launcher, &raw)
            }),
            move |result| Message::Capture(CaptureAction::VoiceEncoded(chat_id.clone(), result)),
        )
    }

    fn deliver_voice(&mut self, chat_id: ChatId, result: Result<VoiceClip, CaptureError>) {
        if !matches!(&self.voice, VoiceState::Encoding { chat_id: pending } if *pending == chat_id)
        {
            return;
        }
        self.voice = VoiceState::Idle;
        let clip = match result {
            Ok(clip) => clip,
            Err(err) => {
                self.toast_error = Some(err.to_string());
                return;
            }
        };
        if self.compose_block_in(&chat_id).is_some() {
            discard_file(&clip.path);
            self.toast_error =
                Some("Voice message not sent: you can't send messages to this group.".into());
            return;
        }
        if !self.is_demo_mode() {
            self.send_feature(FeatureCommand::SendVoiceNote { chat_id, clip });
            return;
        }
        let content = MessageContent::Media {
            attachment: Box::new(MediaAttachment {
                kind: MediaKind::VoiceNote,
                mime_type: "audio/ogg; codecs=opus".to_string(),
                file_name: None,
                file_size_bytes: std::fs::metadata(&clip.path).ok().map(|m| m.len()),
                duration_secs: Some(clip.duration_secs),
                width: None,
                height: None,
                waveform: clip.waveform,
                local_path: Some(clip.path),
                thumb_path: None,
                thumbnail: None,
                download_state: MediaDownloadState::Ready,
                direct_path: None,
                media_key: None,
                file_sha256: None,
                file_enc_sha256: None,
                view_once: false,
                album_parent: None,
            }),
            caption: None,
        };
        self.deliver_demo(chat_id, content, false);
    }

    fn take_photo(&mut self) -> Task<Message> {
        if self.camera != CameraState::Idle || self.compose_block().is_some() {
            return Task::none();
        }
        let Some(chat_id) = self.active_chat_id.clone() else {
            return Task::none();
        };
        self.popup = Popup::None;
        self.camera = CameraState::Capturing {
            chat_id: chat_id.clone(),
        };
        let launcher = Arc::clone(&self.launcher);
        let dir = self.capture_dir();
        let stem = format!("photo_{}", wacore::time::now_millis());
        Task::perform(
            off_thread(move || capture_photo(&launcher, &dir, &stem)),
            move |result| Message::Capture(CaptureAction::PhotoTaken(chat_id.clone(), result)),
        )
    }

    /// A frame that arrives after the capture was abandoned is deleted.
    fn hold_photo(&mut self, chat_id: ChatId, result: Result<PathBuf, CaptureError>) {
        let expected = CameraState::Capturing {
            chat_id: chat_id.clone(),
        };
        if self.camera != expected {
            if let Ok(path) = result {
                discard_file(&path);
            }
            return;
        }
        self.camera = match result {
            Ok(path) => CameraState::Pending {
                chat_id,
                path,
                caption: String::new(),
            },
            Err(err) => {
                self.toast_error = Some(err.to_string());
                CameraState::Idle
            }
        };
    }

    fn send_photo(&mut self) {
        if !self.camera_visible() {
            return;
        }
        match std::mem::take(&mut self.camera) {
            CameraState::Pending {
                chat_id,
                path,
                caption,
            } => {
                let caption = caption.trim();
                let caption = (!caption.is_empty()).then(|| caption.to_string());
                self.handle_send_attachment(
                    chat_id,
                    path,
                    caption,
                    SendAs::Detect,
                    super::media_send::SendChoice::default(),
                );
            }
            other => self.camera = other,
        }
    }

    pub(super) fn discard_photo(&mut self) {
        if let CameraState::Pending { path, .. } = std::mem::take(&mut self.camera) {
            discard_file(&path);
        }
    }

    /// Releases the microphone and drops an unsent photo when a chat is left.
    pub(super) fn release_capture(&mut self) {
        self.cancel_voice();
        self.discard_photo();
        if let CameraState::Capturing { .. } = self.camera {
            self.camera = CameraState::Idle;
        }
    }
}

#[cfg(test)]
#[path = "recording_tests.rs"]
mod tests;
