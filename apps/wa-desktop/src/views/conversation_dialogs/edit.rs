use super::super::composer::{editor_binding, message_editor};
use super::super::overlays::{dialog_header_with_close, modal, round_action};
use super::edit_keys::{close_key, edit_scope, save_key};
use crate::state::edit_draft::{EDIT_INPUT_ID, EditAction, EditDraft};
use crate::state::{AppState, Message};
use crate::theme::{Icon, palette, radius, spacing, styles, typography};
use iced::border;
use iced::widget::{column, container, row, scrollable, text};
use iced::{Alignment, Background, Element, Length, Padding};

const EDIT_WIDTH: f32 = 550.0;
const PREVIEW_MAX_HEIGHT: f32 = 220.0;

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
    let input = message_editor(
        mode,
        &draft.input,
        EDIT_INPUT_ID,
        "Edit message",
        |action| Message::Edit(EditAction::Input(action)),
    )
    .key_binding(move |press| {
        editor_binding(press, Message::Edit(EditAction::Save), enter_is_send)
    });

    let save = draft.can_save();
    let input_row = row![
        container(input)
            .width(Length::Fill)
            .padding(Padding::from([spacing::XS, spacing::SM]))
            .style(styles::composer_pill(mode)),
        save_key(
            round_action(
                mode,
                Icon::CheckSingle,
                save.then_some(Message::Edit(EditAction::Save))
            ),
            save,
            p.on_accent,
        ),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::End);

    modal(
        mode,
        EDIT_WIDTH,
        edit_scope(
            column![
                dialog_header_with_close(
                    mode,
                    "Edit message",
                    |close| close_key(close, p.accent),
                    Message::Edit(EditAction::Cancel),
                ),
                preview,
                input_row,
            ]
            .spacing(spacing::MD),
            save,
        ),
    )
}
