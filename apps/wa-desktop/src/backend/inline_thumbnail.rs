use crate::theme::layout::{MEDIA_FRAME_WIDTH, MEDIA_PORTRAIT_WIDTH};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use iced::widget::image::Handle;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::sync::Arc;

/// WA Web draws the thumbnail with `filter: blur(8px)` at frame size.
const FRAME_BLUR_PX: f32 = 8.0;
/// Senders choose the thumbnail, so anything past this is refused unread.
const MAX_THUMBNAIL_SIDE: u32 = 1024;
/// Blurring at this size looks the same once scaled up and keeps the cost fixed.
const BLUR_SIDE: u32 = 96;

/// The small JPEG a sender embeds in a photo or video message, shown blurred
/// until the media itself is on disk.
#[derive(Clone)]
pub struct InlineThumbnail {
    jpeg: Arc<[u8]>,
    blurred: Handle,
}

impl InlineThumbnail {
    pub fn from_jpeg(jpeg: &[u8]) -> Option<Self> {
        let decoded = decode_bounded(jpeg)?;
        let picture = if decoded.width() > BLUR_SIDE || decoded.height() > BLUR_SIDE {
            decoded.resize(BLUR_SIDE, BLUR_SIDE, image::imageops::FilterType::Triangle)
        } else {
            decoded
        }
        .to_rgba8();
        let (width, height) = picture.dimensions();
        let frame_width = if width < height {
            MEDIA_PORTRAIT_WIDTH
        } else {
            MEDIA_FRAME_WIDTH
        };
        let sigma = FRAME_BLUR_PX * width as f32 / frame_width;
        let blurred = image::imageops::blur(&picture, sigma);
        Some(Self {
            jpeg: Arc::from(jpeg),
            blurred: Handle::from_rgba(width, height, blurred.into_raw()),
        })
    }

    pub const fn blurred(&self) -> &Handle {
        &self.blurred
    }
}

fn decode_bounded(jpeg: &[u8]) -> Option<image::DynamicImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(jpeg))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_THUMBNAIL_SIDE);
    limits.max_image_height = Some(MAX_THUMBNAIL_SIDE);
    reader.limits(limits);
    let decoded = reader.decode().ok()?;
    (decoded.width() > 0 && decoded.height() > 0).then_some(decoded)
}

/// The picture a sender embeds in a link preview, shown as it is.
#[derive(Clone)]
pub struct LinkThumbnail {
    jpeg: Arc<[u8]>,
    picture: Handle,
}

impl LinkThumbnail {
    pub fn from_jpeg(jpeg: &[u8]) -> Option<Self> {
        let picture = decode_bounded(jpeg)?.to_rgba8();
        let (width, height) = picture.dimensions();
        Some(Self {
            jpeg: Arc::from(jpeg),
            picture: Handle::from_rgba(width, height, picture.into_raw()),
        })
    }

    pub const fn picture(&self) -> &Handle {
        &self.picture
    }

    pub fn jpeg(&self) -> &[u8] {
        &self.jpeg
    }
}

impl PartialEq for LinkThumbnail {
    fn eq(&self, other: &Self) -> bool {
        self.jpeg == other.jpeg
    }
}

impl Eq for LinkThumbnail {}

impl fmt::Debug for LinkThumbnail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LinkThumbnail({} bytes)", self.jpeg.len())
    }
}

impl Serialize for LinkThumbnail {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(&self.jpeg))
    }
}

pub fn deserialize_link_thumbnail<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<LinkThumbnail>, D::Error> {
    let encoded = Option::<String>::deserialize(deserializer)?;
    Ok(encoded
        .and_then(|encoded| STANDARD.decode(encoded).ok())
        .and_then(|jpeg| LinkThumbnail::from_jpeg(&jpeg)))
}

impl PartialEq for InlineThumbnail {
    fn eq(&self, other: &Self) -> bool {
        self.jpeg == other.jpeg
    }
}

impl Eq for InlineThumbnail {}

impl fmt::Debug for InlineThumbnail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "InlineThumbnail({} bytes)", self.jpeg.len())
    }
}

impl Serialize for InlineThumbnail {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(&self.jpeg))
    }
}

/// A stored thumbnail that no longer decodes is dropped rather than failing the
/// whole message.
pub fn deserialize_lenient<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<InlineThumbnail>, D::Error> {
    let encoded = Option::<String>::deserialize(deserializer)?;
    Ok(encoded
        .and_then(|encoded| STANDARD.decode(encoded).ok())
        .and_then(|jpeg| InlineThumbnail::from_jpeg(&jpeg)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::jpeg::JpegEncoder;
    use image::{ImageEncoder, Rgb, RgbImage};

    fn jpeg(width: u32, height: u32) -> Vec<u8> {
        let pixels = RgbImage::from_fn(width, height, |x, _| {
            if x < width / 2 {
                Rgb([0, 0, 0])
            } else {
                Rgb([255, 255, 255])
            }
        });
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, 90)
            .write_image(
                pixels.as_raw(),
                width,
                height,
                image::ExtendedColorType::Rgb8,
            )
            .expect("encode");
        out
    }

    #[derive(Serialize, Deserialize)]
    struct Holder {
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_lenient"
        )]
        thumbnail: Option<InlineThumbnail>,
    }

    #[test]
    fn a_thumbnail_survives_storage_and_comes_back_blurred() {
        let original = InlineThumbnail::from_jpeg(&jpeg(40, 30)).expect("thumbnail");
        let json = serde_json::to_string(&Holder {
            thumbnail: Some(original.clone()),
        })
        .expect("encode");

        let restored = serde_json::from_str::<Holder>(&json)
            .expect("decode")
            .thumbnail
            .expect("thumbnail");

        assert_eq!(restored, original);
        let Handle::Rgba {
            width,
            height,
            pixels,
            ..
        } = restored.blurred()
        else {
            panic!("blurred thumbnail is decoded pixels");
        };
        assert_eq!((*width, *height), (40, 30));
        let edge = usize::try_from((15 * 40 + 20) * 4).expect("index");
        let mixed = pixels[edge];
        assert!(
            mixed > 40 && mixed < 215,
            "edge pixel {mixed} is not blurred"
        );
    }

    #[test]
    fn a_sender_cannot_make_the_thumbnail_costly() {
        assert!(InlineThumbnail::from_jpeg(&jpeg(1025, 8)).is_none());
        let large = InlineThumbnail::from_jpeg(&jpeg(1000, 500)).expect("thumbnail");
        let Handle::Rgba { width, height, .. } = large.blurred() else {
            panic!("blurred thumbnail is decoded pixels");
        };
        assert_eq!((*width, *height), (96, 48));
    }

    #[test]
    fn an_undecodable_stored_thumbnail_is_dropped_without_failing_the_message() {
        let holder = serde_json::from_str::<Holder>(r#"{"thumbnail":"bm90IGEganBlZw=="}"#)
            .expect("message still decodes");
        assert!(holder.thumbnail.is_none());
        let missing = serde_json::from_str::<Holder>("{}").expect("decode");
        assert!(missing.thumbnail.is_none());
    }
}
