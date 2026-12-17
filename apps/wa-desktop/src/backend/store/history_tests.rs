use crate::backend::api::{HistoryAnchor, HistoryPage};
use crate::backend::store::UiCacheStore;
use crate::backend::store::tests::sample_msg;
use crate::model::{ChatId, MessageContent};
use std::sync::Arc;

const CHAT: &str = "15550100001@s.whatsapp.net";
const OTHER: &str = "15550100002@s.whatsapp.net";

fn store_with(messages: &[(&str, i64)]) -> UiCacheStore {
    let store = UiCacheStore::open_in_memory().expect("store");
    for (id, ts) in messages {
        store
            .upsert_message(&sample_msg(CHAT, id, *ts, false, "hi"), false)
            .expect("insert");
    }
    store
}

fn numbered(count: i64) -> UiCacheStore {
    let ids: Vec<(String, i64)> = (1..=count).map(|n| (format!("m{n:03}"), n)).collect();
    let borrowed: Vec<(&str, i64)> = ids.iter().map(|(id, ts)| (id.as_str(), *ts)).collect();
    store_with(&borrowed)
}

fn around(store: &UiCacheStore, anchor: HistoryAnchor, limit: usize) -> Option<HistoryPage> {
    store
        .messages_around(&ChatId::from(CHAT), &anchor, limit)
        .expect("query")
}

fn ids(page: &HistoryPage) -> Vec<&str> {
    page.messages.iter().map(|msg| msg.id.as_ref()).collect()
}

#[test]
fn a_date_lands_on_the_first_message_from_then_on_that_is_not_a_system_notice() {
    let store = store_with(&[("before", 100), ("after", 300), ("later", 400)]);
    let mut notice = sample_msg(CHAT, "notice", 200, false, "");
    notice.content = MessageContent::System("Security code changed".to_string());
    store.upsert_message(&notice, false).expect("insert");

    let page = around(&store, HistoryAnchor::Since(150), 120).expect("page");

    assert_eq!(page.target.as_ref(), "after");
    assert_eq!(ids(&page), ["before", "notice", "after", "later"]);
    assert!(!page.has_older && !page.has_newer);
}

#[test]
fn a_date_past_the_last_message_lands_on_the_last_one_before_it() {
    let store = store_with(&[("first", 100), ("last", 200)]);

    let page = around(&store, HistoryAnchor::Since(5_000), 120).expect("page");

    assert_eq!(page.target.as_ref(), "last");
}

#[test]
fn a_page_deep_in_a_chat_is_bounded_and_says_what_lies_either_side() {
    let store = numbered(60);

    let page = around(&store, HistoryAnchor::Since(20), 12).expect("page");

    assert_eq!(page.target.as_ref(), "m020");
    assert_eq!(ids(&page).first(), Some(&"m016"));
    assert_eq!(ids(&page).last(), Some(&"m027"));
    assert!(page.has_older && page.has_newer);
}

#[test]
fn a_page_near_the_end_fills_up_with_older_messages() {
    let store = numbered(60);

    let page = around(&store, HistoryAnchor::Since(59), 12).expect("page");

    assert_eq!(ids(&page).first(), Some(&"m049"));
    assert_eq!(ids(&page).last(), Some(&"m060"));
    assert!(page.has_older && !page.has_newer);
}

#[test]
fn messages_sharing_a_second_stay_in_order_around_the_target() {
    let store = store_with(&[("a", 100), ("b", 100), ("c", 100)]);

    let page = around(&store, HistoryAnchor::Message(Arc::from("b")), 120).expect("page");

    assert_eq!(page.target.as_ref(), "b");
    assert_eq!(ids(&page), ["a", "b", "c"]);
}

#[test]
fn a_message_of_another_chat_is_not_found() {
    let store = store_with(&[("mine", 100)]);
    store
        .upsert_message(&sample_msg(OTHER, "theirs", 100, false, "hi"), false)
        .expect("insert");

    assert!(around(&store, HistoryAnchor::Message(Arc::from("theirs")), 120).is_none());
}

#[test]
fn the_earliest_stored_message_bounds_the_calendar() {
    let store = store_with(&[("late", 900), ("undated", 0), ("early", 500)]);
    store
        .upsert_message(&sample_msg(OTHER, "elsewhere", 300, false, "hi"), false)
        .expect("insert");

    assert_eq!(store.earliest_message_ts().expect("query"), Some(300));
    assert_eq!(store_with(&[]).earliest_message_ts().expect("query"), None);
}
