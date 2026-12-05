//! Shortcut circles shown while no chat is open.

use crate::model::ThemeMode;
use crate::state::Message;
use crate::state::chats::{ChatsAction, PickPurpose};
use crate::theme::{Icon, icon, palette, spacing, styles, typography};
use iced::widget::{button, column, container, row, text};
use iced::{Alignment, Element, Length, Padding};

const CIRCLE: f32 = 56.0;
const SLOT_WIDTH: f32 = 110.0;

fn circle<'a>(
    mode: ThemeMode,
    kind: Icon,
    label: &'a str,
    action: ChatsAction,
) -> Element<'a, Message> {
    let p = palette(mode);
    let glyph = container(icon(kind, 22.0, p.text_primary))
        .center_x(Length::Fixed(CIRCLE))
        .center_y(Length::Fixed(CIRCLE))
        .style(styles::search_pill_box(mode));

    button(
        column![
            glyph,
            text(label)
                .size(typography::FILTER_CHIP)
                .color(p.text_secondary),
        ]
        .spacing(spacing::SM)
        .width(Length::Fill)
        .align_x(Alignment::Center),
    )
    .width(Length::Fixed(SLOT_WIDTH))
    .padding(Padding::from([spacing::SM, 0.0]))
    .style(styles::menu_item_button(mode))
    .on_press(Message::Chats(action))
    .into()
}

pub(super) fn view(mode: ThemeMode) -> Element<'static, Message> {
    row![
        circle(
            mode,
            Icon::Document,
            "Send document",
            ChatsAction::OpenChatPicker(PickPurpose::SendDocument),
        ),
        circle(
            mode,
            Icon::PersonSilhouette,
            "Add contact",
            ChatsAction::OpenContactForm(None),
        ),
        circle(
            mode,
            Icon::Phone,
            "New call",
            ChatsAction::OpenChatPicker(PickPurpose::Call),
        ),
    ]
    .spacing(spacing::MD)
    .into()
}

#[cfg(test)]
mod tests {
    use crate::state::Message;
    use crate::views::{root, test_state};

    #[test]
    fn the_circles_sit_evenly_under_the_title() {
        let (mut state, _) = test_state("empty_shortcuts_center");
        let _ = state.update(Message::CloseActiveChat);
        let mut ui = iced_test::simulator(root(&state));

        let mut center_of = |label: &str| ui.find(label).expect(label).bounds().center_x();
        let title =
            center_of("Send and receive messages from your computer. Select a chat to start.");
        let [left, middle, right] =
            ["Send document", "Add contact", "New call"].map(&mut center_of);

        assert!((middle - title).abs() <= 1.0, "{middle} vs {title}");
        assert!(
            ((middle - left) - (right - middle)).abs() <= 1.0,
            "{left} {middle} {right}"
        );
    }

    #[test]
    fn each_circle_on_the_empty_screen_opens_its_dialog() {
        let expected = [
            ("Send document", "Send document to"),
            ("Add contact", "New contact"),
            ("New call", "New voice call"),
        ];
        for (circle, dialog_title) in expected {
            let (mut state, _) = test_state("empty_shortcuts");
            let _ = state.update(Message::CloseActiveChat);

            let messages: Vec<_> = {
                let mut ui = iced_test::simulator(root(&state));
                ui.click(circle).expect(circle);
                ui.into_messages().collect()
            };
            for message in messages {
                let _ = state.update(message);
            }

            let mut ui = iced_test::simulator(root(&state));
            assert!(ui.find(dialog_title).is_ok(), "{dialog_title}");
        }
    }
}
