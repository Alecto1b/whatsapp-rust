use crate::backend::calls::types::{
    CallDirection, CallKey, CallLogEntry, CallOutcome, IncomingOffer,
};
use crate::model::ChatId;
use std::sync::Arc;
use wacore::types::call::{CallAction, ElsewhereOutcome, IncomingCall};
use wacore::types::events::Event;
use wacore_binary::Jid;
use waproto::whatsapp as wa;
use waproto::whatsapp::call_log_record::CallResult;

#[derive(Debug)]
pub enum SdkSignal {
    Offer {
        offer: IncomingOffer,
        raw: Arc<IncomingCall>,
    },
    PeerRinging {
        call_id: String,
    },
    PeerDeclined {
        call_id: String,
    },
    PeerTerminated {
        call_id: String,
    },
    Resolved(CallLogEntry),
}

fn chat_id(jid: &Jid) -> ChatId {
    ChatId::new(jid.to_non_ad_string())
}

pub fn translate(event: &Event) -> Option<SdkSignal> {
    match event {
        Event::IncomingCall(call) => translate_call(call),
        Event::MissedCall(missed) => Some(SdkSignal::Resolved(CallLogEntry {
            call_id: missed.call_id.clone(),
            peer: chat_id(&missed.from),
            name_hint: None,
            direction: CallDirection::Incoming,
            video: false,
            outcome: CallOutcome::Missed,
            started_at: missed.timestamp.as_secs(),
            duration_secs: 0,
        })),
        Event::CallEndedElsewhere(ended) => Some(SdkSignal::Resolved(CallLogEntry {
            call_id: ended.call_id.clone(),
            peer: chat_id(&ended.from),
            name_hint: None,
            direction: CallDirection::Incoming,
            video: false,
            outcome: match ended.outcome {
                ElsewhereOutcome::Accepted => CallOutcome::AnsweredElsewhere,
                ElsewhereOutcome::Rejected => CallOutcome::DeclinedElsewhere,
                _ => return None,
            },
            started_at: ended.timestamp.as_secs(),
            duration_secs: 0,
        })),
        Event::CallLogSync(sync) => record_entry(
            &sync.call_id,
            Some(&sync.call_creator_jid),
            sync.from_me,
            &sync.record,
        )
        .map(SdkSignal::Resolved),
        Event::CallLogHistory(history) => record_entry(
            history.record.call_id.as_deref()?,
            history.call_creator_jid.as_ref(),
            history.from_me?,
            &history.record,
        )
        .map(SdkSignal::Resolved),
        _ => None,
    }
}

fn translate_call(call: &IncomingCall) -> Option<SdkSignal> {
    let call_id = call.action.call_id().to_string();
    match &call.action {
        CallAction::Offer {
            caller_pn,
            is_video,
            group_jid,
            ..
        } => {
            if call.offline {
                return None;
            }
            let group = group_jid.as_ref();
            let peer = group.unwrap_or_else(|| caller_pn.as_ref().unwrap_or(&call.from));
            Some(SdkSignal::Offer {
                offer: IncomingOffer {
                    key: CallKey::new(call_id),
                    peer: chat_id(peer),
                    name_hint: call.notify.clone(),
                    video: *is_video,
                    group: group.is_some() || call.group.is_some(),
                },
                raw: Arc::new(call.clone()),
            })
        }
        CallAction::PreAccept { .. } => Some(SdkSignal::PeerRinging { call_id }),
        // A reason means one device could not take the call; the others keep ringing.
        CallAction::Reject { reason: None, .. } => Some(SdkSignal::PeerDeclined { call_id }),
        CallAction::Terminate { .. } => Some(SdkSignal::PeerTerminated { call_id }),
        _ => None,
    }
}

fn record_entry(
    call_id: &str,
    creator: Option<&Jid>,
    from_me: bool,
    record: &wa::CallLogRecord,
) -> Option<CallLogEntry> {
    let outcome = match record.call_result? {
        CallResult::CONNECTED => CallOutcome::Answered,
        CallResult::REJECTED => CallOutcome::Declined,
        CallResult::CANCELLED => CallOutcome::Cancelled,
        CallResult::ACCEPTEDELSEWHERE => CallOutcome::AnsweredElsewhere,
        CallResult::MISSED if from_me => CallOutcome::NoAnswer,
        CallResult::MISSED => CallOutcome::Missed,
        CallResult::FAILED | CallResult::UNAVAILABLE | CallResult::ABANDONED => CallOutcome::Failed,
        _ => return None,
    };
    let other_party = || {
        if !from_me {
            return creator.map(Jid::to_non_ad_string);
        }
        record
            .participants
            .iter()
            .find_map(|participant| participant.user_jid.clone())
    };
    let peer = record.group_jid.clone().or_else(other_party)?;
    Some(CallLogEntry {
        call_id: call_id.to_string(),
        peer: ChatId::new(peer),
        name_hint: None,
        direction: if from_me {
            CallDirection::Outgoing
        } else {
            CallDirection::Incoming
        },
        video: record.is_video.unwrap_or(false),
        outcome,
        started_at: record.start_time?,
        duration_secs: u32::try_from(record.duration.unwrap_or(0)).unwrap_or(0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use wacore::types::events::EventKind;

    const CALLER_LID: &str = "100000000000001@lid";
    const CALLER_PN: &str = "15550100001@s.whatsapp.net";

    fn jid(raw: &str) -> Jid {
        raw.parse().expect("fictitious jid")
    }

    fn incoming(action: CallAction, offline: bool) -> Event {
        Event::IncomingCall(Box::new(
            IncomingCall::builder()
                .from(jid(CALLER_LID))
                .stanza_id("STANZA-1".to_string())
                .notify("Sample Caller".to_string())
                .offline(offline)
                .action(action)
                .build(),
        ))
    }

    fn offer() -> CallAction {
        CallAction::Offer {
            call_id: "CALL-1".to_string(),
            call_creator: jid(CALLER_LID),
            caller_pn: Some(jid(CALLER_PN)),
            caller_country_code: None,
            device_class: None,
            joinable: false,
            is_video: true,
            audio: Vec::new(),
            group_jid: None,
        }
    }

    #[test]
    fn a_live_offer_rings_under_the_callers_phone_number_chat() {
        let Some(SdkSignal::Offer { offer, .. }) = translate(&incoming(offer(), false)) else {
            panic!("expected a ringing offer");
        };

        assert_eq!(offer.key.as_str(), "CALL-1");
        assert_eq!(offer.peer.as_str(), CALLER_PN);
        assert_eq!(offer.name_hint.as_deref(), Some("Sample Caller"));
        assert!(offer.video && !offer.group);
    }

    #[test]
    fn the_bridge_subscribes_to_the_events_that_drive_calls() {
        let interest = crate::backend::client_bridge::bridge_event_interest();

        for event in [incoming(offer(), false), incoming(offer(), true)] {
            assert!(interest.wants(event.kind()));
        }
        for kind in [
            EventKind::MissedCall,
            EventKind::CallEndedElsewhere,
            EventKind::CallLogSync,
            EventKind::CallLogHistory,
        ] {
            assert!(interest.wants(kind));
        }
    }

    #[test]
    fn replayed_offers_never_ring() {
        assert!(translate(&incoming(offer(), true)).is_none());
    }

    #[test]
    fn only_a_reasonless_reject_counts_as_the_peer_declining() {
        let reject = |reason: Option<&str>| CallAction::Reject {
            call_id: "CALL-1".to_string(),
            call_creator: jid(CALLER_LID),
            reason: reason.map(str::to_string),
        };

        assert!(translate(&incoming(reject(Some("busy")), false)).is_none());
        assert!(matches!(
            translate(&incoming(reject(None), false)),
            Some(SdkSignal::PeerDeclined { .. })
        ));
    }

    #[test]
    fn synced_records_name_the_other_party_for_both_directions() {
        let mut participant = wa::call_log_record::ParticipantInfo::default();
        participant.user_jid = Some(CALLER_PN.to_string());
        let mut record = wa::CallLogRecord::default();
        record.call_result = Some(CallResult::MISSED);
        record.start_time = Some(1_700_000_000);
        record.participants.push(participant);
        let own = jid("15550100099@s.whatsapp.net");

        let placed = record_entry("CALL-1", Some(&own), true, &record).expect("outgoing");
        let taken = record_entry("CALL-2", Some(&jid(CALLER_PN)), false, &record).expect("in");

        assert_eq!(placed.peer.as_str(), CALLER_PN);
        assert_eq!(placed.outcome, CallOutcome::NoAnswer);
        assert_eq!(taken.peer.as_str(), CALLER_PN);
        assert_eq!(taken.outcome, CallOutcome::Missed);
    }
}
