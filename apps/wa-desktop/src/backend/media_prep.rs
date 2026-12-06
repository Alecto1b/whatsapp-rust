use crate::model::AppError;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::webp::WebPEncoder;
use image::imageops::{self, FilterType};
use image::{DynamicImage, ImageDecoder, ImageReader, RgbaImage};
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
        .encode_image(&image.to_rgb8())
        .map_err(|e| AppError::Media(format!("encode jpeg: {e}")))?;
    Ok(out)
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
    let source = decode(&read(path)?)?;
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

    #[test]
    fn a_sideways_camera_photo_reports_its_upright_size() {
        use image::ImageEncoder;
        let rotate_90 = [
            b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0,
            0,
        ];
        let pixels = image::RgbImage::from_pixel(40, 20, image::Rgb([5, 50, 150]));
        let mut jpeg = Vec::new();
        let mut encoder = JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY);
        encoder.set_exif_metadata(rotate_90.to_vec()).expect("exif");
        encoder
            .write_image(pixels.as_raw(), 40, 20, image::ExtendedColorType::Rgb8)
            .expect("encode");

        let meta = image_meta(&jpeg).expect("meta");

        assert_eq!((meta.width, meta.height), (20, 40));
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
