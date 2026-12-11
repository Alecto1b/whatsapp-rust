use super::super::emoji_panel;
use super::super::menus::{self, MenuEntry};
use super::super::motion::{Effect, reveal};
use super::super::popover::{Anchor, popover};
use super::truncate_preview;
use crate::backend::outbound::can_forward;
use crate::model::{
    MediaBadge, MediaKind, MessageContent, Popup, QUICK_REACTIONS, QuotedMessage, ThemeMode,
    UiMessage,
};
use crate::state::compose::ComposeAction;
use crate::state::edit_draft::{EditAction, is_editable};
use crate::state::motion::Motion;
use crate::state::selection::{ForwardAction, SelectionAction};
use crate::state::{AppState, Message};
use crate::theme::{EMOJI_FONT, Icon, icon, palette, spacing, styles};
use iced::widget::{button, column, container, hover, row, stack, text};
use iced::{Alignment, Element, Length, Padding};
use std::sync::Arc;

const CHEVRON_SIZE: f32 = 24.0;
const REACTION_MENU_WIDTH: f32 = 284.0;
const MORE_REACTIONS_ID: &str = "more-reactions";

/// What hangs off a message bubble: nothing, its context menu, or the full reaction picker.
pub enum MenuLayer<'a> {
    Closed,
    Menu,
    ReactionPicker(Element<'a, Message>),
}

pub fn layer_for<'a>(state: &'a AppState, message_id: &'a Arc<str>) -> MenuLayer<'a> {
    match &state.popup {
        Popup::MessageMenu(id) if id == message_id => MenuLayer::Menu,
        Popup::ReactionPicker(id) if id == message_id => {
            MenuLayer::ReactionPicker(emoji_panel::reaction_picker(state, message_id))
        }
        _ => MenuLayer::Closed,
    }
}

pub fn with_message_menu<'a>(
    mode: ThemeMode,
    msg: &'a UiMessage,
    bubble: Element<'a, Message>,
    layer_state: MenuLayer<'a>,
    motion: &Motion,
) -> Element<'a, Message> {
    let p = palette(mode);
    let chevron = button(
        container(icon(Icon::ChevronDown, 16.0, p.text_secondary))
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::Fixed(CHEVRON_SIZE))
    .height(Length::Fixed(CHEVRON_SIZE))
    .padding(0)
    .style(styles::bubble_chevron(mode, msg.from_me))
    .on_press(Message::TogglePopup(Popup::MessageMenu(msg.id.clone())));

    let layer = container(chevron)
        .width(Length::Fill)
        .align_x(Alignment::End)
        .padding(spacing::XXS);

    let underlay: Element<'a, Message> = if matches!(layer_state, MenuLayer::Closed) {
        hover(bubble, layer)
    } else {
        stack![bubble, layer].into()
    };
    let (panel, width) = match layer_state {
        MenuLayer::Closed => (None, REACTION_MENU_WIDTH),
        MenuLayer::Menu => (Some(message_menu(mode, msg, motion)), REACTION_MENU_WIDTH),
        MenuLayer::ReactionPicker(picker) => (Some(picker), emoji_panel::REACTION_PICKER_WIDTH),
    };

    popover(underlay, panel, Anchor::Cursor, width)
        .reveal(motion.menu())
        .on_right_click(Message::TogglePopup(Popup::MessageMenu(msg.id.clone())))
        .into()
}

fn message_menu<'a>(mode: ThemeMode, msg: &'a UiMessage, motion: &Motion) -> Element<'a, Message> {
    let more = container(
        button(icon(Icon::Plus, 20.0, palette(mode).text_secondary))
            .padding(Padding::from([5.0, 6.0]))
            .style(styles::icon_button(mode))
            .on_press(Message::TogglePopup(Popup::ReactionPicker(msg.id.clone()))),
    )
    .id(MORE_REACTIONS_ID);
    let reactions = row(QUICK_REACTIONS
        .iter()
        .enumerate()
        .map(|(index, emoji)| {
            let emoji_button = button(
                text(*emoji)
                    .size(20.0)
                    .font(EMOJI_FONT)
                    .shaping(text::Shaping::Advanced),
            )
            .padding(Padding::from([4.0, 6.0]))
            .style(styles::icon_button(mode))
            .on_press(Message::PopupAction(Box::new(Message::SendReaction {
                message_id: msg.id.clone(),
                emoji: (*emoji).to_string(),
            })));
            reveal(emoji_button, Effect::POP, motion.tray_item(index)).into()
        })
        .chain([reveal(more, Effect::POP, motion.tray_item(QUICK_REACTIONS.len())).into()]))
    .spacing(spacing::XXS)
    .align_y(Alignment::Center);

    column![
        container(reactions)
            .width(Length::Fill)
            .center_x(Length::Fill)
            .padding(spacing::XS)
            .style(styles::faded(
                styles::menu_panel(mode),
                crate::theme::motion::dropdown(motion.menu()).opacity,
            )),
        menus::menu_panel(mode, entries(msg, wacore::time::now_secs()), motion.menu()),
    ]
    .spacing(spacing::XS)
    .into()
}

fn entries(msg: &UiMessage, now_secs: i64) -> Vec<MenuEntry> {
    let copyable = match &msg.content {
        MessageContent::Text(body) => Some(body.clone()),
        MessageContent::Media { caption, .. } => caption.clone(),
        _ => None,
    };

    [
        crate::state::message_info::can_open_info(msg).then(|| {
            MenuEntry::new(
                Icon::Info,
                "Message info",
                Message::OpenMessageInfo(Arc::clone(&msg.id)),
            )
        }),
        Some(MenuEntry::new(
            Icon::Reply,
            "Reply",
            Message::StartReply(build_quoted_message(msg)),
        )),
        (msg.chat_id.is_group() && !msg.from_me).then(|| {
            MenuEntry::new(
                Icon::Reply,
                "Reply privately",
                Message::ReplyPrivately(build_quoted_message(msg)),
            )
        }),
        copyable.map(|body| MenuEntry::new(Icon::Copy, "Copy", Message::CopyText(body))),
        can_forward(&msg.content).then(|| {
            MenuEntry::new(
                Icon::Forward,
                "Forward",
                Message::Forward(ForwardAction::Open(vec![Arc::clone(&msg.id)])),
            )
        }),
        matches!(
            &msg.content,
            MessageContent::Media { attachment, .. } if attachment.kind == MediaKind::Sticker
        )
        .then(|| {
            MenuEntry::new(
                Icon::Sticker,
                "Send this sticker",
                Message::Compose(ComposeAction::ResendSticker(Arc::clone(&msg.id))),
            )
        }),
        Some(MenuEntry::new(
            Icon::Star,
            if msg.is_starred { "Unstar" } else { "Star" },
            Message::ToggleStarMessage(msg.id.clone()),
        )),
        is_editable(msg, now_secs).then(|| {
            MenuEntry::new(
                Icon::Edit,
                "Edit",
                Message::Edit(EditAction::Open(Arc::clone(&msg.id))),
            )
        }),
        Some(MenuEntry::new(
            Icon::CheckSingle,
            "Select messages",
            Message::Selection(SelectionAction::Start(Some(Arc::clone(&msg.id)))),
        )),
        Some(MenuEntry::new(
            Icon::Trash,
            "Delete for me",
            Message::DeleteMessageForMe(msg.id.clone()),
        )),
        msg.from_me.then(|| {
            MenuEntry::new(
                Icon::Block,
                "Delete for everyone",
                Message::RevokeMessage(msg.id.clone()),
            )
            .danger()
        }),
    ]
    .into_iter()
    .flatten()
    .collect()
}

pub(in crate::views) fn build_quoted_message(msg: &UiMessage) -> QuotedMessage {
    let (preview, media_badge) = match &msg.content {
        MessageContent::Text(body) | MessageContent::Link { text: body, .. } => {
            (truncate_preview(body, 96), None)
        }
        MessageContent::Media {
            attachment,
            caption,
        } => {
            let badge = match attachment.kind {
                MediaKind::Image => MediaBadge::Image,
                MediaKind::Video => MediaBadge::Video,
                MediaKind::Audio => MediaBadge::Audio,
                MediaKind::VoiceNote => MediaBadge::VoiceNote,
                MediaKind::Document => MediaBadge::Document,
                MediaKind::Sticker => MediaBadge::Sticker,
            };
            let fallback = match attachment.kind {
                MediaKind::Image => "Photo",
                MediaKind::Video => "Video",
                MediaKind::Audio => "Audio",
                MediaKind::VoiceNote => "Voice message",
                MediaKind::Document => attachment.file_name.as_deref().unwrap_or("Document"),
                MediaKind::Sticker => "Sticker",
            };
            let text = caption
                .as_deref()
                .filter(|c| !c.trim().is_empty())
                .unwrap_or(fallback);
            (truncate_preview(text, 96), Some(badge))
        }
        MessageContent::Poll { question, .. } => {
            (truncate_preview(question, 96), Some(MediaBadge::Poll))
        }
        MessageContent::System(s) => (truncate_preview(s, 96), None),
        MessageContent::Revoked => (
            "This message was deleted".to_string(),
            Some(MediaBadge::Deleted),
        ),
        MessageContent::Unsupported(u) => (truncate_preview(u, 96), None),
        MessageContent::Withheld(reason) => (truncate_preview(reason.label(), 96), reason.badge()),
    };

    QuotedMessage {
        message_id: msg.id.clone(),
        sender_name: if msg.from_me {
            "You".into()
        } else {
            msg.sender_name.clone()
        },
        sender_color_idx: msg.sender_color_idx,
        preview,
        media_badge,
        sender_jid: Some(Arc::clone(&msg.sender_jid)),
        origin_chat: Some(msg.chat_id.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ChatId;
    use crate::state::demo_seed::CHAT_RUST_CORE;
    use crate::views::test_support::demo_state_with;

    fn offers_private_reply(chat: &str, from_me: bool) -> bool {
        let state = demo_state_with("private-reply-menu", ThemeMode::Dark, true);
        let message = UiMessage {
            chat_id: ChatId::from(chat),
            from_me,
            ..state.messages[0].clone()
        };
        entries(&message, message.timestamp)
            .iter()
            .any(|entry| entry.label() == "Reply privately")
    }

    #[test]
    fn only_someone_elses_group_message_can_be_answered_privately() {
        assert!(offers_private_reply(CHAT_RUST_CORE, false));
        assert!(!offers_private_reply(CHAT_RUST_CORE, true));
        assert!(!offers_private_reply("15550100001@s.whatsapp.net", false));
    }

    fn click_more(state: &mut AppState) {
        let messages: Vec<_> = {
            let mut ui = iced_test::simulator(crate::views::root(state));
            assert!(ui.click(iced::widget::Id::new(MORE_REACTIONS_ID)).is_ok());
            ui.into_messages().collect()
        };
        deliver(state, messages);
    }

    fn click_text(state: &mut AppState, label: &str) {
        let messages: Vec<_> = {
            let mut ui = iced_test::simulator(crate::views::root(state));
            assert!(ui.click(label).is_ok(), "{label}");
            ui.into_messages().collect()
        };
        deliver(state, messages);
    }

    fn deliver(state: &mut AppState, messages: Vec<Message>) {
        for message in messages {
            let _ = state.update(message);
        }
    }

    #[test]
    fn the_plus_after_the_quick_reactions_reacts_with_any_emoji() {
        let mut state = demo_state_with("reaction_picker", ThemeMode::Light, true);
        let message_id = state
            .messages
            .iter()
            .rev()
            .find(|m| {
                !matches!(
                    m.content,
                    MessageContent::Revoked | MessageContent::System(_)
                )
            })
            .expect("message")
            .id
            .clone();
        let _ = state.update(Message::TogglePopup(Popup::MessageMenu(Arc::clone(
            &message_id,
        ))));

        click_more(&mut state);
        assert_eq!(state.popup, Popup::ReactionPicker(Arc::clone(&message_id)));
        let _ = state.update(Message::EmojiQueryChanged("rocket".into()));
        click_text(&mut state, "🚀");

        assert_eq!(state.popup, Popup::None);
        let reacted = state.messages.iter().find(|m| m.id == message_id);
        assert!(reacted.is_some_and(|m| m.reactions.iter().any(|r| r.emoji == "🚀" && r.from_me)));
    }
}
