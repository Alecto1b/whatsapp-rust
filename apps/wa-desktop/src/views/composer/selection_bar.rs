use super::composer_button;
use crate::model::ThemeMode;
use crate::state::selection::{Selection, SelectionAction};
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, spacing, styles, typography};
use iced::widget::{button, container, row, space, text};
use iced::{Alignment, Element, Length, Padding};

pub fn view<'a>(state: &'a AppState, selection: &'a Selection) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let any = !selection.ids.is_empty();
    let action = |kind, enabled: bool, message| {
        action_button(mode, kind, enabled.then_some(Message::Selection(message)))
    };

    container(
        row![
            composer_button(
                mode,
                Icon::Close,
                false,
                Message::Selection(SelectionAction::Cancel),
            ),
            text(format!("{} selected", selection.ids.len()))
                .size(typography::CONV_HEADER_TITLE)
                .color(palette(mode).text_primary),
            space::horizontal(),
            action(Icon::Star, any, SelectionAction::Star),
            action(Icon::Trash, any, SelectionAction::RequestDelete),
            action(
                Icon::Forward,
                state.selection_can_forward(),
                SelectionAction::Forward
            ),
            action(Icon::Copy, any, SelectionAction::Copy),
        ]
        .spacing(spacing::MD)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(layout::HEADER_HEIGHT))
    .padding(Padding::from([0.0, spacing::XL]))
    .center_y(Length::Fixed(layout::HEADER_HEIGHT))
    .style(styles::surface_header(mode))
    .into()
}

fn action_button<'a>(
    mode: ThemeMode,
    kind: Icon,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let p = palette(mode);
    let tint = if on_press.is_some() {
        p.text_secondary
    } else {
        p.text_disabled
    };
    button(
        container(icon(kind, 21.0, tint))
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::Fixed(layout::HEADER_BUTTON))
    .height(Length::Fixed(layout::HEADER_BUTTON))
    .padding(0)
    .style(styles::icon_button(mode))
    .on_press_maybe(on_press)
    .into()
}
