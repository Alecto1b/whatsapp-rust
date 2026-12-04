use crate::state::{AppState, Message};
use crate::theme;
use iced::widget::{container, text};
use iced::{Element, Length};

pub fn root(state: &AppState) -> Element<'_, Message> {
    let p = theme::palette(state.theme_mode);
    container(text("WhatsApp Desktop").size(22).color(p.text_primary))
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into()
}
