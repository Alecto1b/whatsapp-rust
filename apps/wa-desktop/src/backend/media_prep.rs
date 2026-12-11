use crate::model::AppError;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::webp::WebPEncoder;
use image::imageops::{self, FilterType};
use image::{DynamicImage, ImageDecoder, ImageReader, Rgb, RgbImage, RgbaImage};
use std::io::Cursor;
use std::path::Path;

pub const STICKER_DIM: u32 = 512;
pub const MEDIA_THUMB_DIM: u32 = 100;
/// WA Web's "Standard quality" choice offers 1600 x 1200 for a 4000 x 3000 photo.
pub const STANDARD_PHOTO_SIDE: u32 = 1600;
pub const HD_PHOTO_SIDE: u32 = 4096;
const PROFILE_PHOTO_DIM: u32 = 640;
const STATUS_THUMB_DIM: u32 = 100;
const JPEG_QUALITY: u8 = 85;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisualMeta {
    pub width: u32,
    pub height: u32,
    pub jpeg_thumbnail: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedSticker {
    pub webp: Vec<u8>,
    pub is_animated: bool,
}

fn decode(bytes: &[u8]) -> Result<DynamicImage, AppError> {
    image::load_from_memory(bytes).map_err(|e| AppError::Media(format!("read image: {e}")))
}

fn read(path: &Path) -> Result<Vec<u8>, AppError> {
    std::fs::read(path).map_err(|e| AppError::Io(format!("read image file: {e}")))
}

fn encode_jpeg(image: &DynamicImage) -> Result<Vec<u8>, AppError> {
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)
        .encode_image(&on_white(image))
        .map_err(|e| AppError::Media(format!("encode jpeg: {e}")))?;
    Ok(out)
}

/// JPEG has no alpha, and dropping it would turn transparent areas black.
fn on_white(image: &DynamicImage) -> RgbImage {
    if !image.color().has_alpha() {
        return image.to_rgb8();
    }
    let rgba = image.to_rgba8();
    RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        let over = |c: u8| ((u16::from(c) * u16::from(a) + 255 * (255 - u16::from(a))) / 255) as u8;
        Rgb([over(r), over(g), over(b)])
    })
}

/// What the send preview shows: the upright size, a picture no larger than
/// `view_side`, and a square crop for the thumbnail strip.
pub struct PhotoPreview {
    pub width: u32,
    pub height: u32,
    pub view: RgbaImage,
    pub thumb: RgbaImage,
}

pub fn photo_preview(
    bytes: &[u8],
    view_side: u32,
    thumb_side: u32,
) -> Result<PhotoPreview, AppError> {
    let upright = decode_upright(bytes)?;
    let (width, height) = (upright.width(), upright.height());
    let thumb = upright
        .resize_to_fill(thumb_side, thumb_side, FilterType::Triangle)
        .to_rgba8();
    let view = if width.max(height) > view_side {
        upright.resize(view_side, view_side, FilterType::Triangle)
    } else {
        upright
    };
    Ok(PhotoPreview {
        width,
        height,
        thumb,
        view: view.to_rgba8(),
    })
}

/// A WebP that already has sticker dimensions is passed through, which keeps its
/// animation. Anything else is letterboxed onto a transparent square.
pub fn prepare_sticker(path: &Path) -> Result<PreparedSticker, AppError> {
    let bytes = read(path)?;
    let source = decode(&bytes)?;
    let is_webp = image::guess_format(&bytes).is_ok_and(|f| f == image::ImageFormat::WebP);
    if is_webp && source.width() == STICKER_DIM && source.height() == STICKER_DIM {
        let is_animated = wacore::webp::is_animated(&bytes);
        return Ok(PreparedSticker {
            webp: bytes,
            is_animated,
        });
    }

    let fitted = source
        .resize(STICKER_DIM, STICKER_DIM, FilterType::Lanczos3)
        .to_rgba8();
    let mut canvas = RgbaImage::new(STICKER_DIM, STICKER_DIM);
    imageops::overlay(
        &mut canvas,
        &fitted,
        i64::from((STICKER_DIM - fitted.width()) / 2),
        i64::from((STICKER_DIM - fitted.height()) / 2),
    );

    let mut webp = Vec::new();
    WebPEncoder::new_lossless(&mut webp)
        .encode(
            canvas.as_raw(),
            STICKER_DIM,
            STICKER_DIM,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| AppError::Media(format!("encode webp: {e}")))?;
    Ok(PreparedSticker {
        webp,
        is_animated: false,
    })
}

pub fn prepare_profile_photo(path: &Path) -> Result<Vec<u8>, AppError> {
    let source = decode_upright(&read(path)?)?;
    let side = source.width().min(source.height());
    let square = source.crop_imm(
        (source.width() - side) / 2,
        (source.height() - side) / 2,
        side,
        side,
    );
    let dim = side.min(PROFILE_PHOTO_DIM);
    encode_jpeg(&square.resize_exact(dim, dim, FilterType::Lanczos3))
}

/// Returns the JPEG upload body and its small preview.
pub fn prepare_status_image(path: &Path) -> Result<(Vec<u8>, Vec<u8>), AppError> {
    let source = decode(&read(path)?)?;
    let body = encode_jpeg(&source)?;
    let thumb = encode_jpeg(&source.thumbnail(STATUS_THUMB_DIM, STATUS_THUMB_DIM))?;
    Ok((body, thumb))
}

/// Size as the recipient sees it, so a camera photo stored sideways with an EXIF
/// rotation reports its upright size.
pub fn image_meta(bytes: &[u8]) -> Result<VisualMeta, AppError> {
    let upright = decode_upright(bytes)?;
    Ok(VisualMeta {
        width: upright.width(),
        height: upright.height(),
        jpeg_thumbnail: encode_jpeg(&upright.thumbnail(MEDIA_THUMB_DIM, MEDIA_THUMB_DIM))?,
    })
}

/// `None` when the photo already fits, so it is sent byte for byte.
pub fn downscale_photo(bytes: &[u8], max_side: u32) -> Result<Option<Vec<u8>>, AppError> {
    let upright = decode_upright(bytes)?;
    if upright.width().max(upright.height()) <= max_side {
        return Ok(None);
    }
    encode_jpeg(&upright.resize(max_side, max_side, FilterType::Lanczos3)).map(Some)
}

fn decode_upright(bytes: &[u8]) -> Result<DynamicImage, AppError> {
    let failed = |e: image::ImageError| AppError::Media(format!("read image: {e}"));
    let mut decoder = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| AppError::Media(format!("read image: {e}")))?
        .into_decoder()
        .map_err(failed)?;
    let orientation = decoder.orientation().map_err(failed)?;
    let mut upright = DynamicImage::from_decoder(decoder).map_err(failed)?;
    upright.apply_orientation(orientation);
    Ok(upright)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn sticker_is_a_square_webp_with_transparent_padding() {
        let dir = crate::backend::test_support::temp_dir("sticker");
        let source = dir.join("wide.png");
        RgbaImage::from_pixel(40, 20, Rgba([200, 10, 10, 255]))
            .save(&source)
            .expect("write source");

        let sticker = prepare_sticker(&source).expect("sticker");
        assert!(!sticker.is_animated);
        assert_eq!(
            image::guess_format(&sticker.webp).expect("format"),
            image::ImageFormat::WebP
        );
        let decoded = decode(&sticker.webp).expect("decode").to_rgba8();
        assert_eq!(decoded.dimensions(), (STICKER_DIM, STICKER_DIM));
        assert_eq!(decoded.get_pixel(256, 4).0[3], 0);
        assert_eq!(decoded.get_pixel(256, 256).0[3], 255);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn image_meta_reads_size_and_makes_a_small_jpeg_thumbnail() {
        let mut png = Vec::new();
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(640, 480, Rgba([9, 99, 199, 255])))
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .expect("encode png");

        let meta = image_meta(&png).expect("meta");

        assert_eq!((meta.width, meta.height), (640, 480));
        assert_eq!(
            image::guess_format(&meta.jpeg_thumbnail).expect("format"),
            image::ImageFormat::Jpeg
        );
        let thumb = decode(&meta.jpeg_thumbnail).expect("decode");
        assert_eq!((thumb.width(), thumb.height()), (MEDIA_THUMB_DIM, 75));
    }

    #[test]
    fn image_meta_rejects_undecodable_bytes() {
        assert!(image_meta(b"definitely not an image").is_err());
    }

    fn sideways_jpeg(width: u32, height: u32) -> Vec<u8> {
        quarter_turned(&RgbImage::from_pixel(width, height, Rgb([5, 50, 150])))
    }

    /// A camera JPEG whose EXIF says to turn the stored pixels a quarter clockwise.
    fn quarter_turned(pixels: &RgbImage) -> Vec<u8> {
        use image::ImageEncoder;
        let rotate_90 = [
            b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0,
            0,
        ];
        let mut jpeg = Vec::new();
        let mut encoder = JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY);
        encoder.set_exif_metadata(rotate_90.to_vec()).expect("exif");
        encoder
            .write_image(
                pixels.as_raw(),
                pixels.width(),
                pixels.height(),
                image::ExtendedColorType::Rgb8,
            )
            .expect("encode");
        jpeg
    }

    #[test]
    fn a_sideways_profile_photo_is_uploaded_upright() {
        let dir = crate::backend::test_support::temp_dir("sideways-photo");
        let source = dir.join("camera.jpg");
        let left_red = RgbImage::from_fn(400, 200, |x, _| {
            Rgb(if x < 200 { [230, 0, 0] } else { [0, 0, 230] })
        });
        std::fs::write(&source, quarter_turned(&left_red)).expect("write source");

        let jpeg = prepare_profile_photo(&source).expect("photo");
        let uploaded = decode(&jpeg).expect("decode").to_rgb8();

        let (top, bottom) = (uploaded.get_pixel(40, 20), uploaded.get_pixel(40, 180));
        assert!(top[0] > 200 && top[2] < 60, "{top:?}");
        assert!(bottom[2] > 200 && bottom[0] < 60, "{bottom:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_sideways_camera_photo_reports_its_upright_size() {
        let meta = image_meta(&sideways_jpeg(40, 20)).expect("meta");

        assert_eq!((meta.width, meta.height), (20, 40));
    }

    #[test]
    fn the_send_preview_shows_a_sideways_photo_upright_and_bounded() {
        let preview = photo_preview(&sideways_jpeg(400, 200), 100, 16).expect("preview");

        assert_eq!((preview.width, preview.height), (200, 400));
        assert_eq!(preview.view.dimensions(), (50, 100));
        assert_eq!(preview.thumb.dimensions(), (16, 16));
    }

    #[test]
    fn a_transparent_photo_is_scaled_onto_white() {
        let mut png = Vec::new();
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(40, 20, Rgba([0, 0, 0, 0])))
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .expect("encode png");

        let jpeg = downscale_photo(&png, 20).expect("scale").expect("scaled");
        let scaled = decode(&jpeg).expect("decode").to_rgb8();

        assert_eq!(scaled.dimensions(), (20, 10));
        assert!(
            scaled
                .pixels()
                .all(|pixel| pixel.0.iter().all(|&c| c > 245))
        );
    }

    #[test]
    fn profile_photo_is_cropped_to_a_square_jpeg() {
        let dir = crate::backend::test_support::temp_dir("photo");
        let source = dir.join("tall.png");
        RgbaImage::from_pixel(30, 90, Rgba([1, 2, 3, 255]))
            .save(&source)
            .expect("write source");

        let jpeg = prepare_profile_photo(&source).expect("photo");
        let decoded = decode(&jpeg).expect("decode");
        assert_eq!((decoded.width(), decoded.height()), (30, 30));
        let _ = std::fs::remove_dir_all(dir);
    }
}
