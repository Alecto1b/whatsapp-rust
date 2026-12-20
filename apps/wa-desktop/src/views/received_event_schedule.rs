//! Read-only schedule for an already-received event. No event actions are emitted.

use chrono::{DateTime, FixedOffset, Local, Offset, TimeZone};
use iced::{
    Element,
    widget::{column, text},
};

pub(super) fn view<Message: 'static>(
    name: &str,
    start_secs: Option<i64>,
    end_secs: Option<i64>,
) -> Element<'static, Message> {
    view_in(&Local, name, start_secs, end_secs)
}

struct ScheduleLabels {
    start: String,
    end: Option<String>,
}

fn viewer_time<Tz: TimeZone>(zone: &Tz, unix_secs: i64) -> Option<DateTime<FixedOffset>> {
    let utc = DateTime::from_timestamp(unix_secs, 0)?;
    let offset = zone.offset_from_utc_datetime(&utc.naive_utc()).fix();
    // Formatting an otherwise valid UTC value can still overflow near the
    // edge of Chrono's representable range after applying the viewer's offset.
    utc.naive_utc().checked_add_offset(offset)?;
    Some(utc.with_timezone(&offset))
}

fn schedule_labels<Tz: TimeZone>(
    zone: &Tz,
    start_secs: Option<i64>,
    end_secs: Option<i64>,
) -> Option<ScheduleLabels> {
    const DATE_TIME: &str = "%b %-d, %Y at %H:%M";

    let start_secs = start_secs.filter(|&secs| secs > 0)?;
    let start = viewer_time(zone, start_secs)?;
    let end = end_secs
        .filter(|&secs| secs > start_secs)
        .and_then(|secs| viewer_time(zone, secs))
        .map(|at| format!("Ends: {}", at.format(DATE_TIME)));
    Some(ScheduleLabels {
        start: format!("Starts: {}", start.format(DATE_TIME)),
        end,
    })
}

fn view_in<Tz: TimeZone, Message: 'static>(
    zone: &Tz,
    name: &str,
    start_secs: Option<i64>,
    end_secs: Option<i64>,
) -> Element<'static, Message> {
    let title = if name.trim().is_empty() {
        "Event".to_owned()
    } else {
        format!("Event: {name}")
    };
    let mut body = column![text(title).size(14)].spacing(3);
    if let Some(schedule) = schedule_labels(zone, start_secs, end_secs) {
        body = body
            .push(text("Local time").size(12))
            .push(text(schedule.start).size(14));
        if let Some(end) = schedule.end {
            body = body.push(text(end).size(14));
        }
    } else {
        body = body.push(text("Schedule unavailable").size(14));
    }
    body.into()
}

#[cfg(test)]
mod tests;
