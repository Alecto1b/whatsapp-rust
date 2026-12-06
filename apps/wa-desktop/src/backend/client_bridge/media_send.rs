use crate::backend::media_prep::{VisualMeta, image_meta};
use crate::backend::video::{self, VideoDecoder};
use crate::model::{MediaAttachment, MediaKind};
use std::path::Path;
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

pub(crate) fn local_file_kind(path: &Path) -> (MediaKind, String) {
    let (kind, _, mime_type) = classify_local_file(path);
    (kind, mime_type)
}

pub(super) fn classify_local_file(path: &Path) -> (MediaKind, MediaType, String) {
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

#[cfg(test)]
mod tests {
    use super::*;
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
    fn an_undecodable_image_is_sent_without_meta() {
        let meta = MediaMeta::read(MediaKind::Image, Path::new("broken.png"), b"not an image");

        assert_eq!(meta, MediaMeta::default());
    }
}
