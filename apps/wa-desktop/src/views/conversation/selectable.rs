use super::super::motion::{Effect, reveal};
use super::super::overlays::check_indicator;
use crate::model::ThemeMode;
use crate::state::Message;
use crate::state::selection::SelectionAction;
use crate::theme::{palette, radius};
use iced::border;
use iced::widget::{button, container, row, space, stack};
use iced::{Alignment, Background, Element, Length};
use std::sync::Arc;

const CHECKBOX_COLUMN: f32 = 40.0;

/// A timeline row in selection mode: a checkbox, and the whole row toggles it. `lane` is how far
/// the checkbox column has opened.
pub fn selectable<'a>(
    mode: ThemeMode,
    selected: bool,
    message_id: Arc<str>,
    content: Element<'a, Message>,
    lane: f32,
) -> Element<'a, Message> {
    let p = palette(mode);
    let checkbox =
        container(check_indicator(mode, selected, false)).center_x(Length::Fixed(CHECKBOX_COLUMN));
    let marked = row![reveal(checkbox, Effect::GrowX, lane), content,].align_y(Alignment::Center);

    let toggle = button(space().width(Length::Fill).height(Length::Fill))
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(0)
        .style(move |_theme, status| {
            let alpha = match (selected, status) {
                (true, _) => 0.12,
                (false, button::Status::Hovered | button::Status::Pressed) => 0.05,
                (false, button::Status::Active | button::Status::Disabled) => 0.0,
            };
            button::Style {
                background: Some(Background::Color(p.accent.scale_alpha(alpha))),
                border: border::rounded(radius::QUOTE),
                ..Default::default()
            }
        })
        .on_press(Message::Selection(SelectionAction::Toggle(message_id)));

    stack![marked, toggle].width(Length::Fill).into()
}
