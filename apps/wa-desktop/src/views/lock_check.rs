//! Stands in for the whole app until the account's chat locks have been read once.

use super::overlays::pill_button;
use super::{FONT_BOLD, spinner};
use crate::backend::chat_lock::LockCheck;
use crate::model::{AuthState, Confirmation};
use crate::state::chat_lock::ChatLockAction;
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, palette, spacing, styles, typography};
use iced::widget::{column, container, text};
use iced::{Alignment, Element, Length};

const ICON_SIZE: f32 = 48.0;

pub fn view(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let failed = state.chat_lock.check() == LockCheck::Failed;
    let offline = matches!(state.auth, AuthState::Disconnected { .. });
    let title = if failed {
        "Couldn't check your locked chats"
    } else {
        "Checking your locked chats"
    };
    let body = if offline {
        "Connect to the internet to finish. Your chats stay hidden until then."
    } else {
        "Your chats stay hidden until this is done, so a locked one can't show up."
    };
    let indicator: Element<'_, Message> = if failed || offline {
        icon(Icon::Lock, ICON_SIZE, p.text_muted).into()
    } else {
        spinner::spinner(mode, state.spinner_frame).into()
    };

    container(
        column![
            indicator,
            text(title)
                .size(typography::PANEL_HEADER)
                .font(FONT_BOLD)
                .color(p.text_primary),
            text(body)
                .size(typography::CHAT_PREVIEW)
                .color(p.text_secondary),
            pill_button("Retry")
                .style(styles::primary_pill_button(mode))
                .on_press(Message::ChatLock(ChatLockAction::Retry)),
            pill_button("Log out")
                .style(styles::secondary_pill_button(mode))
                .on_press(Message::RequestConfirm(Confirmation::Logout)),
        ]
        .spacing(spacing::LG)
        .align_x(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .center_x(Length::Fill)
    .center_y(Length::Fill)
    .style(styles::surface_panel(mode))
    .into()
}
