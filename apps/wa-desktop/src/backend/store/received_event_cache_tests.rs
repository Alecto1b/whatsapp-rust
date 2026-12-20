use super::*;
use serde_json::{Value, json};
use waproto::protobuf::MessageField;

const CHAT: &str = "120363000000000901@g.us";
const SENDER: &str = "15550000901@s.whatsapp.net";
const OWNER: &str = "15550000902@s.whatsapp.net";
const RECEIVED: i64 = 1_700_000_000;
const START: i64 = 1_797_780_600;
const END: i64 = 1_797_784_200;
const NAME: &str = "Fixture meetup";
const BODY: &str = "Event: Fixture meetup";

#[derive(QueryableByName)]
struct CacheContentRow {
    #[diesel(sql_type = Text)]
    content_kind: String,
    #[diesel(sql_type = Nullable<Text>)]
    body_text: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    content_json: Option<String>,
}

fn cached(store: &UiCacheStore, id: &str) -> CacheContentRow {
    sql_query("SELECT content_kind, body_text, content_json FROM messages WHERE chat_jid = ?1 AND id = ?2")
        .bind::<Text, _>(CHAT)
        .bind::<Text, _>(id)
        .get_result(&mut store.conn().unwrap())
        .unwrap()
}

fn fictional_event(start: Option<i64>, end: Option<i64>, canceled: bool) -> wa::Message {
    let mut event = wa::message::EventMessage::default();
    event.name = Some(NAME.into());
    event.start_time = start;
    event.end_time = end;
    event.is_canceled = Some(canceled);
    // Other fields are deliberately omitted from the schedule projection.
    event.join_link = Some("https://example.invalid/not-actionable".into());
    event.description = Some("Unrelated fixture description".into());
    let mut context = wa::ContextInfo::default();
    context.stanza_id = Some("fake-original-id".into());
    context.participant = Some(SENDER.into());
    event.context_info = MessageField::some(context);
    let mut proto = wa::Message::default();
    proto.event_message = MessageField::some(event);
    proto
}

fn decoded_message(id: &str, from_me: bool, proto: &wa::Message) -> Box<UiMessage> {
    let meta = ProtoMessageMeta {
        chat_id: ChatId::from(CHAT),
        message_id: Arc::from(id),
        sender_jid: Arc::from(SENDER),
        sender_name: Arc::from("Fixture participant"),
        from_me,
        timestamp: RECEIVED,
        receipt: ReceiptStatus::Delivered,
        is_starred: false,
    };
    let ExtractedProtoAction::Message(message) = extract_proto_message(meta, proto) else {
        panic!("expected one decoded fictional message");
    };
    message
}

fn assert_event_card(
    content: &MessageContent,
    expected_label: &str,
    expected_schedule: Option<(i64, Option<i64>)>,
) {
    let MessageContent::ReceivedEvent(card) = content else {
        panic!("expected a typed received event, got {content:?}");
    };
    assert_eq!(card.label, expected_label);
    assert_eq!(
        card.schedule
            .as_ref()
            .map(|schedule| (schedule.start_ts, schedule.end_ts)),
        expected_schedule,
    );
    if let Some(schedule) = &card.schedule {
        assert_eq!(schedule.name, NAME);
    }
}

fn stored_schedule(store: &UiCacheStore, id: &str, expected: Value) {
    let row = cached(store, id);
    assert_eq!(row.content_kind, "event", "received schedule was flattened");
    assert_eq!(row.body_text.as_deref(), Some(BODY));
    assert_eq!(
        serde_json::from_str::<Value>(&row.content_json.expect("typed schedule JSON")).unwrap(),
        expected
    );
}

#[test]
fn received_event_cache_live_reopen_retains_schedule_without_changing_label() {
    let path = crate::backend::test_support::temp_dir("received_event_live").join("ui_cache.db");
    let proto = fictional_event(Some(START), Some(END), false);
    let event = decoded_message("fake-live-event", false, &proto);
    assert_event_card(&event.content, BODY, Some((START, Some(END))));
    assert_eq!(event.timestamp, RECEIVED, "arrival timestamp is separate");
    let quote = event.quoted.clone().expect("existing context projection");

    {
        let store = UiCacheStore::open(&path).unwrap();
        for _ in 0..2 {
            store
                .upsert_message_with_cached_media(&event, true, Some(&proto))
                .unwrap();
        }

        let mut plain = wa::Message::default();
        plain.conversation = Some("Fictional neighboring message".into());
        let adjacent = decoded_message("fake-adjacent-text", false, &plain);
        store.upsert_message(&adjacent, false).unwrap();
    }

    let reopened = UiCacheStore::open(&path).unwrap();
    stored_schedule(
        &reopened,
        "fake-live-event",
        json!({"Event": {"name": NAME, "start_ts": START, "end_ts": END}}),
    );
    let (messages, _) = reopened
        .query_messages(&ChatId::from(CHAT), None, 10)
        .unwrap();
    assert_eq!(messages.len(), 2, "replaying the event is idempotent");
    let saved = messages
        .iter()
        .find(|m| m.id.as_ref() == "fake-live-event")
        .unwrap();
    assert_event_card(&saved.content, BODY, Some((START, Some(END))));
    assert_eq!(saved.timestamp, RECEIVED);
    assert_eq!(saved.quoted.as_ref(), Some(&quote));
    assert!(messages.iter().any(|m| {
        m.id.as_ref() == "fake-adjacent-text"
            && m.content == MessageContent::Text("Fictional neighboring message".into())
    }));
    let searched = reopened
        .search_messages_in_chat(&ChatId::from(CHAT), NAME, 10)
        .unwrap();
    assert_eq!(
        searched.len(),
        1,
        "the readable fallback remains searchable"
    );
}

fn history_message(id: &str, proto: wa::Message) -> wa::HistorySyncMsg {
    let mut key = wa::MessageKey::default();
    key.id = Some(id.to_string());
    key.participant = Some(SENDER.into());
    key.from_me = Some(false);
    let mut web = wa::WebMessageInfo::default();
    web.key = MessageField::some(key);
    web.message_timestamp = Some(RECEIVED as u64);
    web.push_name = Some("Fixture participant".into());
    web.message = MessageField::some(proto);
    let mut history = wa::HistorySyncMsg::default();
    history.message = MessageField::some(web);
    history
}

#[test]
fn received_event_cache_history_preserves_start_and_only_valid_end() {
    let path = crate::backend::test_support::temp_dir("received_event_history").join("ui_cache.db");
    let mut conv = wa::Conversation::default();
    conv.id = CHAT.into();
    conv.name = Some("Fictional group".into());

    for (id, end) in [
        ("fake-history-scheduled", Some(END)),
        ("fake-history-open-end", None),
        ("fake-history-early-end", Some(START - 1)),
        ("fake-history-same-end", Some(START)),
        ("fake-history-range-end", Some(i64::MAX)),
    ] {
        conv.messages.push(history_message(
            id,
            fictional_event(Some(START), end, false),
        ));
    }
    {
        let store = UiCacheStore::open(&path).unwrap();
        for _ in 0..2 {
            store
                .ingest_single_conversation(&conv, Some(OWNER), HistoryScope::Snapshot)
                .unwrap();
        }
    }
    let reopened = UiCacheStore::open(&path).unwrap();
    stored_schedule(
        &reopened,
        "fake-history-scheduled",
        json!({"Event": {"name": NAME, "start_ts": START, "end_ts": END}}),
    );
    for id in [
        "fake-history-open-end",
        "fake-history-early-end",
        "fake-history-same-end",
        "fake-history-range-end",
    ] {
        stored_schedule(
            &reopened,
            id,
            json!({"Event": {"name": NAME, "start_ts": START}}),
        );
    }
    let (messages, _) = reopened
        .query_messages(&ChatId::from(CHAT), None, 10)
        .unwrap();
    assert_eq!(messages.len(), 5);
    for message in messages {
        assert_eq!(message.timestamp, RECEIVED);
        let end = (message.id.as_ref() == "fake-history-scheduled").then_some(END);
        assert_event_card(&message.content, BODY, Some((START, end)));
    }
}

#[test]
fn received_event_cache_omits_invalid_start_and_preserves_existing_outbound_fallback() {
    let store = UiCacheStore::open_in_memory().unwrap();
    for (id, start, canceled, from_me) in [
        ("fake-missing-start", None, false, false),
        ("fake-zero-start", Some(0), false, false),
        ("fake-negative-start", Some(-1), false, false),
        ("fake-range-start", Some(i64::MAX), false, false),
        ("fake-canceled-event", Some(START), true, false),
        ("fake-own-copy", Some(START), false, true),
    ] {
        let proto = fictional_event(start, Some(END), canceled);
        let event = decoded_message(id, from_me, &proto);
        store
            .upsert_message_with_cached_media(&event, false, Some(&proto))
            .unwrap();
        let row = cached(&store, id);
        if canceled || from_me {
            assert_eq!(event.content, MessageContent::Unsupported(BODY.into()));
            assert_eq!(row.content_kind, "unsupported", "{id}");
        } else {
            assert_event_card(&event.content, BODY, None);
            assert_eq!(row.content_kind, "event", "{id}");
        }
        assert_eq!(row.body_text.as_deref(), Some(BODY), "{id}");
        assert_eq!(row.content_json, None, "{id}");
    }
}

#[test]
fn received_event_cache_legacy_and_wrong_shape_json_have_honest_fallbacks() {
    let valid = json!({"Event": {"name": NAME, "start_ts": START}});
    assert_event_card(
        &decode_message_content("event", None, Some(&valid.to_string())),
        BODY,
        Some((START, None)),
    );
    assert_event_card(
        &decode_message_content(
            "event",
            Some("Other cached label"),
            Some(&valid.to_string()),
        ),
        "Other cached label",
        None,
    );
    let serialized_model_event = serde_json::to_string(&decode_message_content(
        "event",
        Some(BODY),
        Some(&valid.to_string()),
    ))
    .unwrap();
    for kind in ["media", "poll", "withheld"] {
        assert_eq!(
            decode_message_content(
                kind,
                Some("Other content kind"),
                Some(&serialized_model_event)
            ),
            MessageContent::Unsupported("Other content kind".into()),
        );
    }
    assert_eq!(
        decode_message_content(
            "link",
            Some("Ordinary fallback"),
            Some(&serialized_model_event)
        ),
        MessageContent::Text("Ordinary fallback".into()),
    );

    let text_json = json!({"Text": "Not an event"}).to_string();
    let invalid_start = json!({"Event": {"name": NAME, "start_ts": i64::MAX}}).to_string();
    for raw_json in [
        None,
        Some("{"),
        Some(text_json.as_str()),
        Some(invalid_start.as_str()),
    ] {
        assert_event_card(
            &decode_message_content("event", Some(BODY), raw_json),
            BODY,
            None,
        );
        assert_event_card(
            &decode_message_content("event", None, raw_json),
            "Event",
            None,
        );
    }
    assert_eq!(
        decode_message_content("unsupported", Some(BODY), None),
        MessageContent::Unsupported(BODY.into())
    );
}

#[test]
fn received_event_cache_own_rows_do_not_show_a_typed_schedule() {
    let store = UiCacheStore::open_in_memory().unwrap();
    let proto = fictional_event(Some(START), Some(END), false);
    let message = decoded_message("fake-cache-tampered-owner", false, &proto);
    store
        .upsert_message_with_cached_media(&message, false, Some(&proto))
        .unwrap();
    sql_query("UPDATE messages SET from_me = 1 WHERE id = ?1")
        .bind::<Text, _>(message.id.as_ref())
        .execute(&mut store.conn().unwrap())
        .unwrap();
    let (messages, _) = store.query_messages(&ChatId::from(CHAT), None, 10).unwrap();
    assert!(messages[0].from_me);
    assert_event_card(&messages[0].content, BODY, None);
}

// Real conversation tests use only synthetic metadata and temporary caches.
fn received_event_fixture_for_ui(path: &Path, chat_id: ChatId) -> UiMessage {
    let payload = fictional_event(Some(START), Some(END), false);
    let value = extract_proto_message(
        ProtoMessageMeta {
            chat_id,
            message_id: Arc::from("fake-rendered-received-event"),
            sender_jid: Arc::from(SENDER),
            sender_name: Arc::from("Fixture participant"),
            from_me: false,
            timestamp: RECEIVED,
            receipt: ReceiptStatus::Delivered,
            is_starred: false,
        },
        &payload,
    );
    let ExtractedProtoAction::Message(msg) = value else {
        panic!("expected one synthetic event");
    };
    UiCacheStore::open(path)
        .unwrap()
        .upsert_message_with_cached_media(&msg, false, Some(&payload))
        .unwrap();
    *msg
}

fn local_fixture_time(unix_seconds: i64, format: &str) -> String {
    chrono::DateTime::from_timestamp(unix_seconds, 0)
        .expect("fictional timestamp")
        .with_timezone(&chrono::Local)
        .format(format)
        .to_string()
}

#[test]
fn received_event_ui_renders_native_schedule_live_and_reopened() {
    use crate::views::{conversation, test_support};

    let mut state = test_support::demo_state("received-event-ui");
    let chat_id = state.active_chat_id.clone().expect("selected demo chat");
    let path =
        crate::backend::test_support::temp_dir("received-event-ui-cache").join("ui_cache.db");
    let live = received_event_fixture_for_ui(&path, chat_id.clone());
    let reopened = UiCacheStore::open(&path)
        .unwrap()
        .query_messages(&chat_id, None, 10)
        .unwrap()
        .0
        .pop()
        .expect("one row after SQLite reopen");
    let start = format!(
        "Starts: {}",
        local_fixture_time(START, "%b %-d, %Y at %H:%M")
    );
    let end = format!("Ends: {}", local_fixture_time(END, "%b %-d, %Y at %H:%M"));
    let arrival = local_fixture_time(RECEIVED, "%H:%M");

    for (source, event) in [("live", live), ("reopened", reopened)] {
        assert_eq!(event.timestamp, RECEIVED);
        let mut neighbor = event.clone();
        neighbor.id = Arc::from("fake-adjacent-rendered-message");
        neighbor.timestamp = RECEIVED - 60;
        neighbor.content = MessageContent::System("Fictional adjacent notice".into());
        state.messages = vec![neighbor, event];

        test_support::interact(&mut state, conversation::view, |ui| {
            ui.find("Fictional adjacent notice")
                .expect("real timeline control");
            ui.find(BODY).expect("old readable title");
            ui.find(arrival.as_str()).expect("separate arrival clock");
            assert!(
                ui.find(start.as_str()).is_ok(),
                "{source}: missing received start label"
            );
            assert!(
                ui.find(end.as_str()).is_ok(),
                "{source}: missing received end label"
            );
        });
    }
}

#[test]
fn received_event_ui_valid_and_bad_typed_cache_never_offer_forward() {
    use crate::model::Popup;
    use crate::state::{Message, selection::ForwardAction};
    use crate::views::{conversation, test_support};
    use diesel::{Connection, SqliteConnection};

    let mut state = test_support::demo_state("received-event-ui-negative");
    let chat_id = state.active_chat_id.clone().expect("selected demo chat");
    let path =
        crate::backend::test_support::temp_dir("received-event-ui-bad-cache").join("ui_cache.db");
    let live = received_event_fixture_for_ui(&path, chat_id.clone());
    let id = live.id.clone();

    {
        let mut conn = SqliteConnection::establish(path.to_str().expect("UTF-8 fixture path"))
            .expect("open synthetic cache");
        assert_eq!(
            sql_query(
                "UPDATE messages SET content_kind = 'event', content_json = '{' WHERE id = ?1"
            )
            .bind::<Text, _>(id.as_ref())
            .execute(&mut conn)
            .expect("write malformed JSON only to fake cache"),
            1
        );
    }
    let malformed = UiCacheStore::open(&path)
        .unwrap()
        .query_messages(&chat_id, None, 10)
        .unwrap()
        .0
        .pop()
        .expect("one malformed typed row");
    let start = format!(
        "Starts: {}",
        local_fixture_time(START, "%b %-d, %Y at %H:%M")
    );
    let end = format!("Ends: {}", local_fixture_time(END, "%b %-d, %Y at %H:%M"));

    for (case, message) in [("malformed", malformed), ("valid", live)] {
        state.messages = vec![message];
        let _ = state.update(Message::TogglePopup(Popup::MessageMenu(id.clone())));
        test_support::interact(&mut state, conversation::view, |ui| {
            ui.find(BODY).expect("same readable event label");
            ui.find("Reply")
                .expect("the actual message menu is visible");
            if case == "malformed" {
                assert!(
                    ui.find(start.as_str()).is_err(),
                    "corrupt cache invented a start"
                );
                assert!(
                    ui.find(end.as_str()).is_err(),
                    "corrupt cache invented an end"
                );
            }
            assert!(
                ui.find("Forward").is_err(),
                "{case}: Forward must not be offered"
            );
        });
        let _ = state.update(Message::Forward(ForwardAction::Open(vec![id.clone()])));
        assert!(
            state.forward.is_none(),
            "{case}: selection must not open Forward dialog"
        );
        assert!(crate::backend::outbound::rebuild_message(&state.messages[0].content).is_none());
        state.popup = Popup::None;
    }
}

#[test]
fn received_event_ui_invalid_direct_start_never_enters_forward_picker() {
    use crate::model::Popup;
    use crate::state::{Message, selection::ForwardAction};
    use crate::views::{conversation, test_support};

    for start in [None, Some(0), Some(i64::MAX)] {
        let mut state = test_support::demo_state("received-event-ui-invalid-start");
        let payload = fictional_event(start, Some(END), false);
        let mut message = decoded_message("fake-invalid-direct-ui-event", false, &payload);
        message.chat_id = state.active_chat_id.clone().expect("selected demo chat");
        assert_event_card(&message.content, BODY, None);
        let id = message.id.clone();
        state.messages = vec![*message];
        let _ = state.update(Message::TogglePopup(Popup::MessageMenu(id.clone())));
        test_support::interact(&mut state, conversation::view, |ui| {
            ui.find(BODY).expect("readable fallback");
            ui.find("Reply").expect("menu rendered");
            assert!(ui.find("Local time").is_err(), "no schedule for {start:?}");
            assert!(ui.find("Forward").is_err(), "read-only event for {start:?}");
        });
        state.popup = Popup::None;
        let _ = state.update(Message::Forward(ForwardAction::Open(vec![id])));
        assert!(
            state.forward.is_none(),
            "invalid event must not enter the picker"
        );
    }
}
