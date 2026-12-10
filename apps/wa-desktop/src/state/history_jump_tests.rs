use super::*;
use crate::backend::BackendHandle;
use crate::backend::test_support::temp_dir;
use crate::model::{BackendEvent, ReceiptStatus, RightDrawerMode};
use crate::state::Message;
use crate::state::demo_seed::{CHAT_MAYA, CHAT_OWEN};
use crate::views::date_picker::{JUMP_TO_DATE_ID, day_id};
use crate::views::test_support::{click_label, demo_state, interact, send_text, shows_label};
use iced::widget::Id;

const PER_DAY: i64 = 10;
const OLDEST_DAY: u64 = 40;

fn today() -> NaiveDate {
    timefmt::wall_clock(wacore::time::now_secs()).date()
}

fn days_ago(days: u64) -> NaiveDate {
    today() - Days::new(days)
}

fn id(days: u64, n: i64) -> String {
    format!("d{days}-{n}")
}

/// Maya's chat with ten messages on each of the last forty days, except a quiet one and today.
fn long_history(label: &str) -> AppState {
    let mut state = demo_state(label);
    let template = state.messages.last().cloned().expect("demo message");
    let messages: Vec<UiMessage> = (1..=OLDEST_DAY)
        .rev()
        .filter(|days| *days != 25)
        .flat_map(|days| {
            let start = timefmt::day_start(days_ago(days));
            let template = &template;
            (0..PER_DAY).map(move |n| UiMessage {
                id: Arc::from(id(days, n)),
                timestamp: start + 3_600 + n * 60,
                content: MessageContent::Text(format!("note {days} {n}")),
                quoted: None,
                reactions: Vec::new(),
                ..template.clone()
            })
        })
        .collect();
    state
        .demo_store
        .as_mut()
        .expect("demo")
        .messages_by_chat
        .insert(ChatId::from(CHAT_MAYA), messages);
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_OWEN)));
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
    state.warm.clear();
    state
}

fn pick(state: &mut AppState, day: NaiveDate) {
    let _ = state.update(Message::HistoryJump(HistoryJumpAction::PickDay(day)));
}

fn holds(state: &AppState, id: &str) -> bool {
    state.messages.iter().any(|msg| msg.id.as_ref() == id)
}

fn newest(state: &AppState) -> &str {
    state.messages.last().expect("message").id.as_ref()
}

fn is_target(state: &AppState, id: &str) -> bool {
    state.quote_jump_row(id).is_some()
}

#[test]
fn the_calendar_covers_whole_sunday_first_weeks() {
    let december = NaiveDate::from_ymd_opt(2026, 12, 1).expect("date");

    let weeks = weeks(december);

    assert_eq!(weeks.len(), 5);
    assert_eq!(
        weeks[0][0],
        NaiveDate::from_ymd_opt(2026, 11, 29).expect("date")
    );
    assert_eq!(
        weeks[4][6],
        NaiveDate::from_ymd_opt(2027, 1, 2).expect("date")
    );
}

#[test]
fn picking_a_day_in_the_calendar_opens_the_chat_at_that_day() {
    let mut state = long_history("jump_calendar");
    let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::SearchInChat));
    let day = days_ago(1);

    interact(&mut state, crate::views::root, |ui| {
        assert!(ui.click(Id::new(JUMP_TO_DATE_ID)).is_ok());
    });
    interact(&mut state, crate::views::root, |ui| {
        assert!(ui.click(Id::from(day_id(day))).is_ok());
    });

    assert!(is_target(&state, &id(1, 0)));
    assert_eq!(state.popup, Popup::None);
}

#[test]
fn an_old_day_loads_a_window_around_its_first_message() {
    let mut state = long_history("jump_old_day");
    assert!(!holds(&state, &id(30, 0)));

    pick(&mut state, days_ago(30));

    assert!(is_target(&state, &id(30, 0)));
    assert!(holds(&state, &id(31, 9)), "older context");
    assert!(holds(&state, &id(26, 0)), "what follows");
    assert!(state.has_newer_local_messages && state.has_more_local_messages);
    assert!(state.messages.len() <= ACTIVE_MESSAGE_WINDOW_LIMIT);
}

#[test]
fn a_day_without_messages_opens_at_the_next_one() {
    let mut state = long_history("jump_quiet_day");

    pick(&mut state, days_ago(25));

    assert!(is_target(&state, &id(24, 0)));
}

#[test]
fn a_day_after_the_last_message_opens_at_that_message() {
    let mut state = long_history("jump_after_last");

    pick(&mut state, today());

    assert!(is_target(&state, &id(1, 9)));
    assert!(!state.has_newer_local_messages);
}

#[test]
fn days_outside_the_stored_history_cannot_be_picked() {
    let mut state = long_history("jump_bounds");
    let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::SearchInChat));
    let _ = state.update(Message::TogglePopup(Popup::DatePicker));
    assert_eq!(state.date_picker.earliest, Some(days_ago(OLDEST_DAY)));
    let mid_month = NaiveDate::from_ymd_opt(2026, 11, 11).expect("date");
    state.date_picker.today = mid_month;
    state.date_picker.month = first_of_month(mid_month);
    state.date_picker.earliest = Some(mid_month - Days::new(2));

    for day in [mid_month + Days::new(1), mid_month - Days::new(3)] {
        interact(&mut state, crate::views::root, |ui| {
            assert!(ui.click(Id::from(day_id(day))).is_ok());
        });
        assert_eq!(state.popup, Popup::DatePicker, "{day}");
    }
    interact(&mut state, crate::views::root, |ui| {
        assert!(ui.click(Id::from(day_id(mid_month))).is_ok());
    });
    assert_eq!(state.popup, Popup::None);
}

#[test]
fn the_calendar_reopens_on_the_day_last_picked_in_that_chat_only() {
    let mut state = long_history("jump_remember");
    pick(&mut state, days_ago(35));

    let _ = state.update(Message::TogglePopup(Popup::DatePicker));
    let selected = state.date_picker.selected(state.active_chat_id.as_ref());
    assert_eq!(selected, days_ago(35));
    assert_eq!(state.date_picker.month(), first_of_month(days_ago(35)));

    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_OWEN)));
    let selected = state.date_picker.selected(state.active_chat_id.as_ref());
    assert_eq!(selected, today());
}

#[test]
fn a_new_message_does_not_land_after_a_gap() {
    let mut state = long_history("jump_incoming");
    pick(&mut state, days_ago(30));
    let before = newest(&state).to_owned();
    let incoming = UiMessage {
        id: Arc::from("fresh"),
        from_me: false,
        timestamp: wacore::time::now_secs(),
        ..state.messages[0].clone()
    };

    let _ = state.update(Message::BackendEvent(Box::new(
        BackendEvent::MessageUpserted(Box::new(incoming)),
    )));

    assert_eq!(newest(&state), before);
    assert_eq!(state.jump_badge().unseen, 1);
}

#[test]
fn jumping_to_the_bottom_returns_to_the_latest_messages() {
    let mut state = long_history("jump_back");
    pick(&mut state, days_ago(30));

    let _ = state.update(Message::JumpToBottom);

    assert_eq!(newest(&state), id(1, 9));
    assert!(!state.has_newer_local_messages);
}

#[test]
fn sending_from_an_old_window_shows_the_message_after_the_latest() {
    let mut state = long_history("jump_send");
    pick(&mut state, days_ago(30));

    let sent = send_text(&mut state, "back again");

    assert_eq!(newest(&state), sent.as_ref());
    assert!(holds(&state, &id(1, 9)));
    assert!(!state.has_newer_local_messages);
}

#[test]
fn a_live_send_from_an_old_window_reloads_after_the_message_is_queued() {
    let mut state = long_history("jump_send_live");
    pick(&mut state, days_ago(30));
    let (backend, commands) =
        BackendHandle::with_command_receiver(&temp_dir("jump_send_live_backend")).expect("backend");
    state.demo_store = None;
    state.backend = Some(backend);

    state.type_draft("back again");
    let _ = state.update(Message::SendComposerMessage);

    let order: Vec<&str> = std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            BackendCommand::SendText { .. } => Some("send"),
            BackendCommand::LoadMessages {
                before_ts: None, ..
            } => Some("reload"),
            _ => None,
        })
        .collect();
    assert_eq!(order, ["send", "reload"]);
}

#[test]
fn load_newer_walks_forward_from_the_last_message_shown() {
    let mut state = long_history("jump_forward");
    pick(&mut state, days_ago(30));
    let before = newest(&state).to_owned();

    click_label(&mut state, "Load newer messages");

    assert!(holds(&state, &before));
    assert_ne!(newest(&state), before);
    assert_eq!(state.quote_jump_row(&before), Some(0.0));
}

#[test]
fn leaving_an_old_window_does_not_bring_it_back_on_return() {
    let mut state = long_history("jump_leave");
    pick(&mut state, days_ago(30));

    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_OWEN)));

    assert!(!state.warm.contains_key(&ChatId::from(CHAT_MAYA)));
    assert!(!state.has_newer_local_messages);
}

#[test]
fn clicking_a_search_result_opens_the_chat_at_that_message() {
    let mut state = long_history("jump_result");
    let target = id(33, 4);
    let message = state
        .demo_store
        .as_mut()
        .expect("demo")
        .messages_by_chat
        .get_mut(&ChatId::from(CHAT_MAYA))
        .and_then(|list| list.iter_mut().find(|msg| msg.id.as_ref() == target))
        .expect("stored");
    message.content = MessageContent::Text("the heron sighting".to_string());
    message.from_me = false;
    message.sender_name = Arc::from("Quartz Sender");
    let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::SearchInChat));
    let _ = state.update(Message::SearchInChatChanged("heron".to_string()));

    click_label(&mut state, "Quartz Sender");

    assert!(is_target(&state, &target));
    assert_eq!(state.right_drawer, RightDrawerMode::SearchInChat);
}

#[test]
fn in_chat_search_names_whom_it_searches_before_a_query_is_typed() {
    let mut state = long_history("jump_empty_state");
    let title = state.active_chat().expect("chat").title.clone();

    let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::SearchInChat));

    assert!(shows_label(
        &state,
        &format!("Search for messages with {title}.")
    ));
}

#[test]
fn a_live_chat_asks_the_store_and_shows_the_page_it_returns() {
    let mut state = demo_state("jump_live");
    let (backend, commands) =
        BackendHandle::with_command_receiver(&temp_dir("jump_live_backend")).expect("backend");
    state.demo_store = None;
    state.backend = Some(backend);
    let chat_id = ChatId::from(CHAT_MAYA);
    let day = days_ago(3);
    let _ = state.update(Message::TogglePopup(Popup::DatePicker));

    pick(&mut state, day);

    let sent: Vec<BackendCommand> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    let anchor = HistoryAnchor::Since(timefmt::day_start(day));
    assert!(sent.iter().any(|command| matches!(
        command,
        BackendCommand::History(HistoryRequest::Around { anchor: asked, .. }) if *asked == anchor
    )));

    let found = UiMessage {
        id: Arc::from("stored"),
        receipt: ReceiptStatus::Read,
        ..state.messages[0].clone()
    };
    let reply = |chat_id: ChatId| {
        Message::BackendEvent(Box::new(BackendEvent::History(Box::new(
            HistoryReply::Around {
                chat_id,
                anchor: anchor.clone(),
                arrival: Arrival::Highlight,
                page: Some(HistoryPage {
                    target: Arc::clone(&found.id),
                    messages: vec![found.clone()],
                    has_older: true,
                    has_newer: true,
                }),
            },
        ))))
    };
    let _ = state.update(reply(ChatId::from(CHAT_OWEN)));
    assert!(!holds(&state, "stored"), "a reply for another chat");

    let _ = state.update(reply(chat_id));
    assert!(is_target(&state, "stored"));

    let _ = state.update(Message::JumpToBottom);
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
            command,
            BackendCommand::LoadMessages {
                before_ts: None,
                ..
            }
        ))
    );
}
