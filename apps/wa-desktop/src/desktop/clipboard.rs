//! Images on the system clipboard, which iced only reads as text.

use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum PasteError {
    #[error("clipboard: {0}")]
    Clipboard(#[from] arboard::Error),
    #[error("the copied image is {width}x{height} but holds {len} bytes")]
    Malformed { width: u32, height: u32, len: usize },
    #[error("save pasted image: {0}")]
    Save(String),
}

pub struct CopiedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Blocking. `Ok(None)` when the clipboard holds no image.
pub fn copied_image() -> Result<Option<CopiedImage>, PasteError> {
    match arboard::Clipboard::new()?.get_image() {
        Ok(image) => Ok(Some(CopiedImage {
            width: u32::try_from(image.width).unwrap_or(u32::MAX),
            height: u32::try_from(image.height).unwrap_or(u32::MAX),
            rgba: image.bytes.into_owned(),
        })),
        Err(arboard::Error::ContentNotAvailable) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Blocking. Writes the image as a PNG named by `stamp`, so later pastes never
/// replace a file a pending send still reads.
pub fn save_pasted(image: CopiedImage, dir: &Path, stamp: u64) -> Result<PathBuf, PasteError> {
    let CopiedImage {
        width,
        height,
        rgba,
    } = image;
    let len = rgba.len();
    let picture = ::image::RgbaImage::from_raw(width, height, rgba)
        .ok_or(PasteError::Malformed { width, height, len })?;
    std::fs::create_dir_all(dir).map_err(|e| PasteError::Save(e.to_string()))?;
    let path = dir.join(format!("pasted-{stamp}.png"));
    picture
        .save_with_format(&path, ::image::ImageFormat::Png)
        .map_err(|e| PasteError::Save(e.to_string()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::test_support::temp_dir;

    #[test]
    fn a_copied_image_is_saved_as_a_png_that_reads_back_the_same() {
        let dir = temp_dir("pasted_png");
        let rgba: Vec<u8> = (0..3 * 2).flat_map(|i| [i * 40, 10, 200, 255]).collect();
        let image = CopiedImage {
            width: 3,
            height: 2,
            rgba: rgba.clone(),
        };

        let first = save_pasted(image, &dir, 7).expect("save");
        let second = save_pasted(
            CopiedImage {
                width: 1,
                height: 1,
                rgba: vec![0, 0, 0, 255],
            },
            &dir,
            8,
        )
        .expect("save");

        assert_ne!(first, second);
        let back = ::image::open(&first).expect("open").to_rgba8();
        assert_eq!(back.dimensions(), (3, 2));
        assert_eq!(back.into_raw(), rgba);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_copied_image_whose_size_and_bytes_disagree_is_refused() {
        let dir = temp_dir("pasted_malformed");
        let image = CopiedImage {
            width: 4,
            height: 4,
            rgba: vec![0; 10],
        };

        let saved = save_pasted(image, &dir, 1);

        assert!(matches!(saved, Err(PasteError::Malformed { .. })));
        let _ = std::fs::remove_dir_all(dir);
    }
}
