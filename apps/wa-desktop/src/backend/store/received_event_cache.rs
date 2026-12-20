//! Compatible cache metadata for ordinary, already-received event schedules.
//!
//! Keep a typed fallback so an incomplete cache row does not acquire generic
//! raw-message forwarding. No event fields are used for actions.

use super::{MessageContent, event_label, wa};
use crate::model::{ReceivedEventCard, ReceivedEventSchedule};
use serde::{Deserialize, Serialize};
use wacore::proto_helpers::MessageExt;

pub(super) const KIND: &str = "event";

#[derive(Deserialize)]
enum CacheContent {
    Event(ReceivedEventSchedule),
}

#[derive(Serialize)]
enum CacheContentRef<'a> {
    Event(&'a ReceivedEventSchedule),
}

fn schedule(name: String, start_ts: i64, end_ts: Option<i64>) -> Option<ReceivedEventSchedule> {
    valid_epoch_seconds(start_ts).then(|| ReceivedEventSchedule {
        name,
        start_ts,
        end_ts: end_ts.filter(|ts| *ts > start_ts && valid_epoch_seconds(*ts)),
    })
}

fn valid_epoch_seconds(value: i64) -> bool {
    value > 0 && chrono::DateTime::from_timestamp(value, 0).is_some()
}

/// Decode just an ordinary direct received event, after existing extraction.
/// A mismatched label is evidence this payload belongs to another content kind.
pub(super) fn project(
    content: MessageContent,
    payload: &wa::Message,
    from_me: bool,
) -> MessageContent {
    if from_me || payload.is_view_once() {
        return content;
    }
    let MessageContent::Unsupported(label) = &content else {
        return content;
    };
    let Some(event) = payload.event_message.as_option() else {
        return content;
    };
    if event.is_canceled == Some(true) {
        return content;
    }
    let name = event.name.as_deref().unwrap_or("Untitled");
    if *label != event_label(name) {
        return content;
    }
    let schedule = event
        .start_time
        .and_then(|start_ts| schedule(name.to_string(), start_ts, event.end_time));
    MessageContent::ReceivedEvent(Box::new(ReceivedEventCard {
        label: label.clone(),
        schedule,
    }))
}

pub(super) fn encode(card: &ReceivedEventCard) -> (&'static str, Option<String>, Option<String>) {
    let json = card
        .schedule
        .as_ref()
        .and_then(|schedule| serde_json::to_string(&CacheContentRef::Event(schedule)).ok());
    (KIND, Some(card.label.clone()), json)
}

pub(super) fn decode(body_text: Option<&str>, json: Option<&str>) -> MessageContent {
    let decoded = json.and_then(|raw| {
        let CacheContent::Event(value) = serde_json::from_str(raw).ok()?;
        schedule(value.name, value.start_ts, value.end_ts)
    });
    let label = body_text
        .map(str::to_string)
        .or_else(|| decoded.as_ref().map(|value| event_label(&value.name)))
        .unwrap_or_else(|| "Event".to_string());
    let schedule = decoded.filter(|value| label == event_label(&value.name));
    MessageContent::ReceivedEvent(Box::new(ReceivedEventCard { label, schedule }))
}
