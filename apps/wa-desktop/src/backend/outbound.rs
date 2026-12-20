use crate::backend::api::{
    ChatMediaIndex, ContactCard, LinkItem, MAX_POLL_OPTIONS, PollRequest, StickerItem,
};
use crate::model::{
    AppError, ChatId, LinkPreview, MediaAttachment, MediaKind, MessageContent, PollOptionView,
    QuotedMessage, UiMessage,
};
use std::sync::Arc;
use wacore::proto_helpers::MessageBuilderExt;
use wacore_binary::Jid;
use waproto::protobuf::MessageField;
use waproto::whatsapp as wa;

const MEDIA_INDEX_LIMIT: usize = 200;

/// Key under which this account's own poll vote is cached.
pub const OWN_VOTER: &str = "me";

pub fn text_message(text: &str, reply_to: Option<&QuotedMessage>, chat: &Jid) -> wa::Message {
    let Some(quoted) = reply_to else {
        return wa::Message::text(text);
    };
    let mut ctx = wa::ContextInfo::default();
    ctx.stanza_id = Some(quoted.message_id.to_string());
    ctx.participant = quoted
        .sender_jid
        .as_deref()
        .filter(|sender| sender.parse::<Jid>().is_ok_and(|jid| !jid.user.is_empty()))
        .map(ToOwned::to_owned);
    ctx.remote_jid = quoted
        .origin_chat
        .as_ref()
        .filter(|origin| origin.as_str() != chat.to_non_ad_string())
        .map(|origin| origin.as_str().to_owned());
    ctx.quoted_message = MessageField::some(wa::Message::text(&quoted.preview));
    wa::Message::text_with_context(text, ctx)
}

fn escape_vcard(value: &str) -> String {
    value
        .chars()
        .filter(|c| *c != '\r')
        .map(|c| match c {
            '\\' => "\\\\".to_string(),
            ';' => "\\;".to_string(),
            ',' => "\\,".to_string(),
            '\n' => "\\n".to_string(),
            other => other.to_string(),
        })
        .collect()
}

pub fn vcard(card: &ContactCard) -> String {
    let name = escape_vcard(card.name.trim());
    let digits: String = card.phone.chars().filter(char::is_ascii_digit).collect();
    format!(
        "BEGIN:VCARD\nVERSION:3.0\nN:;{name};;;\nFN:{name}\nTEL;type=CELL;type=VOICE;waid={digits}:+{digits}\nEND:VCARD"
    )
}

fn contact_proto(card: &ContactCard) -> wa::message::ContactMessage {
    let mut proto = wa::message::ContactMessage::default();
    proto.display_name = Some(card.name.trim().to_string());
    proto.vcard = Some(vcard(card));
    proto
}

pub fn contacts_label(names: &[&str]) -> String {
    match names {
        [only] => format!("Contact: {only}"),
        many => format!("{} contacts", many.len()),
    }
}

pub fn event_label(name: &str) -> String {
    format!("Event: {name}")
}

pub fn contacts_message(cards: &[ContactCard]) -> Option<wa::Message> {
    let mut message = wa::Message::default();
    match cards {
        [] => return None,
        [only] => message.contact_message = MessageField::some(contact_proto(only)),
        many => {
            let mut array = wa::message::ContactsArrayMessage::default();
            array.display_name = Some(format!("{} contacts", many.len()));
            array.contacts = many.iter().map(contact_proto).collect();
            message.contacts_array_message = MessageField::some(array);
        }
    }
    Some(message)
}

/// Count Unicode scalar values in the trimmed text that will actually be sent.
/// The documented limits are in characters, not UTF-8 bytes.
pub(crate) fn poll_length_error(question: &str, options: &[String]) -> Option<String> {
    const QUESTION_LIMIT: usize = 255;
    const OPTION_LIMIT: usize = 100;
    if question.trim().chars().nth(QUESTION_LIMIT).is_some() {
        return Some(format!(
            "Shorten the question to {QUESTION_LIMIT} characters or fewer."
        ));
    }
    options
        .iter()
        .position(|option| option.trim().chars().nth(OPTION_LIMIT).is_some())
        .map(|index| {
            format!(
                "Shorten option {} to {OPTION_LIMIT} characters or fewer.",
                index + 1
            )
        })
}

pub fn validate_poll(poll: &PollRequest) -> Result<PollRequest, AppError> {
    if let Some(message) = poll_length_error(&poll.question, &poll.options) {
        return Err(AppError::Send(message));
    }
    let question = poll.question.trim().to_string();
    let options: Vec<String> = poll
        .options
        .iter()
        .map(|option| option.trim().to_string())
        .filter(|option| !option.is_empty())
        .collect();
    if question.is_empty() {
        return Err(AppError::Send("A poll needs a question".to_string()));
    }
    if options.len() < 2 || options.len() > MAX_POLL_OPTIONS {
        return Err(AppError::Send(format!(
            "A poll needs between 2 and {MAX_POLL_OPTIONS} options"
        )));
    }
    let has_duplicate = options
        .iter()
        .enumerate()
        .any(|(index, option)| options[..index].contains(option));
    if has_duplicate {
        return Err(AppError::Send("Poll options must be different".to_string()));
    }
    Ok(PollRequest {
        question,
        options,
        allow_multiple: poll.allow_multiple,
    })
}

pub fn new_poll_content(poll: &PollRequest) -> MessageContent {
    MessageContent::Poll {
        question: poll.question.clone(),
        options: poll
            .options
            .iter()
            .map(|name| PollOptionView {
                name: name.clone(),
                votes: 0,
                selected_by_me: false,
            })
            .collect(),
        total_votes: 0,
    }
}

pub fn toggle_selection(selected: &[usize], index: usize, allow_multiple: bool) -> Vec<usize> {
    if selected.contains(&index) {
        return selected.iter().copied().filter(|i| *i != index).collect();
    }
    if !allow_multiple {
        return vec![index];
    }
    selected.iter().copied().chain([index]).collect()
}

/// Replaces this account's choice while keeping everyone else's votes.
pub fn apply_own_vote(options: &[PollOptionView], selected: &[usize]) -> Vec<PollOptionView> {
    options
        .iter()
        .enumerate()
        .map(|(index, option)| {
            let others = option
                .votes
                .saturating_sub(u32::from(option.selected_by_me));
            let selected_by_me = selected.contains(&index);
            PollOptionView {
                name: option.name.clone(),
                votes: others + u32::from(selected_by_me),
                selected_by_me,
            }
        })
        .collect()
}

pub fn poll_content(question: String, options: Vec<PollOptionView>) -> MessageContent {
    let total_votes = options.iter().map(|option| option.votes).sum();
    MessageContent::Poll {
        question,
        options,
        total_votes,
    }
}

pub fn tally_votes(
    question: &str,
    names: &[String],
    votes: &[(String, Vec<Vec<u8>>)],
) -> MessageContent {
    let options = names
        .iter()
        .map(|name| {
            let hash = wacore::poll::compute_option_hash(name);
            let chose = |hashes: &[Vec<u8>]| hashes.iter().any(|h| h.as_slice() == hash);
            PollOptionView {
                name: name.clone(),
                votes: votes.iter().filter(|(_, hashes)| chose(hashes)).count() as u32,
                selected_by_me: votes
                    .iter()
                    .any(|(voter, hashes)| voter == OWN_VOTER && chose(hashes)),
            }
        })
        .collect();
    poll_content(question.to_string(), options)
}

pub fn sticker_proto(attachment: &MediaAttachment, is_animated: bool) -> Option<wa::Message> {
    let mut proto = wa::message::StickerMessage::default();
    proto.direct_path = Some(attachment.direct_path.clone()?);
    proto.media_key = Some(attachment.media_key.clone()?);
    proto.file_sha256 = attachment.file_sha256.clone();
    proto.file_enc_sha256 = attachment.file_enc_sha256.clone();
    proto.file_length = attachment.file_size_bytes;
    proto.mimetype = Some(attachment.mime_type.clone());
    proto.width = attachment.width;
    proto.height = attachment.height;
    proto.is_animated = Some(is_animated);
    let mut message = wa::Message::default();
    message.sticker_message = MessageField::some(proto);
    Some(message)
}

pub fn library_sticker_proto(sticker: &StickerItem) -> Result<wa::Message, AppError> {
    sticker_proto(&sticker.attachment, sticker.is_animated)
        .ok_or_else(|| AppError::Media("This sticker can't be sent again".to_string()))
}

pub fn can_forward(content: &MessageContent) -> bool {
    matches!(
        content,
        MessageContent::Text(_)
            | MessageContent::Link { .. }
            | MessageContent::Media { .. }
            | MessageContent::Unsupported(_)
    )
}

/// Rebuilds a sendable body from the cached row, for messages whose original
/// protobuf was never stored.
pub fn rebuild_message(content: &MessageContent) -> Option<wa::Message> {
    let (attachment, caption) = match content {
        MessageContent::Text(text) => return Some(wa::Message::text(text)),
        MessageContent::Link { text, preview } => return Some(link_message(text, preview)),
        MessageContent::Media {
            attachment,
            caption,
        } => (attachment.as_ref(), caption.clone()),
        MessageContent::Poll { .. }
        | MessageContent::System(_)
        | MessageContent::Revoked
        | MessageContent::Unsupported(_)
        | MessageContent::ReceivedEvent(_)
        | MessageContent::Withheld(_) => return None,
    };
    if attachment.kind == MediaKind::Sticker {
        return sticker_proto(attachment, false);
    }

    let direct_path = Some(attachment.direct_path.clone()?);
    let media_key = Some(attachment.media_key.clone()?);
    let file_sha256 = attachment.file_sha256.clone();
    let file_enc_sha256 = attachment.file_enc_sha256.clone();
    let file_length = attachment.file_size_bytes;
    let mimetype = Some(attachment.mime_type.clone());
    let mut message = wa::Message::default();

    match attachment.kind {
        MediaKind::Image => {
            let mut proto = wa::message::ImageMessage::default();
            proto.direct_path = direct_path;
            proto.media_key = media_key;
            proto.file_sha256 = file_sha256;
            proto.file_enc_sha256 = file_enc_sha256;
            proto.file_length = file_length;
            proto.mimetype = mimetype;
            proto.width = attachment.width;
            proto.height = attachment.height;
            proto.caption = caption;
            message.image_message = MessageField::some(proto);
        }
        MediaKind::Video => {
            let mut proto = wa::message::VideoMessage::default();
            proto.direct_path = direct_path;
            proto.media_key = media_key;
            proto.file_sha256 = file_sha256;
            proto.file_enc_sha256 = file_enc_sha256;
            proto.file_length = file_length;
            proto.mimetype = mimetype;
            proto.seconds = attachment.duration_secs;
            proto.width = attachment.width;
            proto.height = attachment.height;
            proto.caption = caption;
            message.video_message = MessageField::some(proto);
        }
        MediaKind::Audio | MediaKind::VoiceNote => {
            let mut proto = wa::message::AudioMessage::default();
            proto.direct_path = direct_path;
            proto.media_key = media_key;
            proto.file_sha256 = file_sha256;
            proto.file_enc_sha256 = file_enc_sha256;
            proto.file_length = file_length;
            proto.mimetype = mimetype;
            proto.seconds = attachment.duration_secs;
            proto.ptt = Some(attachment.kind == MediaKind::VoiceNote);
            proto.waveform =
                Some(attachment.waveform.clone()).filter(|waveform| !waveform.is_empty());
            message.audio_message = MessageField::some(proto);
        }
        MediaKind::Document => {
            let mut proto = wa::message::DocumentMessage::default();
            proto.direct_path = direct_path;
            proto.media_key = media_key;
            proto.file_sha256 = file_sha256;
            proto.file_enc_sha256 = file_enc_sha256;
            proto.file_length = file_length;
            proto.mimetype = mimetype;
            proto.file_name = attachment.file_name.clone();
            proto.title = attachment.file_name.clone();
            proto.caption = caption;
            message.document_message = MessageField::some(proto);
        }
        MediaKind::Sticker => return None,
    }
    Some(message)
}

/// Fails closed: an audience mode this client does not understand must never be
/// widened to every contact.
pub fn status_recipients(
    contacts: &[String],
    audience: Option<&wa::sync_action_value::StatusPrivacyAction>,
) -> Result<Vec<Jid>, AppError> {
    use wa::sync_action_value::status_privacy_action::StatusDistributionMode as Mode;
    let Some(audience) = audience else {
        return Err(AppError::Send(
            "Your status privacy setting has not synced from the phone yet".to_string(),
        ));
    };
    let listed = &audience.user_jid;
    let selected: Vec<&String> = match audience.mode.and_then(|mode| mode.as_known()) {
        Some(Mode::CONTACTS) => contacts.iter().collect(),
        Some(Mode::DENY_LIST) => contacts.iter().filter(|c| !listed.contains(c)).collect(),
        Some(Mode::ALLOW_LIST) => listed.iter().collect(),
        _ => {
            return Err(AppError::Send(
                "This status audience is not supported here. Post from your phone".to_string(),
            ));
        }
    };
    let recipients: Vec<Jid> = selected
        .into_iter()
        .filter_map(|jid| jid.parse::<Jid>().ok())
        .filter(|jid| jid.is_pn() || jid.is_lid())
        .collect();
    if recipients.is_empty() {
        return Err(AppError::Send(
            "No contacts to share this status with".to_string(),
        ));
    }
    Ok(recipients)
}

pub fn extract_links(text: &str) -> Vec<String> {
    text.split_whitespace()
        .filter_map(|word| {
            let start = ["https://", "http://", "www."]
                .into_iter()
                .filter_map(|prefix| word.find(prefix).map(|at| (at, prefix.len())))
                .min();
            let (at, prefix_len) = start?;
            let url = word[at..]
                .trim_end_matches(['.', ',', ':', ';', '!', '?', ')', ']', '"', '\'', '*', '_']);
            (url.len() > prefix_len).then(|| url.to_string())
        })
        .collect()
}

fn searchable_text(content: &MessageContent) -> Option<&str> {
    match content {
        MessageContent::Text(text) | MessageContent::Link { text, .. } => Some(text),
        MessageContent::Media { caption, .. } => caption.as_deref(),
        _ => None,
    }
}

fn link_message(text: &str, preview: &LinkPreview) -> wa::Message {
    let mut ext = wa::message::ExtendedTextMessage::default();
    ext.text = Some(text.to_owned());
    ext.matched_text = Some(preview.url.clone());
    ext.title = preview.title.clone();
    ext.description = preview.description.clone();
    ext.jpeg_thumbnail = preview
        .thumbnail
        .as_ref()
        .map(|thumbnail| thumbnail.jpeg().to_vec());
    let mut message = wa::Message::default();
    message.extended_text_message = MessageField::some(ext);
    message
}

pub fn build_media_index(chat_id: ChatId, messages: &[UiMessage]) -> ChatMediaIndex {
    let newest_first = || {
        let mut sorted: Vec<&UiMessage> = messages.iter().collect();
        sorted.sort_by_key(|message| std::cmp::Reverse(message.timestamp));
        sorted
    };
    let of_kinds = |kinds: &[MediaKind]| -> Vec<UiMessage> {
        newest_first()
            .into_iter()
            .filter(|message| {
                matches!(&message.content, MessageContent::Media { attachment, .. }
                    if kinds.contains(&attachment.kind))
            })
            .take(MEDIA_INDEX_LIMIT)
            .cloned()
            .collect()
    };
    let links = newest_first()
        .into_iter()
        .filter_map(|message| searchable_text(&message.content).map(|text| (message, text)))
        .flat_map(|(message, text)| {
            extract_links(text).into_iter().map(|url| LinkItem {
                message_id: Arc::clone(&message.id),
                sender_name: Arc::clone(&message.sender_name),
                url,
                text: text.to_string(),
                timestamp: message.timestamp,
            })
        })
        .take(MEDIA_INDEX_LIMIT)
        .collect();
    ChatMediaIndex {
        chat_id,
        media: of_kinds(&[MediaKind::Image, MediaKind::Video]),
        docs: of_kinds(&[MediaKind::Document]),
        links,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wa::sync_action_value::StatusPrivacyAction;
    use wa::sync_action_value::status_privacy_action::StatusDistributionMode as Mode;

    const ALICE: &str = "15550100201@s.whatsapp.net";
    const BOB: &str = "15550100202@s.whatsapp.net";
    const GROUP: &str = "120363000000000001@g.us";

    fn quote(sender: &str, origin: Option<&str>) -> QuotedMessage {
        QuotedMessage {
            message_id: Arc::from("quoted-1"),
            sender_name: Arc::from("Alice"),
            sender_color_idx: 0,
            preview: "Lunch at noon?".to_string(),
            media_badge: None,
            sender_jid: Some(Arc::from(sender)),
            origin_chat: origin.map(ChatId::from),
        }
    }

    fn reply_context(message: &wa::Message) -> &wa::ContextInfo {
        message
            .extended_text_message
            .as_option()
            .and_then(|text| text.context_info.as_option())
            .expect("reply context")
    }

    #[test]
    fn a_reply_in_a_group_names_the_author_of_the_quoted_message() {
        let group: Jid = GROUP.parse().expect("group");
        let message = text_message("Yes", Some(&quote(ALICE, Some(GROUP))), &group);
        let ctx = reply_context(&message);
        assert_eq!(ctx.stanza_id.as_deref(), Some("quoted-1"));
        assert_eq!(ctx.participant.as_deref(), Some(ALICE));
        assert_eq!(ctx.remote_jid, None);
    }

    #[test]
    fn a_private_reply_points_back_to_the_group_it_quotes() {
        let alice: Jid = ALICE.parse().expect("alice");
        let message = text_message("Just you", Some(&quote(ALICE, Some(GROUP))), &alice);
        let ctx = reply_context(&message);
        assert_eq!(ctx.participant.as_deref(), Some(ALICE));
        assert_eq!(ctx.remote_jid.as_deref(), Some(GROUP));
    }

    #[test]
    fn a_quote_whose_author_is_not_an_address_names_no_participant() {
        let group: Jid = GROUP.parse().expect("group");
        let message = text_message("Mine", Some(&quote("me", Some(GROUP))), &group);
        assert_eq!(reply_context(&message).participant, None);
    }

    fn card(name: &str, phone: &str) -> ContactCard {
        ContactCard {
            name: name.to_string(),
            phone: phone.to_string(),
        }
    }

    #[test]
    fn vcard_escapes_the_name_and_carries_the_waid() {
        let text = vcard(&card("Doe; Jane\nEND:VCARD", "+1 (555) 010-0201"));
        assert!(text.contains("FN:Doe\\; Jane\\nEND:VCARD\n"));
        assert!(text.contains("waid=15550100201:+15550100201\n"));
        assert_eq!(text.lines().filter(|line| *line == "END:VCARD").count(), 1);
    }

    #[test]
    fn one_card_and_many_cards_use_their_own_wire_fields() {
        let one = contacts_message(&[card("A", "15550100201")]).expect("one");
        assert!(one.contact_message.is_set());
        let two =
            contacts_message(&[card("A", "15550100201"), card("B", "15550100202")]).expect("two");
        assert_eq!(
            two.contacts_array_message
                .as_option()
                .map(|array| array.contacts.len()),
            Some(2)
        );
        assert!(contacts_message(&[]).is_none());
    }

    #[test]
    fn voting_replaces_the_own_choice_and_keeps_other_votes() {
        let options = vec![
            PollOptionView {
                name: "Yes".to_string(),
                votes: 3,
                selected_by_me: true,
            },
            PollOptionView {
                name: "No".to_string(),
                votes: 1,
                selected_by_me: false,
            },
        ];
        let single = apply_own_vote(&options, &toggle_selection(&[0], 1, false));
        assert_eq!((single[0].votes, single[1].votes), (2, 2));
        assert!(!single[0].selected_by_me && single[1].selected_by_me);

        let multiple = apply_own_vote(&options, &toggle_selection(&[0], 1, true));
        assert_eq!((multiple[0].votes, multiple[1].votes), (3, 2));

        let withdrawn = apply_own_vote(&options, &toggle_selection(&[0], 0, false));
        assert_eq!((withdrawn[0].votes, withdrawn[1].votes), (2, 1));
    }

    #[test]
    fn poll_character_limits_accept_boundaries_and_preserve_trim_order_and_mode() {
        let mut poll = PollRequest {
            question: format!(" {} ", "q".repeat(255)),
            options: vec!["a".repeat(100), " ".into(), " b ".into()],
            allow_multiple: false,
        };
        let valid = validate_poll(&poll).expect("boundary");
        assert_eq!(valid.question, "q".repeat(255));
        assert_eq!(valid.options, ["a".repeat(100), "b".to_owned()]);
        assert!(!valid.allow_multiple);

        poll.question = "q".repeat(256);
        assert!(
            matches!(validate_poll(&poll), Err(AppError::Send(message)) if message.contains("question") && message.contains("255"))
        );
        poll.question = "Choice?".into();
        poll.options[2] = "b".repeat(101);
        assert!(
            matches!(validate_poll(&poll), Err(AppError::Send(message)) if message.contains("option 3") && message.contains("100"))
        );
    }

    #[test]
    fn poll_character_limits_count_unicode_scalars_not_bytes() {
        let mut poll = PollRequest {
            question: "🍐".repeat(255),
            options: vec!["é".repeat(100), "b".into()],
            allow_multiple: true,
        };
        assert!(validate_poll(&poll).is_ok());
        // This project's local counting rule, not an assertion about the official client.
        poll.options[0] = "e\u{301}".repeat(50);
        assert!(validate_poll(&poll).is_ok());
        poll.options[0].push('x');
        assert!(validate_poll(&poll).is_err());
        poll.options[0] = "a".into();
        poll.question.push('🍐');
        assert!(validate_poll(&poll).is_err());
    }

    #[test]
    fn poll_validation_rejects_duplicates_and_too_few_options() {
        let poll = |options: &[&str]| PollRequest {
            question: "Lunch?".to_string(),
            options: options.iter().map(|o| (*o).to_string()).collect(),
            allow_multiple: false,
        };
        assert!(validate_poll(&poll(&["Soup", "  "])).is_err());
        assert!(validate_poll(&poll(&["Soup", "Soup"])).is_err());
        let ok = validate_poll(&poll(&[" Soup ", "", "Salad"])).expect("valid");
        assert_eq!(ok.options, ["Soup", "Salad"]);
    }

    #[test]
    fn status_audience_never_widens_past_the_phone_setting() {
        let contacts = vec![ALICE.to_string(), BOB.to_string()];
        let audience = |mode| {
            let mut action = StatusPrivacyAction::default();
            action.mode = Some(Mode::into(mode));
            action.user_jid = vec![BOB.to_string()];
            action
        };
        let users = |mode| {
            status_recipients(&contacts, Some(&audience(mode)))
                .map(|jids| jids.iter().map(Jid::to_string).collect::<Vec<_>>())
        };
        assert_eq!(users(Mode::CONTACTS).expect("all"), [ALICE, BOB]);
        assert_eq!(users(Mode::DENY_LIST).expect("deny"), [ALICE]);
        assert_eq!(users(Mode::ALLOW_LIST).expect("allow"), [BOB]);
        assert!(users(Mode::CLOSE_FRIENDS).is_err());
        assert!(status_recipients(&contacts, None).is_err());
    }

    #[test]
    fn links_are_found_without_trailing_punctuation() {
        assert_eq!(
            extract_links("see (https://example.org/a). and www.example.net, not http://"),
            ["https://example.org/a", "www.example.net"]
        );
    }
}
