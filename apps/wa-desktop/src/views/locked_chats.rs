//! The Locked chats row, its drawer and the secret code prompt.

use super::chat_list::{banner_row, chat_row_card, search_pill};
use super::overlays::{self, pill_button};
use super::{FONT_BOLD, header_button};
use crate::model::NavTab;
use crate::state::chat_lock::{ChatLockAction, Prompt, SECRET_CODE_ID};
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, spacing, styles, typography};
use iced::widget::{column, container, row, scrollable, space, text, text_input};
use iced::{Alignment, Element, Length, Padding};

pub const SEARCH_ID: &str = "locked-chat-search";
const PROMPT_WIDTH: f32 = 420.0;

pub fn entry_row(state: &AppState) -> Option<Element<'_, Message>> {
    let plain_list = state.search_query.trim().is_empty()
        && state.chat_filter == crate::model::ChatFilter::All
        && state.selected_list().is_none();
    (state.nav_tab == NavTab::Chats && state.chat_lock.shows_entry(plain_list)).then(|| {
        banner_row(
            state.theme_mode,
            Icon::Lock,
            "Locked chats",
            None,
            Message::ChatLock(ChatLockAction::OpenFolder),
        )
    })
}

pub fn drawer(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let now_ts = wacore::time::now_secs();

    let header = container(
        row![
            header_button(Icon::Back, p.text_primary)
                .style(styles::icon_button(mode))
                .on_press(Message::ChatLock(ChatLockAction::CloseFolder)),
            text("Locked chats")
                .size(typography::PANEL_HEADER)
                .font(FONT_BOLD)
                .color(p.text_primary),
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(layout::HEADER_HEIGHT))
    .padding(Padding::from([0.0, layout::SIDE_PANEL_INSET]))
    .center_y(Length::Fixed(layout::HEADER_HEIGHT))
    .style(styles::surface_header(mode));

    let search = search_pill(
        mode,
        "Search locked chats",
        SEARCH_ID,
        &state.chat_lock.search,
        |query| Message::ChatLock(ChatLockAction::SearchChanged(query)),
    );

    let chats = state.visible_chats();
    let body: Element<'_, Message> = if chats.is_empty() {
        let empty = if state.chat_lock.search.trim().is_empty() {
            "You have no locked chats"
        } else {
            "No locked chats found"
        };
        container(
            text(empty)
                .size(typography::CHAT_PREVIEW)
                .color(p.text_secondary),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into()
    } else {
        let rows = chats.into_iter().map(|chat| {
            let selected = state.active_chat_id.as_ref() == Some(&chat.id);
            chat_row_card(mode, chat, state.draft_of(&chat.id), selected, now_ts).into()
        });
        scrollable(
            column(rows)
                .spacing(spacing::XS)
                .padding(Padding::from([spacing::XS, layout::CHAT_LIST_INSET]))
                .width(Length::Fill),
        )
        .height(Length::Fill)
        .direction(styles::thin_scrollbar())
        .style(styles::scrollbar(mode))
        .into()
    };

    column![header, search, body]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

pub fn prompt(state: &AppState) -> Option<Element<'_, Message>> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let title = |label| {
        text(label)
            .size(typography::PANEL_HEADER)
            .font(FONT_BOLD)
            .color(p.text_primary)
    };
    let cancel = Message::ChatLock(ChatLockAction::Cancel);

    let content = match state.chat_lock.prompt.as_ref()? {
        Prompt::Setup => column![
            title("Set up your secret code"),
            text(
                "To open locked chats on this device, you first need to create a secret code. \
                 Open Locked chats on your primary device and select Settings > Secret code."
            )
            .size(typography::CHAT_PREVIEW)
            .color(p.text_secondary),
            row![
                space::horizontal(),
                pill_button("OK")
                    .style(styles::primary_pill_button(mode))
                    .on_press(cancel),
            ],
        ],
        Prompt::Enter { code, wrong, .. } => {
            let submit = Message::ChatLock(ChatLockAction::Submit);
            let input = text_input("Secret code", code)
                .id(SECRET_CODE_ID)
                .secure(true)
                .on_input(|value| Message::ChatLock(ChatLockAction::CodeChanged(value)))
                .on_submit(submit.clone())
                .size(typography::CHAT_PREVIEW)
                .padding(spacing::MD)
                .style(styles::outlined_search_input(mode));
            let error = wrong.then(|| {
                text("That's not the right secret code. Try again.")
                    .size(typography::CHAT_PREVIEW)
                    .color(p.danger)
            });
            let buttons = row![
                space::horizontal(),
                pill_button("Cancel")
                    .style(styles::secondary_pill_button(mode))
                    .on_press(cancel),
                pill_button("Continue")
                    .style(styles::primary_pill_button(mode))
                    .on_press_maybe((!code.is_empty()).then_some(submit)),
            ]
            .spacing(spacing::SM);
            column![
                row![
                    icon(Icon::Lock, layout::HEADER_ICON, p.text_secondary),
                    title("Enter your secret code")
                ]
                .spacing(spacing::SM)
                .align_y(Alignment::Center),
                input,
            ]
            .push(error)
            .push(buttons)
        }
    };
    Some(overlays::modal(
        mode,
        PROMPT_WIDTH,
        content.spacing(spacing::LG).width(Length::Fill),
    ))
}
