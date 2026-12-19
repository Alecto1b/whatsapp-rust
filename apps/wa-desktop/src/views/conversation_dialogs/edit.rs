use super::super::composer::{editor_binding, message_editor};
use super::super::overlays::{dialog_header_with_close, modal, pill_button, round_action};
use super::edit_keys::{COPY_ID, SAVE_ID, close_key, copy_key, edit_scope, save_key};
use crate::state::edit_draft::{EDIT_INPUT_ID, EditAction, EditDraft};
use crate::state::{AppState, Message};
use crate::theme::{Icon, palette, radius, spacing, styles, typography};
use iced::border;
use iced::widget::text_editor::{Binding, KeyPress};
use iced::widget::{column, container, row, scrollable, text};
use iced::{Alignment, Background, Element, Length, Padding};

const EDIT_WIDTH: f32 = 550.0;
const PREVIEW_MAX_HEIGHT: f32 = 220.0;
pub(super) const COPY_ONLY_HINT: &str = "Edit window expired. You can still copy your changes.";

fn copy_only_binding(press: KeyPress) -> Option<Binding<Message>> {
    Binding::from_key_press(press).filter(|binding| {
        matches!(
            binding,
            Binding::Copy
                | Binding::Move(_)
                | Binding::Select(_)
                | Binding::SelectWord
                | Binding::SelectLine
                | Binding::SelectAll
        )
    })
}

pub fn view<'a>(state: &'a AppState, draft: &'a EditDraft) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);

    let bubble = container(
        text(&draft.original)
            .size(typography::MESSAGE_BODY)
            .color(p.text_primary)
            .shaping(text::Shaping::Advanced)
            .wrapping(text::Wrapping::WordOrGlyph),
    )
    .max_width(EDIT_WIDTH * 0.75)
    .padding(Padding::from([spacing::SM, spacing::MD]))
    .style(styles::message_bubble(mode, true, true));

    let preview = container(
        scrollable(
            container(bubble)
                .width(Length::Fill)
                .align_x(Alignment::End)
                .padding(spacing::LG),
        )
        .direction(styles::thin_scrollbar())
        .style(styles::scrollbar(mode)),
    )
    .width(Length::Fill)
    .max_height(PREVIEW_MAX_HEIGHT)
    .style(move |_theme| container::Style {
        background: Some(Background::Color(p.wallpaper_bg)),
        border: border::rounded(radius::CARD),
        ..Default::default()
    });

    let enter_is_send = state.account.chats.enter_is_send;
    let copy_only = draft.is_copy_only();
    let input = message_editor(
        mode,
        &draft.input,
        EDIT_INPUT_ID,
        "Edit message",
        |action| Message::Edit(EditAction::Input(action)),
    )
    .key_binding(move |press| {
        if copy_only {
            copy_only_binding(press)
        } else {
            editor_binding(press, Message::Edit(EditAction::Save), enter_is_send)
        }
    });

    let (trailing_button, trailing_id) = if copy_only {
        let action = draft.copy_action();
        let button = pill_button("Copy changes").on_press(Message::Edit(action.clone()));
        (copy_key(button.into(), action, p.accent), Some(COPY_ID))
    } else {
        let save = draft.can_save();
        (
            save_key(
                round_action(
                    mode,
                    Icon::CheckSingle,
                    save.then_some(Message::Edit(EditAction::Save)),
                ),
                save,
                p.on_accent,
            ),
            save.then_some(SAVE_ID),
        )
    };
    let input_row = row![
        container(input)
            .width(Length::Fill)
            .padding(Padding::from([spacing::XS, spacing::SM]))
            .style(styles::composer_pill(mode)),
        trailing_button,
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::End);

    let content = column![
        dialog_header_with_close(
            mode,
            "Edit message",
            |close| close_key(close, p.accent),
            Message::Edit(EditAction::Cancel),
        ),
        preview,
        input_row,
    ]
    .spacing(spacing::MD);
    let content = if copy_only {
        content.push(text(COPY_ONLY_HINT).color(p.text_secondary))
    } else {
        content
    };
    modal(mode, EDIT_WIDTH, edit_scope(content, trailing_id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::keyboard::key::{Code, Physical};
    use iced::keyboard::{Key, Modifiers};
    use iced::widget::text_editor::Status;

    fn command_letter(letter: &str, code: Code) -> KeyPress {
        let key = Key::Character(letter.into());
        KeyPress {
            modified_key: key.clone(),
            key,
            physical_key: Physical::Code(code),
            modifiers: Modifiers::COMMAND,
            text: None,
            status: Status::Focused { is_hovered: false },
        }
    }

    #[test]
    fn copy_only_binding_preserves_copy_and_select_all_without_cut_or_paste() {
        assert!(matches!(
            copy_only_binding(command_letter("c", Code::KeyC)),
            Some(Binding::Copy)
        ));
        assert!(matches!(
            copy_only_binding(command_letter("a", Code::KeyA)),
            Some(Binding::SelectAll)
        ));
        assert!(copy_only_binding(command_letter("x", Code::KeyX)).is_none());
        assert!(copy_only_binding(command_letter("v", Code::KeyV)).is_none());
    }
}
