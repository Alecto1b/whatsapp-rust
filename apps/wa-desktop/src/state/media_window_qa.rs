//! Opt-in Linux debug-only validation, never in a release binary.
use super::{
    AppState, Message, audio_devices::AudioDevices, demo_seed, desktop::DesktopLaunch,
    video::VideoAction,
};
use crate::backend::audio_devices::{AudioRouter, DeviceCatalog, DeviceList};
use crate::backend::playback::{
    AudioOutput, AudioSink, FfmpegDecoder, PlaybackEngine, PlaybackError,
};
use crate::model::{AppConfig, ChatId, MediaDownloadState, MediaKind, MessageContent, ThemeMode};
use iced::widget::{column, container, row, space};
use iced::{Background, Color, Element, Length, Task};
use std::ffi::OsStr;
use std::io::{self, ErrorKind};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const PRIVATE_PATHS: [(&str, &str); 8] = [
    ("HOME", "home"),
    ("XDG_CONFIG_HOME", "config"),
    ("XDG_DATA_HOME", "data"),
    ("XDG_CACHE_HOME", "cache"),
    ("XDG_STATE_HOME", "state"),
    ("XDG_RUNTIME_DIR", "runtime"),
    ("XDG_CONFIG_DIRS", "config-dirs"),
    ("XDG_DATA_DIRS", "data-dirs"),
];

fn invalid() -> io::Error {
    io::Error::new(
        ErrorKind::InvalidInput,
        "use the private Xvfb QA supervisor with an absent profile",
    )
}

fn private_metadata(path: &Path) -> io::Result<std::fs::Metadata> {
    let meta = path.symlink_metadata()?;
    if meta.uid() != rustix::process::getuid().as_raw() || meta.permissions().mode() & 0o077 != 0 {
        return Err(invalid());
    }
    Ok(meta)
}

pub fn locate(data_dir: &Path) -> io::Result<PathBuf> {
    if !data_dir.is_absolute() || data_dir.file_name() != Some(OsStr::new("profile")) {
        return Err(invalid());
    }
    let root = data_dir.parent().ok_or_else(invalid)?;
    if root.canonicalize()? != root
        || !private_metadata(root)?.is_dir()
        || !matches!(data_dir.symlink_metadata(), Err(error) if error.kind() == ErrorKind::NotFound)
    {
        return Err(invalid());
    }
    for (name, suffix) in PRIVATE_PATHS {
        let path = root.join(suffix);
        if std::env::var_os(name).as_deref() != Some(path.as_os_str())
            || !private_metadata(&path)?.is_dir()
        {
            return Err(invalid());
        }
    }
    let xauthority = root.join("Xauthority");
    let authority_meta = private_metadata(&xauthority)?;
    let witness = root.join("display");
    let witness_meta = private_metadata(&witness)?;
    if std::env::var_os("XAUTHORITY").as_deref() != Some(xauthority.as_os_str())
        || !authority_meta.is_file()
        || !(32..=128).contains(&authority_meta.len())
        || !witness_meta.is_file()
        || !(2..=10).contains(&witness_meta.len())
        || std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var_os("WAYLAND_SOCKET").is_some()
        || std::env::var("DBUS_SESSION_BUS_ADDRESS").ok().as_deref()
            != Some(format!("unix:path={}", root.join("no-session-bus").display()).as_str())
    {
        return Err(invalid());
    }
    let display = std::env::var("DISPLAY").map_err(|_| invalid())?;
    let digits = display.strip_prefix(':').ok_or_else(invalid)?;
    if digits.is_empty()
        || !digits.bytes().all(|byte| byte.is_ascii_digit())
        || std::fs::read_to_string(witness)? != display
    {
        return Err(invalid());
    }
    let clip = root.join("fixture.mp4");
    let meta = private_metadata(&clip)?;
    if !meta.is_file() || !(1..=1_048_576).contains(&meta.len()) {
        return Err(invalid());
    }
    Ok(clip)
}

#[derive(Debug)]
struct EmptyCatalog;

impl DeviceCatalog for EmptyCatalog {
    fn list(&self) -> DeviceList {
        DeviceList::default()
    }
}

struct NoPhysicalAudio;

impl AudioOutput for NoPhysicalAudio {
    fn open(&self) -> Result<Box<dyn AudioSink>, PlaybackError> {
        // This is intentionally a picture-only check. Playback opens a sink
        // before decoding AAC, so this does not exercise the audio flow.
        Err(PlaybackError::Device(
            "disabled in the visual QA scenario".into(),
        ))
    }
}

pub fn boot(
    config: AppConfig,
    launch: DesktopLaunch,
    theme_override: Option<ThemeMode>,
    clip: &Path,
) -> (AppState, Task<Message>) {
    let audio = AudioDevices::new(AudioRouter::new(Arc::new(EmptyCatalog)));
    let playback = PlaybackEngine::new(
        Box::new(FfmpegDecoder::default()),
        Box::new(NoPhysicalAudio),
    );
    let (mut state, boot) =
        AppState::boot_desktop_with_audio(config, launch, theme_override, Some((audio, playback)));
    state.qa_media_window = true;
    let chat = ChatId::from(demo_seed::CHAT_CLARA);
    let selected = state.update(Message::SelectChat(chat.clone()));
    let mut installed = None;
    let (mut messages, has_more) = state
        .demo_store
        .as_ref()
        .expect("demo only")
        .initial_page(&chat);
    for row in &mut messages {
        if let MessageContent::Media { attachment, .. } = &mut row.content
            && attachment.kind == MediaKind::Video
        {
            attachment.local_path = Some(clip.to_path_buf());
            attachment.thumbnail = None;
            attachment.thumb_path = None;
            attachment.download_state = MediaDownloadState::Ready;
            attachment.width = Some(320);
            attachment.height = Some(192);
            attachment.duration_secs = Some(8);
            installed = Some(row.id.clone());
            break;
        }
    }
    let marker = installed.expect("QA fixture message exists in the demo seed");
    state.with_chat_window(|window| {
        window.load_page(&chat, messages, has_more, false);
    });
    let open = Task::perform(
        async { tokio::time::sleep(Duration::from_millis(1_750)).await },
        move |()| Message::Video(VideoAction::Open(marker.clone())),
    );
    (state, Task::batch([boot, selected, open]))
}

pub fn show_witness(state: &AppState) -> bool {
    state.qa_media_window
        && state.video.is_none()
        && state
            .active_chat_id
            .as_ref()
            .is_some_and(|chat| chat.as_str() == demo_seed::CHAT_CLARA)
        && state.messages.iter().any(|row| {
            matches!(
                &row.content,
                MessageContent::Media { attachment, .. }
                    if attachment.local_path.as_deref()
                        .and_then(Path::file_name) == Some(OsStr::new("fixture.mp4"))
            )
        })
}

/// Positive pixel witness only above the restored synthetic chat, never over
/// the video dialog. X11 captures must observe both halves on the same client.
pub fn witness(body: Element<'_, Message>) -> Element<'_, Message> {
    let strip = |color| {
        container(space().width(Length::Fill).height(Length::Fixed(28.0)))
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: Some(Background::Color(color)),
                ..Default::default()
            })
    };
    column![
        row![
            strip(Color::from_rgb8(255, 180, 0)),
            strip(Color::from_rgb8(166, 23, 216)),
        ],
        body,
    ]
    .into()
}
