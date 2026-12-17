use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, TimeZone};

pub fn wall_clock(unix_secs: i64) -> NaiveDateTime {
    wall_clock_in(&Local, unix_secs)
}

pub fn wall_clock_in<Tz: TimeZone>(tz: &Tz, unix_secs: i64) -> NaiveDateTime {
    DateTime::from_timestamp(unix_secs, 0)
        .unwrap_or_default()
        .with_timezone(tz)
        .naive_local()
}

/// The instant `day` starts in the local zone.
pub fn day_start(day: NaiveDate) -> i64 {
    day_start_in(&Local, day)
}

pub fn day_start_in<Tz: TimeZone>(tz: &Tz, day: NaiveDate) -> i64 {
    let midnight = day.and_time(NaiveTime::MIN);
    // Daylight saving can skip midnight, and the day then starts an hour in.
    tz.from_local_datetime(&midnight)
        .earliest()
        .or_else(|| {
            tz.from_local_datetime(&(midnight + TimeDelta::hours(1)))
                .earliest()
        })
        .map_or_else(|| midnight.and_utc().timestamp(), |start| start.timestamp())
}

pub fn hour_minute(at: NaiveDateTime) -> String {
    at.format("%H:%M").to_string()
}

fn days_before(at: NaiveDateTime, now: NaiveDateTime) -> i64 {
    now.date().signed_duration_since(at.date()).num_days()
}

fn month_day(at: NaiveDateTime, now: NaiveDateTime) -> String {
    if at.year() == now.year() {
        at.format("%b %-d").to_string()
    } else {
        at.format("%b %-d, %Y").to_string()
    }
}

pub fn chat_list_label(at: NaiveDateTime, now: NaiveDateTime) -> String {
    match days_before(at, now) {
        0 => hour_minute(at),
        1 => "Yesterday".to_string(),
        2..=6 => at.format("%A").to_string(),
        _ => at.format("%d/%m/%Y").to_string(),
    }
}

pub fn date_separator(at: NaiveDateTime, now: NaiveDateTime) -> String {
    match days_before(at, now) {
        0 => "Today".to_string(),
        1 => "Yesterday".to_string(),
        2..=6 => at.format("%A").to_string(),
        _ => month_day(at, now),
    }
}

pub fn compact_label(at: NaiveDateTime, now: NaiveDateTime) -> String {
    match days_before(at, now) {
        0 => hour_minute(at),
        1 => "Yesterday".to_string(),
        _ => month_day(at, now),
    }
}

pub fn last_seen(at: NaiveDateTime, now: NaiveDateTime) -> String {
    let time = hour_minute(at);
    match days_before(at, now) {
        0 => format!("last seen today at {time}"),
        1 => format!("last seen yesterday at {time}"),
        _ => format!("last seen {} at {time}", month_day(at, now)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, MappedLocalTime, Timelike, Utc};

    const DAY: i64 = 86_400;
    const NOW: i64 = 20_000 * DAY + 15 * 3_600 + 30 * 60;

    fn utc(unix_secs: i64) -> NaiveDateTime {
        wall_clock_in(&Utc, unix_secs)
    }

    #[test]
    fn times_and_day_boundaries_follow_the_given_zone() {
        let utc_plus_8 = FixedOffset::east_opt(8 * 3_600).unwrap();
        let late_utc = 20_000 * DAY - 3_600;
        let next_morning_utc = 20_000 * DAY + 2 * 3_600 + 50 * 60;
        let at = wall_clock_in(&utc_plus_8, late_utc);
        let now = wall_clock_in(&utc_plus_8, next_morning_utc);

        assert_eq!(hour_minute(now), "10:50");
        assert_eq!(chat_list_label(at, now), "07:00");
        assert_eq!(date_separator(at, now), "Today");
        assert_eq!(
            date_separator(utc(late_utc), utc(next_morning_utc)),
            "Yesterday"
        );
    }

    /// Two hours behind UTC, with the hour after every midnight missing.
    #[derive(Clone)]
    struct SkipsMidnight;

    impl TimeZone for SkipsMidnight {
        type Offset = FixedOffset;

        fn from_offset(_: &FixedOffset) -> Self {
            Self
        }

        fn offset_from_local_date(&self, _: &NaiveDate) -> MappedLocalTime<FixedOffset> {
            MappedLocalTime::Single(self.offset_from_utc_date(&NaiveDate::default()))
        }

        fn offset_from_local_datetime(
            &self,
            local: &NaiveDateTime,
        ) -> MappedLocalTime<FixedOffset> {
            if local.hour() == 0 {
                return MappedLocalTime::None;
            }
            MappedLocalTime::Single(self.offset_from_utc_datetime(local))
        }

        fn offset_from_utc_date(&self, _: &NaiveDate) -> FixedOffset {
            FixedOffset::west_opt(2 * 3_600).unwrap()
        }

        fn offset_from_utc_datetime(&self, _: &NaiveDateTime) -> FixedOffset {
            self.offset_from_utc_date(&NaiveDate::default())
        }
    }

    #[test]
    fn a_day_without_a_midnight_starts_an_hour_into_it() {
        let day = NaiveDate::from_ymd_opt(2026, 10, 4).unwrap();

        let start = wall_clock_in(&SkipsMidnight, day_start_in(&SkipsMidnight, day));

        assert_eq!(start, day.and_hms_opt(1, 0, 0).unwrap());
    }

    #[test]
    fn labels_cover_today_yesterday_weekday_and_calendar_dates() {
        let now = utc(NOW);

        assert_eq!(chat_list_label(utc(NOW - 3_600), now), "14:30");
        assert_eq!(chat_list_label(utc(NOW - DAY), now), "Yesterday");
        assert_eq!(chat_list_label(utc(NOW - 3 * DAY), now), "Tuesday");
        assert_eq!(chat_list_label(utc(1_704_067_200), now), "01/01/2024");
        assert_eq!(date_separator(utc(0), now), "Jan 1, 1970");
        assert_eq!(compact_label(utc(NOW - 3 * DAY), now), "Oct 1");
        assert_eq!(last_seen(now, now), "last seen today at 15:30");
        assert_eq!(
            last_seen(utc(NOW - DAY), now),
            "last seen yesterday at 15:30"
        );
    }
}
