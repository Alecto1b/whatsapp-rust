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
use iced::advanced::Renderer as _;
use iced::advanced::widget::{Operation, Tree, Widget, tree};
use iced::advanced::{Clipboard, Layout, Shell, layout, overlay, renderer};
use iced::animation::{Animation, Easing};
use iced::time::Instant;
use iced::widget::{button, column, container, hover, row, stack, text};
use iced::{Alignment, Element, Event, Length, Padding, Rectangle, Renderer, Size, Theme, Vector};
use iced::{mouse, window};
use std::sync::Arc;

const CHEVRON_SIZE: f32 = 24.0;
const CHEVRON_SLIDE: f32 = CHEVRON_SIZE + spacing::XXS;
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
        .height(Length::Fill)
        .align_x(Alignment::End)
        .padding(spacing::XXS);

    let underlay: Element<'a, Message> = if !matches!(layer_state, MenuLayer::Closed) {
        stack![bubble, layer].into()
    } else if motion.reduced() {
        hover(bubble, layer)
    } else {
        stack![bubble, HoverSlide(layer.into())].into()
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

pub(crate) fn quote_content_preview(content: &MessageContent) -> (String, Option<MediaBadge>) {
    match content {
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
        MessageContent::ReceivedEvent(card) => (truncate_preview(&card.label, 96), None),
        MessageContent::Withheld(reason) => (truncate_preview(reason.label(), 96), reason.badge()),
    }
}

pub(in crate::views) fn build_quoted_message(msg: &UiMessage) -> QuotedMessage {
    let (preview, media_badge) = quote_content_preview(&msg.content);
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

fn slide_offset(progress: f32) -> f32 {
    CHEVRON_SLIDE * (1.0 - progress.clamp(0.0, 1.0))
}

fn hovered_in_viewport(layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) -> bool {
    layout
        .bounds()
        .intersection(viewport)
        .is_some_and(|bounds| cursor.is_over(bounds))
}

fn visible_chevron_cursor(
    progress: f32,
    layout: Layout<'_>,
    cursor: mouse::Cursor,
    viewport: &Rectangle,
) -> Option<mouse::Cursor> {
    if progress <= 0.0 {
        return None;
    }
    let clip = layout.bounds().intersection(viewport)?;
    let pos = cursor.position().filter(|point| clip.contains(*point))?;
    Some(mouse::Cursor::Available(
        pos - Vector::new(slide_offset(progress), 0.0),
    ))
}

#[derive(Debug, Clone)]
struct SlideState {
    hovered: bool,
    pending: Option<bool>,
    last_frame: Option<Instant>,
    animation: Animation<bool>,
    progress: f32,
}

impl Default for SlideState {
    fn default() -> Self {
        Self {
            hovered: false,
            pending: None,
            last_frame: None,
            animation: Animation::new(false)
                .very_quick()
                .easing(Easing::EaseOutCubic),
            progress: 0.0,
        }
    }
}

impl SlideState {
    fn set_hovered(&mut self, hovered: bool) -> bool {
        if self.hovered == hovered {
            return false;
        }
        self.hovered = hovered;
        self.pending = Some(hovered);
        true
    }

    fn on_redraw(&mut self, at: Instant) -> bool {
        let now = self.last_frame.map_or(at, |prev| prev.max(at));
        self.last_frame = Some(now);
        if let Some(target) = self.pending.take() {
            self.animation.go_mut(target, now);
        }
        self.progress = self.animation.interpolate(0.0, 1.0, now);
        self.animation.is_animating(now)
    }
}

struct HoverSlide<'a>(Element<'a, Message>);

impl Widget<Message, Theme, Renderer> for HoverSlide<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<SlideState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(SlideState::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.0)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.0));
    }

    fn size(&self) -> Size<Length> {
        self.0.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.0.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.0
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if tree.state.downcast_ref::<SlideState>().progress > 0.0 {
            self.0
                .as_widget_mut()
                .operate(&mut tree.children[0], layout, renderer, operation);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let is_hovered = hovered_in_viewport(layout, cursor, viewport);
        let state = tree.state.downcast_mut::<SlideState>();
        if state.set_hovered(is_hovered) {
            shell.request_redraw();
        }
        if let Event::Window(window::Event::RedrawRequested(now)) = event
            && state.on_redraw(*now)
        {
            shell.request_redraw();
        }
        let progress = state.progress;
        if let Some(chevron_cursor) = visible_chevron_cursor(progress, layout, cursor, viewport) {
            self.0.as_widget_mut().update(
                &mut tree.children[0],
                event,
                layout,
                chevron_cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        } else if matches!(event, Event::Mouse(mouse::Event::ButtonReleased(_))) {
            self.0.as_widget_mut().update(
                &mut tree.children[0],
                event,
                layout,
                mouse::Cursor::Unavailable,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let progress = tree.state.downcast_ref::<SlideState>().progress;
        if progress <= 0.0 {
            return;
        }
        let chevron_cursor = visible_chevron_cursor(progress, layout, cursor, viewport)
            .unwrap_or(mouse::Cursor::Unavailable);
        let draw = |renderer: &mut Renderer| {
            self.0.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                layout,
                chevron_cursor,
                viewport,
            );
        };
        if progress >= 1.0 {
            draw(renderer);
        } else if let Some(clip) = layout.bounds().intersection(viewport) {
            let offset = Vector::new(slide_offset(progress), 0.0);
            renderer.with_layer(clip, |r| r.with_translation(offset, draw));
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let progress = tree.state.downcast_ref::<SlideState>().progress;
        let Some(chevron_cursor) = visible_chevron_cursor(progress, layout, cursor, viewport)
        else {
            return mouse::Interaction::None;
        };
        self.0.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            chevron_cursor,
            viewport,
            renderer,
        )
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.0.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a> From<HoverSlide<'a>> for Element<'a, Message> {
    fn from(widget: HoverSlide<'a>) -> Self {
        Element::new(widget)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ChatId;
    use crate::state::demo_seed::CHAT_RUST_CORE;
    use crate::views::test_support::demo_state_with;
    use iced::Color;
    use iced::time::Duration;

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
    fn ordinary_reply_to_an_older_page_survives_switch_and_explicit_send() {
        use crate::state::demo_seed::CHAT_MAYA;
        const BODY: &str = "Reply specifically to the older fixture";
        const TARGET: &str = "rc-old-01";
        let group = ChatId::from(CHAT_RUST_CORE);
        let mut state = demo_state_with("ordinary-reply-older-page", ThemeMode::Dark, true);
        let _ = state.update(Message::SelectChat(group.clone()));
        assert!(state.has_more_local_messages);
        assert!(state.messages.iter().all(|row| row.id.as_ref() != TARGET));

        let _ = state.update(Message::LoadOlderMessages);
        let source = state
            .messages
            .iter()
            .find(|row| row.id.as_ref() == TARGET)
            .unwrap();
        assert!(!source.from_me);
        let quote = build_quoted_message(source);
        assert_eq!(quote.origin_chat.as_ref(), Some(&group));
        assert_eq!(quote.sender_jid.as_ref(), Some(&source.sender_jid));
        let _ = state.update(Message::StartReply(quote.clone()));
        state.type_draft(BODY);

        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
        assert!(state.composer.text().is_empty());
        let _ = state.update(Message::SelectChat(group.clone()));
        assert!(state.has_more_local_messages);
        assert!(state.messages.iter().all(|row| row.id.as_ref() != TARGET));
        assert_eq!(state.composer.text(), BODY);
        let matches_body = |row: &UiMessage| {
            row.from_me && matches!(&row.content, MessageContent::Text(body) if body == BODY)
        };
        assert!(!state.messages.iter().any(matches_body));

        let _ = state.update(Message::SendComposerMessage);
        let mut sent = state.messages.iter().filter(|row| {
            row.from_me && matches!(&row.content, MessageContent::Text(body) if body == BODY)
        });
        let only = sent.next().expect("one explicit demo send");
        assert!(sent.next().is_none());
        assert_eq!(only.chat_id, group);
        assert_eq!(only.quoted.as_ref(), Some(&quote));
    }

    #[test]
    fn a_revoked_ordinary_reply_waits_for_explicit_cancel_and_send() {
        use crate::model::BackendEvent;
        use crate::state::demo_seed::CHAT_MAYA;

        const BODY: &str = "Keep these words when the source disappears";
        let group = ChatId::from(CHAT_RUST_CORE);
        let other = ChatId::from(CHAT_MAYA);
        let matches_body = |row: &UiMessage| {
            row.from_me && matches!(&row.content, MessageContent::Text(body) if body == BODY)
        };

        for parked in [false, true] {
            let mut state = demo_state_with("ordinary-reply-revoked", ThemeMode::Dark, true);
            let _ = state.update(Message::SelectChat(group.clone()));
            let _ = state.update(Message::LoadOlderMessages);
            let source = state
                .messages
                .iter()
                .find(|row| row.id.as_ref() == "rc-old-01")
                .expect("older fixture");
            let quote = build_quoted_message(source);
            let id = Arc::clone(&quote.message_id);
            let _ = state.update(Message::StartReply(quote));
            state.type_draft(BODY);
            if parked {
                let _ = state.update(Message::SelectChat(other.clone()));
            }
            let _ = state.update(Message::BackendEvent(Box::new(
                BackendEvent::MessageRevoked {
                    chat_id: group.clone(),
                    message_id: id,
                },
            )));
            if !parked {
                let _ = state.update(Message::SelectChat(other.clone()));
            }
            assert!(state.composer.is_empty());
            assert!(!state.messages.iter().any(matches_body));
            let _ = state.update(Message::SelectChat(group.clone()));
            assert_eq!(state.composer.text(), BODY);
            assert!(!state.messages.iter().any(matches_body));

            let _ = state.update(Message::SendComposerMessage);
            assert_eq!(
                state.composer.text(),
                BODY,
                "must not send an unquoted fallback"
            );
            assert!(!state.messages.iter().any(matches_body));
            let _ = state.update(Message::CancelComposerMode);
            assert_eq!(state.composer.text(), BODY);
            assert!(!state.messages.iter().any(matches_body));
            let _ = state.update(Message::SendComposerMessage);
            let mut sent = state.messages.iter().filter(|row| matches_body(row));
            let only = sent
                .next()
                .expect("one explicit unquoted send after cancel");
            assert_eq!(only.chat_id, group);
            assert!(only.quoted.is_none());
            assert!(sent.next().is_none());
        }
    }

    #[test]
    fn replacing_the_owner_drops_active_and_parked_ordinary_reply_bodies() {
        use crate::backend::test_support::temp_dir;
        use crate::model::{AppConfig, AuthState, BackendEvent, ComposerMode, DemoMode};
        use crate::state::demo_seed::CHAT_MAYA;

        for (parked, reconnect) in [(false, false), (true, false), (false, true)] {
            let dir = temp_dir("ordinary-reply-owner");
            // Drive the demo's directly populated initial chat, before any previous auth event
            // or chat switch has had an opportunity to register the owner.
            let (mut state, _) = AppState::boot(AppConfig {
                data_dir: dir.join("data"),
                cache_dir: dir.join("cache"),
                demo_mode: DemoMode::DemoChats,
                initial_theme: ThemeMode::Dark,
                phone_pair: None,
            });
            let original = state.active_chat_id.clone().expect("open demo chat");
            let other = ChatId::from(CHAT_MAYA);
            assert_ne!(original, other);
            let row = state
                .messages
                .iter()
                .find(|row| matches!(row.content, MessageContent::Text(_)))
                .expect("text fixture");
            let _ = state.update(Message::StartReply(build_quoted_message(row)));
            state.type_draft("For the previous owner only");
            if parked {
                let _ = state.update(Message::SelectChat(other));
            }
            let changed = |auth| Message::BackendEvent(Box::new(BackendEvent::AuthChanged(auth)));
            if reconnect {
                let _ = state.update(changed(AuthState::Disconnected {
                    reason: "demo connection lost".into(),
                }));
            }
            let _ = state.update(changed(AuthState::Connected {
                self_jid: Arc::from("second@example.test"),
                self_name: "Different demo owner".into(),
                self_about: String::new(),
            }));
            let _ = state.update(Message::SelectChat(original));
            assert!(state.composer.is_empty());
            assert_eq!(state.composer_mode, ComposerMode::Normal);
        }
    }

    #[test]
    fn a_late_ordinary_group_reply_does_not_retarget_existing_direct_chat_text() {
        use crate::model::ComposerMode;
        use crate::state::demo_seed::CHAT_MAYA;

        const BODY: &str = "A separate direct message";
        let mut state = demo_state_with("ordinary-reply-wrong-chat", ThemeMode::Dark, true);
        let direct = ChatId::from(CHAT_MAYA);
        let group = ChatId::from(CHAT_RUST_CORE);
        let _ = state.update(Message::SelectChat(group));
        let row = state
            .messages
            .iter()
            .find(|row| matches!(row.content, MessageContent::Text(_)))
            .expect("group text");
        let delayed = Message::StartReply(build_quoted_message(row));
        let _ = state.update(Message::SelectChat(direct.clone()));
        state.type_draft(BODY);
        let _ = state.update(delayed);
        assert_eq!(state.active_chat_id.as_ref(), Some(&direct));
        assert_eq!(state.composer_mode, ComposerMode::Normal);
        assert_eq!(state.composer.text(), BODY);
        assert!(!state.messages.iter().any(|row| {
            row.from_me && matches!(&row.content, MessageContent::Text(body) if body == BODY)
        }));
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

    #[expect(
        clippy::disallowed_methods,
        reason = "iced redraws carry std instants, and a test needs one to start from"
    )]
    fn origin() -> Instant {
        Instant::now()
    }

    fn chevron_pixels(
        ui: &mut iced_test::Simulator<'_, Message>,
        viewport_w: u32,
        bubble_w: u32,
        tag: &str,
    ) -> Vec<[u8; 4]> {
        let scratch = crate::backend::test_support::temp_dir(tag);
        ui.snapshot(&crate::theme::iced_theme(ThemeMode::Light))
            .expect("snapshot")
            .matches_image(scratch.join("frame"))
            .expect("write");
        let png = std::fs::read_dir(&scratch)
            .expect("scratch")
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|ext| ext == "png"))
            .expect("png");
        let img = image::open(&png).expect("decode").to_rgba8();
        let _ = std::fs::remove_dir_all(&scratch);
        let img = &img;
        let scale = img.width() / viewport_w;
        let (pad, size) = (spacing::XXS as u32, CHEVRON_SIZE as u32);
        (pad * scale..(pad + size) * scale)
            .flat_map(|y| {
                ((bubble_w - pad - size) * scale..(bubble_w - pad) * scale)
                    .map(move |x| img.get_pixel(x, y).0)
            })
            .collect()
    }

    fn menu_harness<'a>(
        msg: &'a UiMessage,
        layer: MenuLayer<'a>,
        motion: &Motion,
        width: f32,
    ) -> Element<'a, Message> {
        let bubble = container(text("Hello"))
            .width(Length::Fixed(width))
            .height(Length::Fixed(48.0))
            .style(|_| container::Style {
                background: Some(iced::Background::Color(Color::BLACK)),
                ..Default::default()
            });
        with_message_menu(ThemeMode::Light, msg, bubble.into(), layer, motion)
    }

    #[test]
    fn hover_slide_has_intermediate_enter_leave_and_reversal_frames() {
        let start = origin();
        let mut s = SlideState::default();
        assert!(s.set_hovered(true));
        assert!(s.on_redraw(start));
        assert!(s.on_redraw(start + Duration::from_millis(40)));
        assert!(s.progress > 0.0 && s.progress < 1.0, "{}", s.progress);
        assert!(!s.on_redraw(start + Duration::from_millis(120)));
        assert_eq!(s.progress, 1.0);

        let leave = start + Duration::from_millis(130);
        assert!(s.set_hovered(false));
        assert!(s.on_redraw(leave));
        assert!(s.on_redraw(leave + Duration::from_millis(40)));
        assert!(s.progress > 0.0 && s.progress < 1.0, "{}", s.progress);
        assert!(!s.on_redraw(leave + Duration::from_millis(120)));
        assert_eq!(s.progress, 0.0);

        let mut rev = SlideState::default();
        assert!(rev.set_hovered(true));
        assert!(rev.on_redraw(start));
        let mid = start + Duration::from_millis(40);
        assert!(rev.on_redraw(mid));
        let partway = rev.progress;
        assert!(rev.set_hovered(false));
        assert!(rev.on_redraw(mid));
        assert!((rev.progress - partway).abs() < 1e-4);
        assert!(rev.on_redraw(mid + Duration::from_millis(40)));
        assert!(rev.progress > 0.0 && rev.progress < partway);
        assert!(!rev.on_redraw(mid + Duration::from_millis(120)));
        assert_eq!(rev.progress, 0.0);
    }

    #[test]
    fn reduced_motion_and_open_layers_preserve_immediate_and_pinned_chevron_visibility() {
        let demo = demo_state_with("chevron_slim_vis", ThemeMode::Light, true);
        let msg = &demo.messages[0];
        let reduced = Motion::new(Some(true));
        let mut ui = iced_test::Simulator::with_size(
            iced::Settings::default(),
            (500.0, 200.0),
            menu_harness(msg, MenuLayer::Closed, &reduced, 460.0),
        );
        ui.point_at(iced::Point::new(490.0, 180.0));
        let hidden = chevron_pixels(&mut ui, 500, 460, "slim_rm_hidden");
        ui.point_at(iced::Point::new(100.0, 24.0));
        assert_ne!(chevron_pixels(&mut ui, 500, 460, "slim_rm_shown"), hidden);
        ui.point_at(iced::Point::new(490.0, 180.0));
        assert_eq!(chevron_pixels(&mut ui, 500, 460, "slim_rm_out"), hidden);

        let animated = Motion::new(Some(false));
        let render = |layer, tag| {
            let mut ui = iced_test::Simulator::with_size(
                iced::Settings::default(),
                (500.0, 320.0),
                menu_harness(msg, layer, &animated, 460.0),
            );
            ui.point_at(iced::Point::new(490.0, 300.0));
            chevron_pixels(&mut ui, 500, 460, tag)
        };
        let closed = render(MenuLayer::Closed, "slim_closed");
        let menu = render(MenuLayer::Menu, "slim_menu");
        let picker = render(
            MenuLayer::ReactionPicker(container(text("P")).width(40.0).height(40.0).into()),
            "slim_picker",
        );
        assert_ne!(menu, closed);
        assert_eq!(menu, picker);
    }

    #[test]
    fn hover_chevron_hit_target_follows_visible_position_and_preserves_bubble_interactions() {
        let demo = demo_state_with("chevron_slim_click", ThemeMode::Light, true);
        let msg = &demo.messages[0];
        let click = |btn| {
            [
                Event::Mouse(mouse::Event::ButtonPressed(btn)),
                Event::Mouse(mouse::Event::ButtonReleased(btn)),
            ]
        };
        let build = |motion: &Motion| {
            let bubble = button("Bubble")
                .width(Length::Fixed(200.0))
                .height(Length::Fixed(48.0))
                .padding(0)
                .on_press(Message::CloseActiveChat);
            with_message_menu(
                ThemeMode::Light,
                msg,
                bubble.into(),
                MenuLayer::Closed,
                motion,
            )
        };

        let animated = Motion::new(Some(false));
        let start = origin();

        let mut ui = iced_test::simulator(build(&animated));
        ui.point_at(iced::Point::new(186.0, 14.0));
        let _ = ui.simulate(click(mouse::Button::Left));
        assert!(matches!(
            ui.into_messages().collect::<Vec<_>>().as_slice(),
            [Message::CloseActiveChat]
        ));

        let mut ui = iced_test::simulator(build(&animated));
        ui.point_at(iced::Point::new(176.0, 14.0));
        let _ = ui.simulate([
            Event::Window(window::Event::RedrawRequested(start)),
            Event::Window(window::Event::RedrawRequested(
                start + Duration::from_millis(15),
            )),
        ]);
        let _ = ui.simulate(click(mouse::Button::Left));
        assert!(matches!(
            ui.into_messages().collect::<Vec<_>>().as_slice(),
            [Message::CloseActiveChat]
        ));

        let mut ui = iced_test::simulator(build(&animated));
        ui.point_at(iced::Point::new(194.0, 14.0));
        let _ = ui.simulate([
            Event::Window(window::Event::RedrawRequested(start)),
            Event::Window(window::Event::RedrawRequested(
                start + Duration::from_millis(15),
            )),
        ]);
        let _ = ui.simulate(click(mouse::Button::Left));
        let msgs: Vec<_> = ui.into_messages().collect();
        assert!(
            matches!(msgs.as_slice(), [Message::TogglePopup(Popup::MessageMenu(id))] if *id == msg.id),
            "{msgs:?}"
        );

        let mut ui = iced_test::simulator(build(&animated));
        ui.point_at(iced::Point::new(176.0, 14.0));
        let _ = ui.simulate([
            Event::Window(window::Event::RedrawRequested(start)),
            Event::Window(window::Event::RedrawRequested(
                start + Duration::from_millis(120),
            )),
        ]);
        let _ = ui.simulate(click(mouse::Button::Left));
        let msgs: Vec<_> = ui.into_messages().collect();
        assert!(
            matches!(msgs.as_slice(), [Message::TogglePopup(Popup::MessageMenu(id))] if *id == msg.id),
            "{msgs:?}"
        );

        for reduced in [false, true] {
            let motion = Motion::new(Some(reduced));
            let mut ui = iced_test::simulator(build(&motion));
            let bounds = ui.find("Bubble").expect("bubble").bounds();
            assert_eq!(bounds.size(), Size::new(200.0, 48.0));

            if reduced {
                ui.point_at(iced::Point::new(176.0, 14.0));
                let _ = ui.simulate(click(mouse::Button::Left));
                let msgs: Vec<_> = ui.into_messages().collect();
                assert!(
                    matches!(msgs.as_slice(), [Message::TogglePopup(Popup::MessageMenu(id))] if *id == msg.id),
                    "reduced: {msgs:?}"
                );
            }

            let mut ui = iced_test::simulator(build(&motion));
            ui.point_at(iced::Point::new(40.0, 24.0));
            let _ = ui.simulate(click(mouse::Button::Left));
            assert!(matches!(
                ui.into_messages().collect::<Vec<_>>().as_slice(),
                [Message::CloseActiveChat]
            ));

            let mut ui = iced_test::simulator(build(&motion));
            ui.point_at(iced::Point::new(40.0, 24.0));
            let _ = ui.simulate(click(mouse::Button::Right));
            let msgs: Vec<_> = ui.into_messages().collect();
            assert!(
                matches!(msgs.as_slice(), [Message::TogglePopup(Popup::MessageMenu(id))] if *id == msg.id),
                "reduced={reduced}: {msgs:?}"
            );
        }
    }
}
