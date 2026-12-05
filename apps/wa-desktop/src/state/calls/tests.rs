use super::*;

const PEER: &str = "15550100101@s.whatsapp.net";
const OTHER: &str = "15550100102@s.whatsapp.net";
const T0: i64 = 1_700_000_000_000;

fn peer() -> ChatId {
    ChatId::new(PEER)
}

fn live() -> CallsModel {
    let mut model = CallsModel::new(CallsMode::Live);
    model.apply(CallEvent::LogLoaded(Vec::new()), T0);
    model
}

fn offer(id: &str) -> CallEvent {
    CallEvent::Incoming(IncomingOffer {
        key: CallKey::new(id),
        peer: peer(),
        name_hint: None,
        video: false,
        group: false,
    })
}

fn current_key(model: &CallsModel) -> CallKey {
    model.state().info().expect("a call").key.clone()
}

fn outcome(model: &CallsModel) -> CallOutcome {
    match model.state() {
        CallState::Ended { outcome, .. } => *outcome,
        other => panic!("expected an ended call, got {other:?}"),
    }
}

fn record(id: &str, outcome: CallOutcome) -> CallLogEntry {
    CallLogEntry {
        call_id: id.to_string(),
        peer: peer(),
        name_hint: None,
        direction: CallDirection::Incoming,
        video: false,
        outcome,
        started_at: T0 / 1_000,
        duration_secs: 0,
    }
}

#[test]
fn outgoing_call_runs_from_dialing_to_a_logged_duration() {
    let mut model = live();

    let placed = model.update(CallsMessage::Place(peer()), T0);
    let key = current_key(&model);
    assert_eq!(
        placed,
        [CallCommand::Place {
            key: key.clone(),
            peer: peer()
        }]
    );
    model.apply(
        CallEvent::Started {
            key: key.clone(),
            call_id: Arc::from("CALL-1"),
        },
        T0 + 100,
    );
    model.apply(CallEvent::Connected { key: key.clone() }, T0 + 2_000);
    model.update(CallsMessage::Tick, T0 + 67_500);
    assert_eq!(model.active_duration_secs(), Some(65));

    let commands = model.update(CallsMessage::HangUp, T0 + 67_900);

    assert_eq!(commands, [CallCommand::HangUp { key }]);
    let entry = &model.log()[0];
    assert_eq!(entry.call_id, "CALL-1");
    assert_eq!(entry.outcome, CallOutcome::Answered);
    assert_eq!(entry.duration_secs, 65);
    let saved = model.update(CallsMessage::Tick, T0 + 68_000);
    assert_eq!(saved, [CallCommand::SaveLog(model.log().to_vec())]);
}

#[test]
fn unanswered_outgoing_call_times_out_and_the_banner_clears() {
    let mut model = live();
    model.update(CallsMessage::Place(peer()), T0);
    let key = current_key(&model);

    let commands = model.update(CallsMessage::Tick, T0 + OUTGOING_RING_LIMIT_MS);

    assert_eq!(commands[0], CallCommand::HangUp { key });
    assert_eq!(outcome(&model), CallOutcome::NoAnswer);
    model.update(
        CallsMessage::Tick,
        T0 + OUTGOING_RING_LIMIT_MS + ENDED_BANNER_MS,
    );
    assert_eq!(*model.state(), CallState::Idle);
    assert!(!model.needs_tick());
}

#[test]
fn a_late_decline_corrects_the_outcome_of_an_unanswered_call() {
    let mut model = live();
    model.update(CallsMessage::Place(peer()), T0);
    let key = current_key(&model);
    model.apply(
        CallEvent::Ended {
            key: key.clone(),
            reason: EndReason::RemoteHangUp,
        },
        T0,
    );
    assert_eq!(outcome(&model), CallOutcome::NoAnswer);

    model.apply(
        CallEvent::Ended {
            key,
            reason: EndReason::DeclinedByPeer,
        },
        T0,
    );

    assert_eq!(outcome(&model), CallOutcome::Declined);
    assert_eq!(model.log().len(), 1);
    assert_eq!(model.log()[0].outcome, CallOutcome::Declined);
}

#[test]
fn incoming_call_can_be_accepted_muted_and_ended_by_the_peer() {
    let mut model = live();
    model.apply(offer("CALL-IN"), T0);
    let key = CallKey::new("CALL-IN");

    assert_eq!(
        model.update(CallsMessage::Accept, T0),
        [CallCommand::Accept { key: key.clone() }]
    );
    assert_eq!(
        model.update(CallsMessage::ToggleMute, T0),
        [CallCommand::SetMuted {
            key: key.clone(),
            muted: true
        }]
    );
    model.apply(CallEvent::Connected { key: key.clone() }, T0 + 500);
    assert!(matches!(
        model.state(),
        CallState::Active { muted: true, .. }
    ));
    model.apply(
        CallEvent::Ended {
            key,
            reason: EndReason::RemoteHangUp,
        },
        T0 + 10_500,
    );

    assert_eq!(outcome(&model), CallOutcome::Answered);
    assert_eq!(model.log()[0].duration_secs, 10);
}

#[test]
fn declining_and_missing_calls_are_logged_apart() {
    let mut model = live();
    model.apply(offer("CALL-A"), T0);
    assert_eq!(
        model.update(CallsMessage::Decline, T0),
        [CallCommand::Decline {
            key: CallKey::new("CALL-A")
        }]
    );
    model.apply(offer("CALL-B"), T0 + 1_000);
    model.apply(
        CallEvent::Resolved(record("CALL-B", CallOutcome::Missed)),
        T0 + 2_000,
    );

    assert_eq!(outcome(&model), CallOutcome::Missed);
    let outcomes: Vec<_> = model
        .log()
        .iter()
        .map(|e| (e.call_id.as_str(), e.outcome))
        .collect();
    assert_eq!(
        outcomes,
        [
            ("CALL-B", CallOutcome::Missed),
            ("CALL-A", CallOutcome::Declined)
        ]
    );
}

#[test]
fn a_second_call_never_replaces_the_current_one() {
    let mut model = live();
    model.update(CallsMessage::Place(peer()), T0);
    let key = current_key(&model);

    model.apply(offer("CALL-SECOND"), T0);
    let commands = model.update(CallsMessage::Place(ChatId::new(OTHER)), T0);
    model.apply(
        CallEvent::Ended {
            key: CallKey::new("CALL-SECOND"),
            reason: EndReason::RemoteHangUp,
        },
        T0,
    );

    assert!(commands.is_empty());
    assert_eq!(current_key(&model), key);
    assert!(matches!(model.state(), CallState::Dialing { .. }));
}

#[test]
fn groups_cannot_be_called_or_answered_but_can_be_ignored() {
    let group = ChatId::new("120363000000000001@g.us");
    let mut model = live();
    assert!(
        model
            .update(CallsMessage::Place(group.clone()), T0)
            .is_empty()
    );

    model.apply(
        CallEvent::Incoming(IncomingOffer {
            key: CallKey::new("CALL-G"),
            peer: group,
            name_hint: None,
            video: false,
            group: true,
        }),
        T0,
    );

    assert!(model.update(CallsMessage::Accept, T0).is_empty());
    assert!(model.update(CallsMessage::Dismiss, T0).is_empty());
    assert_eq!(*model.state(), CallState::Idle);
}

#[test]
fn history_is_not_saved_before_loading_and_merges_with_the_stored_one() {
    let mut model = CallsModel::new(CallsMode::Live);
    model.apply(
        CallEvent::Resolved(record("CALL-NEW", CallOutcome::Missed)),
        T0,
    );
    assert!(model.update(CallsMessage::Tick, T0).is_empty());

    let mut answered = record("CALL-OLD", CallOutcome::Answered);
    answered.duration_secs = 30;
    answered.started_at -= 100;
    model.apply(CallEvent::LogLoaded(vec![answered]), T0);
    assert_eq!(model.log().len(), 2);
    assert!(matches!(
        model.update(CallsMessage::Tick, T0).as_slice(),
        [CallCommand::SaveLog(entries)] if entries.len() == 2
    ));

    model.apply(
        CallEvent::Resolved(record("CALL-OLD", CallOutcome::Missed)),
        T0,
    );

    assert_eq!(model.log()[1].outcome, CallOutcome::Answered);
    assert_eq!(model.log()[1].duration_secs, 30);
    assert!(model.update(CallsMessage::Tick, T0).is_empty());
}

#[test]
fn history_stays_bounded_to_the_newest_calls() {
    let mut model = live();
    for n in 0..(LOG_LIMIT as i64 + 5) {
        let mut entry = record(&format!("CALL-{n}"), CallOutcome::Missed);
        entry.started_at = n;
        model.apply(CallEvent::Resolved(entry), T0);
    }

    assert_eq!(model.log().len(), LOG_LIMIT);
    assert_eq!(model.log()[0].started_at, LOG_LIMIT as i64 + 4);
}

#[test]
fn demo_simulates_ringing_talking_and_ending_without_commands() {
    let mut model = CallsModel::new(CallsMode::Demo);
    let mut commands = model.update(CallsMessage::Place(peer()), T0);

    commands.extend(model.update(CallsMessage::Tick, T0 + DEMO_PEER_RINGING_MS));
    assert!(matches!(
        model.state(),
        CallState::Dialing {
            peer_ringing: true,
            ..
        }
    ));
    commands.extend(model.update(CallsMessage::Tick, T0 + DEMO_PEER_ANSWERS_MS));
    assert!(matches!(model.state(), CallState::Active { .. }));
    commands.extend(model.update(CallsMessage::Tick, T0 + DEMO_PEER_ANSWERS_MS + DEMO_TALK_MS));
    assert_eq!(outcome(&model), CallOutcome::Answered);

    commands.extend(model.update(CallsMessage::SimulateIncoming(peer()), T0 + 60_000));
    commands.extend(model.update(CallsMessage::Accept, T0 + 61_000));
    commands.extend(model.update(CallsMessage::Tick, T0 + 62_000));
    assert!(matches!(model.state(), CallState::Active { .. }));
    commands.extend(model.update(CallsMessage::HangUp, T0 + 63_000));

    assert!(commands.is_empty());
    assert_eq!(model.log().len(), 2);
}

#[test]
fn logout_hangs_up_and_clears_the_history() {
    let mut model = live();
    model.update(CallsMessage::Place(peer()), T0);
    let key = current_key(&model);

    let commands = model.reset();

    assert_eq!(
        commands,
        [CallCommand::HangUp { key }, CallCommand::ClearLog]
    );
    assert_eq!(*model.state(), CallState::Idle);
    assert!(model.log().is_empty());
}
