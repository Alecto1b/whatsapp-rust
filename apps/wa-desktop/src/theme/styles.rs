use crate::model::ThemeMode;
use crate::theme::{
    ChatsToolbarPalette, avatar_colors, palette, quote_bar_color, radius, silhouette_colors,
};
use iced::border::{self, Border, Radius};
use iced::widget::{self, button, container, scrollable, text_editor, text_input};
use iced::{Background, Color, Shadow, Theme};

pub fn thin_scrollbar() -> scrollable::Direction {
    scrollable::Direction::Vertical(scrollable::Scrollbar::new().width(6.0).scroller_width(6.0))
}

pub fn nav_rail(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.surface_nav_rail)),
            text_color: Some(p.text_primary),
            ..Default::default()
        }
    }
}

pub fn surface_panel(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.surface_default)),
            text_color: Some(p.text_primary),
            ..Default::default()
        }
    }
}

pub fn surface_header(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.surface_default)),
            text_color: Some(p.text_primary),
            ..Default::default()
        }
    }
}

pub fn surface_elevated(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.surface_elevated)),
            text_color: Some(p.text_primary),
            border: Border {
                color: p.border_divider,
                width: 1.0,
                radius: radius::CHAT_ROW.into(),
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn divider(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.border_divider)),
            ..Default::default()
        }
    }
}

pub fn search_pill_box(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.surface_elevated)),
            text_color: Some(p.text_primary),
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: radius::PILL.into(),
            },
            ..Default::default()
        }
    }
}

pub fn unread_badge(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.accent)),
            text_color: Some(p.on_accent),
            border: border::rounded(radius::PILL),
            ..Default::default()
        }
    }
}

pub fn unread_badge_muted(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.text_disabled)),
            text_color: Some(p.text_primary),
            border: border::rounded(radius::PILL),
            ..Default::default()
        }
    }
}

pub fn avatar_silhouette(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let (bg, fg) = silhouette_colors(mode);
        container::Style {
            background: Some(Background::Color(bg)),
            text_color: Some(fg),
            border: border::rounded(radius::PILL),
            ..Default::default()
        }
    }
}

pub fn avatar_initial(mode: ThemeMode, color_idx: usize) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let (bg, fg) = avatar_colors(mode, color_idx);
        container::Style {
            background: Some(Background::Color(bg)),
            text_color: Some(fg),
            border: border::rounded(radius::PILL),
            ..Default::default()
        }
    }
}

pub fn avatar_ring(mode: ThemeMode, unseen: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        let ring_color = if unseen { p.accent } else { p.border_divider };
        container::Style {
            background: None,
            border: Border {
                color: ring_color,
                width: 2.0,
                radius: radius::PILL.into(),
            },
            ..Default::default()
        }
    }
}

pub fn online_dot(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.online_dot)),
            border: Border {
                color: p.surface_nav_rail,
                width: 1.5,
                radius: radius::PILL.into(),
            },
            ..Default::default()
        }
    }
}

pub fn message_bubble(
    mode: ThemeMode,
    from_me: bool,
    is_first_in_group: bool,
) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        let bg = if from_me {
            p.bubble_outgoing
        } else {
            p.bubble_incoming
        };
        let r = radius::BUBBLE;
        let corner_radius = match (from_me, is_first_in_group) {
            (true, true) => Radius {
                top_left: r,
                top_right: 0.0,
                bottom_right: r,
                bottom_left: r,
            },
            (false, true) => Radius {
                top_left: 0.0,
                top_right: r,
                bottom_right: r,
                bottom_left: r,
            },
            (_, false) => Radius::new(r),
        };
        container::Style {
            background: Some(Background::Color(bg)),
            text_color: Some(p.text_primary),
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: corner_radius,
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn unread_divider_strip(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(palette(mode).bubble_overlay)),
        ..Default::default()
    }
}

pub fn unread_divider_pill(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.bubble_system)),
            text_color: Some(p.text_secondary),
            border: border::rounded(radius::PILL),
            ..Default::default()
        }
    }
}

/// A message row flashing after a jump to it; `alpha` follows the web's accent keyframe.
pub fn quote_flash(mode: ThemeMode, alpha: f32) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: (alpha > 0.0)
            .then(|| Background::Color(palette(mode).accent.scale_alpha(alpha))),
        ..Default::default()
    }
}

pub fn date_separator_pill(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.bubble_system)),
            text_color: Some(p.text_secondary),
            border: Border {
                color: p.border_divider,
                width: 0.5,
                radius: radius::BUBBLE.into(),
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn e2e_notice_banner(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.bubble_e2e_bg)),
            text_color: Some(p.bubble_e2e_fg),
            border: Border {
                color: p.border_divider,
                width: 0.5,
                radius: radius::BUBBLE.into(),
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn quoted_reply_box(mode: ThemeMode, from_me: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        let bg = if from_me {
            p.quote_bg_outgoing
        } else {
            p.quote_bg_incoming
        };
        container::Style {
            background: Some(Background::Color(bg)),
            text_color: Some(p.text_primary),
            border: border::rounded(radius::QUOTE),
            ..Default::default()
        }
    }
}

pub fn quoted_reply_bar(
    mode: ThemeMode,
    sender_color_idx: usize,
) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let bar_color = quote_bar_color(mode, sender_color_idx);
        container::Style {
            background: Some(Background::Color(bar_color)),
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: Radius {
                    top_left: radius::QUOTE,
                    top_right: 0.0,
                    bottom_right: 0.0,
                    bottom_left: radius::QUOTE,
                },
            },
            ..Default::default()
        }
    }
}

pub fn quoted_contact_tile(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.surface_elevated)),
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: Radius {
                    top_left: 0.0,
                    top_right: radius::QUOTE,
                    bottom_right: radius::QUOTE,
                    bottom_left: 0.0,
                },
            },
            ..Default::default()
        }
    }
}

pub fn media_card(mode: ThemeMode, from_me: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        let bg = if from_me {
            p.card_inset_outgoing
        } else {
            p.card_inset_incoming
        };
        container::Style {
            background: Some(Background::Color(bg)),
            text_color: Some(p.text_primary),
            border: border::rounded(radius::BUBBLE),
            ..Default::default()
        }
    }
}

pub fn document_card(mode: ThemeMode, from_me: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        let bg = if from_me {
            p.card_inset_outgoing
        } else {
            p.card_inset_incoming
        };
        container::Style {
            background: Some(Background::Color(bg)),
            text_color: Some(p.text_primary),
            border: border::rounded(radius::QUOTE),
            ..Default::default()
        }
    }
}

pub fn composer_tray(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.composer_tray)),
            text_color: Some(p.text_primary),
            ..Default::default()
        }
    }
}

pub fn composer_pill(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.composer_input)),
            text_color: Some(p.text_primary),
            border: Border {
                color: p.border_divider,
                width: 1.0,
                radius: radius::COMPOSER.into(),
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn composer_reply_strip(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.surface_elevated)),
            text_color: Some(p.text_primary),
            border: Border {
                color: p.border_divider,
                width: 1.0,
                radius: radius::CHAT_ROW.into(),
            },
            ..Default::default()
        }
    }
}

pub fn info_drawer_section(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.surface_default)),
            text_color: Some(p.text_primary),
            ..Default::default()
        }
    }
}

pub fn info_drawer_gap(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.surface_nav_rail)),
            ..Default::default()
        }
    }
}

pub fn admin_badge(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.filter_active_bg)),
            text_color: Some(p.filter_active_fg),
            border: border::rounded(radius::QUOTE),
            ..Default::default()
        }
    }
}

pub fn pairing_backdrop(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.pairing_bg)),
            text_color: Some(p.text_primary),
            ..Default::default()
        }
    }
}

pub fn pairing_card(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.pairing_card)),
            text_color: Some(p.text_primary),
            border: Border {
                color: p.pairing_card_border,
                width: 1.0,
                radius: radius::PAIRING_CARD.into(),
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn pairing_step_circle(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.pairing_card)),
            text_color: Some(p.text_primary),
            border: Border {
                color: p.text_primary,
                width: 1.0,
                radius: radius::PILL.into(),
            },
            ..Default::default()
        }
    }
}

pub fn pairing_code_cell(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.surface_elevated)),
            text_color: Some(p.text_primary),
            border: Border {
                color: p.border_divider,
                width: 1.0,
                radius: radius::BUBBLE.into(),
            },
            ..Default::default()
        }
    }
}

pub fn toast_error(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.surface_elevated)),
            text_color: Some(p.danger),
            border: Border {
                color: p.danger,
                width: 1.0,
                radius: radius::CHAT_ROW.into(),
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn bubble_chevron(
    mode: ThemeMode,
    from_me: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, _status| {
        let p = palette(mode);
        button::Style {
            background: Some(Background::Color(if from_me {
                p.bubble_outgoing
            } else {
                p.bubble_incoming
            })),
            text_color: p.text_secondary,
            border: border::rounded(radius::PILL),
            ..Default::default()
        }
    }
}

pub fn floating_round_button(mode: ThemeMode) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let p = palette(mode);
        button::Style {
            background: Some(Background::Color(
                if matches!(status, button::Status::Hovered) {
                    p.surface_elevated
                } else {
                    p.bubble_incoming
                },
            )),
            text_color: p.text_secondary,
            border: border::rounded(radius::PILL),
            ..Default::default()
        }
    }
}

pub fn menu_panel(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let base = context_menu(mode)(theme);
        container::Style {
            border: Border {
                radius: radius::MENU.into(),
                ..base.border
            },
            ..base
        }
    }
}

/// Iced 0.14 has no group opacity, so a fading popup fades every style it draws with.
pub fn faded(
    style: impl Fn(&Theme) -> container::Style,
    opacity: f32,
) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let base = style(theme);
        container::Style {
            background: base.background.map(|bg| bg.scale_alpha(opacity)),
            text_color: base.text_color.map(|color| color.scale_alpha(opacity)),
            border: Border {
                color: base.border.color.scale_alpha(opacity),
                ..base.border
            },
            shadow: Shadow {
                color: base.shadow.color.scale_alpha(opacity),
                ..base.shadow
            },
            ..base
        }
    }
}

pub fn faded_button(
    style: impl Fn(&Theme, button::Status) -> button::Style,
    opacity: f32,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let base = style(theme, status);
        button::Style {
            background: base.background.map(|bg| bg.scale_alpha(opacity)),
            text_color: base.text_color.scale_alpha(opacity),
            border: Border {
                color: base.border.color.scale_alpha(opacity),
                ..base.border
            },
            shadow: Shadow {
                color: base.shadow.color.scale_alpha(opacity),
                ..base.shadow
            },
            ..base
        }
    }
}

/// Opaque, so it hides the row content it floats over.
pub fn chat_row_hover_cluster(
    mode: ThemeMode,
    selected: bool,
) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        let tint = if selected { p.row_active } else { p.row_hover };
        container::Style {
            background: Some(Background::Color(composite(tint, p.surface_default))),
            ..Default::default()
        }
    }
}

fn composite(tint: Color, base: Color) -> Color {
    let mix = |over: f32, under: f32| over * tint.a + under * (1.0 - tint.a);
    Color::from_rgb(
        mix(tint.r, base.r),
        mix(tint.g, base.g),
        mix(tint.b, base.b),
    )
}

pub fn segmented_track(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            border: Border {
                color: p.border_divider,
                width: 1.0,
                radius: radius::PILL.into(),
            },
            ..Default::default()
        }
    }
}

pub fn segment_selected(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.row_active)),
            border: border::rounded(radius::PILL),
            ..Default::default()
        }
    }
}

pub fn tab_underline(mode: ThemeMode, active: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: active.then_some(Background::Color(p.accent)),
            border: border::rounded(radius::PILL),
            ..Default::default()
        }
    }
}

pub fn context_menu(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.surface_elevated)),
            text_color: Some(p.text_primary),
            border: Border {
                color: p.border_divider,
                width: 1.0,
                radius: radius::CHAT_ROW.into(),
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// `opacity` fades the scrim in with its modal or drawer.
pub fn modal_scrim(mode: ThemeMode, opacity: f32) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.overlay_scrim.scale_alpha(opacity))),
            text_color: Some(p.text_primary),
            ..Default::default()
        }
    }
}

pub fn rail_icon_button(
    mode: ThemeMode,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let p = palette(mode);
        let bg = if active {
            Some(Background::Color(p.row_active))
        } else {
            match status {
                button::Status::Hovered => Some(Background::Color(p.row_hover)),
                button::Status::Pressed => Some(Background::Color(p.row_active)),
                button::Status::Active | button::Status::Disabled => None,
            }
        };
        let fg = if active {
            p.text_primary
        } else if matches!(status, button::Status::Disabled) {
            p.text_disabled
        } else {
            p.text_secondary
        };
        button::Style {
            background: bg,
            text_color: fg,
            border: border::rounded(radius::PILL),
            ..Default::default()
        }
    }
}

pub fn chat_row(
    mode: ThemeMode,
    selected: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let p = palette(mode);
        let bg = if selected {
            Some(Background::Color(p.row_active))
        } else {
            match status {
                button::Status::Hovered => Some(Background::Color(p.row_hover)),
                button::Status::Pressed => Some(Background::Color(p.row_active)),
                button::Status::Active | button::Status::Disabled => None,
            }
        };
        button::Style {
            background: bg,
            text_color: p.text_primary,
            border: border::rounded(radius::CHAT_ROW),
            ..Default::default()
        }
    }
}

pub fn filter_chip(
    mode: ThemeMode,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    let p = palette(mode);
    filter_chip_colored(mode, active, p.filter_active_bg, p.filter_active_fg)
}

pub fn chats_filter_chip(
    mode: ThemeMode,
    toolbar: ChatsToolbarPalette,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    filter_chip_colored(mode, active, toolbar.chip_bg, toolbar.chip_fg)
}

fn filter_chip_colored(
    mode: ThemeMode,
    active: bool,
    active_bg: Color,
    active_fg: Color,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let p = palette(mode);
        if active {
            let bg = match status {
                button::Status::Hovered | button::Status::Pressed => active_bg.scale_alpha(0.92),
                button::Status::Active | button::Status::Disabled => active_bg,
            };
            return button::Style {
                background: Some(Background::Color(bg)),
                text_color: active_fg,
                border: Border {
                    color: p.border_divider,
                    width: 1.0,
                    radius: radius::PILL.into(),
                },
                ..Default::default()
            };
        }
        let bg = match status {
            button::Status::Hovered => Some(Background::Color(p.row_hover)),
            button::Status::Pressed => Some(Background::Color(p.row_active)),
            button::Status::Active | button::Status::Disabled => {
                Some(Background::Color(p.filter_inactive_bg))
            }
        };
        button::Style {
            background: bg,
            text_color: p.filter_inactive_fg,
            border: Border {
                color: p.border_divider,
                width: 1.0,
                radius: radius::PILL.into(),
            },
            ..Default::default()
        }
    }
}

pub fn archived_banner(mode: ThemeMode) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let p = palette(mode);
        let bg = match status {
            button::Status::Hovered => Some(Background::Color(p.row_hover)),
            button::Status::Pressed => Some(Background::Color(p.row_active)),
            button::Status::Active | button::Status::Disabled => None,
        };
        button::Style {
            background: bg,
            text_color: p.text_primary,
            border: border::rounded(radius::CHAT_ROW),
            ..Default::default()
        }
    }
}

pub fn icon_button(mode: ThemeMode) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let p = palette(mode);
        let bg = match status {
            button::Status::Hovered => Some(Background::Color(p.row_hover)),
            button::Status::Pressed => Some(Background::Color(p.row_active)),
            button::Status::Active | button::Status::Disabled => None,
        };
        let fg = match status {
            button::Status::Disabled => p.text_disabled,
            button::Status::Hovered | button::Status::Pressed => p.text_primary,
            button::Status::Active => p.text_secondary,
        };
        button::Style {
            background: bg,
            text_color: fg,
            border: border::rounded(radius::PILL),
            ..Default::default()
        }
    }
}

pub fn ptt_speed_pill(mode: ThemeMode) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, _status| {
        let p = palette(mode);
        button::Style {
            background: Some(Background::Color(p.ptt_speed_pill_bg)),
            text_color: p.ptt_speed_pill_text,
            border: border::rounded(radius::PILL),
            ..Default::default()
        }
    }
}

pub fn ptt_dot(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(color)),
        border: border::rounded(radius::PILL),
        ..Default::default()
    }
}

pub fn send_button(mode: ThemeMode) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let p = palette(mode);
        let (bg, fg) = match status {
            button::Status::Active => (p.accent, p.on_accent),
            button::Status::Hovered => (p.accent_hover, p.on_accent),
            button::Status::Pressed => (p.accent_alt, p.on_accent),
            button::Status::Disabled => (p.surface_elevated, p.text_disabled),
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: fg,
            border: border::rounded(radius::PILL),
            ..Default::default()
        }
    }
}

pub fn new_chat_button(
    mode: ThemeMode,
    toolbar: ChatsToolbarPalette,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let p = palette(mode);
        let (bg, fg) = match status {
            button::Status::Active => (toolbar.button_bg, toolbar.button_fg),
            button::Status::Hovered => (toolbar.button_bg_hover, toolbar.button_fg),
            button::Status::Pressed => (toolbar.button_bg_pressed, toolbar.button_fg),
            button::Status::Disabled => (p.surface_elevated, p.text_disabled),
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: fg,
            border: border::rounded(radius::PILL),
            ..Default::default()
        }
    }
}

pub fn primary_pill_button(mode: ThemeMode) -> impl Fn(&Theme, button::Status) -> button::Style {
    send_button(mode)
}

/// A day in the jump-to-date calendar; days of the neighbouring months are dimmed.
pub fn calendar_day(
    mode: ThemeMode,
    selected: bool,
    in_month: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let p = palette(mode);
        let (background, text_color) = match status {
            button::Status::Disabled => (None, p.text_disabled),
            _ if selected => (Some(p.accent), p.on_accent),
            button::Status::Hovered | button::Status::Pressed => {
                (Some(p.row_hover), p.text_primary)
            }
            button::Status::Active if in_month => (None, p.text_primary),
            button::Status::Active => (None, p.text_muted),
        };
        button::Style {
            background: background.map(Background::Color),
            text_color,
            border: border::rounded(radius::PILL),
            ..Default::default()
        }
    }
}

pub fn secondary_pill_button(mode: ThemeMode) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let p = palette(mode);
        let bg = match status {
            button::Status::Hovered => Some(Background::Color(p.row_hover)),
            button::Status::Pressed => Some(Background::Color(p.row_active)),
            button::Status::Active | button::Status::Disabled => None,
        };
        let fg = match status {
            button::Status::Disabled => p.text_disabled,
            _ => p.text_primary,
        };
        button::Style {
            background: bg,
            text_color: fg,
            border: Border {
                color: p.border_divider,
                width: 1.0,
                radius: radius::PILL.into(),
            },
            ..Default::default()
        }
    }
}

pub fn text_link_button(mode: ThemeMode) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let p = palette(mode);
        let fg = match status {
            button::Status::Hovered | button::Status::Pressed => p.accent_hover,
            button::Status::Disabled => p.text_disabled,
            button::Status::Active => p.accent,
        };
        button::Style {
            background: None,
            text_color: fg,
            border: Border::default(),
            ..Default::default()
        }
    }
}

pub fn reaction_pill(
    mode: ThemeMode,
    from_me: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let p = palette(mode);
        let base_bg = if from_me {
            p.reaction_active_bg
        } else {
            p.reaction_bg
        };
        let bg = match status {
            button::Status::Hovered => p.row_hover,
            button::Status::Pressed => p.row_active,
            button::Status::Active | button::Status::Disabled => base_bg,
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: p.text_primary,
            border: Border {
                color: if from_me { p.accent } else { p.reaction_border },
                width: 1.0,
                radius: radius::PILL.into(),
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn danger_row_button(mode: ThemeMode) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let p = palette(mode);
        let bg = match status {
            button::Status::Hovered | button::Status::Pressed => {
                Some(Background::Color(p.danger_hover))
            }
            button::Status::Active | button::Status::Disabled => None,
        };
        let fg = match status {
            button::Status::Disabled => p.text_disabled,
            _ => p.danger,
        };
        button::Style {
            background: bg,
            text_color: fg,
            border: border::rounded(radius::BUBBLE),
            ..Default::default()
        }
    }
}

pub fn menu_item_button(mode: ThemeMode) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let p = palette(mode);
        let bg = match status {
            button::Status::Hovered => Some(Background::Color(p.row_hover)),
            button::Status::Pressed => Some(Background::Color(p.row_active)),
            button::Status::Active | button::Status::Disabled => None,
        };
        let fg = match status {
            button::Status::Disabled => p.text_disabled,
            _ => p.text_primary,
        };
        button::Style {
            background: bg,
            text_color: fg,
            border: border::rounded(radius::BUBBLE),
            ..Default::default()
        }
    }
}

pub fn drawer_row_button(mode: ThemeMode) -> impl Fn(&Theme, button::Status) -> button::Style {
    menu_item_button(mode)
}

pub fn search_input(mode: ThemeMode) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_theme, status| {
        let p = palette(mode);
        let border_color = match status {
            text_input::Status::Focused { .. } => p.accent,
            text_input::Status::Hovered => p.border_divider,
            text_input::Status::Active | text_input::Status::Disabled => Color::TRANSPARENT,
        };
        text_input::Style {
            background: Background::Color(p.surface_elevated),
            border: Border {
                color: border_color,
                width: 1.0,
                radius: radius::PILL.into(),
            },
            icon: p.text_secondary,
            placeholder: p.text_secondary,
            value: p.text_primary,
            selection: p.accent.scale_alpha(0.32),
        }
    }
}

/// For fields on elevated surfaces, where the filled field alone would not show.
pub fn outlined_search_input(
    mode: ThemeMode,
) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |theme, status| {
        let base = search_input(mode)(theme, status);
        let p = palette(mode);
        let (color, width) = match status {
            text_input::Status::Focused { .. } => (p.accent, 2.0),
            text_input::Status::Hovered
            | text_input::Status::Active
            | text_input::Status::Disabled => (p.border_divider, 1.0),
        };
        text_input::Style {
            border: Border {
                color,
                width,
                ..base.border
            },
            ..base
        }
    }
}

pub fn search_input_borderless(
    mode: ThemeMode,
) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_theme, _status| {
        let p = palette(mode);
        text_input::Style {
            background: Background::Color(Color::TRANSPARENT),
            border: Border::default(),
            icon: p.text_secondary,
            placeholder: p.text_secondary,
            value: p.text_primary,
            selection: p.accent.scale_alpha(0.32),
        }
    }
}

pub fn composer_input(mode: ThemeMode) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_theme, status| {
        let p = palette(mode);
        let border_color = match status {
            text_input::Status::Focused { .. } => p.accent.scale_alpha(0.5),
            text_input::Status::Hovered => p.border_divider,
            text_input::Status::Active | text_input::Status::Disabled => p.border_divider,
        };
        text_input::Style {
            background: Background::Color(p.composer_input),
            border: Border {
                color: border_color,
                width: 1.0,
                radius: radius::COMPOSER.into(),
            },
            icon: p.text_secondary,
            placeholder: p.text_secondary,
            value: p.text_primary,
            selection: p.accent.scale_alpha(0.32),
        }
    }
}

pub fn composer_input_borderless(
    mode: ThemeMode,
) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    search_input_borderless(mode)
}

pub fn composer_editor(
    mode: ThemeMode,
) -> impl Fn(&Theme, text_editor::Status) -> text_editor::Style {
    move |_theme, _status| {
        let p = palette(mode);
        text_editor::Style {
            background: Background::Color(Color::TRANSPARENT),
            border: Border::default(),
            placeholder: p.text_secondary,
            value: p.text_primary,
            selection: p.accent.scale_alpha(0.32),
        }
    }
}

pub fn pairing_input(mode: ThemeMode) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_theme, status| {
        let p = palette(mode);
        let border_color = match status {
            text_input::Status::Focused { .. } => p.accent,
            text_input::Status::Hovered => p.text_secondary,
            text_input::Status::Active => p.pairing_card_border,
            text_input::Status::Disabled => p.text_disabled,
        };
        text_input::Style {
            background: Background::Color(p.pairing_card),
            border: Border {
                color: border_color,
                width: 1.0,
                radius: radius::PILL.into(),
            },
            icon: p.text_secondary,
            placeholder: p.text_secondary,
            value: p.text_primary,
            selection: p.accent.scale_alpha(0.32),
        }
    }
}

pub fn scrollbar(mode: ThemeMode) -> impl Fn(&Theme, scrollable::Status) -> scrollable::Style {
    move |_theme, status| {
        let p = palette(mode);
        let (v_thumb, h_thumb) = match status {
            scrollable::Status::Active { .. } => (p.scrollbar_thumb, p.scrollbar_thumb),
            scrollable::Status::Hovered {
                is_vertical_scrollbar_hovered,
                is_horizontal_scrollbar_hovered,
                ..
            } => (
                if is_vertical_scrollbar_hovered {
                    p.scrollbar_thumb_hover
                } else {
                    p.scrollbar_thumb
                },
                if is_horizontal_scrollbar_hovered {
                    p.scrollbar_thumb_hover
                } else {
                    p.scrollbar_thumb
                },
            ),
            scrollable::Status::Dragged {
                is_vertical_scrollbar_dragged,
                is_horizontal_scrollbar_dragged,
                ..
            } => (
                if is_vertical_scrollbar_dragged {
                    p.scrollbar_thumb_hover
                } else {
                    p.scrollbar_thumb
                },
                if is_horizontal_scrollbar_dragged {
                    p.scrollbar_thumb_hover
                } else {
                    p.scrollbar_thumb
                },
            ),
        };

        let make_rail = |thumb: Color| scrollable::Rail {
            background: None,
            border: Border::default(),
            scroller: scrollable::Scroller {
                background: Background::Color(thumb),
                border: border::rounded(radius::XS),
            },
        };

        scrollable::Style {
            container: container::Style::default(),
            vertical_rail: make_rail(v_thumb),
            horizontal_rail: make_rail(h_thumb),
            gap: None,
            auto_scroll: scrollable::AutoScroll {
                background: Background::Color(p.surface_elevated),
                border: Border {
                    color: p.border_divider,
                    width: 1.0,
                    radius: radius::PILL.into(),
                },
                shadow: Shadow::default(),
                icon: p.text_secondary,
            },
        }
    }
}

pub fn checkbox(
    mode: ThemeMode,
) -> impl Fn(&Theme, widget::checkbox::Status) -> widget::checkbox::Style {
    move |_theme, status| {
        let p = palette(mode);
        let (checked, disabled) = match status {
            widget::checkbox::Status::Active { is_checked }
            | widget::checkbox::Status::Hovered { is_checked } => (is_checked, false),
            widget::checkbox::Status::Disabled { is_checked } => (is_checked, true),
        };
        let bg = if disabled {
            p.surface_elevated
        } else if checked {
            p.accent
        } else {
            Color::TRANSPARENT
        };
        let border_color = if disabled {
            p.text_disabled
        } else if checked {
            p.accent
        } else {
            p.text_secondary
        };
        widget::checkbox::Style {
            background: Background::Color(bg),
            icon_color: p.on_accent,
            border: Border {
                color: border_color,
                width: 1.5,
                radius: radius::XS.into(),
            },
            text_color: Some(p.text_primary),
        }
    }
}

pub fn radio(mode: ThemeMode) -> impl Fn(&Theme, widget::radio::Status) -> widget::radio::Style {
    move |_theme, status| {
        let p = palette(mode);
        let selected = match status {
            widget::radio::Status::Active { is_selected }
            | widget::radio::Status::Hovered { is_selected } => is_selected,
        };
        widget::radio::Style {
            background: Background::Color(Color::TRANSPARENT),
            dot_color: p.accent,
            border_width: 2.0,
            border_color: if selected { p.accent } else { p.text_secondary },
            text_color: Some(p.text_primary),
        }
    }
}

pub fn toggler(
    mode: ThemeMode,
) -> impl Fn(&Theme, widget::toggler::Status) -> widget::toggler::Style {
    move |_theme, status| {
        let p = palette(mode);
        let (toggled, disabled) = match status {
            widget::toggler::Status::Active { is_toggled }
            | widget::toggler::Status::Hovered { is_toggled } => (is_toggled, false),
            widget::toggler::Status::Disabled { is_toggled } => (is_toggled, true),
        };
        let bg = if disabled {
            p.surface_elevated
        } else if toggled {
            p.accent
        } else {
            p.text_disabled
        };
        let fg = if toggled { p.on_accent } else { p.text_primary };
        widget::toggler::Style {
            background: Background::Color(bg),
            background_border_width: 0.0,
            background_border_color: Color::TRANSPARENT,
            foreground: Background::Color(fg),
            foreground_border_width: 0.0,
            foreground_border_color: Color::TRANSPARENT,
            text_color: Some(p.text_primary),
            border_radius: None,
            padding_ratio: 0.15,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AccountKind;
    use crate::theme::{chats_toolbar, iced_theme};

    const STATUSES: [button::Status; 4] = [
        button::Status::Active,
        button::Status::Hovered,
        button::Status::Pressed,
        button::Status::Disabled,
    ];

    fn solid(style: &button::Style) -> Color {
        match style.background {
            Some(Background::Color(color)) => color,
            _ => panic!("expected a solid background"),
        }
    }

    fn chroma(color: Color) -> f32 {
        color.r.max(color.g).max(color.b) - color.r.min(color.g).min(color.b)
    }

    fn luminance(color: Color) -> f32 {
        let linear = |channel: f32| {
            if channel <= 0.04045 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    }

    fn contrast(a: Color, b: Color) -> f32 {
        let (hi, lo) = (
            luminance(a).max(luminance(b)),
            luminance(a).min(luminance(b)),
        );
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn a_light_business_toolbar_is_neutral_while_the_send_button_keeps_the_accent() {
        let theme = iced_theme(ThemeMode::Light);
        let p = palette(ThemeMode::Light);
        let business = *chats_toolbar(ThemeMode::Light, AccountKind::Business);
        for status in [
            button::Status::Active,
            button::Status::Hovered,
            button::Status::Pressed,
        ] {
            let new_chat = new_chat_button(ThemeMode::Light, business)(&theme, status);
            let send = send_button(ThemeMode::Light)(&theme, status);
            assert_ne!(new_chat.background, send.background, "{status:?}");
        }
        let new_chat = new_chat_button(ThemeMode::Light, business)(&theme, button::Status::Active);
        assert!(chroma(solid(&new_chat)) < 0.05);
        assert!(chroma(business.title) < 0.05);
        let send = send_button(ThemeMode::Light)(&theme, button::Status::Active);
        assert_eq!(solid(&send), p.accent);

        let chip =
            chats_filter_chip(ThemeMode::Light, business, true)(&theme, button::Status::Active);
        assert!(chroma(solid(&chip)) < 0.05);
        assert!(chroma(chip.text_color) < 0.05);
    }

    #[test]
    fn a_light_consumer_toolbar_keeps_the_green_it_always_had() {
        let theme = iced_theme(ThemeMode::Light);
        let p = palette(ThemeMode::Light);
        let consumer = *chats_toolbar(ThemeMode::Light, AccountKind::Consumer);
        assert_eq!(consumer.title, p.accent);
        assert_eq!(consumer.button_fg, p.on_accent);
        for status in STATUSES {
            let new_chat = new_chat_button(ThemeMode::Light, consumer)(&theme, status);
            let send = send_button(ThemeMode::Light)(&theme, status);
            assert_eq!(new_chat.background, send.background, "{status:?}");
            assert_eq!(new_chat.text_color, send.text_color, "{status:?}");
            for active in [true, false] {
                let chip = chats_filter_chip(ThemeMode::Light, consumer, active)(&theme, status);
                let shared = filter_chip(ThemeMode::Light, active)(&theme, status);
                assert_eq!(chip.background, shared.background, "{status:?} {active}");
                assert_eq!(chip.text_color, shared.text_color, "{status:?} {active}");
            }
        }
    }

    #[test]
    fn the_dark_toolbar_is_the_same_for_both_account_kinds_and_matches_the_shared_styles() {
        let theme = iced_theme(ThemeMode::Dark);
        let p = palette(ThemeMode::Dark);
        assert_eq!(
            chats_toolbar(ThemeMode::Dark, AccountKind::Business),
            chats_toolbar(ThemeMode::Dark, AccountKind::Consumer)
        );
        let toolbar = *chats_toolbar(ThemeMode::Dark, AccountKind::Business);
        assert_eq!(toolbar.title, p.text_primary);
        assert_eq!(toolbar.button_fg, p.on_accent);
        for status in STATUSES {
            let new_chat = new_chat_button(ThemeMode::Dark, toolbar)(&theme, status);
            let send = send_button(ThemeMode::Dark)(&theme, status);
            assert_eq!(new_chat.background, send.background, "{status:?}");
            assert_eq!(new_chat.text_color, send.text_color, "{status:?}");
            for active in [true, false] {
                let chip = chats_filter_chip(ThemeMode::Dark, toolbar, active)(&theme, status);
                let shared = filter_chip(ThemeMode::Dark, active)(&theme, status);
                assert_eq!(chip.background, shared.background, "{status:?} {active}");
                assert_eq!(chip.text_color, shared.text_color, "{status:?} {active}");
            }
        }
    }

    #[test]
    fn the_light_business_toolbar_stays_legible_on_the_panel() {
        let p = palette(ThemeMode::Light);
        let toolbar = *chats_toolbar(ThemeMode::Light, AccountKind::Business);
        assert!(contrast(toolbar.title, p.surface_default) >= 4.5);
        assert!(contrast(toolbar.chip_fg, toolbar.chip_bg) >= 4.5);
        for background in [
            toolbar.button_bg,
            toolbar.button_bg_hover,
            toolbar.button_bg_pressed,
        ] {
            assert!(contrast(toolbar.button_fg, background) >= 4.5);
            assert!(contrast(background, p.surface_default) >= 3.0);
        }
    }

    // iced_tiny_skia 0.14 `Engine::draw_quad` blits quad shadows without the clip mask,
    // so a shadow scrolled out of view still paints over the chat header.
    #[test]
    fn styles_never_paint_shadows_the_software_renderer_cannot_clip() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let theme = iced_theme(mode);
            let shadows = [
                message_bubble(mode, false, true)(&theme).shadow,
                message_bubble(mode, true, false)(&theme).shadow,
                date_separator_pill(mode)(&theme).shadow,
                e2e_notice_banner(mode)(&theme).shadow,
                surface_elevated(mode)(&theme).shadow,
                context_menu(mode)(&theme).shadow,
                menu_panel(mode)(&theme).shadow,
                composer_pill(mode)(&theme).shadow,
                reaction_pill(mode, false)(&theme, button::Status::Active).shadow,
            ];
            assert!(shadows.iter().all(|shadow| shadow.color.a == 0.0));
        }
    }

    #[test]
    fn message_bubble_corners_match_wds_grouping_rules() {
        let theme = iced_theme(ThemeMode::Dark);
        let p = palette(ThemeMode::Dark);

        let first_in = message_bubble(ThemeMode::Dark, false, true)(&theme);
        assert_eq!(
            first_in.background,
            Some(Background::Color(p.bubble_incoming))
        );
        assert_eq!(first_in.border.radius.top_left, 0.0);
        assert_eq!(first_in.border.radius.top_right, radius::BUBBLE);
        assert_eq!(first_in.border.radius.bottom_right, radius::BUBBLE);
        assert_eq!(first_in.border.radius.bottom_left, radius::BUBBLE);

        let first_out = message_bubble(ThemeMode::Dark, true, true)(&theme);
        assert_eq!(
            first_out.background,
            Some(Background::Color(p.bubble_outgoing))
        );
        assert_eq!(first_out.border.radius.top_left, radius::BUBBLE);
        assert_eq!(first_out.border.radius.top_right, 0.0);
        assert_eq!(first_out.border.radius.bottom_right, radius::BUBBLE);
        assert_eq!(first_out.border.radius.bottom_left, radius::BUBBLE);

        let grouped_out = message_bubble(ThemeMode::Dark, true, false)(&theme);
        assert_eq!(grouped_out.border.radius, Radius::new(radius::BUBBLE));
    }

    #[test]
    fn key_radii_and_surfaces_match_wds_spec() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let theme = iced_theme(mode);
            let p = palette(mode);

            let card = pairing_card(mode)(&theme);
            assert_eq!(card.border.radius, Radius::new(25.0));
            assert_eq!(card.border.width, 1.0);
            assert_eq!(card.border.color, p.pairing_card_border);

            let search = search_input(mode)(&theme, text_input::Status::Active);
            assert_eq!(search.border.radius, Radius::new(radius::PILL));

            let composer = composer_input(mode)(&theme, text_input::Status::Active);
            assert_eq!(composer.border.radius, Radius::new(radius::COMPOSER));

            let row_sel = chat_row(mode, true)(&theme, button::Status::Active);
            assert_eq!(row_sel.border.radius, Radius::new(radius::CHAT_ROW));
            assert_eq!(row_sel.background, Some(Background::Color(p.row_active)));

            let chip_on = filter_chip(mode, true)(&theme, button::Status::Active);
            assert_eq!(chip_on.border.radius, Radius::new(radius::PILL));
            assert_eq!(
                chip_on.background,
                Some(Background::Color(p.filter_active_bg))
            );
            assert_eq!(chip_on.text_color, p.filter_active_fg);

            let danger_hover = danger_row_button(mode)(&theme, button::Status::Hovered);
            assert_eq!(danger_hover.text_color, p.danger);
            assert_eq!(
                danger_hover.background,
                Some(Background::Color(p.danger_hover))
            );
        }
    }
}
