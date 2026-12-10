use super::{FONT_MEDIUM, header_button};
use crate::backend::api::CodeSet;
use crate::model::RightDrawerMode;
use crate::state::security_code::{SecurityCode, ShownCode, digit_groups};
use crate::state::{AppState, Message};
use crate::theme::{Icon, WaPalette, icon, layout, palette, spacing, styles, typography};
use iced::font::{Family, Font};
use iced::widget::{button, column, container, row, scrollable, text};
use iced::{Alignment, Element, Length, Padding};

const GROUPS_PER_ROW: usize = 4;
const CODE_SIZE: f32 = 20.0;
const ILLUSTRATION_SIZE: f32 = 96.0;
const CODE_FONT: Font = Font {
    family: Family::Monospace,
    ..Font::DEFAULT
};

pub fn view(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let name = state
        .active_chat()
        .map_or("this contact", |chat| chat.title.as_ref());

    let header = container(
        row![
            header_button(Icon::Back, p.text_secondary)
                .style(styles::icon_button(mode))
                .on_press(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo)),
            text("Verify security code")
                .size(typography::CONV_HEADER_TITLE)
                .font(FONT_MEDIUM)
                .color(p.text_primary),
        ]
        .spacing(spacing::MD)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(layout::HEADER_HEIGHT))
    .padding(Padding::from([0.0, spacing::MD]))
    .center_y(Length::Fixed(layout::HEADER_HEIGHT))
    .style(styles::surface_header(mode));

    let code: Element<'_, Message> = match state.active_security_code() {
        Some(SecurityCode::Ready(shown)) => code_with_switch(mode, p, shown),
        Some(SecurityCode::Failed(error)) => {
            text(format!("Couldn't load the security code. {error}"))
                .size(typography::CHAT_PREVIEW)
                .color(p.text_secondary)
                .into()
        }
        Some(SecurityCode::Loading) | None => text("Loading security code…")
            .size(typography::CHAT_PREVIEW)
            .color(p.text_secondary)
            .into(),
    };

    let body = column![
        container(icon(Icon::Lock, ILLUSTRATION_SIZE, p.accent))
            .width(Length::Fill)
            .center_x(Length::Fill)
            .padding(Padding::from([spacing::XL, 0.0])),
        container(code).width(Length::Fill).center_x(Length::Fill),
        text(format!(
            "To verify that messages and calls with {name} are end-to-end encrypted, \
             compare the numbers above with their device."
        ))
        .size(typography::CHAT_PREVIEW)
        .color(p.text_secondary),
    ]
    .spacing(spacing::XL)
    .padding(Padding::from([spacing::MD, spacing::XL]));

    column![header, scrollable(body).height(Length::Fill)]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn code_with_switch<'a>(
    mode: crate::model::ThemeMode,
    p: &WaPalette,
    shown: &'a ShownCode,
) -> Element<'a, Message> {
    let digits = column(
        digit_groups(shown.code())
            .chunks(GROUPS_PER_ROW)
            .map(|line| {
                row(line.iter().map(|group| {
                    text(*group)
                        .size(CODE_SIZE)
                        .font(CODE_FONT)
                        .color(p.text_primary)
                        .into()
                }))
                .spacing(spacing::XL)
                .into()
            }),
    )
    .spacing(spacing::MD)
    .align_x(Alignment::Center);
    let Some(other) = shown.other_set() else {
        return digits.into();
    };
    let label = match other {
        CodeSet::Older => "Try an older set of numbers",
        CodeSet::Newer => "Try a newer set of numbers",
    };
    let switch = button(text(label).size(typography::CHAT_PREVIEW).font(FONT_MEDIUM))
        .padding(Padding::from([spacing::SM, spacing::LG]))
        .style(styles::secondary_pill_button(mode))
        .on_press(Message::SwitchSecurityCode);
    column![digits, switch]
        .spacing(spacing::XL)
        .align_x(Alignment::Center)
        .into()
}
