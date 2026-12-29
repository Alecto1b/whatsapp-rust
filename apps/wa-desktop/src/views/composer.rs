mod attach_menu;
mod compose_notice;
mod recording_bar;
mod selection_bar;
#[cfg(test)]
mod tests;

use super::emoji_panel;
use super::menus;
use super::motion::{Effect, reveal};
use super::popover::{Anchor, popover};
use crate::model::{ComposerMode, Popup, QuotedMessage, ThemeMode};
use crate::state::recording::CaptureAction;
use crate::state::shortcuts::{Shortcut, shortcut_for};
use crate::state::text_buffer::TextBuffer;
use crate::state::{AppState, COMPOSER_ID, Message};
use crate::theme::{self, Icon, icon, layout, palette, spacing, styles, typography};
use iced::keyboard::Key;
use iced::keyboard::key::Named;
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::text_editor::{self, Binding, KeyPress, Status, TextEditor};
use iced::widget::{button, column, container, row, space, text};
use iced::{Alignment, Element, Length, Padding, Pixels, Size};

const BUTTON_SIZE: f32 = 40.0;
const BUTTON_ICON_SIZE: f32 = 24.0;
const PILL_PADDING_X: f32 = 6.0;
const PILL_PADDING_Y: f32 = (layout::COMPOSER_MIN_HEIGHT - BUTTON_SIZE) / 2.0;
const INPUT_TEXT_SIZE: f32 = 15.0;
const INPUT_LINE_HEIGHT: f32 = 22.0;
const INPUT_MAX_LINES: f32 = 8.0;
const INPUT_PADDING_Y: f32 = (BUTTON_SIZE - INPUT_LINE_HEIGHT) / 2.0;

pub fn view(state: &AppState) -> Element<'_, Message> {
    if let Some(selection) = &state.selection {
        return selection_bar::view(state, selection);
    }
    if let Some(block) = state.compose_block() {
        return compose_notice::view(state, block);
    }
    let mode = state.theme_mode;
    if let Some(bar) = recording_bar::view(state) {
        return pill(mode, bar);
    }

    // The input keeps its tree position, and with it focus, when the strip appears.
    let strip = match &state.composer_mode {
        ComposerMode::Normal => Element::from(space()),
        ComposerMode::ReplyUnavailable => unavailable_reply_strip(mode),
        ComposerMode::ReplyingTo(quoted) => reveal(
            container(reply_strip(mode, quoted)).padding(Padding::ZERO.bottom(spacing::XS)),
            Effect::GrowY {
                rise: theme::motion::REPLY_BANNER_RISE,
            },
            state.motion.reply(),
        )
        .into(),
    };
    pill(mode, column![strip, input_row(state)])
}

fn pill<'a>(mode: ThemeMode, content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(
        container(content)
            .width(Length::Fill)
            .padding(Padding::from([PILL_PADDING_Y, PILL_PADDING_X]))
            .style(styles::composer_pill(mode)),
    )
    .width(Length::Fill)
    .padding(
        Padding::from([0.0, spacing::MD])
            .bottom(spacing::MD)
            .top(spacing::XS),
    )
    .into()
}

fn input_row(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;

    let attach = popover(
        composer_button(
            mode,
            Icon::Attach,
            state.popup == Popup::AttachMenu,
            Message::TogglePopup(Popup::AttachMenu),
        ),
        (state.popup == Popup::AttachMenu).then(|| attach_menu::view(mode, state.motion.menu())),
        Anchor::Above,
        menus::MENU_WIDTH,
    )
    .reveal(state.motion.menu());

    let window = Size::new(state.window_width, state.window_height);
    let emoji = popover(
        composer_button(
            mode,
            Icon::Emoji,
            state.popup == Popup::EmojiPanel,
            Message::TogglePopup(Popup::EmojiPanel),
        ),
        (state.popup == Popup::EmojiPanel).then(|| emoji_panel::view(state, window)),
        Anchor::Above,
        emoji_panel::panel_size(window).width,
    )
    .on_escape(Message::EscapePressed);

    let is_empty = state.composer.is_empty();
    let replying = !matches!(state.composer_mode, ComposerMode::Normal);
    let enter_is_send = state.account.chats.enter_is_send;
    let input = message_editor(
        mode,
        &state.composer,
        COMPOSER_ID,
        "Type a message",
        Message::ComposerAction,
    )
    .key_binding(move |press| composer_binding(press, is_empty, replying, enter_is_send));

    let trailing: Element<'_, Message> = if state.composer.text().trim().is_empty() {
        composer_button(
            mode,
            Icon::Mic,
            false,
            Message::Capture(CaptureAction::StartVoice),
        )
    } else {
        let can_send = !matches!(state.composer_mode, ComposerMode::ReplyUnavailable);
        super::overlays::round_action(
            mode,
            Icon::Send,
            can_send.then_some(Message::SendComposerMessage),
        )
    };

    row![Element::from(attach), Element::from(emoji), input, trailing]
        .align_y(Alignment::End)
        .into()
}

/// A multiline message input that grows with its text and scrolls past the line limit.
pub fn message_editor<'a>(
    mode: ThemeMode,
    buffer: &'a TextBuffer,
    id: &'static str,
    placeholder: &'static str,
    on_action: impl Fn(text_editor::Action) -> Message + 'a,
) -> TextEditor<'a, iced::advanced::text::highlighter::PlainText, Message> {
    iced::widget::text_editor(buffer.content())
        .id(id)
        .placeholder(placeholder)
        .size(INPUT_TEXT_SIZE)
        .line_height(LineHeight::Absolute(Pixels(INPUT_LINE_HEIGHT)))
        .wrapping(Wrapping::WordOrGlyph)
        .padding(Padding::from([INPUT_PADDING_Y, 6.0]))
        .max_height(INPUT_LINE_HEIGHT * INPUT_MAX_LINES + 2.0 * INPUT_PADDING_Y)
        .style(styles::composer_editor(mode))
        .on_action(on_action)
}

/// As WA Web's `WAWebOnEnterPlugin`: with Enter is send, Enter submits and Ctrl, Alt or Shift
/// with it breaks the line; without it, those swap. Application shortcuts are left alone.
pub fn editor_binding(
    press: KeyPress,
    submit: Message,
    enter_is_send: bool,
) -> Option<Binding<Message>> {
    if !matches!(press.status, Status::Focused { .. }) {
        return None;
    }
    if press.key == Key::Named(Named::Enter) {
        let held = press.modifiers.control() || press.modifiers.alt() || press.modifiers.shift();
        let sends = if enter_is_send {
            !held
        } else {
            held || press.modifiers.logo()
        };
        return if sends {
            Some(Binding::Custom(submit))
        } else {
            Some(Binding::Enter)
        };
    }
    // Leave ordinary text paste in Iced; the app subscription separately checks for images.
    if press.modifiers == iced::keyboard::Modifiers::COMMAND
        && press
            .key
            .to_latin(press.physical_key)
            .is_some_and(|key| key.eq_ignore_ascii_case(&'v'))
    {
        return Some(Binding::Paste);
    }
    let shortcut = shortcut_for(&press.key, press.physical_key, press.modifiers);
    if shortcut.is_some_and(|shortcut| !shortcut.is_plain()) {
        return None;
    }
    Binding::from_key_press(press)
}

fn composer_binding(
    press: KeyPress,
    is_empty: bool,
    replying: bool,
    enter_is_send: bool,
) -> Option<Binding<Message>> {
    let focused = matches!(press.status, Status::Focused { .. });
    let plain = press.modifiers.is_empty();
    match press.key {
        Key::Named(Named::ArrowUp) if focused && plain && is_empty => Some(Binding::Custom(
            Message::Shortcut(Shortcut::EditLastIfComposerEmpty),
        )),
        Key::Named(Named::Escape) if focused && replying => {
            Some(Binding::Custom(Message::CancelComposerMode))
        }
        // A sequence is captured, so one Escape only leaves the input.
        Key::Named(Named::Escape) if focused => Some(Binding::Sequence(vec![Binding::Unfocus])),
        _ => editor_binding(press, Message::SendComposerMessage, enter_is_send),
    }
}

fn composer_button<'a>(
    mode: ThemeMode,
    kind: Icon,
    active: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let p = palette(mode);
    let tint = if active { p.accent } else { p.text_secondary };
    button(
        container(icon(kind, BUTTON_ICON_SIZE, tint))
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::Fixed(BUTTON_SIZE))
    .height(Length::Fixed(BUTTON_SIZE))
    .padding(0)
    .style(styles::rail_icon_button(mode, active))
    .on_press(on_press)
    .into()
}

fn unavailable_reply_strip(mode: ThemeMode) -> Element<'static, Message> {
    container(
        row![
            text("Reply target unavailable")
                .size(typography::QUOTE_BODY)
                .color(palette(mode).text_secondary)
                .width(Length::Fill),
            composer_button(mode, Icon::Close, false, Message::CancelComposerMode),
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([spacing::XS, spacing::SM]))
    .style(styles::composer_reply_strip(mode))
    .into()
}

fn reply_strip(mode: ThemeMode, quoted: &QuotedMessage) -> Element<'_, Message> {
    let p = palette(mode);

    let bar = container(
        space()
            .width(Length::Fixed(layout::QUOTE_BAR_WIDTH))
            .height(Length::Fixed(34.0)),
    )
    .style(styles::quoted_reply_bar(mode, quoted.sender_color_idx));

    let details = column![
        text(quoted.sender_name.as_ref())
            .size(typography::QUOTE_SENDER)
            .font(super::FONT_MEDIUM)
            .color(theme::quote_bar_color(mode, quoted.sender_color_idx))
            .shaping(text::Shaping::Advanced),
        container(
            text(quoted.preview.lines().next().unwrap_or_default())
                .size(typography::QUOTE_BODY)
                .color(p.text_secondary)
                .shaping(text::Shaping::Advanced)
                .wrapping(Wrapping::None)
        )
        .width(Length::Fill)
        .clip(true),
    ]
    .spacing(2.0)
    .width(Length::Fill);

    let cancel = composer_button(mode, Icon::Close, false, Message::CancelComposerMode);

    container(
        row![bar, details, cancel]
            .spacing(spacing::SM)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .max_height(layout::COMPOSER_TRAY_HEIGHT)
    .padding(Padding::from([spacing::XS, spacing::SM]))
    .style(styles::composer_reply_strip(mode))
    .into()
}
