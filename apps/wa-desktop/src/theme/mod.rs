pub mod icons;
pub mod motion;
pub mod styles;
pub mod wallpaper;

pub use icons::{Icon, icon, icon_sized};
pub use wallpaper::Wallpaper;

use crate::model::{AccountKind, ThemeMode, avatar_color_index_for};
use iced::theme::Palette;
use iced::{Color, Font, Theme};

pub const AVATAR_COLOR_COUNT: usize = 11;

// WhatsApp Web draws its UI in Roboto. cosmic-text 0.15 uses the requested family
// only on an exact weight match, so the UI sticks to the bundled faces.
pub const UI_FONT: Font = Font::with_name("Roboto");
pub const UI_FONT_FILES: [&[u8]; 4] = [
    include_bytes!("../../assets/fonts/Roboto-Regular.ttf"),
    include_bytes!("../../assets/fonts/Roboto-Medium.ttf"),
    include_bytes!("../../assets/fonts/Roboto-Bold.ttf"),
    include_bytes!("../../assets/fonts/Roboto-Italic.ttf"),
];
// Without it, fallback picks monochrome symbol fonts for many faces.
pub const EMOJI_FONT: Font = Font::with_name("Noto Color Emoji");

pub mod typography {
    pub const PAIRING_HEADING: f32 = 28.0;
    pub const PANEL_HEADER: f32 = 22.0;
    pub const HERO_NAME: f32 = 20.0;
    pub const CHAT_TITLE: f32 = 16.0;
    pub const CONV_HEADER_TITLE: f32 = 16.0;
    pub const SECTION_TITLE: f32 = 15.0;
    pub const MESSAGE_BODY: f32 = 14.2;
    pub const MESSAGE_LINE_HEIGHT: f32 = 20.0;
    pub const COMPOSER: f32 = 14.5;
    pub const CHAT_PREVIEW: f32 = 13.5;
    pub const INFO_META: f32 = 13.5;
    pub const FILTER_CHIP: f32 = 13.33;
    pub const CONV_SUBTITLE: f32 = 12.5;
    pub const QUOTE_BODY: f32 = 12.5;
    pub const DATE_PILL: f32 = 12.0;
    pub const DATE_SEPARATOR: f32 = 12.5;
    pub const MENU_ITEM: f32 = 14.0;
    pub const CHAT_TIME: f32 = 12.0;
    pub const E2E_NOTICE: f32 = 12.0;
    pub const QUOTE_SENDER: f32 = 12.0;
    pub const BUBBLE_TIME: f32 = 11.0;
    pub const UNREAD_BADGE: f32 = 11.0;
    pub const LINE_HEIGHT_BODY: f32 = 1.35;
}

pub mod spacing {
    pub const XXS: f32 = 2.0;
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 8.0;
    pub const MD: f32 = 12.0;
    pub const LG: f32 = 16.0;
    pub const XL: f32 = 20.0;
    pub const XXL: f32 = 24.0;
    pub const XXXL: f32 = 32.0;
    pub const HUGE: f32 = 40.0;
}

pub mod radius {
    pub const XS: f32 = 4.0;
    pub const QUOTE: f32 = 6.0;
    pub const BUBBLE: f32 = 7.5;
    pub const CARD: f32 = 10.0;
    pub const CHAT_ROW: f32 = 12.0;
    pub const MENU: f32 = 16.0;
    pub const COMPOSER: f32 = 26.0;
    pub const PAIRING_CARD: f32 = 25.0;
    pub const PILL: f32 = 9999.0;
}

pub mod video {
    use iced::Color;

    pub const PLAYER_BACKGROUND: Color = super::rgb(0x0b141a);
    pub const PRIMARY: Color = super::rgb(0xffffff);
    pub const CONTROLS_SCRIM: Color = super::rgba(0x0b141a, 0.6);
}

pub mod layout {
    /// WA Web's conversation photo and video frame (`WAWebMessageCropping`).
    pub const MEDIA_FRAME_WIDTH: f32 = 330.0;
    pub const MEDIA_PORTRAIT_WIDTH: f32 = 240.0;
    pub const HISTORY_SPINNER: f32 = 24.0;
    pub const NAV_RAIL_WIDTH: f32 = 64.0;
    pub const NAV_RAIL_COMPACT_WIDTH: f32 = 56.0;
    pub const HEADER_HEIGHT: f32 = 64.0;
    pub const HEADER_BUTTON: f32 = 40.0;
    pub const HEADER_ICON: f32 = 24.0;
    pub const COMPOSER_TRAY_HEIGHT: f32 = 62.0;
    pub const COMPOSER_MIN_HEIGHT: f32 = 52.0;
    pub const QUOTE_BAR_WIDTH: f32 = 4.0;
    pub const SEARCH_BAR_HEIGHT: f32 = 40.0;
    pub const CHAT_ROW_HEIGHT: f32 = 72.0;
    pub const SIDE_PANEL_INSET: f32 = 20.0;
    pub const CHAT_LIST_INSET: f32 = 10.0;
    pub const CHAT_ROW_LEADING: f32 = 13.0;
    pub const CHAT_ROW_AVATAR_GAP: f32 = 15.0;
    pub const CHAT_ROW_TRAILING: f32 = 15.0;
    pub const FILTER_CHIP_HEIGHT: f32 = 32.0;
    pub const MENU_ROW_HEIGHT: f32 = 36.0;
    pub const AVATAR_SM: f32 = 30.0;
    pub const AVATAR_HEADER: f32 = 40.0;
    pub const AVATAR_ROW: f32 = 48.0;
    pub const AVATAR_HERO: f32 = 112.0;
    pub const BREAKPOINT_NARROW: f32 = 748.0;
    pub const BREAKPOINT_COMPACT: f32 = 900.0;
    pub const BREAKPOINT_WIDE: f32 = 1301.0;
    pub const PTT_AVATAR: f32 = 55.0;
    pub const PTT_AVATAR_GAP: f32 = 8.0;
    pub const PTT_BADGE: f32 = 20.0;
    pub const PTT_BADGE_ICON: f32 = 16.0;
    pub const PTT_PLAY_BUTTON: f32 = 34.0;
    pub const PTT_PLAY_MARGIN: f32 = 12.0;
    pub const PTT_WAVEFORM_WIDTH: f32 = 181.0;
    pub const PTT_WAVEFORM_HEIGHT: f32 = 24.0;
    pub const PTT_WAVEFORM_MARGIN_START: f32 = 11.0;
    pub const PTT_WAVEFORM_MARGIN_END: f32 = 19.0;
    pub const PTT_BAR_WIDTH: f32 = 2.5;
    pub const PTT_BAR_GAP: f32 = 1.8;
    pub const PTT_THUMB: f32 = 12.0;
    pub const PTT_SPEED_PILL_MIN_WIDTH: f32 = 48.0;
    pub const PTT_SPEED_PILL_TEXT: f32 = 13.0;
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChatsToolbarPalette {
    pub title: Color,
    pub button_bg: Color,
    pub button_bg_hover: Color,
    pub button_bg_pressed: Color,
    pub button_fg: Color,
    pub chip_bg: Color,
    pub chip_fg: Color,
}

#[derive(Debug, Clone, Copy, PartialEq)]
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
    pub bubble_overlay: Color,
    pub bubble_e2e_bg: Color,
    pub bubble_e2e_fg: Color,
    pub wallpaper_bg: Color,
    pub wallpaper_doodle: Color,
    pub composer_tray: Color,
    pub composer_input: Color,
    pub accent: Color,
    pub accent_alt: Color,
    pub accent_hover: Color,
    pub on_accent: Color,
    pub filter_active_bg: Color,
    pub filter_active_fg: Color,
    pub filter_inactive_bg: Color,
    pub filter_inactive_fg: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub text_disabled: Color,
    pub tick_read: Color,
    pub danger: Color,
    pub danger_hover: Color,
    pub warning: Color,
    pub verified: Color,
    pub online_dot: Color,
    pub ptt_wave_played: Color,
    pub ptt_wave_unplayed: Color,
    pub ptt_speed_pill_bg: Color,
    pub ptt_speed_pill_text: Color,
    pub quote_bg_outgoing: Color,
    pub quote_bg_incoming: Color,
    pub card_inset_outgoing: Color,
    pub card_inset_incoming: Color,
    pub reaction_bg: Color,
    pub reaction_active_bg: Color,
    pub reaction_border: Color,
    pub scrollbar_thumb: Color,
    pub scrollbar_thumb_hover: Color,
    pub overlay_scrim: Color,
    pub brand_wordmark: Color,
    pub pairing_bg: Color,
    pub pairing_card: Color,
    pub pairing_card_border: Color,
    pub spinner: Color,
    pub chats_toolbar: ChatsToolbarPalette,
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
    bubble_overlay: rgba(0x000000, 0.20),
    bubble_e2e_bg: rgb(0x1D1F1F),
    bubble_e2e_fg: rgb(0xFFD279),
    wallpaper_bg: rgb(0x161717),
    wallpaper_doodle: rgba(0xFFFFFF, 0.06),
    composer_tray: rgb(0x161717),
    composer_input: rgb(0x242626),
    accent: rgb(0x21C063),
    accent_alt: rgb(0x00A884),
    accent_hover: rgb(0x25D366),
    on_accent: rgb(0x0A0A0A),
    filter_active_bg: rgb(0x103529),
    filter_active_fg: rgb(0xD9FDD3),
    filter_inactive_bg: Color::TRANSPARENT,
    filter_inactive_fg: rgba(0xFFFFFF, 0.60),
    text_primary: rgb(0xFAFAFA),
    text_secondary: rgba(0xFFFFFF, 0.60),
    text_muted: rgba(0xFFFFFF, 0.45),
    text_disabled: rgb(0x424445),
    tick_read: rgb(0x53BDEB),
    danger: rgb(0xFB5061),
    danger_hover: rgba(0xFB5061, 0.12),
    warning: rgb(0xFFD279),
    verified: rgb(0x0085F4),
    online_dot: rgb(0x25D366),
    ptt_wave_played: rgb(0x99BEB7),
    ptt_wave_unplayed: rgb(0x4D8D81),
    ptt_speed_pill_bg: rgba(0x000000, 0.50),
    ptt_speed_pill_text: rgb(0xFFFFFF),
    quote_bg_outgoing: rgba(0x000000, 0.22),
    quote_bg_incoming: rgba(0x000000, 0.25),
    card_inset_outgoing: rgba(0x000000, 0.20),
    card_inset_incoming: rgba(0x000000, 0.22),
    reaction_bg: rgb(0x242626),
    reaction_active_bg: rgb(0x103529),
    reaction_border: rgba(0xFFFFFF, 0.12),
    scrollbar_thumb: rgba(0xFFFFFF, 0.22),
    scrollbar_thumb_hover: rgba(0xFFFFFF, 0.36),
    overlay_scrim: rgba(0x000000, 0.68),
    brand_wordmark: rgb(0x25D366),
    pairing_bg: rgb(0x0E0F0F),
    pairing_card: rgb(0x161717),
    pairing_card_border: rgba(0xFFFFFF, 0.12),
    spinner: rgb(0x5C666B),
    chats_toolbar: ChatsToolbarPalette {
        title: rgb(0xFAFAFA),
        button_bg: rgb(0x21C063),
        button_bg_hover: rgb(0x25D366),
        button_bg_pressed: rgb(0x00A884),
        button_fg: rgb(0x0A0A0A),
        chip_bg: rgb(0x103529),
        chip_fg: rgb(0xD9FDD3),
    },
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
    bubble_overlay: rgba(0xC2BDB8, 0.15),
    bubble_e2e_bg: rgb(0xFFF0D4),
    bubble_e2e_fg: rgba(0x000000, 0.65),
    wallpaper_bg: rgb(0xF5F1EB),
    // #EAE0D3 at 60% over #F5F1EB; preblend to keep overlapping strokes at the same contrast.
    wallpaper_doodle: rgb(0xEEE7DD),
    composer_tray: rgb(0xF5F1EB),
    composer_input: rgb(0xFFFFFF),
    accent: rgb(0x1DAA61),
    accent_alt: rgb(0x00A884),
    accent_hover: rgb(0x169352),
    on_accent: rgb(0xFFFFFF),
    filter_active_bg: rgb(0xD9FDD3),
    filter_active_fg: rgb(0x15603E),
    filter_inactive_bg: Color::TRANSPARENT,
    filter_inactive_fg: rgba(0x000000, 0.60),
    text_primary: rgb(0x0A0A0A),
    text_secondary: rgba(0x000000, 0.60),
    text_muted: rgba(0x000000, 0.45),
    text_disabled: rgb(0xBDBDBD),
    tick_read: rgb(0x007BFC),
    danger: rgb(0xEA0038),
    danger_hover: rgba(0xEA0038, 0.08),
    warning: rgb(0xFFB938),
    verified: rgb(0x0085F4),
    online_dot: rgb(0x25D366),
    ptt_wave_played: rgb(0x728977),
    ptt_wave_unplayed: rgb(0xB0CEAE),
    ptt_speed_pill_bg: rgba(0x000000, 0.50),
    ptt_speed_pill_text: rgb(0xFFFFFF),
    quote_bg_outgoing: rgba(0x000000, 0.06),
    quote_bg_incoming: rgba(0x000000, 0.05),
    card_inset_outgoing: rgba(0x000000, 0.05),
    card_inset_incoming: rgba(0x000000, 0.04),
    reaction_bg: rgb(0xFFFFFF),
    reaction_active_bg: rgb(0xD9FDD3),
    reaction_border: rgba(0x000000, 0.10),
    scrollbar_thumb: rgba(0x000000, 0.20),
    scrollbar_thumb_hover: rgba(0x000000, 0.34),
    overlay_scrim: rgba(0x000000, 0.45),
    brand_wordmark: rgb(0x25D366),
    pairing_bg: rgb(0xFCF5EB),
    pairing_card: rgb(0xFFFFFF),
    pairing_card_border: rgb(0x0A0A0A),
    spinner: rgb(0xB8BBBC),
    chats_toolbar: ChatsToolbarPalette {
        title: rgb(0x1DAA61),
        button_bg: rgb(0x1DAA61),
        button_bg_hover: rgb(0x169352),
        button_bg_pressed: rgb(0x00A884),
        button_fg: rgb(0xFFFFFF),
        chip_bg: rgb(0xD9FDD3),
        chip_fg: rgb(0x15603E),
    },
};

const BUSINESS_LIGHT_CHATS_TOOLBAR: ChatsToolbarPalette = ChatsToolbarPalette {
    title: rgb(0x171616),
    button_bg: rgb(0x171616),
    button_bg_hover: rgb(0x262524),
    button_bg_pressed: rgb(0x262524),
    button_fg: rgb(0xFFFFFF),
    chip_bg: rgb(0xF1EEEB),
    chip_fg: rgb(0x262524),
};

pub const fn chats_toolbar(mode: ThemeMode, kind: AccountKind) -> &'static ChatsToolbarPalette {
    match (mode, kind) {
        (ThemeMode::Light, AccountKind::Business) => &BUSINESS_LIGHT_CHATS_TOOLBAR,
        (ThemeMode::Dark, _) | (ThemeMode::Light, AccountKind::Consumer) => {
            &palette(mode).chats_toolbar
        }
    }
}

const DARK_AVATARS: [(Color, Color); AVATAR_COLOR_COUNT] = [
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

const LIGHT_AVATARS: [(Color, Color); AVATAR_COLOR_COUNT] = [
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
    let slot = idx % AVATAR_COLOR_COUNT;
    match mode {
        ThemeMode::Dark => DARK_AVATARS[slot],
        ThemeMode::Light => LIGHT_AVATARS[slot],
    }
}

pub const fn silhouette_colors(mode: ThemeMode) -> (Color, Color) {
    match mode {
        ThemeMode::Dark => (rgb(0x6A7175), rgb(0xD1D7DB)),
        ThemeMode::Light => (rgb(0xDFE5E7), rgb(0xFFFFFF)),
    }
}

pub fn avatar_colors_for_key(mode: ThemeMode, key: &str) -> (Color, Color) {
    avatar_colors(mode, avatar_color_index_for(key))
}

pub const fn quote_bar_color(mode: ThemeMode, idx: usize) -> Color {
    avatar_colors(mode, idx).1
}

pub const fn sender_name_color(mode: ThemeMode, idx: usize) -> Color {
    avatar_colors(mode, idx).1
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ChatId;

    fn assert_rgb_eq(color: Color, hex: u32) {
        let expected = rgb(hex);
        assert!(
            (color.r - expected.r).abs() < 1e-5
                && (color.g - expected.g).abs() < 1e-5
                && (color.b - expected.b).abs() < 1e-5
                && (color.a - 1.0).abs() < 1e-5,
            "expected #{hex:06X}, got {color:?}"
        );
    }

    #[test]
    fn dark_palette_matches_wds_tokens() {
        let p = palette(ThemeMode::Dark);
        assert_rgb_eq(p.surface_default, 0x161717);
        assert_rgb_eq(p.surface_nav_rail, 0x1D1F1F);
        assert_rgb_eq(p.surface_elevated, 0x242626);
        assert_rgb_eq(p.bubble_outgoing, 0x144D37);
        assert_rgb_eq(p.bubble_incoming, 0x242626);
        assert_rgb_eq(p.bubble_e2e_fg, 0xFFD279);
        assert_rgb_eq(p.wallpaper_bg, 0x161717);
        assert_rgb_eq(p.accent, 0x21C063);
        assert_rgb_eq(p.on_accent, 0x0A0A0A);
        assert_rgb_eq(p.filter_active_bg, 0x103529);
        assert_rgb_eq(p.filter_active_fg, 0xD9FDD3);
        assert_rgb_eq(p.text_primary, 0xFAFAFA);
        assert_rgb_eq(p.tick_read, 0x53BDEB);
        assert_rgb_eq(p.danger, 0xFB5061);
        assert_rgb_eq(p.spinner, 0x5C666B);
        assert!((p.wallpaper_doodle.a - 0.06).abs() < 1e-5);
        assert!((p.border_divider.a - 0.10).abs() < 1e-5);
    }

    #[test]
    fn light_palette_matches_wds_tokens() {
        let p = palette(ThemeMode::Light);
        assert_rgb_eq(p.surface_default, 0xFFFFFF);
        assert_rgb_eq(p.surface_nav_rail, 0xF7F5F3);
        assert_rgb_eq(p.surface_elevated, 0xF7F5F3);
        assert_rgb_eq(p.bubble_outgoing, 0xD9FDD3);
        assert_rgb_eq(p.bubble_incoming, 0xFFFFFF);
        assert_rgb_eq(p.bubble_e2e_bg, 0xFFF0D4);
        assert_rgb_eq(p.wallpaper_bg, 0xF5F1EB);
        assert_rgb_eq(p.wallpaper_doodle, 0xEEE7DD);
        assert_rgb_eq(p.accent, 0x1DAA61);
        assert_rgb_eq(p.on_accent, 0xFFFFFF);
        assert_rgb_eq(p.filter_active_bg, 0xD9FDD3);
        assert_rgb_eq(p.filter_active_fg, 0x15603E);
        assert_rgb_eq(p.text_primary, 0x0A0A0A);
        assert_rgb_eq(p.tick_read, 0x007BFC);
        assert_rgb_eq(p.danger, 0xEA0038);
        assert_rgb_eq(p.pairing_bg, 0xFCF5EB);
        assert_rgb_eq(p.pairing_card_border, 0x0A0A0A);
        assert_rgb_eq(p.spinner, 0xB8BBBC);
    }

    #[test]
    fn avatar_colors_are_deterministic_and_distinct() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let slots: Vec<(Color, Color)> = (0..AVATAR_COLOR_COUNT)
                .map(|idx| avatar_colors(mode, idx))
                .collect();
            for (idx, pair) in slots.iter().enumerate() {
                assert_ne!(pair.0, pair.1);
                assert_eq!(avatar_colors(mode, idx + AVATAR_COLOR_COUNT), *pair);
                assert_eq!(quote_bar_color(mode, idx), pair.1);
                assert_eq!(sender_name_color(mode, idx), pair.1);
                for other in slots.iter().skip(idx + 1) {
                    assert_ne!(pair.1, other.1);
                }
            }
        }

        let jid = ChatId::new("15550101234@s.whatsapp.net");
        let first = avatar_colors_for_key(ThemeMode::Dark, jid.as_str());
        let second = avatar_colors(ThemeMode::Dark, jid.avatar_color_index());
        assert_eq!(first, second);
    }

    #[test]
    fn iced_theme_reflects_mode_palette() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let expected = palette(mode);
            let theme = iced_theme(mode);
            let iced_palette = theme.palette();
            assert_eq!(iced_palette.background, expected.surface_default);
            assert_eq!(iced_palette.text, expected.text_primary);
            assert_eq!(iced_palette.primary, expected.accent);
            assert_eq!(iced_palette.danger, expected.danger);
        }
    }

    #[test]
    fn every_ui_weight_resolves_to_a_bundled_face_of_the_ui_family() {
        use iced::advanced::graphics::text::cosmic_text::fontdb;

        let mut db = fontdb::Database::new();
        for file in UI_FONT_FILES {
            db.load_font_data(file.to_vec());
        }
        let iced::font::Family::Name(family) = UI_FONT.family else {
            panic!("the UI font must name a family");
        };
        let wanted = [
            (fontdb::Weight::NORMAL, fontdb::Style::Normal),
            (fontdb::Weight::MEDIUM, fontdb::Style::Normal),
            (fontdb::Weight::BOLD, fontdb::Style::Normal),
            (fontdb::Weight::NORMAL, fontdb::Style::Italic),
        ];
        for (weight, style) in wanted {
            let query = fontdb::Query {
                families: &[fontdb::Family::Name(family)],
                weight,
                style,
                ..fontdb::Query::default()
            };
            let face = db
                .query(&query)
                .and_then(|id| db.face(id))
                .unwrap_or_else(|| panic!("no {family} face for {weight:?} {style:?}"));
            assert_eq!((face.weight, face.style), (weight, style));
        }
    }
}
