//! The bar that replaces search and filters while chats are being selected
//! (`WAWebConsumerMultiSelectBar`).

use super::menus::{self, MenuEntry};
use super::popover::{Anchor, popover};
use super::{FONT_MEDIUM, header_button};
use crate::model::{ChatSummary, Popup};
use crate::state::chat_selection::{BulkOffer, ChatSelectionAction};
use crate::state::{AppState, Message};
use crate::theme::{Icon, layout, palette, spacing, styles, typography};
use iced::widget::{container, row, text};
use iced::{Alignment, Element, Length, Padding};

pub(super) fn bar(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let selected = state.selected_chats();
    let menu_open = state.popup == Popup::SelectionMenu;

    let cancel = header_button(Icon::Close, p.text_primary)
        .style(styles::icon_button(mode))
        .on_press(Message::ChatSelection(ChatSelectionAction::Cancel));
    let count = text(format!("{} selected", selected.len()))
        .size(typography::SECTION_TITLE)
        .font(FONT_MEDIUM)
        .color(p.text_primary)
        .width(Length::Fill);
    let menu = (!selected.is_empty()).then(|| {
        Element::from(
            popover(
                header_button(Icon::MoreVert, p.text_primary)
                    .style(styles::rail_icon_button(mode, menu_open))
                    .on_press(Message::TogglePopup(Popup::SelectionMenu)),
                menu_open.then(|| {
                    menus::menu_panel(
                        mode,
                        entries(&selected, wacore::time::now_secs()),
                        state.motion.menu(),
                    )
                }),
                Anchor::BelowLeft,
                menus::MENU_WIDTH,
            )
            .reveal(state.motion.menu()),
        )
    });

    container(
        row![cancel, count]
            .push(menu)
            .spacing(spacing::MD)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding {
        top: spacing::XS,
        right: layout::SIDE_PANEL_INSET,
        bottom: spacing::SM,
        left: layout::SIDE_PANEL_INSET,
    })
    .into()
}

pub(super) fn entries(chats: &[&ChatSummary], now_secs: i64) -> Vec<MenuEntry> {
    let offer = BulkOffer::for_chats(chats, now_secs);
    let one = chats.len() == 1;

    let read = if offer.mark_read {
        MenuEntry::new(
            Icon::Chats,
            "Mark as read",
            Message::ChatSelection(ChatSelectionAction::SetRead(true)),
        )
    } else {
        MenuEntry::new(
            Icon::Unread,
            "Mark as unread",
            Message::ChatSelection(ChatSelectionAction::SetRead(false)),
        )
    };
    let mute = if offer.mute {
        MenuEntry::new(
            Icon::Mute,
            "Mute notifications",
            Message::ChatSelection(ChatSelectionAction::Mute),
        )
    } else {
        MenuEntry::new(
            Icon::Volume,
            "Unmute notifications",
            Message::ChatSelection(ChatSelectionAction::Unmute),
        )
    };
    let archive_label = match (offer.archive, one) {
        (true, true) => "Archive chat",
        (true, false) => "Archive chats",
        (false, true) => "Unarchive chat",
        (false, false) => "Unarchive chats",
    };
    let archive = MenuEntry::new(
        Icon::Archived,
        archive_label,
        Message::ChatSelection(ChatSelectionAction::SetArchived(offer.archive)),
    );
    let delete = offer.delete.then(|| {
        MenuEntry::new(
            Icon::Trash,
            "Delete selected chats",
            Message::ChatSelection(ChatSelectionAction::RequestDelete),
        )
        .danger()
    });

    [read, mute, archive].into_iter().chain(delete).collect()
}
