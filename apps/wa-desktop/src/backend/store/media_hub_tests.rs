use super::*;
use crate::model::{
    LinkPreview, MediaAttachment, MediaDownloadState, MediaKind, MessageContent, ReceiptStatus,
};
use diesel::connection::SimpleConnection;
use waproto::protobuf::MessageField;
use waproto::whatsapp as wa;

const MAYA: &str = "15550100001@s.whatsapp.net";
const CLARA: &str = "15550100002@s.whatsapp.net";
const CREW: &str = "120363000000000001@g.us";
const LOCKED: &str = "15550100003@s.whatsapp.net";
const NEWSLETTER: &str = "120363000000000002@newsletter";
const NOW: i64 = 1_000_000;
const DAY: u32 = 86_400;

fn media(chat: &str, id: &str, kind: MediaKind, timestamp: i64) -> UiMessage {
    UiMessage {
        id: Arc::from(id),
        chat_id: ChatId::from(chat),
        sender_jid: Arc::from(MAYA),
        sender_name: Arc::from("Maya"),
        sender_color_idx: 0,
        from_me: false,
        timestamp,
        content: MessageContent::Media {
            attachment: Box::new(attachment(kind, "file.bin", 100)),
            caption: None,
        },
        receipt: ReceiptStatus::Delivered,
        is_edited: false,
        is_starred: false,
        is_forwarded: false,
        quoted: None,
        reactions: Vec::new(),
    }
}

fn attachment(kind: MediaKind, name: &str, size: u64) -> MediaAttachment {
    MediaAttachment {
        kind,
        mime_type: "application/octet-stream".to_string(),
        file_name: Some(name.to_string()),
        file_size_bytes: Some(size),
        duration_secs: None,
        width: None,
        height: None,
        waveform: Vec::new(),
        local_path: None,
        thumb_path: None,
        thumbnail: None,
        download_state: MediaDownloadState::RemoteAvailable,
        direct_path: None,
        media_key: None,
        file_sha256: None,
        file_enc_sha256: None,
    }
}

fn captioned(message: UiMessage, name: &str, size: u64, caption: &str) -> UiMessage {
    let kind = match &message.content {
        MessageContent::Media { attachment, .. } => attachment.kind,
        _ => MediaKind::Document,
    };
    UiMessage {
        content: MessageContent::Media {
            attachment: Box::new(attachment(kind, name, size)),
            caption: Some(caption.to_string()),
        },
        ..message
    }
}

fn text(chat: &str, id: &str, body: &str, timestamp: i64) -> UiMessage {
    UiMessage {
        content: MessageContent::Text(body.to_string()),
        ..media(chat, id, MediaKind::Image, timestamp)
    }
}

fn store_with(chats: &[(&str, &str)], messages: &[UiMessage]) -> UiCacheStore {
    let store = UiCacheStore::open_in_memory().expect("store");
    insert_chats(&store, chats);
    for message in messages {
        store.upsert_message(message, false).expect("message");
    }
    store
}

fn insert_chats(store: &UiCacheStore, chats: &[(&str, &str)]) {
    for (jid, title) in chats {
        sql_query("INSERT INTO chats (jid, title, is_group) VALUES (?1, ?2, ?3)")
            .bind::<Text, _>(*jid)
            .bind::<Text, _>(*title)
            .bind::<Integer, _>(i32::from(jid.ends_with("@g.us")))
            .execute(&mut store.conn().expect("conn"))
            .expect("chat");
    }
}

fn all(tab: HubTab) -> HubQuery {
    HubQuery {
        tab,
        sort: HubSort::Newest,
        sent_by: SentBy::All,
        filter: HubFilter::Everything,
        after: None,
        limit: 100,
    }
}

fn ids_at(store: &UiCacheStore, query: &HubQuery, now: i64) -> Vec<String> {
    store
        .query_media_hub(query, now)
        .expect("query")
        .items
        .into_iter()
        .map(|item| item.message.id.to_string())
        .collect()
}

fn ids(store: &UiCacheStore, query: &HubQuery) -> Vec<String> {
    ids_at(store, query, NOW)
}

fn disappearing(secs: u32) -> wa::Message {
    let mut context = wa::ContextInfo::default();
    context.expiration = Some(secs);
    let mut image = wa::message::ImageMessage::default();
    image.context_info = MessageField::some(context);
    let mut message = wa::Message::default();
    message.image_message = MessageField::some(image);
    message
}

fn view_once() -> wa::Message {
    let mut image = wa::message::ImageMessage::default();
    image.view_once = Some(true);
    let mut message = wa::Message::default();
    message.image_message = MessageField::some(image);
    message
}

#[test]
fn each_tab_lists_its_own_kind_from_every_open_chat_newest_first() {
    let link = UiMessage {
        content: MessageContent::Link {
            text: "read this".to_string(),
            preview: Box::new(LinkPreview {
                url: "https://example.com/post".to_string(),
                title: Some("A post".to_string()),
                description: None,
                thumbnail: None,
            }),
        },
        ..media(CREW, "preview", MediaKind::Image, 8)
    };
    let store = store_with(
        &[
            (MAYA, "Maya"),
            (CREW, "Crew"),
            (LOCKED, "Hidden"),
            (NEWSLETTER, "News"),
            ("status@broadcast", "Status"),
        ],
        &[
            media(MAYA, "photo", MediaKind::Image, 1),
            media(CREW, "video", MediaKind::Video, 2),
            media(MAYA, "doc", MediaKind::Document, 3),
            media(MAYA, "voice", MediaKind::VoiceNote, 4),
            media(LOCKED, "locked", MediaKind::Image, 5),
            media(NEWSLETTER, "channel", MediaKind::Image, 6),
            media("status@broadcast", "story", MediaKind::Image, 7),
            link,
            text(MAYA, "typed", "see www.example.org/a.", 9),
            text(MAYA, "bare", "type www. first", 10),
            text(MAYA, "plain", "no address here", 11),
        ],
    );
    sql_query("UPDATE chats SET is_locked = 1 WHERE jid = ?1")
        .bind::<Text, _>(LOCKED)
        .execute(&mut store.conn().expect("conn"))
        .expect("lock");

    assert_eq!(ids(&store, &all(HubTab::Media)), ["video", "photo"]);
    assert_eq!(ids(&store, &all(HubTab::Docs)), ["doc"]);
    assert_eq!(ids(&store, &all(HubTab::Links)), ["typed", "preview"]);

    let page = store
        .query_media_hub(&all(HubTab::Media), NOW)
        .expect("query");
    assert_eq!(page.items[0].chat_title.as_ref(), "Crew");
    assert!(page.items[0].is_group);
}

#[test]
fn deleted_revoked_view_once_and_expired_messages_stay_hidden() {
    let store = store_with(
        &[(MAYA, "Maya")],
        &[
            media(MAYA, "deleted", MediaKind::Image, 1),
            media(MAYA, "revoked", MediaKind::Image, 2),
            media(MAYA, "once", MediaKind::Image, 3),
            media(MAYA, "timed", MediaKind::Image, 4),
            media(MAYA, "kept", MediaKind::Image, 5),
        ],
    );
    let chat = ChatId::from(MAYA);
    store
        .save_payload(&chat, "once", &view_once())
        .expect("once");
    store
        .save_payload(&chat, "timed", &disappearing(DAY))
        .expect("timed");
    store.delete_message(&chat, "deleted").expect("delete");
    store.revoke_message(&chat, "revoked").expect("revoke");

    let query = all(HubTab::Media);
    let expiry = 4 + i64::from(DAY);
    assert_eq!(ids_at(&store, &query, expiry - 1), ["kept", "timed"]);
    assert_eq!(ids_at(&store, &query, expiry), ["kept"]);
}

#[test]
fn a_message_sent_here_expires_with_the_chat_timer_under_its_server_id() {
    let store = store_with(&[(MAYA, "Maya")], &[]);
    let chat = ChatId::from(MAYA);
    store.set_chat_timer(&chat, DAY).expect("timer");
    let sent = UiMessage {
        from_me: true,
        ..text(MAYA, "temp", "https://example.com", 50)
    };
    store.upsert_sent_message(&sent).expect("send");
    store
        .confirm_sent_message(&chat, "temp", "server", ReceiptStatus::Sent)
        .expect("confirm");

    let query = all(HubTab::Links);
    assert_eq!(ids_at(&store, &query, 50), ["server"]);
    assert_eq!(
        ids_at(&store, &query, 50 + i64::from(DAY)),
        Vec::<String>::new()
    );
}

#[test]
fn messages_cached_before_the_limits_were_recorded_are_hidden_after_reopening() {
    let path = crate::backend::test_support::temp_dir("hub_limits").join("ui.db");
    let store = UiCacheStore::open(&path).expect("store");
    insert_chats(&store, &[(MAYA, "Maya")]);
    store
        .upsert_message(&media(MAYA, "once", MediaKind::Image, 1), false)
        .expect("message");
    store
        .save_payload(&ChatId::from(MAYA), "once", &view_once())
        .expect("payload");
    store
        .conn()
        .expect("conn")
        .batch_execute("DROP TRIGGER trg_message_limits_deleted; DROP TABLE message_limits;")
        .expect("older schema");
    drop(store);

    let reopened = UiCacheStore::open(&path).expect("reopen");

    assert_eq!(ids(&reopened, &all(HubTab::Media)), Vec::<String>::new());
}

#[test]
fn own_links_cached_without_a_payload_follow_the_chat_timer_after_reopening() {
    let path = crate::backend::test_support::temp_dir("hub_own_limits").join("ui.db");
    let store = UiCacheStore::open(&path).expect("store");
    insert_chats(&store, &[(MAYA, "Maya")]);
    store
        .set_chat_timer(&ChatId::from(MAYA), DAY)
        .expect("timer");
    let sent = UiMessage {
        from_me: true,
        ..text(MAYA, "sent", "https://example.com/mine", 50)
    };
    store.upsert_sent_message(&sent).expect("sent");
    store
        .upsert_message(
            &text(MAYA, "received", "https://example.com/theirs", 40),
            false,
        )
        .expect("received");
    store
        .conn()
        .expect("conn")
        .batch_execute("DROP TRIGGER trg_message_limits_deleted; DROP TABLE message_limits;")
        .expect("older schema");
    drop(store);

    let reopened = UiCacheStore::open(&path).expect("reopen");

    let query = all(HubTab::Links);
    assert_eq!(ids_at(&reopened, &query, 50), ["sent", "received"]);
    assert_eq!(ids_at(&reopened, &query, 50 + i64::from(DAY)), ["received"]);
}

#[test]
fn an_own_message_from_the_phone_does_not_take_the_chat_timer() {
    let store = store_with(&[(MAYA, "Maya")], &[]);
    store
        .set_chat_timer(&ChatId::from(MAYA), DAY)
        .expect("timer");
    let from_phone = UiMessage {
        from_me: true,
        ..text(MAYA, "phone", "https://example.com", 50)
    };
    store.upsert_message(&from_phone, false).expect("message");

    assert_eq!(
        ids_at(&store, &all(HubTab::Links), 50 + i64::from(DAY)),
        ["phone"]
    );
}

#[test]
fn pages_follow_the_cursor_without_gaps_or_repeats_in_every_order() {
    let sized = |id: &str, timestamp, size| {
        captioned(
            media(MAYA, id, MediaKind::Image, timestamp),
            "a.jpg",
            size,
            "",
        )
    };
    let store = store_with(
        &[(MAYA, "Maya"), (CREW, "Crew")],
        &[
            sized("a", 10, 5),
            sized("b", 20, 40),
            sized("c", 20, 1),
            media(CREW, "d", MediaKind::Image, 20),
            sized("e", 30, 40),
        ],
    );
    let walk = |sort| {
        let first = HubQuery {
            sort,
            limit: 2,
            ..all(HubTab::Media)
        };
        std::iter::successors(
            Some(store.query_media_hub(&first, NOW).expect("first")),
            |page| {
                page.next.clone().map(|after| {
                    let query = HubQuery {
                        after: Some(after),
                        ..first.clone()
                    };
                    store.query_media_hub(&query, NOW).expect("next")
                })
            },
        )
        .flat_map(|page| page.items)
        .map(|item| item.message.id.to_string())
        .collect::<Vec<_>>()
    };

    assert_eq!(walk(HubSort::Newest), ["e", "c", "b", "d", "a"]);
    assert_eq!(walk(HubSort::Oldest), ["a", "d", "b", "c", "e"]);
    assert_eq!(walk(HubSort::Largest), ["d", "e", "b", "a", "c"]);
}

#[test]
fn search_matches_names_or_text_and_respects_who_sent_it() {
    let mine = UiMessage {
        from_me: true,
        sender_name: Arc::from("You"),
        ..captioned(
            media(CLARA, "mine", MediaKind::Document, 1),
            "budget_2026.pdf",
            1,
            "numbers",
        )
    };
    let theirs = captioned(
        media(CREW, "theirs", MediaKind::Document, 2),
        "notes.txt",
        1,
        "Maya's 100% final list",
    );
    let store = store_with(&[(CLARA, "Clara"), (CREW, "Crew")], &[mine, theirs]);
    let find = |filter, sent_by| {
        ids(
            &store,
            &HubQuery {
                filter,
                sent_by,
                ..all(HubTab::Docs)
            },
        )
    };
    let names = |needle: &str| HubFilter::Names(Arc::from(needle));
    let words = |needle: &str| HubFilter::Text(Arc::from(needle));

    assert_eq!(find(names("clara"), SentBy::All), ["mine"]);
    assert_eq!(find(names("maya"), SentBy::All), ["theirs"]);
    assert_eq!(find(names("you"), SentBy::All), Vec::<String>::new());
    assert_eq!(find(words("budget"), SentBy::All), ["mine"]);
    assert_eq!(find(words("100% final"), SentBy::All), ["theirs"]);
    assert_eq!(find(words("100_"), SentBy::All), Vec::<String>::new());
    assert_eq!(find(HubFilter::Everything, SentBy::You), ["mine"]);
    assert_eq!(find(HubFilter::Everything, SentBy::Others), ["theirs"]);
}

#[test]
fn voice_sequence_requires_adjacent_retained_ordinary_payloads_and_unlocked_chat() {
    use crate::backend::api::VoicePair;
    let dir = crate::backend::test_support::temp_dir("voice-sequence");
    for raw in [MAYA, CREW] {
        let chat = ChatId::from(raw);
        let hash = vec![1; 32];
        let ids = [Arc::<str>::from("a"), Arc::from("b")];
        let paths = ids.clone().map(|id| {
            dir.join(format!(
                "{}.ogg",
                crate::backend::media_cache::attachment_stem(
                    &chat,
                    &id,
                    MediaKind::VoiceNote,
                    &hash
                )
            ))
        });
        let pair = VoicePair {
            account: Some(crate::backend::account_session::AccountSession::Fixture {
                owner: "me-test".into(),
                generation: 1,
            }),
            block_epoch: 0,
            senders: [MAYA.into(), CLARA.into()],
            session: 1,
            owner: Arc::from("me-test"),
            chat: chat.clone(),
            ids,
            paths,
        };
        let store = store_with(&[(raw, "Test")], &[]);
        let mut proto = wa::Message::default();
        let mut audio = wa::message::AudioMessage::default();
        audio.ptt = Some(true);
        audio.file_sha256 = Some(hash.clone());
        proto.audio_message = MessageField::some(audio);
        for (idx, id) in pair.ids.iter().enumerate() {
            let mut msg = media(raw, id, MediaKind::VoiceNote, 1 + idx as i64 * 2);
            msg.sender_jid = pair.senders[idx].clone();
            let MessageContent::Media { attachment, .. } = &mut msg.content else {
                unreachable!()
            };
            attachment.file_sha256 = Some(hash.clone());
            attachment.local_path = Some(pair.paths[idx].clone());
            attachment.download_state = MediaDownloadState::Ready;
            store.upsert_message(&msg, false).unwrap();
            store.save_payload(&chat, id, &proto).unwrap();
            std::fs::write(&pair.paths[idx], b"test").unwrap();
        }
        let allowed = || store.retained_voice_pair_matches(&pair, &dir).unwrap();
        assert!(allowed());
        sql_query("UPDATE chats SET is_blocked=1")
            .execute(&mut store.conn().unwrap())
            .unwrap();
        // A legacy flag cannot override a direct live authority; this function only
        // verifies the physical rows. A reply still needs the separate network check.
        assert_eq!(allowed(), !chat.is_group());
        let mut wrong_sender = pair.clone();
        wrong_sender.senders[1] = MAYA.into();
        sql_query("UPDATE chats SET is_blocked=0")
            .execute(&mut store.conn().unwrap())
            .unwrap();
        assert!(
            !store
                .retained_voice_pair_matches(&wrong_sender, &dir)
                .unwrap()
        );
        let gap = text(raw, "gap", "hello", 2);
        store.upsert_message(&gap, false).unwrap();
        assert!(!allowed());
        store.delete_message(&chat, "gap").unwrap();
        assert!(allowed());
        sql_query("UPDATE chats SET is_locked=1")
            .execute(&mut store.conn().unwrap())
            .unwrap();
        assert!(!allowed());
        sql_query("UPDATE chats SET is_locked=0")
            .execute(&mut store.conn().unwrap())
            .unwrap();
        std::fs::remove_file(&pair.paths[1]).unwrap();
        assert!(!allowed());
        std::fs::write(&pair.paths[1], b"test").unwrap();
        proto.audio_message.as_option_mut().unwrap().view_once = Some(true);
        store.save_payload(&chat, "b", &proto).unwrap();
        assert!(!allowed());
        // Even a legacy cache whose restriction index is stale cannot authorize
        // flag-only View Once audio by accident.
        sql_query("DELETE FROM message_limits")
            .execute(&mut store.conn().unwrap())
            .unwrap();
        assert!(!allowed());
        sql_query("DELETE FROM message_payloads WHERE id = 'b'")
            .execute(&mut store.conn().unwrap())
            .unwrap();
        assert!(!allowed());
    }
}
