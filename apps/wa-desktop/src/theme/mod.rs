use crate::model::ThemeMode;
use iced::theme::Palette;
use iced::{Color, Theme};

#[derive(Debug, Clone, Copy)]
pub struct WaPalette {
    pub surface_default: Color,
    pub surface_nav_rail: Color,
    pub surface_elevated: Color,
    pub row_active: Color,
    pub row_hover: Color,
    pub border_divider: Color,
    pub bubble_outgoing: Color,
    pub bubble_incoming: Color,
    pub bubble_system: Color,
    pub bubble_e2e_bg: Color,
    pub bubble_e2e_fg: Color,
    pub wallpaper_bg: Color,
    pub wallpaper_doodle: Color,
    pub composer_tray: Color,
    pub composer_input: Color,
    pub accent: Color,
    pub accent_alt: Color,
    pub on_accent: Color,
    pub filter_active_bg: Color,
    pub filter_active_fg: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_disabled: Color,
    pub tick_read: Color,
    pub danger: Color,
    pub warning: Color,
    pub verified: Color,
    pub online_dot: Color,
    pub ptt_wave_played: Color,
    pub ptt_wave_unplayed: Color,
    pub pairing_bg: Color,
    pub pairing_card: Color,
    pub pairing_card_border: Color,
}

const fn rgb(hex: u32) -> Color {
    Color::from_rgb(
        ((hex >> 16) & 0xFF) as f32 / 255.0,
        ((hex >> 8) & 0xFF) as f32 / 255.0,
        (hex & 0xFF) as f32 / 255.0,
    )
}

const fn rgba(hex: u32, alpha: f32) -> Color {
    Color::from_rgba(
        ((hex >> 16) & 0xFF) as f32 / 255.0,
        ((hex >> 8) & 0xFF) as f32 / 255.0,
        (hex & 0xFF) as f32 / 255.0,
        alpha,
    )
}

pub const DARK_PALETTE: WaPalette = WaPalette {
    surface_default: rgb(0x161717),
    surface_nav_rail: rgb(0x1D1F1F),
    surface_elevated: rgb(0x242626),
    row_active: rgba(0xFFFFFF, 0.10),
    row_hover: rgba(0xFFFFFF, 0.06),
    border_divider: rgba(0xFFFFFF, 0.10),
    bubble_outgoing: rgb(0x144D37),
    bubble_incoming: rgb(0x242626),
    bubble_system: rgb(0x1D1F1F),
    bubble_e2e_bg: rgb(0x1D1F1F),
    bubble_e2e_fg: rgb(0xFFD279),
    wallpaper_bg: rgb(0x161717),
    wallpaper_doodle: rgba(0xFFFFFF, 0.05),
    composer_tray: rgb(0x161717),
    composer_input: rgb(0x242626),
    accent: rgb(0x21C063),
    accent_alt: rgb(0x00A884),
    on_accent: rgb(0x0A0A0A),
    filter_active_bg: rgb(0x103529),
    filter_active_fg: rgb(0xD9FDD3),
    text_primary: rgb(0xFAFAFA),
    text_secondary: rgba(0xFFFFFF, 0.60),
    text_disabled: rgb(0x424445),
    tick_read: rgb(0x53BDEB),
    danger: rgb(0xFB5061),
    warning: rgb(0xFFD279),
    verified: rgb(0x0085F4),
    online_dot: rgb(0x25D366),
    ptt_wave_played: rgb(0x99BEB7),
    ptt_wave_unplayed: rgb(0x4D8D81),
    pairing_bg: rgb(0x0B141A),
    pairing_card: rgb(0x161717),
    pairing_card_border: rgba(0xFFFFFF, 0.12),
};

pub const LIGHT_PALETTE: WaPalette = WaPalette {
    surface_default: rgb(0xFFFFFF),
    surface_nav_rail: rgb(0xF7F5F3),
    surface_elevated: rgb(0xF7F5F3),
    row_active: rgba(0xC2BDB8, 0.15),
    row_hover: rgba(0xC2BDB8, 0.12),
    border_divider: rgba(0x000000, 0.10),
    bubble_outgoing: rgb(0xD9FDD3),
    bubble_incoming: rgb(0xFFFFFF),
    bubble_system: rgba(0xFFFFFF, 0.92),
    bubble_e2e_bg: rgb(0xFFF0D4),
    bubble_e2e_fg: rgba(0x000000, 0.65),
    wallpaper_bg: rgb(0xF5F1EB),
    wallpaper_doodle: rgb(0xEAE0D3),
    composer_tray: rgb(0xF5F1EB),
    composer_input: rgb(0xFFFFFF),
    accent: rgb(0x1DAA61),
    accent_alt: rgb(0x00A884),
    on_accent: rgb(0xFFFFFF),
    filter_active_bg: rgb(0xD9FDD3),
    filter_active_fg: rgb(0x15603E),
    text_primary: rgb(0x0A0A0A),
    text_secondary: rgba(0x000000, 0.60),
    text_disabled: rgb(0xBDBDBD),
    tick_read: rgb(0x007BFC),
    danger: rgb(0xEA0038),
    warning: rgb(0xFFB938),
    verified: rgb(0x0085F4),
    online_dot: rgb(0x25D366),
    ptt_wave_played: rgb(0x728977),
    ptt_wave_unplayed: rgb(0xB0CEAE),
    pairing_bg: rgb(0xFCF5EB),
    pairing_card: rgb(0xFFFFFF),
    pairing_card_border: rgb(0x0A0A0A),
};

const DARK_AVATARS: [(Color, Color); 11] = [
    (rgb(0x103529), rgb(0x25D366)),
    (rgb(0x092D2F), rgb(0x42C7B8)),
    (rgb(0x092C3D), rgb(0x53BDEB)),
    (rgb(0x092642), rgb(0x53A6FD)),
    (rgb(0x242447), rgb(0xA791FF)),
    (rgb(0x36192A), rgb(0xFF72A1)),
    (rgb(0x321622), rgb(0xFB5061)),
    (rgb(0x35221E), rgb(0xFC9775)),
    (rgb(0x362C1F), rgb(0xFFD279)),
    (rgb(0x35271E), rgb(0xDBA685)),
    (rgb(0x242626), rgb(0xBDBDBD)),
];

const LIGHT_AVATARS: [(Color, Color); 11] = [
    (rgb(0xD9FDD3), rgb(0x1B8755)),
    (rgb(0xCBF2EE), rgb(0x028377)),
    (rgb(0xCAECFA), rgb(0x027EB5)),
    (rgb(0xD2E8FE), rgb(0x0063CB)),
    (rgb(0xE8E0FF), rgb(0x5E47DE)),
    (rgb(0xFFDAE7), rgb(0xD42A66)),
    (rgb(0xFBD8DC), rgb(0xB80531)),
    (rgb(0xFEE2D8), rgb(0xC4532D)),
    (rgb(0xFFF0D4), rgb(0x9D6C2C)),
    (rgb(0xF4DED1), rgb(0x855538)),
    (rgb(0xEEEEEE), rgb(0x757778)),
];

pub const fn palette(mode: ThemeMode) -> &'static WaPalette {
    match mode {
        ThemeMode::Dark => &DARK_PALETTE,
        ThemeMode::Light => &LIGHT_PALETTE,
    }
}

pub const fn avatar_colors(mode: ThemeMode, idx: usize) -> (Color, Color) {
    let slot = idx % 11;
    match mode {
        ThemeMode::Dark => DARK_AVATARS[slot],
        ThemeMode::Light => LIGHT_AVATARS[slot],
    }
}

pub fn iced_theme(mode: ThemeMode) -> Theme {
    let p = palette(mode);
    let name = match mode {
        ThemeMode::Dark => "WhatsApp WDS Dark",
        ThemeMode::Light => "WhatsApp WDS Light",
    };
    Theme::custom(
        name.to_string(),
        Palette {
            background: p.surface_default,
            text: p.text_primary,
            primary: p.accent,
            success: p.accent,
            warning: p.warning,
            danger: p.danger,
        },
    )
}
