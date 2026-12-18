//! Modals opened from the conversation: edit, forward, delete, attach drafts and camera.

mod camera;
mod edit;
mod edit_keys;
mod event;
mod picker;
mod pin;
mod poll;
#[cfg(test)]
mod tests;

use super::overlays::{confirm_card, pill_button};
use crate::model::ThemeMode;
use crate::state::recording::CameraState;
use crate::state::selection::SelectionAction;
use crate::state::{AppState, Message};
use crate::theme::{spacing, styles, typography};
use iced::widget::{row, space, text_input};
use iced::{Element, Padding};

const DIALOG_WIDTH: f32 = 450.0;
const LIST_MAX_HEIGHT: f32 = 420.0;
const LIST_MIN_HEIGHT: f32 = 120.0;
const LIST_CHROME_HEIGHT: f32 = 300.0;

/// The topmost conversation dialog, in the order Escape dismisses them.
pub fn view(state: &AppState) -> Option<Element<'_, Message>> {
    let mode = state.theme_mode;
    if let Some(selection) = state.selection.as_ref().filter(|s| s.confirm_delete) {
        let count = selection.ids.len();
        let title = match count {
            1 => "Delete message?".to_string(),
            _ => format!("Delete {count} messages?"),
        };
        return Some(confirm_card(
            mode,
            title,
            "The selected messages will be removed from this device.",
            Message::Selection(SelectionAction::CancelDelete),
            ("Delete for me", Message::Selection(SelectionAction::Delete)),
        ));
    }
    if let Some(draft) = &state.forward {
        return Some(picker::forward(state, draft));
    }
    if let Some(dialog) = &state.pins.dialog {
        return Some(pin::view(mode, dialog));
    }
    if let Some(draft) = &state.edit_draft {
        return Some(edit::view(state, draft));
    }
    if let Some(draft) = &state.drafts.poll {
        return Some(poll::view(state, draft));
    }
    if let Some(draft) = &state.drafts.event {
        return Some(event::view(mode, draft));
    }
    if let Some(draft) = &state.drafts.contacts {
        return Some(picker::contacts(state, draft));
    }
    if !state.camera_visible() {
        return None;
    }
    match &state.camera {
        CameraState::Idle => None,
        CameraState::Capturing { .. } => Some(camera::capturing(mode)),
        CameraState::Pending { path, caption, .. } => Some(camera::preview(mode, path, caption)),
    }
}

fn list_height(state: &AppState) -> f32 {
    (state.window_height - LIST_CHROME_HEIGHT).clamp(LIST_MIN_HEIGHT, LIST_MAX_HEIGHT)
}

fn field<'a>(
    mode: ThemeMode,
    id: Option<&'static str>,
    placeholder: &'a str,
    value: &'a str,
    on_input: impl Fn(String) -> Message + 'a,
    on_submit: Message,
) -> text_input::TextInput<'a, Message> {
    let input = text_input(placeholder, value)
        .size(typography::MENU_ITEM)
        .padding(Padding::from([10.0, spacing::MD]))
        .style(styles::outlined_search_input(mode))
        .on_input(on_input)
        .on_submit(on_submit);
    match id {
        Some(id) => input.id(id),
        None => input,
    }
}

fn footer<'a>(
    mode: ThemeMode,
    cancel: Message,
    (label, submit): (&'static str, Option<Message>),
) -> Element<'a, Message> {
    row![
        space::horizontal(),
        pill_button("Cancel")
            .style(styles::secondary_pill_button(mode))
            .on_press(cancel),
        pill_button(label)
            .style(styles::primary_pill_button(mode))
            .on_press_maybe(submit),
    ]
    .spacing(spacing::SM)
    .into()
}
