use chrono::{DateTime, FixedOffset, Utc};
use iced::event::Status;
use iced::keyboard::key::Named;
use iced_test::Simulator;

use super::{schedule_labels, view, view_in};

const START: i64 = 1_797_780_600;
const END: i64 = 1_797_784_200;
const TITLE: &str = "Fictional study session";

fn simulator(
    zone: &impl chrono::TimeZone,
    start: Option<i64>,
    end: Option<i64>,
) -> Simulator<'static, ()> {
    Simulator::with_size(
        iced::Settings::default(),
        (272.0, 152.0),
        view_in(zone, TITLE, start, end),
    )
}

#[test]
fn received_event_crosses_midnight_only_in_the_viewer_zone() {
    let plus_eight = FixedOffset::east_opt(8 * 3600).unwrap();
    let mut utc = simulator(&Utc, Some(START), Some(END));
    for label in [
        "Event: Fictional study session",
        "Local time",
        "Starts: Dec 20, 2026 at 15:30",
        "Ends: Dec 20, 2026 at 16:30",
    ] {
        assert!(utc.find(label).is_ok(), "missing UTC label: {label}");
    }
    assert!(utc.find("Ends: Dec 21, 2026 at 00:30").is_err());

    let mut local = simulator(&plus_eight, Some(START), Some(END));
    assert!(local.find("Starts: Dec 20, 2026 at 23:30").is_ok());
    assert!(local.find("Ends: Dec 21, 2026 at 00:30").is_ok());
    assert!(local.find("Ends: Dec 20, 2026 at 16:30").is_err());
    assert!(local.click("Starts: Dec 20, 2026 at 23:30").is_ok());
    assert!(local.click("Ends: Dec 21, 2026 at 00:30").is_ok());
    assert_eq!(local.tap_key(Named::Enter), Status::Ignored);
    assert_eq!(local.into_messages().count(), 0);
}

#[test]
fn received_event_invalid_start_has_no_epoch_or_unpaired_end() {
    let plus_eight = FixedOffset::east_opt(8 * 3600).unwrap();
    for bad_start in [
        None,
        Some(0),
        Some(-1),
        Some(i64::MAX),
        Some(DateTime::<Utc>::MAX_UTC.timestamp()),
    ] {
        let mut ui = simulator(&plus_eight, bad_start, Some(END));
        assert!(ui.find("Event: Fictional study session").is_ok());
        assert!(ui.find("Schedule unavailable").is_ok(), "{bad_start:?}");
        assert!(ui.find("Local time").is_err());
        assert!(ui.find("Starts: Jan 1, 1970 at 08:00").is_err());
        assert!(ui.find("Ends: Dec 21, 2026 at 00:30").is_err());
    }
}

#[test]
fn received_event_missing_or_invalid_end_keeps_the_real_start_only() {
    let plus_eight = FixedOffset::east_opt(8 * 3600).unwrap();
    for bad_end in [
        None,
        Some(0),
        Some(START - 1),
        Some(START),
        Some(i64::MAX),
        Some(DateTime::<Utc>::MAX_UTC.timestamp()),
    ] {
        let labels = schedule_labels(&plus_eight, Some(START), bad_end).expect("valid start");
        assert!(labels.end.is_none(), "{bad_end:?}");
        let mut ui = simulator(&plus_eight, Some(START), bad_end);
        assert!(ui.find("Starts: Dec 20, 2026 at 23:30").is_ok());
        assert!(ui.find("Schedule unavailable").is_err());
        assert!(ui.find("Ends: Dec 21, 2026 at 00:30").is_err());
    }
}

#[test]
fn received_event_title_is_plain_read_only_text() {
    let name = "Fictional link https://example.invalid";
    let mut ui = Simulator::with_size(
        iced::Settings::default(),
        (272.0, 152.0),
        view::<()>(name, None, None),
    );
    assert!(
        ui.click("Event: Fictional link https://example.invalid")
            .is_ok()
    );
    assert_eq!(ui.tap_key(Named::Enter), Status::Ignored);
    assert_eq!(ui.tap_key(Named::Space), Status::Ignored);
    assert_eq!(ui.into_messages().count(), 0);
}
