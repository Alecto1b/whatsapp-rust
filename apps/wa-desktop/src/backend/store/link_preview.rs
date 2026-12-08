use crate::backend::inline_thumbnail::LinkThumbnail;
use crate::model::LinkPreview;
use waproto::whatsapp as wa;

fn filled(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

/// The preview card a sender attached to a link, if it has something to show.
pub(super) fn link_preview(ext: &wa::message::ExtendedTextMessage) -> Option<LinkPreview> {
    let url = filled(ext.matched_text.as_deref())?;
    let title = filled(ext.title.as_deref());
    let description = filled(ext.description.as_deref());
    let thumbnail = ext
        .jpeg_thumbnail
        .as_deref()
        .and_then(LinkThumbnail::from_jpeg);
    if title.is_none() && description.is_none() && thumbnail.is_none() {
        return None;
    }
    Some(LinkPreview {
        url,
        title,
        description,
        thumbnail,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::store::{HistoryScope, UiCacheStore, extract_content_and_context};
    use crate::model::{ChatId, MessageContent};
    use waproto::protobuf::MessageField;

    fn jpeg() -> Vec<u8> {
        let pixels = image::RgbImage::from_pixel(12, 8, image::Rgb([200, 40, 40]));
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut out)
            .encode_image(&pixels)
            .expect("encode");
        out
    }

    fn link_message(title: Option<&str>, thumbnail: Option<Vec<u8>>) -> wa::Message {
        let mut ext = wa::message::ExtendedTextMessage::default();
        ext.text = Some("look https://example.com/post".to_string());
        ext.matched_text = Some("https://example.com/post".to_string());
        ext.title = title.map(ToOwned::to_owned);
        ext.description = Some("A short post".to_string());
        ext.jpeg_thumbnail = thumbnail;
        let mut message = wa::Message::default();
        message.extended_text_message = MessageField::some(ext);
        message
    }

    #[test]
    fn a_history_link_preview_survives_reopening_the_sqlite_cache() {
        let message = link_message(Some("Example post"), Some(jpeg()));
        let (content, _) = extract_content_and_context(&message);
        let Some(MessageContent::Link { text, preview }) = content else {
            panic!("expected a link message, got {content:?}");
        };
        assert_eq!(text, "look https://example.com/post");
        assert_eq!(preview.title.as_deref(), Some("Example post"));
        assert_eq!(preview.description.as_deref(), Some("A short post"));
        assert_eq!(preview.site().as_deref(), Some("example.com"));
        assert!(preview.thumbnail.is_some());

        let expected = MessageContent::Link { text, preview };
        let mut conversation = wa::Conversation::default();
        conversation.id = "15550004001@s.whatsapp.net".to_string();
        let key = wa::MessageKey {
            id: Some("history-link".to_string()),
            from_me: Some(false),
            ..Default::default()
        };
        let mut web_message = wa::WebMessageInfo::default();
        web_message.key = MessageField::some(key);
        web_message.message = MessageField::some(message);
        web_message.message_timestamp = Some(1_700_000_000);
        let mut history_message = wa::HistorySyncMsg::default();
        history_message.message = MessageField::some(web_message);
        conversation.messages.push(history_message);

        let dir = crate::backend::test_support::temp_dir("history_link_preview");
        let path = dir.join("ui_cache.db");
        {
            let store = UiCacheStore::open(&path).expect("open cache");
            let count = store
                .ingest_single_conversation(&conversation, None, HistoryScope::Snapshot)
                .expect("import history");
            assert_eq!(count, 1);
        }

        let reopened = UiCacheStore::open(&path).expect("reopen cache");
        let chat = ChatId::new(conversation.id.as_str());
        let (restored, has_more) = reopened
            .query_messages(&chat, None, 10)
            .expect("load cached history");
        assert!(!has_more);
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].id.as_ref(), "history-link");
        assert_eq!(restored[0].content, expected);
    }

    #[test]
    fn a_link_without_anything_to_show_stays_plain_text() {
        let mut message = link_message(None, None);
        if let Some(ext) = message.extended_text_message.as_option_mut() {
            ext.description = Some("  ".to_string());
        }
        let (content, _) = extract_content_and_context(&message);
        assert_eq!(
            content,
            Some(MessageContent::Text(
                "look https://example.com/post".to_string()
            ))
        );
    }
}
