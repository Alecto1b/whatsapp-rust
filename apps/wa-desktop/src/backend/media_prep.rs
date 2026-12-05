use crate::model::AppError;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::webp::WebPEncoder;
use image::imageops::{self, FilterType};
use image::{DynamicImage, RgbaImage};
use std::path::Path;

pub const STICKER_DIM: u32 = 512;
const PROFILE_PHOTO_DIM: u32 = 640;
const STATUS_THUMB_DIM: u32 = 100;
const JPEG_QUALITY: u8 = 85;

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
