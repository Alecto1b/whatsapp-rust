use super::super::FONT_MEDIUM;
use super::super::avatar::{AvatarSubject, avatar};
use crate::backend::api::Reactor;
use crate::model::{Popup, ThemeMode};
use crate::state::reactions::{ReactionDetails, ReactionsAction};
use crate::state::{AppState, Message};
use crate::theme::{EMOJI_FONT, palette, spacing, styles, typography};
use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Alignment, Element, Length, Padding};

pub const PANEL_WIDTH: f32 = 336.0;
const LIST_HEIGHT: f32 = 288.0;
const AVATAR_SIZE: f32 = 40.0;

/// The panel opened from a message's reaction pill, while it is the open popup.
pub fn layer<'a>(state: &'a AppState, message_id: &str) -> Option<Element<'a, Message>> {
    let details = state.reaction_details.as_ref()?;
    let open = matches!(&state.popup, Popup::Reactions(id) if **id == *message_id);
    (open && *details.message_id == *message_id).then(|| panel(state, details))
}

fn panel<'a>(state: &'a AppState, details: &'a ReactionDetails) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let all = tab(
        mode,
        format!("All {}", details.reactors.len()),
        details.tab.is_none(),
        None,
    );
    let tabs = row(
        std::iter::once(all).chain(details.emoji_tabs().into_iter().map(|(emoji, count)| {
            tab(
                mode,
                format!("{emoji} {count}"),
                details.tab.as_deref() == Some(emoji),
                Some(emoji.to_string()),
            )
        })),
    );
    let rows = column(details.visible().map(|reactor| reactor_row(state, reactor)));
    container(column![
        tabs,
        scrollable(rows)
            .direction(styles::thin_scrollbar())
            .style(styles::scrollbar(mode))
            .height(Length::Fixed(LIST_HEIGHT)),
    ])
    .width(Length::Fixed(PANEL_WIDTH))
    .padding(Padding::from([spacing::XS, 0.0]))
    .style(styles::menu_panel(mode))
    .into()
}

fn tab<'a>(
    mode: ThemeMode,
    label: String,
    active: bool,
    emoji: Option<String>,
) -> Element<'a, Message> {
    let p = palette(mode);
    let tint = if active { p.accent } else { p.text_secondary };
    button(
        column![
            container(
                text(label)
                    .size(typography::MENU_ITEM)
                    .font(EMOJI_FONT)
                    .shaping(text::Shaping::Advanced)
                    .color(tint),
            )
            .padding(Padding::from([spacing::SM, spacing::MD])),
            container(space())
                .width(Length::Fill)
                .height(Length::Fixed(3.0))
                .style(styles::tab_underline(mode, active)),
        ]
        .align_x(Alignment::Center),
    )
    .padding(0)
    .style(styles::icon_button(mode))
    .on_press(Message::Reactions(ReactionsAction::SelectTab(emoji)))
    .into()
}

fn reactor_row<'a>(state: &'a AppState, reactor: &'a Reactor) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let photo = if reactor.from_me {
        state.account.profile_photo.as_deref()
    } else {
        state.photo_of(&reactor.sender_jid)
    };
    let name = if reactor.from_me {
        "You"
    } else {
        reactor.name.as_str()
    };
    let label = column![
        text(name)
            .size(typography::CHAT_TITLE)
            .font(FONT_MEDIUM)
            .color(p.text_primary),
    ]
    .push(reactor.from_me.then(|| {
        text("Click to remove")
            .size(typography::CHAT_PREVIEW)
            .color(p.text_secondary)
    }));
    let face = row![
        avatar(mode, AvatarSubject::Person, photo, AVATAR_SIZE),
        container(label).width(Length::Fill),
        text(reactor.emoji.as_str())
            .size(22.0)
            .font(EMOJI_FONT)
            .shaping(text::Shaping::Advanced),
    ]
    .spacing(spacing::MD)
    .align_y(Alignment::Center);
    let row_button = button(face)
        .width(Length::Fill)
        .padding(Padding::from([spacing::SM, spacing::LG]))
        .style(styles::menu_item_button(mode));
    match reactor.from_me {
        true => row_button
            .on_press(Message::Reactions(ReactionsAction::RemoveMine))
            .into(),
        false => row_button.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ChatId;
    use crate::state::demo_seed::CHAT_RUST_CORE;
    use crate::views::test_support::{click_label as click, demo_state_with, shows_label as shows};
    use std::sync::Arc;

    #[test]
    fn the_pill_lists_who_reacted_by_emoji_and_removes_your_own() {
        let mut state = demo_state_with("reactors_demo", ThemeMode::Light, false);
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_RUST_CORE)));
        let message_id: Arc<str> = Arc::from("rc-y-03");

        let _ = state.update(Message::Reactions(ReactionsAction::Open(Arc::clone(
            &message_id,
        ))));
        assert!(shows(&state, "All 5") && shows(&state, "🚀 2"));
        assert!(shows(&state, "Click to remove"));

        click(&mut state, "🚀 2");
        assert!(!shows(&state, "Click to remove"));
        click(&mut state, "All 5");
        click(&mut state, "Click to remove");

        assert_eq!(state.popup, Popup::None);
        let message = state.messages.iter().find(|m| m.id == message_id);
        let fire = message.and_then(|m| m.reactions.iter().find(|r| r.emoji == "🔥"));
        assert!(fire.is_some_and(|r| r.count == 2 && !r.from_me));
    }
}
