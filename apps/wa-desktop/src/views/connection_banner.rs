use super::{FONT_BOLD, FONT_MEDIUM};
use crate::model::{AuthState, ThemeMode};
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, palette, radius, spacing, styles, typography};
use iced::widget::text::LineHeight;
use iced::widget::{button, column, container, row, space, text};
use iced::{Alignment, Background, Element, Length, Padding, border};

const BADGE_SIZE: f32 = 48.0;
const BADGE_ICON_SIZE: f32 = 24.0;
const PROGRESS_HEIGHT: f32 = 3.0;
const LINE_HEIGHT: LineHeight = LineHeight::Relative(1.15);
const OFFLINE_SUBTITLE: &str = "Make sure your computer has an active internet connection.";

pub fn shows_shell(auth: &AuthState, has_local_chats: bool) -> bool {
    match auth {
        AuthState::Connected { .. } => true,
        AuthState::Connecting | AuthState::Syncing { .. } | AuthState::Disconnected { .. } => {
            has_local_chats
        }
        AuthState::Initializing | AuthState::NeedsPairing { .. } | AuthState::LoggedOut { .. } => {
            false
        }
    }
}

pub fn connection_banner(state: &AppState) -> Option<Element<'_, Message>> {
    let mode = state.theme_mode;
    match &state.auth {
        AuthState::Disconnected { .. } => Some(banner(
            mode,
            Icon::Refresh,
            "Computer not connected",
            OFFLINE_SUBTITLE,
            BannerExtra::Reconnect,
        )),
        AuthState::Connecting => Some(banner(
            mode,
            Icon::Refresh,
            "Connecting to WhatsApp",
            OFFLINE_SUBTITLE,
            BannerExtra::None,
        )),
        AuthState::Syncing { progress, .. } => {
            let percent = (*progress).min(100);
            Some(banner(
                mode,
                Icon::Refresh,
                "Syncing chats",
                &format!("{percent}%"),
                BannerExtra::Progress(percent),
            ))
        }
        AuthState::Initializing
        | AuthState::NeedsPairing { .. }
        | AuthState::Connected { .. }
        | AuthState::LoggedOut { .. } => None,
    }
}

enum BannerExtra {
    None,
    Reconnect,
    Progress(u8),
}

fn banner<'a>(
    mode: ThemeMode,
    glyph: Icon,
    title: &'a str,
    subtitle: &str,
    extra: BannerExtra,
) -> Element<'a, Message> {
    let p = palette(mode);
    let badge = container(icon(glyph, BADGE_ICON_SIZE, p.surface_default))
        .width(Length::Fixed(BADGE_SIZE))
        .height(Length::Fixed(BADGE_SIZE))
        .center_x(Length::Fixed(BADGE_SIZE))
        .center_y(Length::Fixed(BADGE_SIZE))
        .style(move |_theme| container::Style {
            background: Some(Background::Color(p.warning)),
            border: border::rounded(radius::PILL),
            ..Default::default()
        });

    let heading = text(title)
        .size(typography::CHAT_TITLE)
        .font(FONT_BOLD)
        .line_height(LINE_HEIGHT)
        .color(p.text_primary);
    let detail = text(subtitle.to_owned())
        .size(typography::CHAT_PREVIEW)
        .line_height(LINE_HEIGHT)
        .color(p.text_secondary);

    let body = match extra {
        BannerExtra::None => column![heading, detail],
        BannerExtra::Reconnect => column![
            heading,
            detail,
            button(
                text("Reconnect")
                    .size(typography::CHAT_PREVIEW)
                    .line_height(LINE_HEIGHT)
                    .font(FONT_MEDIUM),
            )
            .padding(0)
            .style(styles::text_link_button(mode))
            .on_press(Message::ReconnectSession),
        ],
        BannerExtra::Progress(percent) => column![heading, detail, progress_bar(mode, percent)],
    }
    .spacing(spacing::XXS)
    .width(Length::Fill);

    container(
        container(
            row![badge, body]
                .spacing(spacing::MD)
                .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding(Padding::from([spacing::XS, spacing::LG]))
        .style(styles::surface_elevated(mode)),
    )
    .width(Length::Fill)
    .padding(Padding {
        top: 0.0,
        right: spacing::MD,
        bottom: spacing::SM,
        left: spacing::MD,
    })
    .into()
}

fn progress_bar<'a>(mode: ThemeMode, percent: u8) -> Element<'a, Message> {
    let p = palette(mode);
    let filled = u16::from(percent);
    let remaining = 100 - filled;
    container(row![
        container(space())
            .width(Length::FillPortion(filled))
            .height(Length::Fixed(PROGRESS_HEIGHT))
            .style(move |_theme| container::Style {
                background: Some(Background::Color(p.accent)),
                border: border::rounded(radius::PILL),
                ..Default::default()
            }),
        space().width(Length::FillPortion(remaining)),
    ])
    .width(Length::Fill)
    .height(Length::Fixed(PROGRESS_HEIGHT))
    .style(move |_theme| container::Style {
        background: Some(Background::Color(p.border_divider)),
        border: border::rounded(radius::PILL),
        ..Default::default()
    })
    .into()
}
