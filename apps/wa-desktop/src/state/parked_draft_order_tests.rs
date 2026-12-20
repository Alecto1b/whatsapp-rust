use super::{AppState, Message, sort_chats};
use crate::backend::api::ChatList;
use crate::model::{ChatFilter, ChatId, NavTab, ThemeMode};
use crate::views::{test_chat, test_support::demo_state_with};
use std::sync::Arc;

fn fixture(label: &str) -> AppState {
    let mut state = demo_state_with(label, ThemeMode::Dark, false);
    state.chats = [
        ("C", 20, true, false),
        ("P", 10, true, false),
        ("B", 300, false, false),
        ("A", 200, false, false),
        ("D", 100, false, false),
        ("X", 400, false, true),
    ]
    .into_iter()
    .map(|(id, timestamp, is_pinned, is_archived)| {
        let mut chat = test_chat(id, &format!("Topic {id}"));
        chat.last_message_ts = timestamp;
        chat.is_pinned = is_pinned;
        chat.is_archived = is_archived;
        chat
    })
    .collect();
    sort_chats(&mut state.chats);
    state
}

fn ids(state: &AppState) -> Vec<&str> {
    state
        .visible_chats()
        .iter()
        .map(|chat| chat.id.as_str())
        .collect()
}

fn open(state: &mut AppState, id: &str) {
    let _ = state.update(Message::SelectChat(ChatId::from(id)));
}

fn park(state: &mut AppState, id: &str) {
    open(state, id);
    state.type_draft("a parked draft");
    open(state, "B");
}

#[test]
fn parked_draft_priority_changes_when_leaving_not_when_editing() {
    let mut state = fixture("list_parked_draft");
    let original = ["C", "P", "B", "A", "D"];
    let promoted = ["C", "P", "A", "B", "D"];
    let a = ChatId::from("A");
    assert_eq!(ids(&state), original);
    open(&mut state, "A");
    state.type_draft("still writing");
    assert_eq!(ids(&state), original, "a new draft is not yet parked");
    open(&mut state, "B");
    assert_eq!(ids(&state), promoted);
    assert_eq!(state.draft_of(&a), Some("still writing"));

    open(&mut state, "A");
    assert_eq!(
        state.draft_of(&a),
        None,
        "preview is still hidden while open"
    );
    assert_eq!(
        ids(&state),
        promoted,
        "reopening does not demote a parked row"
    );
    state.type_draft("edited");
    assert_eq!(ids(&state), promoted);
    state.type_draft(" \n\t ");
    assert_eq!(
        ids(&state),
        promoted,
        "clearing while typing is not a list move"
    );
    open(&mut state, "B");
    assert_eq!(ids(&state), original);
    assert_eq!(state.draft_of(&a), None);
}

#[test]
fn pinned_and_parked_groups_keep_their_original_order_and_do_not_modify_the_chats() {
    let mut state = fixture("list_stable_parked_draft");
    let backing_order = state
        .chats
        .iter()
        .map(|chat| (chat.id.clone(), chat.last_message_ts, chat.unread_count))
        .collect::<Vec<_>>();
    park(&mut state, "P");
    park(&mut state, "D");
    park(&mut state, "A");
    park(&mut state, "D"); // Editing again does not add a recency tier.
    assert_eq!(ids(&state), ["C", "P", "A", "D", "B"]);
    assert_eq!(
        state
            .chats
            .iter()
            .map(|chat| (chat.id.clone(), chat.last_message_ts, chat.unread_count))
            .collect::<Vec<_>>(),
        backing_order
    );
}

#[test]
fn draft_priority_stays_out_of_existing_search_filters_and_archived_order() {
    let mut state = fixture("list_draft_filter_boundaries");
    park(&mut state, "A");
    park(&mut state, "D");
    let baseline = ["C", "P", "B", "A", "D"];
    state.search_query = "topic".into();
    assert_eq!(ids(&state), baseline);
    state.search_query.clear();

    for chat in &mut state.chats {
        chat.unread_count = 1;
        chat.is_favorite = true;
        chat.is_group = true;
    }
    for filter in [
        ChatFilter::Unread,
        ChatFilter::Favorites,
        ChatFilter::Groups,
    ] {
        state.chat_filter = filter;
        assert_eq!(ids(&state), baseline);
    }
    state.chat_filter = ChatFilter::All;

    let list_id = Arc::<str>::from("qa-custom");
    state.library.lists = vec![ChatList {
        id: list_id.clone(),
        name: "Synthetic list".into(),
        color: None,
        chats: ["B", "A", "D"].into_iter().map(ChatId::from).collect(),
    }];
    state.library.selected_list = Some(list_id);
    assert_eq!(ids(&state), ["B", "A", "D"]);
    state.library.selected_list = None;

    state
        .chats
        .iter_mut()
        .find(|chat| chat.id.as_str() == "D")
        .unwrap()
        .is_archived = true;
    assert!(!ids(&state).contains(&"D"));
    state.nav_tab = NavTab::Archived;
    assert_eq!(ids(&state), ["X", "D"]);
}

#[test]
fn whitespace_unloaded_and_locked_chats_do_not_gain_draft_priority() {
    let mut state = fixture("list_ineligible_parked");
    open(&mut state, "A");
    state.type_draft(" \t ");
    open(&mut state, "B");
    assert_eq!(ids(&state), ["C", "P", "B", "A", "D"]);

    park(&mut state, "A");
    state
        .chats
        .iter_mut()
        .find(|chat| chat.id.as_str() == "A")
        .unwrap()
        .is_locked = true;
    assert_eq!(ids(&state), ["C", "P", "B", "A", "D"]);

    park(&mut state, "D");
    state.chats.retain(|chat| chat.id.as_str() != "D");
    assert_eq!(state.draft_of(&ChatId::from("D")), Some("a parked draft"));
    assert_eq!(ids(&state), ["C", "P", "B", "A"]);
}

#[test]
fn same_timestamp_rows_keep_the_canonical_jid_tiebreaker_within_each_tier() {
    let mut state = fixture("same_timestamp_parked_order");
    state.chats.push(test_chat("T", "Topic T"));
    state.chats.reverse();
    for chat in &mut state.chats {
        chat.last_message_ts = 100;
    }
    sort_chats(&mut state.chats);
    assert_eq!(ids(&state), ["C", "P", "A", "B", "D", "T"]);

    // Park them in reverse lexical order: parking order is not a tiebreaker.
    park(&mut state, "D");
    park(&mut state, "A");
    assert_eq!(ids(&state), ["C", "P", "A", "D", "B", "T"]);
    assert_eq!(
        state
            .chats
            .iter()
            .map(|chat| chat.id.as_str())
            .collect::<Vec<_>>(),
        ["C", "P", "A", "B", "D", "T", "X"],
        "sorting the display does not rewrite canonical JID order",
    );
}

#[test]
fn adjacent_chat_shortcuts_follow_displayed_order_and_do_not_wrap() {
    use super::shortcuts::Shortcut::{NextChat, PreviousChat};

    let mut state = fixture("keyboard_parked_order");
    park(&mut state, "A");
    assert_eq!(state.active_chat_id.as_ref().map(ChatId::as_str), Some("B"));

    for (shortcut, expected) in [
        (PreviousChat, "A"),
        (NextChat, "B"),
        (NextChat, "D"),
        (NextChat, "D"), // no wrap after the final visible row
        (PreviousChat, "B"),
        (PreviousChat, "A"),
        (PreviousChat, "P"),
        (PreviousChat, "C"),
        (PreviousChat, "C"), // no wrap before the first pinned row
    ] {
        let _ = state.update(Message::Shortcut(shortcut));
        assert_eq!(
            state.active_chat_id.as_ref().map(ChatId::as_str),
            Some(expected),
            "{shortcut:?} should follow the rendered projection",
        );
    }
}
