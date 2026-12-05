//! Composer for a text or photo status update.

use super::dialogs::{field, modal, primary, secondary};
use crate::state::updates::{STATUS_BACKGROUNDS, StatusCompose, UpdatesAction};
use crate::state::{AppState, Message};
use crate::theme::{radius, spacing, typography};
use iced::border::{self, Border};
use iced::widget::{button, column, container, image, row, space, text};
use iced::{Background, Color, ContentFit, Element, Length};

const PREVIEW_HEIGHT: f32 = 200.0;
const SWATCH: f32 = 28.0;

fn argb(value: u32) -> Color {
    let channel = |shift: u32| ((value >> shift) & 0xFF) as u8;
    Color::from_rgb8(channel(16), channel(8), channel(0))
}

pub(super) fn view(state: &AppState) -> Option<Element<'_, Message>> {
    let compose = state.status_compose.as_ref()?;
    let mode = state.theme_mode;
    let post = Message::Updates(UpdatesAction::PostStatus);

    let placeholder = if compose.image.is_some() {
        "Add a caption"
    } else {
        "Type a status"
    };
    let input = field(
        mode,
        placeholder,
        &compose.text,
        |value| Message::Updates(UpdatesAction::StatusTextChanged(value)),
        post.clone(),
    );
    let swatches = compose.image.is_none().then(|| swatch_row(compose));
    let photo_label = if compose.image.is_some() {
        "Change photo"
    } else {
        "Add photo"
    };

    let buttons = row![
        secondary(
            mode,
            photo_label,
            Message::Updates(UpdatesAction::PickStatusImage)
        ),
        space::horizontal(),
        secondary(
            mode,
            "Cancel",
            Message::Updates(UpdatesAction::CancelStatus)
        ),
        primary(mode, "Post", compose.draft().map(|_| post)),
    ]
    .spacing(spacing::SM);

    Some(modal(
        mode,
        "New status",
        column![preview(compose), input]
            .push(swatches)
            .push(buttons)
            .spacing(spacing::MD),
    ))
}

fn preview(compose: &StatusCompose) -> Element<'_, Message> {
    if let Some(path) = &compose.image {
        return image(image::Handle::from_path(path))
            .width(Length::Fill)
            .height(Length::Fixed(PREVIEW_HEIGHT))
            .content_fit(ContentFit::Contain)
            .into();
    }
    let background = argb(compose.background_argb);
    container(
        text(&compose.text)
            .size(typography::PANEL_HEADER)
            .color(Color::WHITE)
            .shaping(text::Shaping::Advanced),
    )
    .width(Length::Fill)
    .height(Length::Fixed(PREVIEW_HEIGHT))
    .padding(spacing::LG)
    .center_x(Length::Fill)
    .center_y(Length::Fixed(PREVIEW_HEIGHT))
    .clip(true)
    .style(move |_theme| container::Style {
        background: Some(Background::Color(background)),
        border: border::rounded(radius::CARD),
        ..Default::default()
    })
    .into()
}

fn swatch_row<'a>(compose: &StatusCompose) -> Element<'a, Message> {
    let swatches = STATUS_BACKGROUNDS.into_iter().map(|value| {
        let selected = value == compose.background_argb;
        button(space())
            .width(Length::Fixed(SWATCH))
            .height(Length::Fixed(SWATCH))
            .style(move |_theme, _status| button::Style {
                background: Some(Background::Color(argb(value))),
                border: Border {
                    color: Color::WHITE,
                    width: if selected { 2.0 } else { 0.0 },
                    radius: radius::PILL.into(),
                },
                ..Default::default()
            })
            .on_press(Message::Updates(UpdatesAction::StatusBackgroundChanged(
                value,
            )))
            .into()
    });
    row(swatches).spacing(spacing::SM).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::{root, test_state};

    #[test]
    fn typing_and_posting_adds_a_status_with_the_chosen_colour() {
        let (mut state, _) = test_state("status_compose");
        let _ = state.update(Message::Updates(UpdatesAction::OpenStatusCompose));
        let _ = state.update(Message::Updates(UpdatesAction::StatusTextChanged(
            "Out for lunch".into(),
        )));
        let _ = state.update(Message::Updates(UpdatesAction::StatusBackgroundChanged(
            STATUS_BACKGROUNDS[2],
        )));

        let messages: Vec<_> = {
            let mut ui = iced_test::simulator(root(&state));
            ui.click("Post").expect("Post button");
            ui.into_messages().collect()
        };
        for message in messages {
            let _ = state.update(message);
        }

        assert!(view(&state).is_none());
        let posted = &state.statuses[0];
        assert_eq!(posted.text_preview, "Out for lunch");
        assert_eq!(posted.bg_color_hex, STATUS_BACKGROUNDS[2]);
    }
}
