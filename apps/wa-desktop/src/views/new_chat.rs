use super::avatar::{AvatarSubject, avatar};
use super::ellipsis::ellipsis;
use super::{FONT_BOLD, FONT_MEDIUM, header_button};
use crate::model::{ChatSummary, NavTab};
use crate::state::chats::ChatsAction;
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, spacing, styles, typography};
use iced::widget::{button, column, container, row, scrollable, text, text_input};
use iced::{Alignment, Element, Length, Padding};

/// People the account already has a one-to-one chat with, ordered by name.
fn contacts<'a>(chats: &'a [ChatSummary], query: &str) -> Vec<&'a ChatSummary> {
    let needle = query.trim().to_lowercase();
    let mut matches: Vec<&ChatSummary> = chats
        .iter()
        .filter(|chat| !chat.is_group && chat.title.to_lowercase().contains(&needle))
        .collect();
    matches.sort_by_cached_key(|chat| chat.title.to_lowercase());
    matches
}

pub fn view(state: &AppState) -> Element<'_, Message> {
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
        text_input("Search name", &state.new_chat_query)
            .on_input(Message::NewChatQueryChanged)
            .size(typography::CHAT_PREVIEW)
            .padding(Padding::from([9.0, spacing::LG]))
            .style(styles::search_input(mode)),
    )
    .padding(Padding::from([0.0, spacing::MD]).bottom(spacing::SM));

    let found = contacts(&state.chats, &state.new_chat_query);
    let list: Element<'_, Message> = if found.is_empty() {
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
        let heading = container(
            text("Contacts on WhatsApp")
                .size(typography::CHAT_PREVIEW)
                .color(p.accent),
        )
        .padding(Padding::from([spacing::MD, spacing::LG]));
        let rows = found.into_iter().map(|chat| contact_row(state, chat));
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

    let new_contact = container(
        button(
            row![
                icon(Icon::PersonSilhouette, 22.0, p.accent),
                text("New contact")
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
        .on_press(Message::Chats(ChatsAction::OpenContactForm(None))),
    )
    .padding(Padding::from([0.0, spacing::SM]));

    column![header, search, new_contact, list]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn contact_row<'a>(state: &AppState, chat: &'a ChatSummary) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);

    button(
        row![
            avatar(
                mode,
                AvatarSubject::of_summary(chat),
                chat.avatar_path.as_deref(),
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
    .on_press(Message::SelectChat(chat.id.clone()))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ChatId, PresenceState};
    use std::sync::Arc;

    fn chat(title: &str, is_group: bool) -> ChatSummary {
        ChatSummary {
            id: ChatId::new(title),
            title: Arc::from(title),
            is_group,
            is_archived: false,
            is_pinned: false,
            is_muted: false,
            mute_until_ts: None,
            is_favorite: false,
            is_locked: false,
            unread_count: 0,
            last_message_preview: String::new(),
            last_message_ts: 0,
            last_message_from_me: false,
            last_message_receipt: None,
            last_message_media_tag: None,
            presence: PresenceState::Unknown,
            avatar_path: None,
            avatar_id: None,
            identity: Default::default(),
        }
    }

    #[test]
    fn lists_people_by_name_and_leaves_groups_out() {
        let chats = [
            chat("Maya", false),
            chat("Rust Team", true),
            chat("elena", false),
        ];
        let titles = |query| -> Vec<String> {
            contacts(&chats, query)
                .iter()
                .map(|chat| chat.title.to_string())
                .collect()
        };

        assert_eq!(titles(""), ["elena", "Maya"]);
        assert_eq!(titles("MAY"), ["Maya"]);
        assert!(titles("rust").is_empty());
    }
}
