use image::RgbaImage;

pub const APP_ICON_PNG: &[u8] = include_bytes!("../../assets/wa-desktop.png");
pub const UNREAD_ICON_PNG: &[u8] = include_bytes!("../../assets/wa-desktop-unread.png");

fn decode(png: &[u8]) -> Option<RgbaImage> {
    image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .map_err(|e| log::warn!("embedded icon does not decode: {e}"))
        .ok()
        .map(|decoded| decoded.into_rgba8())
}

pub fn window_icon() -> Option<iced::window::Icon> {
    let rgba = decode(APP_ICON_PNG)?;
    let (width, height) = rgba.dimensions();
    iced::window::icon::from_rgba(rgba.into_raw(), width, height)
        .map_err(|e| log::warn!("window icon rejected: {e}"))
        .ok()
}

/// StatusNotifierItem pixmaps are ARGB32 in network byte order.
pub fn argb32(rgba: &[u8]) -> Vec<u8> {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[r, g, b, a]| [a, r, g, b])
        .collect()
}

pub fn tray_pixmap(png: &[u8]) -> Option<ksni::Icon> {
    let rgba = decode(png)?;
    let (width, height) = rgba.dimensions();
    Some(ksni::Icon {
        width: i32::try_from(width).ok()?,
        height: i32::try_from(height).ok()?,
        data: argb32(rgba.as_raw()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_pixels_move_alpha_first() {
        assert_eq!(
            argb32(&[0x25, 0xD3, 0x66, 0xFF, 1, 2, 3, 0]),
            [0xFF, 0x25, 0xD3, 0x66, 0, 1, 2, 3]
        );
    }

    #[test]
    fn embedded_icons_decode_to_square_pixmaps() {
        for png in [APP_ICON_PNG, UNREAD_ICON_PNG] {
            let icon = tray_pixmap(png).expect("icon decodes");
            assert_eq!(icon.width, icon.height);
            assert_eq!(icon.data.len(), (icon.width * icon.height * 4) as usize);
        }
        assert!(window_icon().is_some());
    }
}
