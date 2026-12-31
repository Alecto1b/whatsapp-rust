//! Settings > Chats and its Media upload quality page, laid out like WA Web's
//! `WAWebChatsSettingsDrawer` and `WAWebMediaUploadQualitySettings`. Spell check has no
//! counterpart in iced's text editor, so its row is left out.

use crate::model::{SettingsPage, ThemeMode, WallpaperPreset};
use crate::state::chat_settings::ChatSettingsAction;
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, palette, spacing, styles, typography};
use iced::widget::{button, column, container, radio, row, text, toggler};
use iced::{Alignment, Element, Length, Padding};

pub(super) fn page(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let chats = state.account.chats;
    column![
        section(
            mode,
            "Display",
            [
                nav_row(
                    mode,
                    "Theme",
                    Some(state.theme_summary()),
                    Message::ChatSettings(ChatSettingsAction::OpenTheme),
                ),
                nav_row(
                    mode,
                    "Wallpaper",
                    Some(chats.wallpaper.preset.label()),
                    Message::OpenSettingsPage(SettingsPage::Wallpaper),
                ),
            ],
        ),
        section(
            mode,
            "Chat settings",
            [
                nav_row(
                    mode,
                    "Media upload quality",
                    None,
                    Message::OpenSettingsPage(SettingsPage::MediaUploadQuality),
                ),
                switch_row(
                    mode,
                    "Enter is send",
                    "Enter key will send your message",
                    chats.enter_is_send,
                    |on| Message::ChatSettings(ChatSettingsAction::SetEnterIsSend(on)),
                ),
            ],
        ),
    ]
    .spacing(spacing::XL)
    .padding(Padding::from([spacing::MD, spacing::XL]))
    .width(Length::Fill)
    .into()
}

pub(super) fn wallpaper_page(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let choice = state.account.chats.wallpaper;
    let p = palette(mode);
    let colors = WallpaperPreset::ALL.map(|value| {
        let choose = |preset| Message::ChatSettings(ChatSettingsAction::SetWallpaperPreset(preset));
        let mark = radio("", value, Some(choice.preset), choose)
            .size(18.0)
            .spacing(0)
            .style(styles::radio(mode));
        let swatch = container(iced::widget::space())
            .width(24)
            .height(18)
            .style(move |_| container::Style {
                background: Some(crate::theme::wallpaper::background(mode, value).into()),
                border: iced::Border {
                    width: 1.,
                    color: p.border_divider,
                    radius: 4.into(),
                },
                ..Default::default()
            });
        button(
            row![
                mark,
                text(value.label())
                    .size(typography::SECTION_TITLE)
                    .color(p.text_primary)
                    .width(Length::Fill),
                swatch
            ]
            .spacing(spacing::LG)
            .align_y(Alignment::Center),
        )
        .on_press(choose(value))
        .width(Length::Fill)
        .padding(Padding::from([spacing::SM, spacing::MD]))
        .style(styles::drawer_row_button(mode))
        .into()
    });
    column![
        text("Applies to all chats on this computer.")
            .size(typography::CHAT_PREVIEW)
            .color(p.text_secondary),
        section(mode, "Background color", colors),
        switch_row(
            mode,
            "Show doodles",
            "Show the built-in pattern over the color",
            choice.doodles,
            |on| Message::ChatSettings(ChatSettingsAction::SetWallpaperDoodles(on))
        ),
        button(text("Reset wallpaper").color(p.text_primary))
            .on_press(Message::ChatSettings(ChatSettingsAction::ResetWallpaper))
            .style(styles::drawer_row_button(mode))
            .padding(Padding::from([spacing::SM, spacing::MD])),
    ]
    .spacing(spacing::MD)
    .padding(Padding::from([spacing::MD, spacing::XL]))
    .width(Length::Fill)
    .into()
}

pub(super) fn upload_quality_page(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let hd = state.account.chats.hd_uploads;
    let options = [
        (
            false,
            "Standard quality",
            "Standard media uses less storage and is faster to send",
        ),
        (
            true,
            "HD quality",
            "HD media is slower to send, can be 6 times larger",
        ),
    ];
    column(
        options
            .into_iter()
            .map(|(value, title, detail)| quality_option(mode, value, hd, title, detail)),
    )
    .spacing(spacing::SM)
    .padding(Padding::from([spacing::MD, spacing::XL]))
    .width(Length::Fill)
    .into()
}

fn quality_option<'a>(
    mode: ThemeMode,
    value: bool,
    picked: bool,
    title: &'a str,
    detail: &'a str,
) -> Element<'a, Message> {
    let p = palette(mode);
    let choose = Message::ChatSettings(ChatSettingsAction::SetHdUploads(value));
    let mark = radio("", value, Some(picked), |hd| {
        Message::ChatSettings(ChatSettingsAction::SetHdUploads(hd))
    })
    .size(18.0)
    .spacing(0)
    .style(styles::radio(mode));
    button(
        row![
            mark,
            column![
                text(title)
                    .size(typography::SECTION_TITLE)
                    .color(p.text_primary),
                text(detail)
                    .size(typography::FILTER_CHIP)
                    .color(p.text_secondary),
            ]
            .spacing(spacing::XS)
            .width(Length::Fill),
        ]
        .spacing(spacing::LG)
        .align_y(Alignment::Center),
    )
    .on_press(choose)
    .padding(Padding::from([spacing::SM, spacing::MD]))
    .width(Length::Fill)
    .style(styles::drawer_row_button(mode))
    .into()
}

fn section<'a, const N: usize>(
    mode: ThemeMode,
    title: &'a str,
    rows: [Element<'a, Message>; N],
) -> Element<'a, Message> {
    let heading = text(title)
        .size(typography::FILTER_CHIP)
        .color(palette(mode).text_secondary);
    column(std::iter::once(heading.into()).chain(rows))
        .spacing(spacing::LG)
        .into()
}

fn labels<'a>(mode: ThemeMode, title: &'a str, detail: Option<&'a str>) -> Element<'a, Message> {
    let p = palette(mode);
    column![
        text(title)
            .size(typography::SECTION_TITLE)
            .color(p.text_primary)
    ]
    .push(detail.map(|detail| {
        text(detail)
            .size(typography::FILTER_CHIP)
            .color(p.text_secondary)
    }))
    .spacing(spacing::XS)
    .into()
}

fn nav_row<'a>(
    mode: ThemeMode,
    title: &'a str,
    detail: Option<&'a str>,
    open: Message,
) -> Element<'a, Message> {
    button(
        row![
            container(labels(mode, title, detail)).width(Length::Fill),
            icon(Icon::ChevronRight, 14.0, palette(mode).text_muted),
        ]
        .align_y(Alignment::Center)
        .spacing(spacing::MD),
    )
    .on_press(open)
    .padding(Padding::from([spacing::SM, spacing::MD]))
    .width(Length::Fill)
    .style(styles::drawer_row_button(mode))
    .into()
}

fn switch_row<'a>(
    mode: ThemeMode,
    title: &'a str,
    detail: &'a str,
    on: bool,
    flip: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    let flipped = flip(!on);
    let switch = toggler(on)
        .size(20.0)
        .style(styles::toggler(mode))
        .on_toggle(flip);
    button(
        row![
            container(labels(mode, title, Some(detail))).width(Length::Fill),
            switch,
        ]
        .align_y(Alignment::Center)
        .spacing(spacing::MD),
    )
    .on_press(flipped)
    .padding(Padding::from([spacing::SM, spacing::MD]))
    .width(Length::Fill)
    .style(styles::drawer_row_button(mode))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::chat_settings::ChatSettingsAction;
    use crate::views::test_support::demo_state;
    use iced_test::simulator;

    #[test]
    fn clicking_enter_is_send_turns_it_off_and_the_page_shows_wa_webs_rows() {
        let state = demo_state("chats-settings");
        let mut ui = simulator(page(&state));
        for label in [
            "Display",
            "Theme",
            "Dark mode",
            "Chat settings",
            "Media upload quality",
        ] {
            assert!(ui.find(label).is_ok(), "{label} is missing");
        }
        let _ = ui.click("Enter is send");
        let messages: Vec<Message> = ui.into_messages().collect();
        assert!(matches!(
            messages.as_slice(),
            [Message::ChatSettings(ChatSettingsAction::SetEnterIsSend(
                false
            ))]
        ));
    }
}
