//! WhatsApp Web's `WAWebPinMessageModal` and the keep-in-chat confirmation.

use super::super::FONT_BOLD;
use super::super::overlays::{check_indicator, confirm_card, modal, pill_button};
use super::DIALOG_WIDTH;
use crate::backend::pins::PinLength;
use crate::model::ThemeMode;
use crate::state::Message;
use crate::state::pins::{PinAction, PinDialog};
use crate::theme::{palette, spacing, styles, typography};
use iced::widget::{button, column, row, space, text};
use iced::{Alignment, Element, Length, Padding};

pub(super) fn view(mode: ThemeMode, dialog: &PinDialog) -> Element<'_, Message> {
    match dialog {
        PinDialog::ReplaceOldest(_) => confirm_card(
            mode,
            "Replace oldest pin?".to_string(),
            "Your new pin will replace the oldest one.",
            Message::Pins(PinAction::Dismiss),
            ("Continue", Message::Pins(PinAction::ReplaceOldest)),
        ),
        PinDialog::Length {
            length,
            replacing,
            may_disappear,
            ..
        } => length_dialog(mode, *length, replacing.is_some(), *may_disappear),
        PinDialog::UnkeepOwn(_) => unkeep_own(mode),
    }
}

fn length_dialog<'a>(
    mode: ThemeMode,
    chosen: PinLength,
    replacing: bool,
    may_disappear: bool,
) -> Element<'a, Message> {
    let p = palette(mode);
    let title = match replacing {
        true => "Choose how long your new pin lasts",
        false => "Choose how long your pin lasts",
    };
    let choices = PinLength::ALL.into_iter().map(|length| {
        button(
            row![
                check_indicator(mode, length == chosen, true),
                text(length.label())
                    .size(typography::MESSAGE_BODY)
                    .color(p.text_primary),
            ]
            .spacing(spacing::LG)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding(Padding::from([spacing::SM, 0.0]))
        .style(styles::menu_item_button(mode))
        .on_press(Message::Pins(PinAction::ChooseLength(length)))
        .into()
    });
    let note = |line: &'static str| {
        text(line)
            .size(typography::CHAT_PREVIEW)
            .color(p.text_secondary)
    };
    let buttons = row![
        space::horizontal(),
        pill_button("Cancel")
            .style(styles::secondary_pill_button(mode))
            .on_press(Message::Pins(PinAction::Dismiss)),
        pill_button("Pin")
            .style(styles::primary_pill_button(mode))
            .on_press(Message::Pins(PinAction::ConfirmPin)),
    ]
    .spacing(spacing::SM)
    .width(Length::Fill);
    modal(
        mode,
        DIALOG_WIDTH,
        column![
            text(title)
                .size(typography::PANEL_HEADER)
                .font(FONT_BOLD)
                .color(p.text_primary),
            note("You can unpin at any time."),
            column(choices),
        ]
        .push(may_disappear.then(|| note("Message may disappear before the pin.")))
        .push(buttons)
        .spacing(spacing::LG),
    )
}

fn unkeep_own<'a>(mode: ThemeMode) -> Element<'a, Message> {
    let buttons = row![
        space::horizontal(),
        pill_button("Cancel")
            .style(styles::secondary_pill_button(mode))
            .on_press(Message::Pins(PinAction::Dismiss)),
        pill_button("OK")
            .style(styles::primary_pill_button(mode))
            .on_press(Message::Pins(PinAction::ConfirmUnkeep)),
    ]
    .spacing(spacing::SM)
    .width(Length::Fill);
    modal(
        mode,
        DIALOG_WIDTH,
        column![
            text(
                "This is your message. If you choose to unkeep it, no one else can keep it \
                 again in the chat."
            )
            .size(typography::CHAT_PREVIEW)
            .color(palette(mode).text_secondary),
            buttons,
        ]
        .spacing(spacing::LG),
    )
}
