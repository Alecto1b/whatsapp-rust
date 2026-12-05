use super::root;
use super::test_support::demo_state_with;
use crate::backend::playback::PlaybackSpeed;
use crate::backend::test_support::temp_dir;
use crate::backend::video::VideoFrame;
use crate::model::{AuthState, ChatId, NavTab, ThemeMode};
use crate::state::demo_seed::{CHAT_CLARA, CHAT_RUST_CORE};
use crate::state::playback::PlaybackState;
use crate::state::video::{VideoPicture, VideoViewer};
use crate::state::{AppState, Message};
use crate::theme::UI_FONT;
use iced_test::Simulator;
use image::imageops::{self, FilterType};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, thiserror::Error)]
enum ParityError {
    #[error("snapshot failed: {0}")]
    Snapshot(#[from] iced_test::Error),
    #[error("image failed: {0}")]
    Image(#[from] image::ImageError),
    #[error("io failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("simulator wrote no png")]
    MissingSnapshot,
}

const SIMULATOR_SCALE: u32 = 2;

fn color_bars(width: u32, height: u32) -> VideoFrame {
    const BARS: [[u8; 4]; 7] = [
        [192, 192, 192, 255],
        [192, 192, 0, 255],
        [0, 192, 192, 255],
        [0, 192, 0, 255],
        [192, 0, 192, 255],
        [192, 0, 0, 255],
        [0, 0, 192, 255],
    ];
    let rgba: Vec<u8> = (0..height)
        .flat_map(|_| (0..width).flat_map(|x| BARS[(x * 7 / width) as usize]))
        .collect();
    VideoFrame {
        width,
        height,
        rgba: rgba.into(),
        position_ms: 11_000,
    }
}

fn render_png(state: &AppState, pixel_size: (u32, u32), path: &Path) -> Result<(), ParityError> {
    let (width, height) = pixel_size;
    let mut simulator = Simulator::with_size(
        iced::Settings {
            default_font: UI_FONT,
            ..Default::default()
        },
        (width as f32, height as f32),
        root(state),
    );
    let snapshot = simulator.snapshot(&state.theme())?;

    let scratch = temp_dir("parity_scratch");
    snapshot.matches_image(scratch.join("frame"))?;
    let frame = std::fs::read_dir(&scratch)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|candidate| candidate.extension().is_some_and(|ext| ext == "png"))
        .ok_or(ParityError::MissingSnapshot)?;
    let rendered = image::open(&frame)?.to_rgba8();
    std::fs::remove_dir_all(&scratch)?;

    debug_assert_eq!(
        rendered.dimensions(),
        (width * SIMULATOR_SCALE, height * SIMULATOR_SCALE)
    );
    imageops::resize(&rendered, width, height, FilterType::Lanczos3).save(path)?;
    Ok(())
}

fn sized_demo_state(
    label: &str,
    theme: ThemeMode,
    select_chat: bool,
    pixel_size: (u32, u32),
) -> AppState {
    let mut state = demo_state_with(label, theme, select_chat);
    let _ = state.update(Message::WindowResized(
        pixel_size.0 as f32,
        pixel_size.1 as f32,
    ));
    state
}

#[test]
fn render_png_writes_expected_dimensions() {
    let size = (800, 600);
    let dir = temp_dir("parity_dims");
    let path = dir.join("shell.png");
    let state = sized_demo_state("parity_dims_state", ThemeMode::Dark, false, size);

    render_png(&state, size, &path).expect("render");

    let image = image::open(&path).expect("decode").to_rgba8();
    assert_eq!(image.dimensions(), size);
    let first = image.pixels().next().expect("pixel");
    assert!(image.pixels().any(|pixel| pixel != first));
}

#[test]
#[ignore = "writes reference PNGs to $WA_PARITY_DIR"]
fn render_parity_snapshots() {
    let Some(dir) = std::env::var_os("WA_PARITY_DIR") else {
        eprintln!("WA_PARITY_DIR is unset, skipping parity snapshots");
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("create output dir");
    let size = (1440, 900);
    let cases = [
        ("shell", false, "dark", ThemeMode::Dark),
        ("shell", false, "light", ThemeMode::Light),
        ("bubbles", true, "dark", ThemeMode::Dark),
        ("bubbles", true, "light", ThemeMode::Light),
    ];
    for (name, select_chat, theme_name, theme) in cases {
        let state = sized_demo_state("parity_snapshots", theme, select_chat, size);
        let path = dir.join(format!("{name}_{}x{}_{theme_name}.png", size.0, size.1));
        render_png(&state, size, &path).expect("render");
    }

    let mut loading_state = sized_demo_state("parity_history_loading", ThemeMode::Dark, true, size);
    loading_state.loading_older_messages = true;
    loading_state.messages.truncate(6);
    loading_state.spinner_frame = 3;
    let path = dir.join(format!("history_loading_{}x{}_dark.png", size.0, size.1));
    render_png(&loading_state, size, &path).expect("render");

    let mut status_state = sized_demo_state("parity_status", ThemeMode::Dark, false, size);
    let _ = status_state.update(Message::SelectNavTab(NavTab::Status));
    let path = dir.join(format!("status_{}x{}_dark.png", size.0, size.1));
    render_png(&status_state, size, &path).expect("render");

    let mut voice_state = sized_demo_state("parity_voice", ThemeMode::Dark, false, size);
    let _ = voice_state.update(Message::SelectChat(ChatId::from(CHAT_RUST_CORE)));
    if let Some(note) = voice_state
        .messages
        .iter_mut()
        .find(|m| m.id.as_ref() == "rc-t-04")
    {
        note.from_me = true;
    }
    voice_state.playback = Some(PlaybackState {
        message_id: Arc::from("rc-t-04"),
        chat_id: ChatId::from(CHAT_RUST_CORE),
        from_me: true,
        path: PathBuf::from("/tmp/wa-parity-voice.ogg"),
        position_ms: 16_000,
        duration_ms: 42_000,
        speed: PlaybackSpeed::X1_5,
        playing: true,
    });
    let path = dir.join(format!("voice_playing_{}x{}_dark.png", size.0, size.1));
    render_png(&voice_state, size, &path).expect("render");

    let mut video_state = sized_demo_state("parity_video", ThemeMode::Dark, false, size);
    let _ = video_state.update(Message::SelectChat(ChatId::from(CHAT_CLARA)));
    video_state.video = Some(VideoViewer::preview(
        "Clara Reyes",
        VideoPicture::from(color_bars(640, 360)),
        11_000,
        29_000,
    ));
    let path = dir.join(format!("video_viewer_{}x{}_dark.png", size.0, size.1));
    render_png(&video_state, size, &path).expect("render");

    let offline_cases = [
        (
            "disconnected",
            AuthState::Disconnected {
                reason: String::new(),
            },
        ),
        (
            "syncing",
            AuthState::Syncing {
                progress: 42,
                label: String::new(),
            },
        ),
    ];
    for (name, auth) in offline_cases {
        let mut state = sized_demo_state("parity_offline", ThemeMode::Dark, false, size);
        state.auth = auth;
        let path = dir.join(format!("{name}_{}x{}_dark.png", size.0, size.1));
        render_png(&state, size, &path).expect("render");
    }
}
