use super::{UiCacheStore, message_exists_tx};
use crate::model::{AppError, ChatSummary, MessageContent, UiMessage, Withheld};
use serde::Deserialize;
use waproto::whatsapp as wa;

type Extracted<'a> = (MessageContent, Option<&'a wa::ContextInfo>);

#[derive(Deserialize)]
struct NativeButtonParams {
    display_text: String,
}

fn button_line(label: &str) -> String {
    format!("[{label}]")
}

fn joined<'a>(
    paragraphs: impl IntoIterator<Item = Option<&'a str>>,
    buttons: impl IntoIterator<Item = String>,
) -> MessageContent {
    let text = paragraphs
        .into_iter()
        .flatten()
        .filter(|line| !line.is_empty())
        .map(ToOwned::to_owned)
        .chain(buttons)
        .collect::<Vec<_>>()
        .join("\n");
    if text.is_empty() {
        MessageContent::Unsupported("Business message".to_string())
    } else {
        MessageContent::Text(text)
    }
}

fn hydrated_button_label(button: &wa::HydratedTemplateButton) -> Option<&str> {
    use wa::hydrated_template_button::HydratedButton;
    match button.hydrated_button.as_ref()? {
        HydratedButton::QuickReplyButton(button) => button.display_text.as_deref(),
        HydratedButton::UrlButton(button) => button.display_text.as_deref(),
        HydratedButton::CallButton(button) => button.display_text.as_deref(),
        _ => None,
    }
}

fn hydrated_template(
    template: &wa::message::template_message::HydratedFourRowTemplate,
) -> MessageContent {
    use wa::message::template_message::hydrated_four_row_template::Title;
    let title = match &template.title {
        Some(Title::HydratedTitleText(title)) => Some(title.as_str()),
        _ => None,
    };
    joined(
        [
            title,
            template.hydrated_content_text.as_deref(),
            template.hydrated_footer_text.as_deref(),
        ],
        template
            .hydrated_buttons
            .iter()
            .filter_map(hydrated_button_label)
            .map(button_line),
    )
}

fn interactive(message: &wa::message::InteractiveMessage) -> MessageContent {
    use wa::message::interactive_message::InteractiveMessage as Kind;
    let header = message.header.as_option();
    let buttons = match &message.interactive_message {
        Some(Kind::NativeFlowMessage(flow)) => flow.buttons.as_slice(),
        _ => &[],
    };
    joined(
        [
            header.and_then(|header| header.title.as_deref()),
            header.and_then(|header| header.subtitle.as_deref()),
            message
                .body
                .as_option()
                .and_then(|body| body.text.as_deref()),
            message
                .footer
                .as_option()
                .and_then(|footer| footer.text.as_deref()),
        ],
        buttons
            .iter()
            .filter_map(|button| button.button_params_json.as_deref())
            .filter_map(|json| serde_json::from_str::<NativeButtonParams>(json).ok())
            .map(|params| button_line(&params.display_text)),
    )
}

fn template(message: &wa::message::TemplateMessage) -> MessageContent {
    use wa::message::template_message::Format;
    let hydrated = message
        .hydrated_template
        .as_option()
        .or(match &message.format {
            Some(Format::HydratedFourRowTemplate(template)) => Some(template.as_ref()),
            _ => None,
        });
    match (hydrated, &message.format) {
        (Some(template), _) if template.mask_linked_devices == Some(true) => {
            MessageContent::Withheld(Withheld::OneTimePasscode)
        }
        (Some(template), _) => hydrated_template(template),
        (None, Some(Format::InteractiveMessageTemplate(message))) => interactive(message),
        _ => joined([], []),
    }
}

fn buttons(message: &wa::message::ButtonsMessage) -> MessageContent {
    use wa::message::buttons_message::Header;
    let header = match &message.header {
        Some(Header::Text(text)) => Some(text.as_str()),
        _ => None,
    };
    joined(
        [
            header,
            message.content_text.as_deref(),
            message.footer_text.as_deref(),
        ],
        message
            .buttons
            .iter()
            .filter_map(|button| button.button_text.as_option()?.display_text.as_deref())
            .map(button_line),
    )
}

fn list(message: &wa::message::ListMessage) -> MessageContent {
    joined(
        [
            message.title.as_deref(),
            message.description.as_deref(),
            message.footer_text.as_deref(),
        ],
        message.button_text.as_deref().map(button_line),
    )
}

/// The formats business accounts send, and the replies users give to them.
pub(super) fn business_content(base: &wa::Message) -> Option<Extracted<'_>> {
    use wa::message::buttons_response_message::Response;
    use wa::message::placeholder_message::PlaceholderType;
    if base
        .placeholder_message
        .as_option()
        .is_some_and(|mask| mask.r#type == Some(PlaceholderType::MaskLinkedDevices))
    {
        return Some((MessageContent::Withheld(Withheld::OneTimePasscode), None));
    }
    if let Some(message) = base.template_message.as_option() {
        return Some((template(message), message.context_info.as_option()));
    }
    if let Some(message) = base.buttons_message.as_option() {
        return Some((buttons(message), message.context_info.as_option()));
    }
    if let Some(message) = base.list_message.as_option() {
        return Some((list(message), message.context_info.as_option()));
    }
    if let Some(message) = base.interactive_message.as_option() {
        return Some((interactive(message), message.context_info.as_option()));
    }
    if let Some(reply) = base.template_button_reply_message.as_option() {
        return Some((
            joined([reply.selected_display_text.as_deref()], []),
            reply.context_info.as_option(),
        ));
    }
    if let Some(reply) = base.buttons_response_message.as_option() {
        let chosen = match &reply.response {
            Some(Response::SelectedDisplayText(text)) => Some(text.as_str()),
            _ => None,
        };
        return Some((joined([chosen], []), reply.context_info.as_option()));
    }
    if let Some(reply) = base.list_response_message.as_option() {
        return Some((
            joined([reply.title.as_deref()], []),
            reply.context_info.as_option(),
        ));
    }
    if let Some(reply) = base.interactive_response_message.as_option() {
        let body = reply.body.as_option().and_then(|body| body.text.as_deref());
        return Some((joined([body], []), reply.context_info.as_option()));
    }
    None
}

impl UiCacheStore {
    /// Stores a placeholder unless the message itself already arrived.
    pub fn insert_withheld(&self, message: &UiMessage) -> Result<Option<ChatSummary>, AppError> {
        let exists = {
            let mut conn = self.conn()?;
            message_exists_tx(&mut conn, &message.chat_id, &message.id)
                .map_err(|e| AppError::Database(format!("insert_withheld: {e}")))?
        };
        if exists {
            return Ok(None);
        }
        self.upsert_message(message, !message.from_me).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use crate::backend::store::{
        ExtractedProtoAction, ProtoMessageMeta, UiCacheStore, extract_proto_message,
    };
    use crate::model::{ChatId, MediaBadge, MessageContent, ReceiptStatus, UiMessage, Withheld};
    use std::sync::Arc;
    use waproto::protobuf::MessageField;
    use waproto::whatsapp as wa;

    const CHAT: &str = "100000000000001@lid";

    fn content(message: wa::Message) -> Option<MessageContent> {
        let meta = ProtoMessageMeta {
            chat_id: ChatId::new(CHAT),
            message_id: Arc::from("m-1"),
            sender_jid: Arc::from(CHAT),
            sender_name: Arc::from("Shop"),
            from_me: false,
            timestamp: 100,
            receipt: ReceiptStatus::Delivered,
            is_starred: false,
        };
        match extract_proto_message(meta, &message) {
            ExtractedProtoAction::Message(message) => Some(message.content),
            _ => None,
        }
    }

    fn text(value: &str) -> Option<MessageContent> {
        Some(MessageContent::Text(value.to_string()))
    }

    fn quick_reply(label: &str) -> wa::HydratedTemplateButton {
        use wa::hydrated_template_button::{HydratedButton, HydratedQuickReplyButton};
        let mut reply = HydratedQuickReplyButton::default();
        reply.display_text = Some(label.to_string());
        let mut button = wa::HydratedTemplateButton::default();
        button.hydrated_button = Some(HydratedButton::QuickReplyButton(Box::new(reply)));
        button
    }

    #[test]
    fn template_shows_title_body_footer_and_button_labels() {
        use wa::message::template_message::hydrated_four_row_template::Title;
        let mut hydrated = wa::message::template_message::HydratedFourRowTemplate::default();
        hydrated.title = Some(Title::HydratedTitleText("Order".to_string()));
        hydrated.hydrated_content_text = Some("Your order shipped".to_string());
        hydrated.hydrated_footer_text = Some("Example Shop".to_string());
        hydrated.hydrated_buttons = vec![quick_reply("Track")];
        let mut template = wa::message::TemplateMessage::default();
        template.hydrated_template = MessageField::some(hydrated);
        let mut message = wa::Message::default();
        message.template_message = MessageField::some(template);

        assert_eq!(
            content(message),
            text("Order\nYour order shipped\nExample Shop\n[Track]")
        );
    }

    #[test]
    fn buttons_message_shows_body_and_button_labels() {
        use wa::message::buttons_message::{Button, button::ButtonText};
        let mut label = ButtonText::default();
        label.display_text = Some("Yes".to_string());
        let mut button = Button::default();
        button.button_text = MessageField::some(label);
        let mut buttons = wa::message::ButtonsMessage::default();
        buttons.content_text = Some("Continue?".to_string());
        buttons.buttons = vec![button];
        let mut message = wa::Message::default();
        message.buttons_message = MessageField::some(buttons);

        assert_eq!(content(message), text("Continue?\n[Yes]"));
    }

    #[test]
    fn list_message_shows_title_description_and_menu_label() {
        let mut list = wa::message::ListMessage::default();
        list.title = Some("Menu".to_string());
        list.description = Some("Pick one".to_string());
        list.button_text = Some("Options".to_string());
        let mut message = wa::Message::default();
        message.list_message = MessageField::some(list);

        assert_eq!(content(message), text("Menu\nPick one\n[Options]"));
    }

    #[test]
    fn interactive_message_shows_body_and_native_button_labels() {
        use wa::message::interactive_message::{
            Body, InteractiveMessage as Kind, NativeFlowMessage,
            native_flow_message::NativeFlowButton,
        };
        let mut button = NativeFlowButton::default();
        button.name = Some("cta_url".to_string());
        button.button_params_json =
            Some(r#"{"display_text":"Open","url":"https://example.com"}"#.to_string());
        let mut flow = NativeFlowMessage::default();
        flow.buttons = vec![button];
        let mut body = Body::default();
        body.text = Some("Session ended".to_string());
        let mut interactive = wa::message::InteractiveMessage::default();
        interactive.body = MessageField::some(body);
        interactive.interactive_message = Some(Kind::NativeFlowMessage(Box::new(flow)));
        let mut message = wa::Message::default();
        message.interactive_message = MessageField::some(interactive);

        assert_eq!(content(message), text("Session ended\n[Open]"));
    }

    #[test]
    fn button_reply_shows_the_chosen_label() {
        let mut reply = wa::message::TemplateButtonReplyMessage::default();
        reply.selected_display_text = Some("Track".to_string());
        let mut message = wa::Message::default();
        message.template_button_reply_message = MessageField::some(reply);

        assert_eq!(content(message), text("Track"));
    }

    const PASSCODE: MessageContent = MessageContent::Withheld(Withheld::OneTimePasscode);

    fn stored(content: MessageContent) -> UiMessage {
        UiMessage {
            id: Arc::from("m-1"),
            chat_id: ChatId::new(CHAT),
            sender_jid: Arc::from(CHAT),
            sender_name: Arc::from("Shop"),
            sender_color_idx: 0,
            from_me: false,
            timestamp: 100,
            content,
            receipt: ReceiptStatus::Delivered,
            is_edited: false,
            is_starred: false,
            is_forwarded: false,
            quoted: None,
            reactions: Vec::new(),
        }
    }

    fn history(store: &UiCacheStore) -> Vec<MessageContent> {
        let (messages, _) = store
            .query_messages(&ChatId::new(CHAT), None, 10)
            .expect("messages");
        messages
            .into_iter()
            .map(|message| message.content)
            .collect()
    }

    #[test]
    fn passcode_hidden_from_linked_devices_is_kept_as_a_placeholder() {
        let mut placeholder = wa::message::PlaceholderMessage::default();
        placeholder.r#type =
            Some(wa::message::placeholder_message::PlaceholderType::MaskLinkedDevices);
        let mut message = wa::Message::default();
        message.placeholder_message = MessageField::some(placeholder);

        assert_eq!(content(message), Some(PASSCODE));
    }

    #[test]
    fn template_marked_as_masked_does_not_show_its_text() {
        let mut hydrated = wa::message::template_message::HydratedFourRowTemplate::default();
        hydrated.hydrated_content_text = Some("123456 is your code".to_string());
        hydrated.mask_linked_devices = Some(true);
        let mut template = wa::message::TemplateMessage::default();
        template.hydrated_template = MessageField::some(hydrated);
        let mut message = wa::Message::default();
        message.template_message = MessageField::some(template);

        assert_eq!(content(message), Some(PASSCODE));
    }

    #[test]
    fn passcode_placeholder_survives_storage_with_its_preview() {
        let store = UiCacheStore::open_in_memory().expect("store");
        let summary = store
            .upsert_message(&stored(PASSCODE), true)
            .expect("upsert");

        assert_eq!(history(&store), [PASSCODE]);
        assert_eq!(summary.last_message_media_tag, Some(MediaBadge::Passcode));
        assert!(
            summary
                .last_message_preview
                .starts_with("You received a one-time passcode.")
        );
    }

    #[test]
    fn real_message_replaces_the_waiting_placeholder_and_counts_once() {
        let store = UiCacheStore::open_in_memory().expect("store");
        let waiting = stored(MessageContent::Withheld(Withheld::Waiting));
        store.insert_withheld(&waiting).expect("placeholder");
        let real = MessageContent::Text("hello".to_string());

        let summary = store
            .upsert_message(&stored(real.clone()), true)
            .expect("real");

        assert_eq!(history(&store), [real]);
        assert_eq!(summary.unread_count, 1);
    }

    #[test]
    fn late_placeholder_never_replaces_a_message_already_received() {
        let store = UiCacheStore::open_in_memory().expect("store");
        let real = MessageContent::Text("hello".to_string());
        store
            .upsert_message(&stored(real.clone()), true)
            .expect("real");

        let inserted = store
            .insert_withheld(&stored(MessageContent::Withheld(Withheld::Waiting)))
            .expect("placeholder");

        assert!(inserted.is_none());
        assert_eq!(history(&store), [real]);
    }

    #[test]
    fn location_arriving_with_a_group_key_is_not_dropped() {
        let mut message = wa::Message::default();
        message.sender_key_distribution_message = MessageField::some(Default::default());
        let mut location = wa::message::LocationMessage::default();
        location.name = Some("Office".to_string());
        message.location_message = MessageField::some(location);

        assert_eq!(
            content(message),
            Some(MessageContent::Unsupported("Location: Office".to_string()))
        );
    }
}
