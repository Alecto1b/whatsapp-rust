use super::super::menus::{self, MenuEntry};
use super::super::motion::{Effect, reveal};
use super::super::popover::{Anchor, popover};
use super::truncate_preview;
use crate::backend::outbound::can_forward;
use crate::model::{
    MediaBadge, MediaKind, MessageContent, Popup, QUICK_REACTIONS, QuotedMessage, ThemeMode,
    UiMessage,
};
use crate::state::Message;
use crate::state::compose::ComposeAction;
use crate::state::edit_draft::{EditAction, is_editable};
use crate::state::motion::Motion;
use crate::state::selection::{ForwardAction, SelectionAction};
use crate::theme::{EMOJI_FONT, Icon, icon, palette, spacing, styles};
use iced::widget::{button, column, container, hover, row, stack, text};
use iced::{Alignment, Element, Length, Padding};
use std::sync::Arc;

const CHEVRON_SIZE: f32 = 24.0;
const REACTION_MENU_WIDTH: f32 = 260.0;

pub fn with_message_menu<'a>(
    mode: ThemeMode,
    msg: &'a UiMessage,
    bubble: Element<'a, Message>,
    menu_open: bool,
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

    let underlay: Element<'a, Message> = if menu_open {
        stack![bubble, layer].into()
    } else {
        hover(bubble, layer)
    };

    popover(
        underlay,
        menu_open.then(|| message_menu(mode, msg, motion)),
        Anchor::Cursor,
        REACTION_MENU_WIDTH,
    )
    .reveal(motion.menu())
    .on_right_click(Message::TogglePopup(Popup::MessageMenu(msg.id.clone())))
    .into()
}

fn message_menu<'a>(mode: ThemeMode, msg: &'a UiMessage, motion: &Motion) -> Element<'a, Message> {
    let reactions = row(QUICK_REACTIONS.iter().enumerate().map(|(index, emoji)| {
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
    }))
    .spacing(spacing::XXS);

    column![
        container(reactions)
            .width(Length::Fill)
            .center_x(Length::Fill)
            .padding(spacing::XS)
            .style(styles::menu_panel(mode)),
        menus::menu_panel(mode, entries(msg, wacore::time::now_secs())),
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
        MessageContent::Text(body) => (truncate_preview(body, 96), None),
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
    use super::entries;
    use crate::model::{ChatId, ThemeMode};
    use crate::state::demo_seed::CHAT_RUST_CORE;
    use crate::views::test_support::demo_state_with;

    fn offers_private_reply(chat: &str, from_me: bool) -> bool {
        let state = demo_state_with("private-reply-menu", ThemeMode::Dark, true);
        let message = crate::model::UiMessage {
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
}
