//! The bar WhatsApp Web shows instead of the composer when the account may not write in a
//! group: `WAWebAnnouncementsOnlyMsgBar` for admin-only groups, and the left-group notice.

use crate::state::compose_access::ComposeBlock;
use crate::state::{AppState, Message};
use crate::theme::{layout, palette, spacing, styles, typography};
use iced::widget::{button, container, row, text};
use iced::{Alignment, Element, Length, Padding};

pub(super) fn view(state: &AppState, block: ComposeBlock) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let say = |words: &'static str| {
        text(words)
            .size(typography::CHAT_PREVIEW)
            .color(p.text_secondary)
    };
    let notice: Element<'_, Message> = match block {
        ComposeBlock::AdminsOnly => row![
            say("Only "),
            button(text("admins").size(typography::CHAT_PREVIEW))
                .padding(0)
                .style(styles::text_link_button(mode))
                .on_press(Message::MessageAdmin),
            say(" can send messages"),
        ]
        .align_y(Alignment::Center)
        .into(),
        ComposeBlock::NotAMember => {
            say("You can't send messages to this group because you're no longer a member.").into()
        }
    };
    container(notice)
        .center_x(Length::Fill)
        .center_y(Length::Fixed(
            layout::COMPOSER_MIN_HEIGHT + spacing::XS + spacing::MD,
        ))
        .padding(Padding::from([0.0, spacing::LG]))
        .style(styles::surface_header(mode))
        .into()
}
