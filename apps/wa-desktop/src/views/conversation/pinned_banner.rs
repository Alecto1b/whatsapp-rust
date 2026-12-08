//! WhatsApp Web's `WAWebPinnedMessagesBanner`: the strip under the chat header.

use super::super::FONT_MEDIUM;
use super::super::ellipsis::ellipsis;
use super::super::menus::{self, MenuEntry};
use super::super::message_preview_text;
use super::super::popover::{Anchor, popover};
use crate::model::{Popup, ThemeMode};
use crate::state::pins::{BannerPin, PinAction};
use crate::state::quote_jump::QuoteJumpAction;
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, palette};
use iced::border::Border;
use iced::widget::{button, column, container, hover, row, space, stack, text};
use iced::{Alignment, Background, Color, Element, Length, Padding, Shadow, Vector};
use std::sync::Arc;

/// `min-height: 49px` in WA Web's banner wrapper.
pub const HEIGHT: f32 = 49.0;
const LEADING_PADDING: f32 = 16.0;
const DASH_WIDTH: f32 = 2.0;
const DASH_HEIGHT: f32 = 32.0;
const DASH_GAP: f32 = 2.0;
const ICON_SIZE: f32 = 24.0;
const ICON_PADDING: Padding = Padding {
    top: 0.0,
    right: 8.0,
    bottom: 0.0,
    left: 6.0,
};
const BODY_INSET: f32 = 14.0;
const BODY_TEXT: f32 = 14.0;
const MENU_BUTTON: f32 = 48.0;
const SENDER_GAP: f32 = 4.0;

pub fn view(state: &AppState) -> Option<Element<'_, Message>> {
    let shown = state.banner_pin(wacore::time::now_secs())?;
    let mode = state.theme_mode;
    let is_group = state.active_chat().is_some_and(|chat| chat.is_group);
    let strip = button(
        row![
            dashes(mode, &shown),
            container(icon(Icon::PushPin, ICON_SIZE, palette(mode).text_secondary))
                .padding(ICON_PADDING),
            container(body(mode, &shown, is_group))
                .width(Length::Fill)
                .padding(Padding::ZERO.left(BODY_INSET).right(MENU_BUTTON)),
        ]
        .align_y(Alignment::Center)
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fixed(HEIGHT))
    .padding(Padding::ZERO.left(LEADING_PADDING))
    .style(move |_, _| button::Style {
        background: Some(Background::Color(palette(mode).surface_nav_rail)),
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.12),
            offset: Vector::new(0.0, 1.0),
            blur_radius: 4.0,
        },
        ..button::Style::default()
    })
    .on_press_maybe(jump_to_pin(state, &shown));

    let open = state.popup == Popup::PinnedBannerMenu;
    let menu = popover(
        menu_button(mode, open),
        open.then(|| {
            let mut entries = Vec::new();
            if shown.count > 1 {
                entries.push(MenuEntry::new(
                    Icon::ChevronDown,
                    "Next pinned message",
                    Message::Pins(PinAction::NextInBanner),
                ));
            }
            entries.push(MenuEntry::new(
                Icon::PushPinSlash,
                "Unpin",
                Message::Pins(PinAction::UnpinShown),
            ));
            menus::menu_panel(mode, entries, state.motion.menu())
        }),
        Anchor::BelowRight,
        menus::MENU_WIDTH,
    )
    .reveal(state.motion.menu());
    let trailing = container(menu)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::End)
        .align_y(Alignment::Center);
    let banner: Element<'_, Message> = match open {
        true => stack![strip, trailing].into(),
        false => hover(strip, trailing),
    };
    Some(container(banner).height(Length::Fixed(HEIGHT)).into())
}

fn jump_to_pin(state: &AppState, shown: &BannerPin<'_>) -> Option<Message> {
    state
        .selection
        .is_none()
        .then(|| Message::QuoteJump(QuoteJumpAction::Start(Arc::clone(&shown.message.id))))
}

fn menu_button<'a>(mode: ThemeMode, open: bool) -> Element<'a, Message> {
    button(
        container(icon(
            Icon::ChevronDown,
            ICON_SIZE,
            palette(mode).text_secondary,
        ))
        .center_x(Length::Fill)
        .center_y(Length::Fill),
    )
    .width(Length::Fixed(MENU_BUTTON))
    .height(Length::Fixed(MENU_BUTTON))
    .padding(0)
    .style(|_, _| button::Style::default())
    .on_press(match open {
        true => Message::ClosePopup,
        false => Message::TogglePopup(Popup::PinnedBannerMenu),
    })
    .into()
}

/// One dash per pin, the shown one in full ink; WA Web only draws them for several pins.
fn dashes<'a>(mode: ThemeMode, shown: &BannerPin<'_>) -> Element<'a, Message> {
    if shown.count < 2 {
        return space().width(0).into();
    }
    let p = palette(mode);
    let idle = match mode {
        ThemeMode::Dark => Color::from_rgb8(0x75, 0x77, 0x78),
        ThemeMode::Light => Color::from_rgb8(0x95, 0x93, 0x93),
    };
    let dash = |active: bool| {
        container(space())
            .width(Length::Fixed(DASH_WIDTH))
            .height(Length::Fill)
            .style(move |_| container::Style {
                background: Some(Background::Color(match active {
                    true => p.text_primary,
                    false => idle,
                })),
                border: Border::default().rounded(DASH_WIDTH),
                ..container::Style::default()
            })
            .into()
    };
    column((0..shown.count).map(|i| dash(i == shown.index)))
        .spacing(DASH_GAP)
        .width(Length::Fixed(DASH_WIDTH))
        .height(Length::Fixed(DASH_HEIGHT))
        .into()
}

fn body<'a>(mode: ThemeMode, shown: &BannerPin<'_>, is_group: bool) -> Element<'a, Message> {
    let p = palette(mode);
    let preview = ellipsis(
        &message_preview_text(&shown.message.content),
        BODY_TEXT,
        p.text_secondary,
    );
    if !is_group {
        return preview.into();
    }
    row![
        text(format!("{}:", sender_label(shown)))
            .size(BODY_TEXT)
            .font(FONT_MEDIUM)
            .color(p.text_secondary)
            .wrapping(text::Wrapping::None),
        preview,
    ]
    .spacing(SENDER_GAP)
    .align_y(Alignment::Center)
    .into()
}

fn sender_label(shown: &BannerPin<'_>) -> String {
    match shown.message.from_me {
        true => "You".to_string(),
        false => shown.message.sender_name.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::jump_to_pin;
    use crate::model::{ChatId, ThemeMode};
    use crate::state::Message;
    use crate::state::demo_seed::CHAT_RUST_CORE;
    use crate::state::pins::PinAction;
    use crate::state::quote_jump::QuoteJumpAction;
    use crate::views::test_support::demo_state_with;
    use std::sync::Arc;

    #[test]
    fn clicking_the_banner_jumps_to_the_current_pin_after_cycling() {
        let mut state = demo_state_with("pin-banner-jump", ThemeMode::Dark, false);
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_RUST_CORE)));
        let now = wacore::time::now_secs();
        let first = {
            let shown = state.banner_pin(now).expect("demo pin");
            assert!(shown.count > 1);
            Arc::clone(&shown.message.id)
        };
        let _ = state.update(Message::Pins(PinAction::NextInBanner));
        let shown = state.banner_pin(now).expect("next demo pin");
        assert_ne!(shown.message.id, first);
        assert!(matches!(
            jump_to_pin(&state, &shown),
            Some(Message::QuoteJump(QuoteJumpAction::Start(id))) if id == shown.message.id
        ));
    }
}
