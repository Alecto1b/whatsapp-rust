use super::root;
use super::test_support::demo_state_with;
use crate::backend::audio_devices::fake::FakeCatalog;
use crate::backend::audio_devices::{AudioRouter, DeviceId, DeviceKind};
use crate::backend::inline_thumbnail::{InlineThumbnail, LinkThumbnail};
use crate::backend::playback::PlaybackSpeed;
use crate::backend::test_support::temp_dir;
use crate::backend::video::VideoFrame;
use crate::model::{
    AccountKind, AuthState, BackendEvent, ChatFilter, ChatId, HubTab, LinkPreview, MediaAttachment,
    MediaBadge, MediaDownloadState, MediaKind, MessageContent, NavTab, Popup, QuotedMessage,
    ReceiptStatus, RightDrawerMode, SendAs, ThemeMode, UiMessage,
};
use crate::state::attach_preview::{PreviewAction, read_items};
use crate::state::audio_devices::AudioDeviceAction;
use crate::state::calls::CallsMessage;
use crate::state::demo_seed::{CHAT_CLARA, CHAT_MAYA, CHAT_RUST_CORE};
use crate::state::media_hub::HubAction;
use crate::state::media_viewer::{ViewerAction, ViewerSource};
use crate::state::motion::MotionAction;
use crate::state::playback::PlaybackState;
use crate::state::video::{VideoPicture, VideoViewer};
use crate::state::{AppState, Message};
use crate::theme::{UI_FONT, UI_FONT_FILES};
use iced_test::Simulator;
use image::imageops::{self, FilterType};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, thiserror::Error)]
pub(super) enum ParityError {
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

fn document_attachment(name: &str, mime: &str, bytes: u64) -> MediaAttachment {
    MediaAttachment {
        kind: MediaKind::Document,
        mime_type: mime.to_string(),
        file_name: Some(name.to_string()),
        file_size_bytes: Some(bytes),
        duration_secs: None,
        width: None,
        height: None,
        waveform: Vec::new(),
        local_path: None,
        thumb_path: None,
        thumbnail: None,
        download_state: MediaDownloadState::Ready,
        direct_path: None,
        media_key: None,
        file_sha256: None,
        file_enc_sha256: None,
        view_once: false,
        album_parent: None,
    }
}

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

fn render_settings() -> iced::Settings {
    iced::Settings {
        default_font: UI_FONT,
        fonts: UI_FONT_FILES.into_iter().map(Into::into).collect(),
        ..Default::default()
    }
}

pub(super) fn render_png(
    state: &AppState,
    pixel_size: (u32, u32),
    path: &Path,
) -> Result<(), ParityError> {
    // The wgpu renderer decodes images on a worker thread, so the first frame
    // can draw them at zero size.
    const IMAGE_DECODE_WAIT: std::time::Duration = std::time::Duration::from_millis(300);
    let (width, height) = pixel_size;
    let mut simulator = Simulator::with_size(
        render_settings(),
        (width as f32, height as f32),
        root(state),
    );
    let _ = simulator.snapshot(&state.theme())?;
    std::thread::sleep(IMAGE_DECODE_WAIT);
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

pub(super) fn sized_demo_state(
    label: &str,
    theme: ThemeMode,
    select_chat: bool,
    pixel_size: (u32, u32),
) -> AppState {
    let mut state = demo_state_with(label, theme, select_chat);
    let _ = state.update(Message::Motion(MotionAction::SetReduced(true)));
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
#[ignore = "writes search drawer PNGs to $WA_PARITY_DIR"]
fn render_search_drawer_snapshots() {
    let Some(dir) = std::env::var_os("WA_PARITY_DIR") else {
        eprintln!("WA_PARITY_DIR is unset, skipping search drawer snapshots");
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("create output dir");
    let size = (1363, 936);
    for (name, theme) in [("light", ThemeMode::Light), ("dark", ThemeMode::Dark)] {
        let mut state = sized_demo_state("parity_search_drawer", theme, true, size);
        let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::SearchInChat));
        assert_eq!(state.right_drawer, RightDrawerMode::SearchInChat);
        let path = dir.join(format!("search_drawer_{}x{}_{name}.png", size.0, size.1));
        render_png(&state, size, &path).expect("render search drawer");
    }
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
    if let Some(first) = status_state.statuses.first().map(|s| s.id.clone()) {
        let _ = status_state.update(Message::SelectStatus(first));
        let _ = status_state.update(Message::StatusReplyChanged("Looks great".to_string()));
        let path = dir.join(format!("status_reply_{}x{}_dark.png", size.0, size.1));
        render_png(&status_state, size, &path).expect("render");
    }

    let mut draft_state = sized_demo_state("parity_draft", ThemeMode::Dark, true, size);
    let open_chat = draft_state.active_chat_id.clone();
    let _ = draft_state.update(Message::SelectChat(ChatId::from(
        crate::state::demo_seed::CHAT_OWEN,
    )));
    draft_state.type_draft("Bring the spare cable tomorrow");
    if let Some(chat) = open_chat {
        let _ = draft_state.update(Message::SelectChat(chat));
    }
    let path = dir.join(format!("draft_{}x{}_dark.png", size.0, size.1));
    render_png(&draft_state, size, &path).expect("render");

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

    let mut document_state = sized_demo_state("parity_document", ThemeMode::Dark, true, size);
    let sent = document_state.messages.len().saturating_sub(1);
    for (index, name, mime, bytes) in [
        (sent, "receipt.jpeg", "image/jpeg", 96_256),
        (
            sent.saturating_sub(1),
            "budget.pdf",
            "application/pdf",
            428_032,
        ),
    ] {
        if let Some(message) = document_state.messages.get_mut(index) {
            message.from_me = index == sent;
            message.content = MessageContent::Media {
                attachment: Box::new(document_attachment(name, mime, bytes)),
                caption: None,
            };
        }
    }
    let path = dir.join(format!("document_{}x{}_dark.png", size.0, size.1));
    render_png(&document_state, size, &path).expect("render");

    let thumb = dir.join("quote_thumb.png");
    let bars = color_bars(120, 160);
    image::RgbaImage::from_raw(bars.width, bars.height, bars.rgba.to_vec())
        .expect("thumb pixels")
        .save(&thumb)
        .expect("save thumb");
    let mut reply_state = sized_demo_state("parity_reply", ThemeMode::Dark, false, size);
    let _ = reply_state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
    let start = reply_state.messages.len().saturating_sub(4);
    if let [original, to_document, to_contact, to_text] = &mut reply_state.messages[start..] {
        let quoted = |message_id: &Arc<str>, preview: &str, media_badge| {
            Some(QuotedMessage {
                message_id: Arc::clone(message_id),
                sender_name: Arc::from("Maya Lin"),
                sender_color_idx: 2,
                preview: preview.to_string(),
                media_badge,
                sender_jid: None,
                origin_chat: None,
            })
        };
        let mut attachment = document_attachment("invoice.pdf", "application/pdf", 96_256);
        attachment.thumb_path = Some(thumb.clone());
        original.content = MessageContent::Media {
            attachment: Box::new(attachment),
            caption: None,
        };
        to_document.quoted = quoted(&original.id, "invoice.pdf", Some(MediaBadge::Document));
        to_document.content = MessageContent::Text("Here is the signed copy".to_string());
        to_contact.quoted = quoted(&to_document.id, "Jordan Vale", Some(MediaBadge::Contact));
        to_contact.content = MessageContent::Text("Saved".to_string());
        to_text.quoted = quoted(
            &to_contact.id,
            "The venue opens at nine, so bring the printed list and meet me by the side entrance",
            None,
        );
        to_text.content = MessageContent::Text("ok".to_string());
        for reply in [to_document, to_contact, to_text] {
            reply.from_me = true;
        }
    }
    let path = dir.join(format!("reply_{}x{}_dark.png", size.0, size.1));
    render_png(&reply_state, size, &path).expect("render");

    let mut upload_state = sized_demo_state("parity_upload", ThemeMode::Dark, true, size);
    let start = upload_state.messages.len().saturating_sub(3);
    for (offset, message) in upload_state.messages[start..].iter_mut().enumerate() {
        let mut attachment = match offset {
            1 => document_attachment("budget.pdf", "application/pdf", 428_032),
            _ => MediaAttachment {
                kind: MediaKind::Image,
                width: Some(120),
                height: Some(160),
                ..document_attachment("bars.png", "image/png", 4_096)
            },
        };
        attachment.local_path = Some(thumb.clone());
        message.from_me = true;
        message.receipt = match offset {
            0 => ReceiptStatus::Pending,
            _ => ReceiptStatus::Failed,
        };
        message.content = MessageContent::Media {
            attachment: Box::new(attachment),
            caption: None,
        };
    }
    let path = dir.join(format!("upload_{}x{}_dark.png", size.0, size.1));
    render_png(&upload_state, size, &path).expect("render");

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
    attach_preview_snapshots(&dir, size);
}

fn gradient(path: &Path, (width, height): (u32, u32), top: [u8; 3], bottom: [u8; 3]) {
    gradient_image((width, height), top, bottom)
        .save(path)
        .expect("write gradient");
}

fn gradient_image((width, height): (u32, u32), top: [u8; 3], bottom: [u8; 3]) -> image::RgbImage {
    let mix = |y: u32, channel: usize| {
        let t = y as f32 / height.max(1) as f32;
        (f32::from(top[channel]) * (1.0 - t) + f32::from(bottom[channel]) * t) as u8
    };
    image::RgbImage::from_fn(width, height, |_, y| {
        image::Rgb([mix(y, 0), mix(y, 1), mix(y, 2)])
    })
}

/// Media, documents and links spread over three chats and four date groups.
fn share_across_chats(state: &mut AppState, files: &Path) {
    const DAY: i64 = 86_400;
    let now = wacore::time::now_secs();
    let picture = |index: usize| {
        let path = files.join(format!("hub-{index}.png"));
        let shade = 0x30 + 0x18 * index as u8;
        gradient(&path, (400, 400), [shade, 0x7b, 0xd5], [0x00, 0xd2, shade]);
        path
    };
    let media =
        |name: &str, path: PathBuf, kind: MediaKind, caption: Option<&str>| MessageContent::Media {
            attachment: Box::new(MediaAttachment {
                kind,
                local_path: Some(path),
                duration_secs: (kind == MediaKind::Video).then_some(29),
                ..document_attachment(name, "image/png", 48_128)
            }),
            caption: caption.map(ToOwned::to_owned),
        };
    let document = |name: &str, bytes: u64, caption: Option<&str>| MessageContent::Media {
        attachment: Box::new(document_attachment(name, "application/pdf", bytes)),
        caption: caption.map(ToOwned::to_owned),
    };
    let link = |url: &str, title: &str| MessageContent::Link {
        text: format!("Worth a read {url}"),
        preview: Box::new(LinkPreview {
            url: url.to_string(),
            title: Some(title.to_string()),
            description: None,
            thumbnail: None,
        }),
    };
    let photos = (0..8).map(|index| {
        let age = [0, 0, 0, 1, 1, 4, 5, 70][index];
        let kind = if index == 2 {
            MediaKind::Video
        } else {
            MediaKind::Image
        };
        let chat = [CHAT_MAYA, CHAT_RUST_CORE, CHAT_CLARA][index % 3];
        (
            chat,
            age,
            media("photo.png", picture(index), kind, Some("Ridge at sunrise")),
        )
    });
    let others = [
        (
            CHAT_MAYA,
            0,
            document("release-plan.pdf", 245_760, Some("Plan for the release")),
        ),
        (CHAT_RUST_CORE, 1, document("benchmarks.csv", 18_432, None)),
        (
            CHAT_CLARA,
            40,
            document("floor-plan.pdf", 1_572_864, Some("Second draft")),
        ),
        (
            CHAT_RUST_CORE,
            0,
            link("https://www.example.com/protocol", "Notes on the protocol"),
        ),
        (
            CHAT_MAYA,
            3,
            MessageContent::Text("Recipe at www.example.org/soup".to_string()),
        ),
        (
            CHAT_CLARA,
            45,
            link("https://example.net/tickets", "Train tickets"),
        ),
    ];
    for (index, (chat, age, content)) in photos.chain(others).enumerate() {
        let from_me = index % 4 == 3;
        state.share_in_demo_chat(UiMessage {
            id: Arc::from(format!("hub-{index}")),
            chat_id: ChatId::from(chat),
            sender_jid: Arc::from("15550100001@s.whatsapp.net"),
            sender_name: Arc::from(if from_me { "You" } else { "Maya" }),
            sender_color_idx: 2,
            from_me,
            timestamp: now - age * DAY - index as i64,
            content,
            receipt: ReceiptStatus::Read,
            is_edited: false,
            is_starred: false,
            is_forwarded: false,
            quoted: None,
            reactions: Vec::new(),
        });
    }
}

#[test]
#[ignore = "writes reference PNGs to $WA_PARITY_DIR"]
fn render_media_hub_snapshots() {
    let Some(dir) = std::env::var_os("WA_PARITY_DIR") else {
        eprintln!("WA_PARITY_DIR is unset, skipping parity snapshots");
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("create output dir");
    let files = temp_dir("parity_hub_files");
    let size = (1440, 900);
    for (theme_name, theme) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
        let mut state = sized_demo_state("parity_hub", theme, true, size);
        share_across_chats(&mut state, &files);
        let hub = |action| Message::MediaHub(action);
        let scenes = [
            ("media", vec![hub(HubAction::Open)]),
            ("docs", vec![hub(HubAction::SelectTab(HubTab::Docs))]),
            ("links", vec![hub(HubAction::SelectTab(HubTab::Links))]),
            (
                "links-menu",
                vec![Message::TogglePopup(Popup::MediaHubSort)],
            ),
            (
                "search",
                vec![
                    Message::ClosePopup,
                    hub(HubAction::SelectTab(HubTab::Docs)),
                    hub(HubAction::OpenSearch),
                    hub(HubAction::SearchInput("plan".to_string())),
                ],
            ),
            (
                "empty",
                vec![hub(HubAction::SearchInput("nothing like it".to_string()))],
            ),
        ];
        for (scene, messages) in scenes {
            for message in messages {
                let _ = state.update(message);
            }
            state.finish_hub_typing();
            render_png(
                &state,
                size,
                &dir.join(format!("hub-{scene}-{theme_name}.png")),
            )
            .expect("render");
        }
    }
}

#[test]
#[ignore = "writes reference PNGs to $WA_PARITY_DIR"]
fn render_media_frame_snapshots() {
    let Some(dir) = std::env::var_os("WA_PARITY_DIR") else {
        eprintln!("WA_PARITY_DIR is unset, skipping parity snapshots");
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("create output dir");
    let files = temp_dir("parity_media_files");
    let landscape = files.join("landscape.png");
    gradient(
        &landscape,
        (1200, 800),
        [0x3a, 0x7b, 0xd5],
        [0x00, 0xd2, 0xff],
    );
    let portrait = files.join("portrait.png");
    gradient(
        &portrait,
        (600, 900),
        [0xf7, 0x97, 0x1e],
        [0xff, 0xd2, 0x00],
    );
    let mut jpeg = Vec::new();
    gradient_image((100, 56), [0x6b, 0x8e, 0x23], [0x22, 0x44, 0x88])
        .write_to(
            &mut std::io::Cursor::new(&mut jpeg),
            image::ImageFormat::Jpeg,
        )
        .expect("encode thumbnail");
    let size = (1440, 900);
    for (theme_name, theme) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
        let mut state = sized_demo_state("parity_media", theme, false, size);
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
        let start = state.messages.len().saturating_sub(4);
        let photo = |path: &Path, (width, height): (u32, u32)| MediaAttachment {
            kind: MediaKind::Image,
            width: Some(width),
            height: Some(height),
            local_path: Some(path.to_path_buf()),
            ..document_attachment("photo.png", "image/png", 48_128)
        };
        if let [captioned, tall, remote, quoting] = &mut state.messages[start..] {
            captioned.from_me = false;
            captioned.quoted = None;
            captioned.content = MessageContent::Media {
                attachment: Box::new(photo(&landscape, (1200, 800))),
                caption: Some("Ridge at sunrise, the light was unreal".to_string()),
            };
            tall.from_me = true;
            tall.quoted = None;
            tall.receipt = ReceiptStatus::Read;
            tall.content = MessageContent::Media {
                attachment: Box::new(photo(&portrait, (600, 900))),
                caption: None,
            };
            remote.from_me = false;
            remote.quoted = None;
            remote.content = MessageContent::Media {
                attachment: Box::new(MediaAttachment {
                    kind: MediaKind::Video,
                    width: Some(1920),
                    height: Some(1080),
                    duration_secs: Some(42),
                    file_size_bytes: Some(5_872_025),
                    thumbnail: InlineThumbnail::from_jpeg(&jpeg),
                    download_state: MediaDownloadState::RemoteAvailable,
                    ..document_attachment("clip.mp4", "video/mp4", 5_872_025)
                }),
                caption: None,
            };
            quoting.from_me = true;
            quoting.receipt = ReceiptStatus::Delivered;
            quoting.quoted = Some(QuotedMessage {
                message_id: Arc::clone(&captioned.id),
                sender_name: Arc::from("Maya Lin"),
                sender_color_idx: 2,
                preview: "Ridge at sunrise, the light was unreal".to_string(),
                media_badge: Some(MediaBadge::Image),
                sender_jid: None,
                origin_chat: None,
            });
            quoting.content = MessageContent::Media {
                attachment: Box::new(photo(&landscape, (1200, 800))),
                caption: Some("Same spot, an hour later".to_string()),
            };
        }
        let path = dir.join(format!("media_{}x{}_{theme_name}.png", size.0, size.1));
        render_png(&state, size, &path).expect("render");
        let captioned_id = Arc::clone(&state.messages[start].id);
        let _ = state.update(Message::MediaViewer(ViewerAction::Open {
            message_id: captioned_id,
            source: ViewerSource::Chat,
        }));
        let path = dir.join(format!("viewer_{}x{}_{theme_name}.png", size.0, size.1));
        render_png(&state, size, &path).expect("render");
        let _ = state.update(Message::MediaViewer(ViewerAction::ToggleZoom));
        let path = dir.join(format!(
            "viewer_zoomed_{}x{}_{theme_name}.png",
            size.0, size.1
        ));
        render_png(&state, size, &path).expect("render");
        let _ = state.update(Message::MediaViewer(ViewerAction::Step(2)));
        let path = dir.join(format!(
            "viewer_video_{}x{}_{theme_name}.png",
            size.0, size.1
        ));
        render_png(&state, size, &path).expect("render");

        let mut state = sized_demo_state("parity_view_once", theme, false, size);
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
        let start = state.messages.len().saturating_sub(3);
        let receipts = [
            (MediaKind::Image, ReceiptStatus::Delivered),
            (MediaKind::Video, ReceiptStatus::Played),
            (MediaKind::Image, ReceiptStatus::Pending),
        ];
        for (message, (kind, receipt)) in state.messages[start..].iter_mut().zip(receipts) {
            message.from_me = true;
            message.quoted = None;
            message.receipt = receipt;
            message.content = MessageContent::Media {
                attachment: Box::new(MediaAttachment {
                    kind,
                    view_once: true,
                    local_path: Some(landscape.clone()),
                    ..document_attachment("once.png", "image/png", 48_128)
                }),
                caption: None,
            };
        }
        let path = dir.join(format!(
            "view_once_bubbles_{}x{}_{theme_name}.png",
            size.0, size.1
        ));
        render_png(&state, size, &path).expect("render");
    }
    album_snapshots(&dir, &files, size);
}

fn album_snapshots(dir: &Path, files: &Path, size: (u32, u32)) {
    let colors = [
        ([0x3a, 0x7b, 0xd5], [0x00, 0xd2, 0xff]),
        ([0xf7, 0x97, 0x1e], [0xff, 0xd2, 0x00]),
        ([0x8e, 0x2d, 0xe2], [0x4a, 0x00, 0xe0]),
        ([0x11, 0x99, 0x8e], [0x38, 0xef, 0x7d]),
        ([0xee, 0x09, 0x79], [0xff, 0x6a, 0x00]),
        ([0x20, 0x2c, 0x3a], [0x5d, 0x7a, 0x9b]),
    ];
    let paths: Vec<PathBuf> = colors
        .iter()
        .enumerate()
        .map(|(n, (top, bottom))| {
            let path = files.join(format!("album_{n}.png"));
            gradient(&path, (800, 600), *top, *bottom);
            path
        })
        .collect();
    let album_photo = |path: &Path| MessageContent::Media {
        attachment: Box::new(MediaAttachment {
            kind: MediaKind::Image,
            width: Some(800),
            height: Some(600),
            local_path: Some(path.to_path_buf()),
            ..document_attachment("album.png", "image/png", 48_128)
        }),
        caption: None,
    };
    for (theme_name, theme) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
        let mut state = sized_demo_state("parity_album", theme, false, size);
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
        state.unread_divider = None;
        let start = state.messages.len().saturating_sub(paths.len() + 4);
        let first_at = state.messages[start].timestamp;
        let peer = state.messages[start..]
            .iter()
            .find(|msg| !msg.from_me)
            .map(|msg| Arc::clone(&msg.sender_jid));
        let me: Arc<str> = state
            .messages
            .iter()
            .find(|msg| msg.from_me)
            .map_or_else(|| Arc::from("me"), |msg| Arc::clone(&msg.sender_jid));
        let (incoming, outgoing) = state.messages[start..].split_at_mut(paths.len());
        for (n, (msg, path)) in incoming.iter_mut().zip(&paths).enumerate() {
            msg.from_me = false;
            if let Some(peer) = &peer {
                msg.sender_jid = Arc::clone(peer);
            }
            msg.quoted = None;
            msg.timestamp = first_at + n as i64;
            msg.content = album_photo(path);
        }
        for (n, (msg, path)) in outgoing.iter_mut().zip(&paths).enumerate() {
            msg.from_me = true;
            msg.sender_jid = Arc::clone(&me);
            msg.quoted = None;
            msg.receipt = ReceiptStatus::Read;
            msg.timestamp = first_at + 60 + n as i64;
            msg.content = album_photo(path);
        }
        let path = dir.join(format!("album_{}x{}_{theme_name}.png", size.0, size.1));
        render_png(&state, size, &path).expect("render");
    }
}

#[test]
#[ignore = "writes parity PNGs to $WA_PARITY_DIR"]
fn render_link_preview_snapshots() {
    let Some(dir) = std::env::var_os("WA_PARITY_DIR") else {
        eprintln!("WA_PARITY_DIR is unset, skipping parity snapshots");
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("create output dir");
    let mut jpeg = Vec::new();
    gradient_image((100, 100), [0x2e, 0x5c, 0x3a], [0x78, 0xaa, 0xe6])
        .write_to(
            &mut std::io::Cursor::new(&mut jpeg),
            image::ImageFormat::Jpeg,
        )
        .expect("encode thumbnail");
    let link = |thumbnail: bool| LinkPreview {
        url: "https://blog.example.com/posts/ridge-loop".to_string(),
        title: Some("Ridge loop: a 64 km gravel route with 1,100 m of climbing".to_string()),
        description: Some(
            "Route notes, water stops and the best place for coffee halfway".to_string(),
        ),
        thumbnail: thumbnail.then(|| LinkThumbnail::from_jpeg(&jpeg)).flatten(),
    };
    let size = (1440, 900);
    for (theme_name, theme) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
        let mut state = sized_demo_state("parity_links", theme, false, size);
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
        let start = state.messages.len().saturating_sub(3);
        if let [incoming, outgoing, bare] = &mut state.messages[start..] {
            incoming.from_me = false;
            incoming.quoted = None;
            incoming.content = MessageContent::Link {
                text: "This is the route https://blog.example.com/posts/ridge-loop".to_string(),
                preview: Box::new(link(true)),
            };
            outgoing.from_me = true;
            outgoing.quoted = None;
            outgoing.receipt = ReceiptStatus::Read;
            outgoing.content = MessageContent::Link {
                text: "https://blog.example.com/posts/ridge-loop".to_string(),
                preview: Box::new(link(true)),
            };
            bare.from_me = false;
            bare.quoted = None;
            bare.content = MessageContent::Link {
                text: "No picture on this one https://blog.example.com/posts/ridge-loop"
                    .to_string(),
                preview: Box::new(link(false)),
            };
        }
        let path = dir.join(format!(
            "link_preview_{}x{}_{theme_name}.png",
            size.0, size.1
        ));
        render_png(&state, size, &path).expect("render");
    }
}

fn attach_preview_snapshots(dir: &Path, size: (u32, u32)) {
    let files = temp_dir("parity_preview_files");
    let photos = [
        (
            "landscape.png",
            (1200, 800),
            [0x3a, 0x7b, 0xd5],
            [0x00, 0xd2, 0xff],
        ),
        (
            "portrait.png",
            (600, 900),
            [0xf7, 0x97, 0x1e],
            [0xff, 0xd2, 0x00],
        ),
        (
            "square.png",
            (800, 800),
            [0x8e, 0x2d, 0xe2],
            [0x4a, 0x00, 0xe0],
        ),
    ];
    let photo_paths: Vec<PathBuf> = photos
        .iter()
        .map(|(name, dims, top, bottom)| {
            let path = files.join(name);
            gradient(&path, *dims, *top, *bottom);
            path
        })
        .collect();
    let pdf = files.join("notes.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n% test\n").expect("write pdf");

    let cases = [
        (
            "preview_photos",
            SendAs::Detect,
            photo_paths.clone(),
            vec![],
        ),
        (
            "preview_document",
            SendAs::Document,
            vec![pdf, files.join("landscape.png")],
            vec![],
        ),
        (
            "preview_discard",
            SendAs::Detect,
            vec![files.join("landscape.png")],
            vec![Message::AttachPreview(PreviewAction::Close)],
        ),
        (
            "preview_caption_emoji",
            SendAs::Detect,
            vec![files.join("landscape.png")],
            vec![Message::TogglePopup(Popup::CaptionEmoji)],
        ),
        (
            "preview_view_once_intro",
            SendAs::Detect,
            photo_paths.clone(),
            vec![Message::AttachPreview(PreviewAction::ToggleViewOnce)],
        ),
        (
            "preview_view_once",
            SendAs::Detect,
            photo_paths,
            vec![
                Message::AttachPreview(PreviewAction::ToggleViewOnce),
                Message::AttachPreview(PreviewAction::KeepEditing),
            ],
        ),
    ];
    for (name, send_as, paths, then) in cases {
        for (theme_name, theme) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
            let mut state = sized_demo_state("parity_preview", theme, true, size);
            let _ = state.update(Message::AttachPreview(PreviewAction::Loaded {
                chat_id: ChatId::from(CHAT_MAYA),
                send_as,
                items: read_items(paths.clone(), send_as),
            }));
            let _ = state.update(Message::AttachPreview(PreviewAction::Select(0)));
            for message in then.iter().cloned() {
                let _ = state.update(message);
            }
            let path = dir.join(format!("{name}_{}x{}_{theme_name}.png", size.0, size.1));
            render_png(&state, size, &path).expect("render");
        }
    }
}

#[test]
#[ignore = "writes reference PNGs to $WA_PARITY_DIR"]
fn render_parity_snapshots_timeline_cues() {
    let Some(dir) = std::env::var_os("WA_PARITY_DIR") else {
        eprintln!("WA_PARITY_DIR is unset, skipping parity snapshots");
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("create output dir");
    let size = (1440, 900);
    for (theme_name, theme) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
        let mut state = sized_demo_state("parity_jump_badge", theme, true, size);
        let _ = state.update(Message::TimelineScrolled(600.0));
        let template = state
            .messages
            .iter()
            .rfind(|m| !m.from_me)
            .cloned()
            .expect("incoming message");
        for (n, mentions_me) in [(1, false), (2, true), (3, false)] {
            let message = UiMessage {
                id: Arc::from(format!("parity-new-{n}")),
                ..template.clone()
            };
            let _ = state.update(Message::BackendEvent(Box::new(
                BackendEvent::MessageUpserted(Box::new(message.clone())),
            )));
            let _ = state.update(Message::BackendEvent(Box::new(
                BackendEvent::LiveMessageReceived {
                    message: Box::new(message),
                    mentions_me,
                },
            )));
        }
        let sensed: Vec<Message> = {
            let mut ui = Simulator::with_size(
                render_settings(),
                (size.0 as f32, size.1 as f32),
                root(&state),
            );
            ui.snapshot(&state.theme()).expect("redraw");
            ui.into_messages().collect()
        };
        for message in sensed {
            if matches!(message, Message::Timeline(_)) {
                let _ = state.update(message);
            }
        }
        let path = dir.join(format!(
            "timeline_cues_{}x{}_{theme_name}.png",
            size.0, size.1
        ));
        render_png(&state, size, &path).expect("render");
    }
}

#[test]
#[ignore = "writes reference PNGs to $WA_PARITY_DIR"]
fn render_notification_settings_snapshots() {
    use crate::model::SettingsPage;
    let Some(dir) = std::env::var_os("WA_PARITY_DIR") else {
        eprintln!("WA_PARITY_DIR is unset, skipping parity snapshots");
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("create output dir");
    let size = (1440, 900);
    for (theme_name, theme) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
        let mut state = sized_demo_state("parity_notification_settings", theme, false, size);
        let _ = state.update(Message::SelectNavTab(NavTab::Settings));
        let _ = state.update(Message::OpenSettingsPage(SettingsPage::Notifications));
        let path = dir.join(format!(
            "notifications_{}x{}_{theme_name}.png",
            size.0, size.1
        ));
        render_png(&state, size, &path).expect("render");
        state.account.notifications.messages = false;
        let path = dir.join(format!(
            "notifications_messages_off_{}x{}_{theme_name}.png",
            size.0, size.1
        ));
        render_png(&state, size, &path).expect("render");
    }
}

#[test]
#[ignore = "writes reference PNGs to $WA_PARITY_DIR"]
fn render_chats_settings_snapshots() {
    use crate::model::SettingsPage;
    use crate::state::chat_settings::ChatSettingsAction;
    let Some(dir) = std::env::var_os("WA_PARITY_DIR") else {
        eprintln!("WA_PARITY_DIR is unset, skipping parity snapshots");
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("create output dir");
    let size = (1440, 900);
    for (theme_name, theme) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
        let mut state = sized_demo_state("parity_chats_settings", theme, false, size);
        let _ = state.update(Message::SelectNavTab(NavTab::Settings));
        let shots = [
            ("settings_root", None),
            (
                "chats_settings",
                Some(Message::OpenSettingsPage(SettingsPage::Chats)),
            ),
            (
                "theme_dialog",
                Some(Message::ChatSettings(ChatSettingsAction::OpenTheme)),
            ),
            (
                "upload_quality",
                Some(Message::OpenSettingsPage(SettingsPage::MediaUploadQuality)),
            ),
        ];
        for (name, step) in shots {
            if name == "upload_quality" {
                let _ = state.update(Message::Chats(
                    crate::state::chats::ChatsAction::CloseDialog,
                ));
            }
            if let Some(step) = step {
                let _ = state.update(step);
            }
            let path = dir.join(format!("{name}_{}x{}_{theme_name}.png", size.0, size.1));
            render_png(&state, size, &path).expect("render");
        }
    }
}

#[test]
#[ignore = "writes reference PNGs to $WA_PARITY_DIR"]
fn render_new_chat_snapshots() {
    let Some(dir) = std::env::var_os("WA_PARITY_DIR") else {
        eprintln!("WA_PARITY_DIR is unset, skipping parity snapshots");
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("create output dir");
    let size = (1440, 900);
    for (theme_name, theme) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
        let mut state = sized_demo_state("parity_new_chat", theme, false, size);
        let _ = state.update(Message::SelectNavTab(NavTab::NewChat));
        state.library.contacts = vec![crate::backend::api::ContactEntry {
            jid: ChatId::from("15550100555@s.whatsapp.net"),
            name: Arc::from("Ada Quill"),
            phone: "+15550100555".to_string(),
            is_saved: true,
        }];
        let path = dir.join(format!("new_chat_{}x{}_{theme_name}.png", size.0, size.1));
        render_png(&state, size, &path).expect("render");
        let _ = state.update(Message::NewChatQueryChanged("+1 555 0100 999".to_string()));
        let path = dir.join(format!(
            "new_chat_number_{}x{}_{theme_name}.png",
            size.0, size.1
        ));
        render_png(&state, size, &path).expect("render");

        let mut state = sized_demo_state("parity_chat_timer", theme, true, size);
        let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));
        let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::Disappearing));
        let path = dir.join(format!("chat_timer_{}x{}_{theme_name}.png", size.0, size.1));
        render_png(&state, size, &path).expect("render");
        let mut locked = sized_demo_state("parity_chat_timer_locked", theme, true, size);
        let _ = locked.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));
        let _ = locked.update(Message::ToggleRightDrawer(RightDrawerMode::Disappearing));
        if let Some(details) = locked.active_details.as_mut() {
            details.can_change_settings = false;
        }
        let path = dir.join(format!(
            "chat_timer_locked_{}x{}_{theme_name}.png",
            size.0, size.1
        ));
        render_png(&locked, size, &path).expect("render");
        let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::Encryption));
        let path = dir.join(format!(
            "security_code_{}x{}_{theme_name}.png",
            size.0, size.1
        ));
        render_png(&state, size, &path).expect("render");

        let mut archived = sized_demo_state("parity_archived", theme, false, size);
        let _ = archived.update(Message::SelectNavTab(NavTab::Archived));
        archived.unarchive_chats = Some(false);
        let path = dir.join(format!("archived_{}x{}_{theme_name}.png", size.0, size.1));
        render_png(&archived, size, &path).expect("render");

        for (chat, name) in [(CHAT_MAYA, "contact"), (CHAT_RUST_CORE, "group")] {
            let mut info = sized_demo_state("parity_message_info", theme, false, size);
            let _ = info.update(Message::SelectChat(ChatId::from(chat)));
            let sent = info
                .messages
                .iter()
                .rev()
                .find(|message| crate::state::message_info::can_open_info(message))
                .map(|message| Arc::clone(&message.id));
            if let Some(id) = sent {
                let _ = info.update(Message::OpenMessageInfo(id));
            }
            let path = dir.join(format!(
                "message_info_{name}_{}x{}_{theme_name}.png",
                size.0, size.1
            ));
            render_png(&info, size, &path).expect("render");
        }
    }
}

#[test]
fn media_hub_crops_wide_and_portrait_thumbnails_to_square_tiles() {
    let files = temp_dir("hub_thumbnail_bounds");
    let size = (1440, 900);
    let cases = [((360, 120), [255, 0, 255]), ((120, 360), [0, 255, 0])];
    for theme in [ThemeMode::Dark, ThemeMode::Light] {
        let mut state = sized_demo_state("hub_thumbnail_bounds", theme, false, size);
        let now = wacore::time::now_secs();
        for (index, ((width, height), color)) in cases.into_iter().enumerate() {
            let path = files.join(format!("thumbnail-{index}.png"));
            image::RgbImage::from_fn(width, height, |x, y| {
                let long_axis = if width > height { x } else { y };
                image::Rgb(if (60..300).contains(&long_axis) {
                    color
                } else {
                    [0, 0, 0]
                })
            })
            .save(&path)
            .expect("write synthetic thumbnail");

            state.share_in_demo_chat(UiMessage {
                id: Arc::from(format!("bounds-{index}")),
                chat_id: ChatId::from(CHAT_MAYA),
                sender_jid: Arc::from(CHAT_MAYA),
                sender_name: Arc::from("Maya"),
                sender_color_idx: 0,
                from_me: false,
                timestamp: now - index as i64 * 86_400,
                content: MessageContent::Media {
                    attachment: Box::new(MediaAttachment {
                        kind: MediaKind::Image,
                        local_path: Some(path.clone()),
                        thumb_path: Some(path),
                        ..document_attachment("thumbnail.png", "image/png", 0)
                    }),
                    caption: None,
                },
                receipt: ReceiptStatus::Delivered,
                is_edited: false,
                is_starred: false,
                is_forwarded: false,
                quoted: None,
                reactions: Vec::new(),
            });
        }
        let _ = state.update(Message::MediaHub(HubAction::Open));
        let frame = files.join("hub-thumbnail-bounds.png");
        render_png(&state, size, &frame).expect("render hub");
        let pixels = image::open(frame).expect("read snapshot").to_rgb8();

        // The 1440px layout uses 219px tiles. Measure the solid center of
        // each thumbnail with room for edge resampling in the snapshot.
        for ((width, height), color) in cases {
            let (mut left, mut top, mut right, mut bottom, mut count) = (size.0, size.1, 0, 0, 0);
            for (x, y, pixel) in pixels.enumerate_pixels() {
                if pixel.0.iter().zip(color).all(|(a, b)| a.abs_diff(b) < 12) {
                    left = left.min(x);
                    top = top.min(y);
                    right = right.max(x + 1);
                    bottom = bottom.max(y + 1);
                    count += 1;
                }
            }
            let painted = (right.saturating_sub(left), bottom.saturating_sub(top));
            assert!(
                (215..=219).contains(&painted.0)
                    && (215..=219).contains(&painted.1)
                    && count >= 215 * 215,
                "{theme:?} {width}×{height} thumbnail painted {painted:?} with {count} colored pixels"
            );
        }
    }
    std::fs::remove_dir_all(files).expect("remove synthetic thumbnails and snapshot");
}

#[test]
#[ignore = "writes reference PNGs to $WA_PARITY_DIR"]
fn render_self_chat_photo_preview() {
    let Some(dir) = std::env::var_os("WA_PARITY_DIR") else {
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("create snapshot dir");
    let photo = temp_dir("self_chat_photo").join("photo.png");
    gradient(&photo, (600, 400), [0x3a, 0x7b, 0xd5], [0x00, 0xd2, 0xff]);
    for (theme_name, theme) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
        let size = (1440, 900);
        for self_chat in [false, true] {
            let mut state = sized_demo_state("self_chat_photo", theme, true, size);
            let normal = ChatId::from(CHAT_MAYA);
            let destination = if self_chat {
                let own = ChatId::from(crate::state::demo_seed::DEMO_SELF_JID);
                let chat = state
                    .chats
                    .iter_mut()
                    .find(|chat| chat.id == normal)
                    .unwrap();
                chat.id = own.clone();
                chat.title = Arc::from("Message yourself");
                own
            } else {
                normal
            };
            state.active_chat_id = Some(destination.clone());
            let _ = state.update(Message::AttachPreview(PreviewAction::Loaded {
                chat_id: destination,
                send_as: SendAs::Detect,
                items: read_items(vec![photo.clone()], SendAs::Detect),
            }));
            let kind = if self_chat { "self" } else { "normal" };
            render_png(&state, size, &dir.join(format!("{kind}-{theme_name}.png")))
                .expect("render");
        }
    }
}

#[test]
#[ignore = "writes reference PNGs to $WA_PARITY_DIR"]
fn render_voice_seek_snapshots() {
    let Some(dir) = std::env::var_os("WA_PARITY_DIR") else {
        eprintln!("WA_PARITY_DIR is unset, skipping parity snapshots");
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("create output dir");
    let size = (1440, 900);
    for (theme_name, theme) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
        let mut state = sized_demo_state("parity_voice_seek", theme, false, size);
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_RUST_CORE)));
        let mut received = state
            .messages
            .iter()
            .find(|m| m.id.as_ref() == "rc-t-04")
            .cloned()
            .expect("voice note");
        if let MessageContent::Media { attachment, .. } = &mut received.content {
            attachment.local_path = Some(PathBuf::from("/tmp/wa-parity-voice.ogg"));
        }
        let sent = UiMessage {
            id: Arc::from("parity-sent-voice"),
            from_me: true,
            ..received.clone()
        };
        if let Some(note) = state.messages.iter_mut().find(|m| m.id == received.id) {
            *note = received.clone();
        }
        let sent_id = Arc::clone(&sent.id);
        state.messages.push(sent);
        let _ = state.update(Message::SeekVoiceNote(received.id, 0.6));
        let _ = state.update(Message::SeekVoiceNote(sent_id, 0.3));

        let path = dir.join(format!("voice_seek_{}x{}_{theme_name}.png", size.0, size.1));
        render_png(&state, size, &path).expect("render");
    }
}

#[test]
#[ignore = "writes reference PNGs to $WA_PARITY_DIR"]
fn render_voice_recorder_snapshots() {
    use crate::backend::capture::fake::FakeLauncher;
    use crate::backend::capture::{ProcessLauncher, VoiceRecording, encode_draft};
    use crate::state::recording::{CaptureAction, VoiceState};

    let Some(dir) = std::env::var_os("WA_PARITY_DIR") else {
        eprintln!("WA_PARITY_DIR is unset, skipping parity snapshots");
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("create output dir");
    let size = (1440, 900);
    let speech: Vec<u8> = (0..96_000_i32)
        .map(|i| ((i / 800 % 7 + 1) * 3_000 * if i % 2 == 0 { 1 } else { -1 }) as i16)
        .flat_map(i16::to_le_bytes)
        .collect();
    let launcher: Arc<dyn ProcessLauncher> = Arc::new(FakeLauncher {
        pcm: speech,
        ..FakeLauncher::default()
    });
    for (theme_name, theme) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
        let mut state = sized_demo_state("parity_voice_recorder", theme, true, size);
        state.set_process_launcher(Arc::clone(&launcher));
        let _ = state.update(Message::Capture(CaptureAction::StartVoice));
        let path = dir.join(format!(
            "voice_recording_{}x{}_{theme_name}.png",
            size.0, size.1
        ));
        render_png(&state, size, &path).expect("render");

        let _ = state.update(Message::Capture(CaptureAction::PauseVoice));
        let VoiceState::Pausing { ticket, .. } = &state.voice else {
            panic!("expected a pause in progress");
        };
        let ticket = ticket.clone();
        let raw =
            VoiceRecording::start(launcher.as_ref(), &temp_dir("parity_draft"), "draft", None)
                .and_then(VoiceRecording::stop)
                .expect("capture");
        let draft = encode_draft(&launcher, &raw).expect("draft");
        let _ = state.update(Message::Capture(CaptureAction::VoicePaused(
            ticket,
            Ok((raw, draft)),
        )));
        let path = dir.join(format!(
            "voice_paused_{}x{}_{theme_name}.png",
            size.0, size.1
        ));
        render_png(&state, size, &path).expect("render");
    }
}

#[test]
#[ignore = "writes reference PNGs to $WA_PARITY_DIR"]
fn render_audio_device_snapshots() {
    let Some(dir) = std::env::var_os("WA_PARITY_DIR") else {
        eprintln!("WA_PARITY_DIR is unset, skipping parity snapshots");
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("create output dir");
    let size = (1440, 900);
    let fake_devices = |state: &mut AppState, microphones: &[&str], speakers: &[&str]| {
        let router = AudioRouter::new(Arc::new(FakeCatalog::new(microphones, speakers)));
        state.set_audio_router(router.clone());
        let listed = router.devices();
        let _ = state.update(Message::AudioDevices(AudioDeviceAction::Listed(listed)));
        router
    };
    let microphones = [
        "Built-in",
        "USB headset with a very long product name for testing",
    ];
    let speakers = ["Built-in", "HDMI", "USB headset"];
    for (theme_name, theme) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
        let render = |state: &AppState, name: &str| {
            let path = dir.join(format!("{name}_{}x{}_{theme_name}.png", size.0, size.1));
            render_png(state, size, &path).expect("render");
        };

        let mut state = sized_demo_state("parity_audio_call", theme, true, size);
        let router = fake_devices(&mut state, &microphones, &speakers);
        router
            .choose(DeviceKind::Speaker, Some(DeviceId::new("HDMI")))
            .expect("choose");
        let _ = state.update(Message::Calls(CallsMessage::SimulateIncoming(
            ChatId::from(CHAT_MAYA),
        )));
        let _ = state.update(Message::Calls(CallsMessage::Accept));
        render(&state, "call_card");
        let _ = state.update(Message::AudioDevices(AudioDeviceAction::ToggleCallMenu));
        render(&state, "call_device_menu");

        let mut state = sized_demo_state("parity_audio_settings", theme, false, size);
        fake_devices(&mut state, &microphones, &speakers);
        let _ = state.update(Message::SelectNavTab(NavTab::Settings));
        render(&state, "settings_root");
        let _ = state.update(Message::AudioDevices(AudioDeviceAction::OpenSettings));
        render(&state, "settings_devices");
        fake_devices(&mut state, &[], &[]);
        render(&state, "settings_no_devices");
    }
}

#[test]
#[ignore = "writes reference PNGs to $WA_PARITY_DIR"]
fn render_chats_toolbar_snapshots() {
    let Some(dir) = std::env::var_os("WA_PARITY_DIR") else {
        eprintln!("WA_PARITY_DIR is unset, skipping parity snapshots");
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("create output dir");
    let size = (1360, 930);
    let accounts = [
        ("dark_consumer", ThemeMode::Dark, AccountKind::Consumer),
        ("light_consumer", ThemeMode::Light, AccountKind::Consumer),
        ("light_business", ThemeMode::Light, AccountKind::Business),
    ];
    for (name, theme, kind) in accounts {
        for (filter_name, filter) in [("all", ChatFilter::All), ("unread", ChatFilter::Unread)] {
            let mut state = sized_demo_state("parity_chats_toolbar", theme, false, size);
            state.account_kind = kind;
            let _ = state.update(Message::SelectChatFilter(filter));
            let path = dir.join(format!(
                "chats_toolbar_{name}_{filter_name}_selected_{}x{}.png",
                size.0, size.1
            ));
            render_png(&state, size, &path).expect("render");
        }
    }
}

fn light_new_chat_button_pixel(kind: AccountKind) -> image::Rgba<u8> {
    const OFF_GLYPH: (u32, u32) = (448, 32);
    let size = (1360, 930);
    let mut state = sized_demo_state("parity_toolbar_pixel", ThemeMode::Light, false, size);
    state.account_kind = kind;
    let path = temp_dir("parity_toolbar_pixel_out").join("frame.png");
    render_png(&state, size, &path).expect("render");
    *image::open(&path)
        .expect("decode")
        .to_rgba8()
        .get_pixel(OFF_GLYPH.0, OFF_GLYPH.1)
}

#[test]
fn only_a_business_account_gets_the_neutral_new_chat_button_in_light_mode() {
    let business = light_new_chat_button_pixel(AccountKind::Business).0;
    let consumer = light_new_chat_button_pixel(AccountKind::Consumer).0;

    let spread = |[r, g, b, _]: [u8; 4]| r.max(g).max(b) - r.min(g).min(b);
    assert!(spread(business) < 12, "business button {business:?}");
    assert!(business[0] < 80, "business button {business:?}");
    assert!(
        consumer[1] > consumer[0] + 60,
        "consumer button {consumer:?}"
    );
}

#[test]
#[ignore = "writes reference PNGs to $WA_PARITY_DIR"]
fn render_compose_block_snapshots() {
    use crate::backend::api::{FeatureEvent, GroupControls, GroupEvent};
    use crate::model::BackendEvent;
    use crate::state::chats::LibraryDialog;
    use crate::state::demo_seed::{CHAT_CYCLING, DEMO_SELF_JID};
    let Some(dir) = std::env::var_os("WA_PARITY_DIR") else {
        eprintln!("WA_PARITY_DIR is unset, skipping parity snapshots");
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("create output dir");
    let size = (1440, 900);
    let controls = |state: &mut AppState, me: Option<Arc<str>>| {
        let event = GroupEvent::Controls {
            chat_id: ChatId::from(CHAT_CYCLING),
            controls: GroupControls {
                announce: true,
                me,
                ..GroupControls::default()
            },
        };
        let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::Feature(
            Box::new(FeatureEvent::Group(event)),
        ))));
    };
    for (theme_name, theme) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
        let shot = |state: &AppState, name: &str| {
            let path = dir.join(format!("{name}_{}x{}_{theme_name}.png", size.0, size.1));
            render_png(state, size, &path).expect("render");
        };
        let mut state = sized_demo_state("parity_admins_only", theme, false, size);
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_CYCLING)));
        controls(&mut state, Some(Arc::from(DEMO_SELF_JID)));
        shot(&state, "compose_admins_only");
        state.library.dialog = Some(LibraryDialog::MessageAdmin);
        shot(&state, "compose_message_admin");
        state.library.dialog = None;
        if let Some(details) = state.active_details.as_mut() {
            details
                .participants
                .retain(|member| member.jid.as_ref() != DEMO_SELF_JID);
        }
        shot(&state, "compose_left_group");
    }
}

#[test]
#[ignore = "writes reference PNGs to $WA_PARITY_DIR"]
fn render_group_snapshots() {
    use crate::model::Popup;
    use crate::state::groups::GroupAction;
    let Some(dir) = std::env::var_os("WA_PARITY_DIR") else {
        eprintln!("WA_PARITY_DIR is unset, skipping parity snapshots");
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("create output dir");
    let size = (1440, 900);
    let shot = |state: &AppState, name: &str, theme_name: &str| {
        let path = dir.join(format!("{name}_{}x{}_{theme_name}.png", size.0, size.1));
        render_png(state, size, &path).expect("render");
    };
    for (theme_name, theme) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
        let mut state = sized_demo_state("parity_new_group", theme, false, size);
        let _ = state.update(Message::SelectNavTab(NavTab::NewChat));
        shot(&state, "group_new_chat_rows", theme_name);
        let _ = state.update(Message::Groups(GroupAction::StartNewGroup));
        for (id, name) in [(CHAT_MAYA, "Maya Lin"), (CHAT_CLARA, "Clara Reyes")] {
            let _ = state.update(Message::Groups(GroupAction::TogglePick(
                ChatId::from(id),
                Arc::from(name),
            )));
        }
        shot(&state, "group_new_members", theme_name);
        let _ = state.update(Message::Groups(GroupAction::Next));
        let _ = state.update(Message::Groups(GroupAction::SubjectChanged(
            "Trail Crew".to_string(),
        )));
        shot(&state, "group_new_subject", theme_name);

        let mut state = sized_demo_state("parity_group_admin", theme, false, size);
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_RUST_CORE)));
        let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));
        let owen = Arc::from("15550100102@s.whatsapp.net");
        let _ = state.update(Message::TogglePopup(Popup::ParticipantMenu(Arc::clone(
            &owen,
        ))));
        shot(&state, "group_member_menu", theme_name);
        let _ = state.update(Message::ClosePopup);
        let _ = state.update(Message::Groups(GroupAction::ChangeMember(
            owen,
            crate::backend::api::MemberChange::Promote,
        )));
        shot(&state, "group_promote_confirm", theme_name);
        let _ = state.update(Message::Groups(GroupAction::CancelConfirm));
        let _ = state.update(Message::Groups(GroupAction::OpenAddMembers));
        let _ = state.update(Message::Groups(GroupAction::TogglePick(
            ChatId::from(CHAT_CLARA),
            Arc::from("Clara Reyes"),
        )));
        shot(&state, "group_add_member", theme_name);
        let _ = state.update(Message::Groups(GroupAction::CloseAddMembers));

        shot(&state, "group_info_editable", theme_name);
        let _ = state.update(Message::Groups(GroupAction::EditInfo(
            crate::state::group_info::InfoField::Subject,
        )));
        shot(&state, "group_edit_subject", theme_name);
        let _ = state.update(Message::Groups(GroupAction::CancelInfoEdit));
        let _ = state.update(Message::Groups(GroupAction::OpenInvite));
        shot(&state, "group_invite_link", theme_name);
        let _ = state.update(Message::Groups(GroupAction::ResetInviteLink));
        shot(&state, "group_reset_invite_confirm", theme_name);
        let _ = state.update(Message::Groups(GroupAction::CancelConfirm));
        let _ = state.update(Message::Groups(GroupAction::OpenPermissions));
        let _ = state.update(Message::Groups(GroupAction::SetSetting(
            crate::backend::api::GroupSetting::ApproveMembers,
            true,
        )));
        shot(&state, "group_permissions", theme_name);
    }
}
