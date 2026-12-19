use super::*;
use crate::model::ChatId;
use crate::state::demo_seed::{CHAT_MAYA, CHAT_RUST_CORE};
use crate::state::motion::MotionAction;
use crate::views::test_support::{demo_state, interact};

#[expect(
    clippy::disallowed_methods,
    reason = "iced frames carry std instants, and a test needs one to start from"
)]
fn origin() -> Instant {
    Instant::now()
}

fn at(start: Instant, millis: u64) -> Instant {
    start + Duration::from_millis(millis)
}

fn timeline(from_top: f32) -> TimelineGeometry {
    TimelineGeometry {
        viewport: Rectangle::new(iced::Point::new(0.0, 100.0), iced::Size::new(800.0, 600.0)),
        content: Rectangle::new(iced::Point::new(0.0, 100.0), iced::Size::new(800.0, 3000.0)),
        from_top,
    }
}

fn row_at(content_y: f32) -> Rectangle {
    Rectangle::new(
        iced::Point::new(0.0, 100.0 + content_y),
        iced::Size::new(800.0, 60.0),
    )
}

#[test]
fn a_row_on_screen_slides_from_where_it_is_to_the_middle() {
    let geometry = timeline(1000.0);
    let row = row_at(1100.0);
    let (from, curve) = slide_start(row, geometry);
    assert_eq!(from, geometry.bottom_offset(1000.0));
    assert_eq!(curve, SLIDE_WHILE_VISIBLE);
    let centre = centred(row, geometry);
    let row_middle_on_screen = 1100.0 - (2400.0 - centre) + 30.0;
    assert_eq!(row_middle_on_screen, 300.0);
}

#[test]
fn a_row_above_the_view_first_lines_up_with_the_top_edge() {
    let geometry = timeline(2000.0);
    let (from, curve) = slide_start(row_at(300.0), geometry);
    assert_eq!(from, geometry.bottom_offset(300.0));
    assert_eq!(curve, SLIDE_FROM_EDGE);
}

#[test]
fn the_first_message_cannot_scroll_past_the_top_of_the_chat() {
    assert_eq!(centred(row_at(0.0), timeline(2000.0)), 2400.0);
}

fn jump_to(state: &mut AppState, id: &str) {
    let _ = state.update(Message::QuoteJump(QuoteJumpAction::Start(Arc::from(id))));
}

fn measure_ticket(state: &AppState) -> QuoteMeasureTicket {
    state
        .quote_jump
        .as_ref()
        .and_then(|jump| jump.measure_ticket.clone())
        .expect("measurement dispatched")
}

fn measured_with_ticket(state: &mut AppState, ticket: QuoteMeasureTicket, content_y: f32) {
    let _ = state.update(Message::QuoteJump(QuoteJumpAction::Measured {
        ticket,
        row: Some(row_at(content_y)),
        timeline: Some(timeline(2000.0)),
    }));
}

fn measured(state: &mut AppState, content_y: f32) {
    let ticket = measure_ticket(state);
    measured_with_ticket(state, ticket, content_y);
}

#[test]
fn stale_layout_measurements_cannot_steer_a_new_jump_to_the_same_quote() {
    let mut state = demo_state("quote_jump_stale_measurement");
    let target = Arc::clone(&state.messages[0].id);
    jump_to(&mut state, &target);
    let stale = measure_ticket(&state);

    jump_to(&mut state, &target);
    let current = measure_ticket(&state);
    assert_ne!(stale, current);
    measured_with_ticket(&mut state, stale, 300.0);
    assert!(matches!(
        state.quote_jump.as_ref().map(|jump| jump.phase),
        Some(Phase::Measuring { due: false, .. })
    ));

    measured_with_ticket(&mut state, current, 900.0);
    let phase = state.quote_jump.as_ref().map(|jump| jump.phase);
    assert!(matches!(
        phase,
        Some(Phase::Sliding { to, .. }) if (to - centred(row_at(900.0), timeline(2000.0))).abs() < f32::EPSILON
    ));
}

fn frame(state: &mut AppState, when: Instant) {
    let _ = state.update(Message::QuoteJump(QuoteJumpAction::Frame(when)));
}

#[test]
fn the_quoted_message_slides_into_view_then_flashes_its_row_once() {
    let mut state = demo_state("quote_jump_flash");
    let target = Arc::clone(&state.messages[0].id);
    jump_to(&mut state, &target);
    assert_eq!(state.quote_jump_row(&target), Some(0.0));
    assert!(
        state.take_quote_measure().is_none(),
        "the measure already went out"
    );
    measured(&mut state, 300.0);

    let start = origin();
    frame(&mut state, start);
    frame(&mut state, at(start, 200));
    assert_eq!(
        state.quote_jump_row(&target),
        Some(0.0),
        "no flash while sliding"
    );
    frame(&mut state, at(start, 400));
    frame(&mut state, at(start, 401));
    frame(&mut state, at(start, 401 + 290));
    let peak = state.quote_jump_row(&target).expect("flashing");
    assert!((peak - QUOTE_FLASH_ALPHA).abs() < 0.01, "{peak}");
    frame(&mut state, at(start, 401 + 450));
    let fading = state.quote_jump_row(&target).expect("flashing");
    assert!(fading > 0.0 && fading < peak, "{fading}");
    frame(&mut state, at(start, 401 + 580));
    assert_eq!(state.quote_jump_row(&target), None);
    assert!(state.quote_jump_frames().is_none());
}

#[test]
fn a_quote_of_an_older_page_loads_history_until_the_message_is_there() {
    let mut oldest = demo_state("quote_jump_oldest");
    let _ = oldest.update(Message::SelectChat(ChatId::from(CHAT_RUST_CORE)));
    while oldest.has_more_local_messages {
        let _ = oldest.update(Message::LoadOlderMessages);
    }
    let target = Arc::clone(&oldest.messages[0].id);

    let mut state = demo_state("quote_jump_paging");
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_RUST_CORE)));
    assert!(!state.messages.iter().any(|msg| msg.id == target));
    jump_to(&mut state, &target);
    assert!(state.messages.iter().any(|msg| msg.id == target));
    assert!(state.quote_jump_row(&target).is_some());
    assert!(state.toast_error.is_none());
}

#[test]
fn a_quote_of_a_deleted_message_says_it_cannot_be_found() {
    let mut state = demo_state("quote_jump_missing");
    jump_to(&mut state, "not-in-this-chat");
    assert_eq!(state.toast_error.as_deref(), Some(NOT_FOUND));
    assert_eq!(state.quote_jump_row("not-in-this-chat"), None);
}

#[test]
fn reduced_motion_scrolls_straight_to_the_message_without_a_flash() {
    let mut state = demo_state("quote_jump_reduced");
    let _ = state.update(Message::Motion(MotionAction::SetReduced(true)));
    let target = Arc::clone(&state.messages[0].id);
    jump_to(&mut state, &target);
    measured(&mut state, 300.0);
    assert_eq!(state.quote_jump_row(&target), None);
}

#[test]
fn switching_chats_drops_a_jump_in_progress() {
    let mut state = demo_state("quote_jump_switch");
    let target = Arc::clone(&state.messages[0].id);
    jump_to(&mut state, &target);
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_RUST_CORE)));
    assert_eq!(state.quote_jump_row(&target), None);
}

#[test]
fn the_measured_row_and_timeline_put_a_scrolled_away_message_in_the_middle() {
    let mut state = demo_state("quote_jump_measure");
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_RUST_CORE)));
    let target = Arc::clone(&state.messages[0].id);
    jump_to(&mut state, &target);
    let mut ui = iced_test::Simulator::with_size(
        iced::Settings::default(),
        (1200.0, 800.0),
        crate::views::conversation::view(&state),
    );
    let row = ui
        .find(Id::new(QUOTE_TARGET_ID))
        .expect("target row")
        .bounds();
    let Ok(selector::Target::Scrollable {
        bounds,
        content_bounds,
        translation,
        ..
    }) = ui.find(Id::new(TIMELINE_ID))
    else {
        panic!("timeline scrollable");
    };
    let geometry = TimelineGeometry {
        viewport: bounds,
        content: content_bounds,
        from_top: translation.y,
    };
    assert!(
        geometry.bottom_offset(geometry.from_top) < 1.0,
        "a freshly opened chat sits at the bottom"
    );
    assert!(
        !geometry.shows(row),
        "the oldest loaded message starts off screen"
    );
    let to = centred(row, geometry);
    let top_on_screen = geometry.row_top(row) - (geometry.max_scroll() - to);
    assert!(
        (top_on_screen + row.height / 2.0 - bounds.height / 2.0).abs() < 1.0
            || to == geometry.max_scroll(),
        "row top {top_on_screen}, height {}, viewport {}",
        row.height,
        bounds.height
    );
}

#[test]
fn clicking_a_quoted_reply_jumps_to_the_message_it_quotes() {
    let mut state = demo_state("quote_jump_click");
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
    let quoted = state
        .messages
        .iter()
        .find_map(|msg| msg.quoted.clone())
        .expect("a reply in the demo chat");
    interact(&mut state, crate::views::conversation::view, |ui| {
        let _ = ui.click(quoted.preview.as_str()).expect("quote");
    });
    assert!(state.quote_jump_row(&quoted.message_id).is_some());
}

/// Activate the real Starred card on a controlled cache with exactly two stars.
#[test]
fn each_starred_card_targets_its_own_message_including_older_pages() {
    use crate::model::{MessageContent, NavTab};
    let mut state = demo_state("starred_card_exact");
    let chat = ChatId::from(CHAT_RUST_CORE);
    let store = state.demo_store.as_mut().unwrap();
    for messages in store.messages_by_chat.values_mut() {
        for message in messages {
            message.is_starred = false;
        }
    }
    let history = store.messages_by_chat.get_mut(&chat).unwrap();
    assert!(history.len() > 18);
    let last = history.len() - 1;
    let targets = [
        (last, "Recent starred fixture"),
        (0, "Older starred fixture"),
    ]
    .map(|(index, label)| {
        let message = &mut history[index];
        message.content = MessageContent::Text(label.into());
        message.is_starred = true;
        (message.id.clone(), label)
    });
    for (id, label) in targets {
        let _ = state.update(Message::SelectNavTab(NavTab::Starred));
        interact(&mut state, crate::views::secondary::view, |ui| {
            ui.click(label).expect("click rendered Starred card");
        });
        assert_eq!(state.active_chat_id.as_ref(), Some(&chat));
        assert!(
            state.quote_jump_row(&id).is_some(),
            "missing target for {label}"
        );
        assert!(state.messages.iter().any(|m| m.id == id && m.is_starred));
        assert_eq!(state.nav_tab, NavTab::Chats);
    }
}
