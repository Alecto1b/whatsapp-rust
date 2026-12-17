use super::avatar::{AvatarSubject, avatar};
use super::ellipsis::ellipsis;
use super::{FONT_BOLD, FONT_MEDIUM, header_button};
use crate::model::{ChatSummary, NavTab};
use crate::state::chats::ChatsAction;
use crate::state::groups::GroupAction;
use crate::state::new_chat::{NEW_CHAT_SEARCH_ID, NumberLookup};
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, spacing, styles, typography};
use iced::widget::{button, column, container, row, scrollable, text, text_input};
use iced::{Alignment, Element, Length, Padding};
use std::borrow::Cow;
use std::sync::Arc;

pub fn view(state: &AppState) -> Element<'_, Message> {
    if let Some(draft) = &state.groups.new_group {
        return super::new_group::view(state, draft);
    }
    let mode = state.theme_mode;
    let p = palette(mode);

    let header = container(
        row![
            header_button(Icon::Back, p.text_primary)
                .style(styles::icon_button(mode))
                .on_press(Message::SelectNavTab(NavTab::Chats)),
            text("New chat")
                .size(typography::PANEL_HEADER)
                .font(FONT_BOLD)
                .color(p.text_primary),
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(layout::HEADER_HEIGHT))
    .padding(Padding::from([0.0, spacing::LG]))
    .center_y(Length::Fixed(layout::HEADER_HEIGHT))
    .style(styles::surface_header(mode));

    let search = container(
        text_input("Search name or number", &state.new_chat_query)
            .id(NEW_CHAT_SEARCH_ID)
            .on_input(Message::NewChatQueryChanged)
            .size(typography::CHAT_PREVIEW)
            .padding(Padding::from([9.0, spacing::LG]))
            .style(styles::search_input(mode)),
    )
    .padding(Padding::from([0.0, spacing::MD]).bottom(spacing::SM));

    let found = state.new_chat_people();
    let stranger = found
        .is_empty()
        .then(|| state.typed_number_lookup())
        .flatten()
        .and_then(|(digits, lookup)| match lookup {
            NumberLookup::OnWhatsApp(chat_id) => {
                Some(Cow::Owned(crate::state::open_chat::unlisted_chat(
                    chat_id.clone(),
                    Arc::from(crate::phone::format_digits(digits)),
                )))
            }
            NumberLookup::Waiting | NumberLookup::Checking | NumberLookup::NotOnWhatsApp => None,
        });
    let (heading, people) = match stranger {
        Some(person) => ("Not in your contacts", vec![person]),
        None => ("Contacts on WhatsApp", found),
    };
    let list: Element<'_, Message> = if people.is_empty() {
        container(
            text("No contacts found")
                .size(typography::CHAT_PREVIEW)
                .color(p.text_secondary),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(spacing::XL)
        .center_x(Length::Fill)
        .into()
    } else {
        let heading = container(text(heading).size(typography::CHAT_PREVIEW).color(p.accent))
            .padding(Padding::from([spacing::MD, spacing::LG]));
        let rows = people.into_iter().map(|chat| contact_row(state, chat));
        scrollable(
            column(std::iter::once(heading.into()).chain(rows))
                .padding(Padding::from([0.0, spacing::SM]))
                .width(Length::Fill),
        )
        .height(Length::Fill)
        .direction(styles::thin_scrollbar())
        .style(styles::scrollbar(mode))
        .into()
    };

    let action_row = |kind: Icon, label: &'static str, action: Message| {
        container(
            button(
                row![
                    icon(kind, 22.0, p.accent),
                    text(label)
                        .size(typography::CHAT_TITLE)
                        .font(FONT_MEDIUM)
                        .color(p.text_primary),
                ]
                .spacing(spacing::MD)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(spacing::MD)
            .style(styles::chat_row(mode, false))
            .on_press(action),
        )
        .padding(Padding::from([0.0, spacing::SM]))
    };
    let new_group = action_row(
        Icon::GroupSilhouette,
        "New group",
        Message::Groups(GroupAction::StartNewGroup),
    );
    let new_contact = action_row(
        Icon::PersonSilhouette,
        "New contact",
        Message::Chats(ChatsAction::OpenContactForm(None)),
    );

    column![header, search, new_group, new_contact, list]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn contact_row<'a>(state: &'a AppState, chat: Cow<'_, ChatSummary>) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let open = match chat {
        Cow::Borrowed(listed) => Message::SelectChat(listed.id.clone()),
        Cow::Owned(ref unlisted) => {
            Message::StartChat(unlisted.id.clone(), Arc::clone(&unlisted.title))
        }
    };

    button(
        row![
            avatar(
                mode,
                AvatarSubject::of_summary(&chat),
                state.photo_of(chat.id.as_str()),
                layout::AVATAR_ROW,
            ),
            ellipsis(&chat.title, typography::CHAT_TITLE, p.text_primary).font(FONT_MEDIUM),
        ]
        .spacing(spacing::MD)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([spacing::SM, spacing::MD]))
    .style(styles::chat_row(mode, false))
    .on_press(open)
    .into()
}
