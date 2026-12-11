use crate::backend::media_prep::{self, VisualMeta, image_meta};
use crate::backend::video::{self, VideoDecoder};
use crate::model::{
    AppError, MediaAttachment, MediaDownloadState, MediaKind, MediaQuality, SendAs,
};
use std::path::Path;
use waproto::protobuf::MessageField;
use waproto::whatsapp as wa;
use whatsapp_rust::download::MediaType;
use whatsapp_rust::media::{
    AudioOptions, DocumentOptions, ImageOptions, VideoOptions, audio_message, document_message,
    image_message, video_message,
};
use whatsapp_rust::upload::UploadResponse;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct MediaMeta {
    pub visual: Option<VisualMeta>,
    pub duration_secs: Option<u32>,
}

impl MediaMeta {
    /// Metadata only enriches the message, so a file it cannot be read from is
    /// still sent without it.
    pub(super) fn read(kind: MediaKind, path: &Path, bytes: &[u8]) -> Self {
        let result = match kind {
            MediaKind::Image => image_meta(bytes)
                .map(|visual| Self {
                    visual: Some(visual),
                    duration_secs: None,
                })
                .map_err(|err| err.to_string()),
            MediaKind::Video => video::video_meta(VideoDecoder::default(), path)
                .map(|(visual, seconds)| Self {
                    visual: Some(visual),
                    duration_secs: Some(seconds),
                })
                .map_err(|err| err.to_string()),
            MediaKind::Audio | MediaKind::VoiceNote | MediaKind::Document | MediaKind::Sticker => {
                Ok(Self::default())
            }
        };
        result.unwrap_or_else(|err| {
            log::warn!("sending {kind:?} without preview metadata: {err}");
            Self::default()
        })
    }

    pub(super) fn describe(&self, attachment: MediaAttachment) -> MediaAttachment {
        MediaAttachment {
            width: self.visual.as_ref().map(|v| v.width),
            height: self.visual.as_ref().map(|v| v.height),
            duration_secs: self.duration_secs,
            ..attachment
        }
    }

    fn size(&self) -> Option<(u32, u32)> {
        self.visual.as_ref().map(|v| (v.width, v.height))
    }

    fn thumbnail(&self) -> Option<Vec<u8>> {
        self.visual.as_ref().map(|v| v.jpeg_thumbnail.clone())
    }
}

/// What an own media message shows before it has been uploaded.
pub(crate) fn local_attachment(
    path: &Path,
    send_as: SendAs,
    file_size_bytes: Option<u64>,
) -> MediaAttachment {
    let (kind, _, mime_type) = classify(path, send_as);
    MediaAttachment {
        kind,
        mime_type,
        file_name: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
        file_size_bytes,
        duration_secs: None,
        width: None,
        height: None,
        waveform: Vec::new(),
        local_path: Some(path.to_path_buf()),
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

pub(super) const MAX_MEDIA_BYTES: u64 = 2 * 1024 * 1024 * 1024;

pub(super) fn check_size(len: u64) -> Result<(), AppError> {
    if len > MAX_MEDIA_BYTES {
        return Err(AppError::Media("File is larger than 2 GB".to_string()));
    }
    Ok(())
}

pub(super) struct LocalMedia {
    pub kind: MediaKind,
    pub media_type: MediaType,
    pub mime_type: String,
    pub bytes: Vec<u8>,
    pub meta: MediaMeta,
}

/// Blocking: the size is checked before anything is read.
pub(super) fn read_local(
    path: &Path,
    send_as: SendAs,
    quality: MediaQuality,
) -> Result<LocalMedia, AppError> {
    let io_error = |err: std::io::Error| match err.kind() {
        std::io::ErrorKind::NotFound => AppError::Io("File not found".to_string()),
        _ => AppError::Io(format!("read media file: {err}")),
    };
    check_size(std::fs::metadata(path).map_err(io_error)?.len())?;
    let original = std::fs::read(path).map_err(io_error)?;
    let (kind, media_type, original_mime) = classify(path, send_as);
    let (bytes, mime_type) = match scaled_photo(kind, &original_mime, &original, quality) {
        Some(jpeg) => (jpeg, "image/jpeg".to_string()),
        None => (original, original_mime),
    };
    let meta = MediaMeta::read(kind, path, &bytes);
    Ok(LocalMedia {
        kind,
        media_type,
        mime_type,
        bytes,
        meta,
    })
}

/// GIFs keep their frames, and a photo that cannot be decoded goes out as it is.
fn scaled_photo(
    kind: MediaKind,
    mime_type: &str,
    bytes: &[u8],
    quality: MediaQuality,
) -> Option<Vec<u8>> {
    if kind != MediaKind::Image || mime_type == "image/gif" {
        return None;
    }
    let max_side = match quality {
        MediaQuality::Standard => media_prep::STANDARD_PHOTO_SIDE,
        MediaQuality::Hd => media_prep::HD_PHOTO_SIDE,
    };
    media_prep::downscale_photo(bytes, max_side)
        .inspect_err(|err| log::warn!("photo sent unscaled: {err}"))
        .ok()
        .flatten()
}

/// The MIME type always follows the extension; only the message kind follows
/// the menu entry the file was picked from.
pub(super) fn classify(path: &Path, send_as: SendAs) -> (MediaKind, MediaType, String) {
    let (kind, media_type, mime_type) = classify_by_extension(path);
    match send_as {
        SendAs::Detect => (kind, media_type, mime_type),
        SendAs::Document => (MediaKind::Document, MediaType::Document, mime_type),
    }
}

fn classify_by_extension(path: &Path) -> (MediaKind, MediaType, String) {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let (kind, media_type, mime_type) = match ext.as_str() {
        "jpg" | "jpeg" => (MediaKind::Image, MediaType::Image, "image/jpeg"),
        "png" => (MediaKind::Image, MediaType::Image, "image/png"),
        "gif" => (MediaKind::Image, MediaType::Image, "image/gif"),
        "webp" => (MediaKind::Image, MediaType::Image, "image/webp"),
        "mp4" => (MediaKind::Video, MediaType::Video, "video/mp4"),
        "webm" => (MediaKind::Video, MediaType::Video, "video/webm"),
        "ogg" | "opus" => (MediaKind::Audio, MediaType::Audio, "audio/ogg; codecs=opus"),
        "mp3" => (MediaKind::Audio, MediaType::Audio, "audio/mpeg"),
        "m4a" => (MediaKind::Audio, MediaType::Audio, "audio/mp4"),
        "pdf" => (MediaKind::Document, MediaType::Document, "application/pdf"),
        "txt" => (MediaKind::Document, MediaType::Document, "text/plain"),
        _ => (
            MediaKind::Document,
            MediaType::Document,
            "application/octet-stream",
        ),
    };
    (kind, media_type, mime_type.to_string())
}

#[derive(Debug)]
pub(super) enum OutboundMedia {
    Image(ImageOptions, Option<(u32, u32)>),
    Video(VideoOptions, Option<(u32, u32)>),
    Audio(AudioOptions),
    Document(DocumentOptions),
}

impl OutboundMedia {
    pub(super) fn new(
        kind: MediaKind,
        mime_type: &str,
        file_name: &str,
        caption: Option<&str>,
        meta: &MediaMeta,
    ) -> Self {
        match kind {
            MediaKind::Image | MediaKind::Sticker => {
                let opts = ImageOptions::default().with_mimetype(mime_type);
                let opts = apply(opts, caption, ImageOptions::with_caption);
                let opts = apply(opts, meta.thumbnail(), ImageOptions::with_jpeg_thumbnail);
                Self::Image(opts, meta.size())
            }
            MediaKind::Video => {
                let opts = VideoOptions::default().with_mimetype(mime_type);
                let opts = apply(opts, caption, VideoOptions::with_caption);
                let opts = apply(opts, meta.thumbnail(), VideoOptions::with_jpeg_thumbnail);
                let opts = apply(
                    opts,
                    meta.duration_secs,
                    VideoOptions::with_duration_seconds,
                );
                Self::Video(opts, meta.size())
            }
            MediaKind::Audio | MediaKind::VoiceNote => {
                let opts = AudioOptions::default()
                    .with_mimetype(mime_type)
                    .with_ptt(kind == MediaKind::VoiceNote);
                let opts = apply(
                    opts,
                    meta.duration_secs,
                    AudioOptions::with_duration_seconds,
                );
                Self::Audio(opts)
            }
            MediaKind::Document => {
                let opts = DocumentOptions::default()
                    .with_mimetype(mime_type)
                    .with_file_name(file_name)
                    .with_title(file_name);
                Self::Document(apply(opts, caption, DocumentOptions::with_caption))
            }
        }
    }

    pub(super) fn into_message(self, upload: UploadResponse) -> wa::Message {
        match self {
            Self::Image(opts, size) => sized(image_message(upload, opts), size),
            Self::Video(opts, size) => sized(video_message(upload, opts), size),
            Self::Audio(opts) => audio_message(upload, opts),
            Self::Document(opts) => document_message(upload, opts),
        }
    }
}

fn apply<O, V>(opts: O, value: Option<V>, with: impl FnOnce(O, V) -> O) -> O {
    match value {
        Some(value) => with(opts, value),
        None => opts,
    }
}

/// The library's option types carry no dimensions, so they go on the built proto.
fn sized(message: wa::Message, size: Option<(u32, u32)>) -> wa::Message {
    let Some((width, height)) = size else {
        return message;
    };
    let mut message = message;
    if let Some(image) = message.image_message.as_option_mut() {
        image.width = Some(width);
        image.height = Some(height);
    }
    if let Some(video) = message.video_message.as_option_mut() {
        video.width = Some(width);
        video.height = Some(height);
    }
    message
}

/// WA Web flags the media itself, drops its preview and wraps it in `viewOnceMessage`.
pub(super) fn as_view_once(message: wa::Message) -> wa::Message {
    let mut inner = message;
    if let Some(image) = inner.image_message.as_option_mut() {
        image.view_once = Some(true);
        image.jpeg_thumbnail = None;
    }
    if let Some(video) = inner.video_message.as_option_mut() {
        video.view_once = Some(true);
        video.jpeg_thumbnail = None;
    }
    let mut wrapper = wa::message::FutureProofMessage::default();
    wrapper.message = MessageField::some(inner);
    let mut outer = wa::Message::default();
    outer.view_once_message = MessageField::some(wrapper);
    outer
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AttachKind;
    use waproto::protobuf::MessageField;

    const THUMB: [u8; 3] = [0xFF, 0xD8, 0xFF];

    fn meta(duration_secs: Option<u32>) -> MediaMeta {
        MediaMeta {
            visual: Some(VisualMeta {
                width: 640,
                height: 480,
                jpeg_thumbnail: THUMB.to_vec(),
            }),
            duration_secs,
        }
    }

    #[test]
    fn image_message_carries_meta() {
        let planned = OutboundMedia::new(
            MediaKind::Image,
            "image/png",
            "photo.png",
            Some("look"),
            &meta(None),
        );

        let OutboundMedia::Image(opts, size) = planned else {
            panic!("expected an image, got {planned:?}");
        };
        assert_eq!(opts.jpeg_thumbnail.as_deref(), Some(&THUMB[..]));
        assert_eq!(opts.caption.as_deref(), Some("look"));
        assert_eq!(opts.mimetype.as_deref(), Some("image/png"));
        assert_eq!(size, Some((640, 480)));
    }

    #[test]
    fn video_message_carries_duration_size_and_thumbnail() {
        let planned = OutboundMedia::new(
            MediaKind::Video,
            "video/mp4",
            "clip.mp4",
            None,
            &meta(Some(10)),
        );

        let OutboundMedia::Video(opts, size) = planned else {
            panic!("expected a video, got {planned:?}");
        };
        assert_eq!(opts.duration_seconds, Some(10));
        assert_eq!(opts.jpeg_thumbnail.as_deref(), Some(&THUMB[..]));
        assert_eq!(opts.caption, None);
        assert_eq!(size, Some((640, 480)));
    }

    #[test]
    fn document_message_keeps_file_name_and_title() {
        let planned = OutboundMedia::new(
            MediaKind::Document,
            "application/pdf",
            "report.pdf",
            Some("Q3"),
            &MediaMeta::default(),
        );

        let OutboundMedia::Document(opts) = planned else {
            panic!("expected a document, got {planned:?}");
        };
        assert_eq!(opts.file_name.as_deref(), Some("report.pdf"));
        assert_eq!(opts.title.as_deref(), Some("report.pdf"));
        assert_eq!(opts.caption.as_deref(), Some("Q3"));
        assert_eq!(opts.mimetype.as_deref(), Some("application/pdf"));
    }

    #[test]
    fn image_without_meta_still_builds() {
        let planned = OutboundMedia::new(
            MediaKind::Image,
            "image/jpeg",
            "photo.jpg",
            None,
            &MediaMeta::default(),
        );

        let OutboundMedia::Image(opts, size) = planned else {
            panic!("expected an image, got {planned:?}");
        };
        assert_eq!(opts.jpeg_thumbnail, None);
        assert_eq!(size, None);
    }

    #[test]
    fn dimensions_land_on_the_built_image_and_video() {
        let mut image = wa::Message::default();
        image.image_message = MessageField::some(wa::message::ImageMessage::default());
        let mut video = wa::Message::default();
        video.video_message = MessageField::some(wa::message::VideoMessage::default());

        let image = sized(image, Some((720, 1280)));
        let video = sized(video, Some((1920, 1080)));

        let image = image.image_message.as_option().expect("image");
        assert_eq!((image.width, image.height), (Some(720), Some(1280)));
        let video = video.video_message.as_option().expect("video");
        assert_eq!((video.width, video.height), (Some(1920), Some(1080)));
    }

    #[test]
    fn a_view_once_photo_is_wrapped_flagged_and_sent_without_its_preview() {
        let mut photo = wa::message::ImageMessage::default();
        photo.jpeg_thumbnail = Some(THUMB.to_vec());
        photo.caption = Some("once".to_string());
        let mut message = wa::Message::default();
        message.image_message = MessageField::some(photo);

        let sent = as_view_once(message);

        assert!(sent.image_message.as_option().is_none());
        let inner = sent
            .view_once_message
            .as_option()
            .and_then(|wrapper| wrapper.message.as_option())
            .and_then(|inner| inner.image_message.as_option())
            .expect("wrapped photo");
        assert_eq!(inner.view_once, Some(true));
        assert_eq!(inner.jpeg_thumbnail, None);
        assert_eq!(inner.caption.as_deref(), Some("once"));
    }

    #[test]
    fn a_view_once_video_is_wrapped_flagged_and_sent_without_its_preview() {
        let mut clip = wa::message::VideoMessage::default();
        clip.jpeg_thumbnail = Some(THUMB.to_vec());
        clip.seconds = Some(12);
        let mut message = wa::Message::default();
        message.video_message = MessageField::some(clip);

        let sent = as_view_once(message);

        assert!(sent.video_message.as_option().is_none());
        let inner = sent
            .view_once_message
            .as_option()
            .and_then(|wrapper| wrapper.message.as_option())
            .and_then(|inner| inner.video_message.as_option())
            .expect("wrapped video");
        assert_eq!(inner.view_once, Some(true));
        assert_eq!(inner.jpeg_thumbnail, None);
        assert_eq!(inner.seconds, Some(12));
    }

    #[test]
    fn an_undecodable_image_is_sent_without_meta() {
        let meta = MediaMeta::read(MediaKind::Image, Path::new("broken.png"), b"not an image");

        assert_eq!(meta, MediaMeta::default());
    }

    #[test]
    fn jpg_sent_as_document_stays_a_document_with_image_mime() {
        assert_eq!(
            classify(Path::new("a.jpg"), SendAs::Document),
            (
                MediaKind::Document,
                MediaType::Document,
                "image/jpeg".to_string()
            )
        );
    }

    #[test]
    fn jpg_detected_is_an_image() {
        assert_eq!(
            classify(Path::new("a.JPG"), SendAs::Detect),
            (MediaKind::Image, MediaType::Image, "image/jpeg".to_string())
        );
    }

    #[test]
    fn unknown_extension_detected_is_a_document() {
        assert_eq!(
            classify(Path::new("notes.xyz"), SendAs::Detect),
            (
                MediaKind::Document,
                MediaType::Document,
                "application/octet-stream".to_string()
            )
        );
    }

    #[test]
    fn media_picker_only_offers_extensions_sent_as_media() {
        for ext in AttachKind::Media.extensions() {
            let (kind, _, _) = classify(Path::new(&format!("clip.{ext}")), SendAs::Detect);
            assert!(
                matches!(kind, MediaKind::Image | MediaKind::Video),
                "{ext} would be sent as {kind:?}"
            );
        }
    }

    #[test]
    fn file_over_limit_is_rejected_before_reading() {
        assert_eq!(check_size(MAX_MEDIA_BYTES), Ok(()));
        assert_eq!(
            check_size(MAX_MEDIA_BYTES + 1),
            Err(AppError::Media("File is larger than 2 GB".to_string()))
        );
    }

    #[test]
    fn a_deleted_file_reports_file_not_found() {
        let path = crate::backend::test_support::temp_dir("media_send_missing").join("gone.png");

        assert_eq!(
            read_local(&path, SendAs::Detect, MediaQuality::Standard).err(),
            Some(AppError::Io("File not found".to_string()))
        );
    }

    #[test]
    fn a_picked_file_is_read_with_its_kind() {
        let path = crate::backend::test_support::temp_dir("media_send_read").join("notes.txt");
        std::fs::write(&path, b"hello").expect("write");

        let local = read_local(&path, SendAs::Detect, MediaQuality::Standard).expect("read");

        assert_eq!(local.kind, MediaKind::Document);
        assert_eq!(local.mime_type, "text/plain");
        assert_eq!(local.bytes, b"hello");
    }

    fn photo_file(label: &str, name: &str, (width, height): (u32, u32)) -> std::path::PathBuf {
        let path = crate::backend::test_support::temp_dir(label).join(name);
        image::RgbImage::new(width, height)
            .save(&path)
            .expect("write photo");
        path
    }

    fn sent_size(local: &LocalMedia) -> (u32, u32) {
        let visual = local.meta.visual.as_ref().expect("visual meta");
        (visual.width, visual.height)
    }

    #[test]
    fn a_large_photo_is_sent_as_a_1600_pixel_jpeg_at_standard_quality() {
        let path = photo_file("standard_photo", "wide.png", (3200, 1800));

        let local = read_local(&path, SendAs::Detect, MediaQuality::Standard).expect("read");

        assert_eq!(local.mime_type, "image/jpeg");
        assert_eq!(sent_size(&local), (1600, 900));
        assert!(local.bytes.starts_with(&[0xFF, 0xD8]));
    }

    #[test]
    fn hd_keeps_a_photo_that_fits_and_a_small_photo_is_never_reencoded() {
        let large = photo_file("hd_photo", "wide.png", (3200, 1800));
        let small = photo_file("small_photo", "small.png", (1600, 1200));

        let hd = read_local(&large, SendAs::Detect, MediaQuality::Hd).expect("read hd");
        let standard =
            read_local(&small, SendAs::Detect, MediaQuality::Standard).expect("read small");

        assert_eq!(
            (hd.mime_type.as_str(), sent_size(&hd)),
            ("image/png", (3200, 1800))
        );
        assert_eq!(standard.bytes, std::fs::read(&small).expect("small bytes"));
    }

    #[test]
    fn a_photo_sent_as_a_document_keeps_its_original_bytes() {
        let path = photo_file("document_photo", "scan.png", (3200, 1800));

        let local = read_local(&path, SendAs::Document, MediaQuality::Standard).expect("read");

        assert_eq!(local.bytes, std::fs::read(&path).expect("bytes"));
        assert_eq!(local.mime_type, "image/png");
    }
}
