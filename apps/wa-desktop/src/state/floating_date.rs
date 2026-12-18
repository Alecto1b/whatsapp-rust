use super::AppState;
use crate::timefmt;
use chrono::NaiveDate;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use wacore::time::Instant;

/// WhatsApp Web's `WAWebMessageStickyDateMarker` hides after this long
/// without scrolling.
pub const FLOATING_DATE_IDLE: Duration = Duration::from_millis(3000);
pub const FLOATING_DATE_POLL: Duration = Duration::from_millis(250);

/// A timeline row whose visibility the floating date follows.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TimelineRow {
    Message(Arc<str>),
    DateMarker(NaiveDate),
}

#[derive(Debug, Clone)]
pub enum TimelineAction {
    Shown(TimelineRow),
    Hidden(TimelineRow),
    Tick,
}

/// The rows currently on screen and when the reader last scrolled; the pill
/// shows only while that was less than [`FLOATING_DATE_IDLE`] ago.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FloatingDate {
    in_view: HashSet<TimelineRow>,
    scrolled_at: Option<Instant>,
}

impl FloatingDate {
    pub fn is_counting_down(&self) -> bool {
        self.scrolled_at.is_some()
    }

    fn shows(&self, row: &TimelineRow) -> bool {
        self.in_view.contains(row)
    }
}

impl AppState {
    pub(super) fn handle_timeline_action(&mut self, action: TimelineAction, now: Instant) {
        let FloatingDate {
            in_view,
            scrolled_at,
        } = &self.floating_date;
        self.floating_date = match action {
            TimelineAction::Shown(row) => FloatingDate {
                in_view: in_view.iter().cloned().chain([row]).collect(),
                scrolled_at: *scrolled_at,
            },
            TimelineAction::Hidden(row) => FloatingDate {
                in_view: in_view
                    .iter()
                    .filter(|seen| **seen != row)
                    .cloned()
                    .collect(),
                scrolled_at: *scrolled_at,
            },
            TimelineAction::Tick => FloatingDate {
                in_view: in_view.clone(),
                scrolled_at: scrolled_at
                    .filter(|at| now.saturating_duration_since(*at) < FLOATING_DATE_IDLE),
            },
        };
    }

    pub(super) fn note_timeline_scroll(&mut self, from_bottom: f32, now: Instant) {
        if (from_bottom - self.scrolled_from_bottom).abs() <= f32::EPSILON {
            return;
        }
        self.floating_date = FloatingDate {
            scrolled_at: Some(now),
            ..self.floating_date.clone()
        };
    }

    pub(super) fn forget_timeline_rows(&mut self) {
        self.floating_date = FloatingDate::default();
    }

    pub(super) fn prune_benchmark_timeline_rows(&mut self) {
        let active: HashSet<_> = self
            .messages
            .iter()
            .map(|message| message.id.as_ref())
            .collect();
        self.floating_date.in_view.retain(|row| match row {
            TimelineRow::Message(id) => active.contains(id.as_ref()),
            TimelineRow::DateMarker(_) => false,
        });
    }

    pub(super) fn benchmark_anchor_visible(
        &self,
        chat_id: &crate::model::ChatId,
        message_id: &Arc<str>,
    ) -> bool {
        self.active_chat_id.as_ref() == Some(chat_id)
            && self
                .messages
                .iter()
                .any(|message| message.id == *message_id && message.chat_id == *chat_id)
            && self
                .floating_date
                .shows(&TimelineRow::Message(Arc::clone(message_id)))
    }

    /// The day of the topmost message on screen, unless its own inline date
    /// separator is already in view.
    pub fn floating_date_label(&self) -> Option<String> {
        self.floating_date.scrolled_at?;
        let top = self.messages.iter().find(|message| {
            self.floating_date
                .shows(&TimelineRow::Message(Arc::clone(&message.id)))
        })?;
        let at = timefmt::wall_clock(top.timestamp);
        if self
            .floating_date
            .shows(&TimelineRow::DateMarker(at.date()))
        {
            return None;
        }
        Some(timefmt::date_separator(
            at,
            timefmt::wall_clock(wacore::time::now_secs()),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ThemeMode, UiMessage};
    use crate::state::Message;
    use crate::views::test_support::{demo_state_with, interact};

    fn shown(state: &mut AppState, row: TimelineRow, now: Instant) {
        state.handle_timeline_action(TimelineAction::Shown(row), now);
    }

    #[test]
    fn the_floating_date_names_the_top_message_and_hides_three_seconds_after_scrolling() {
        let mut state = demo_state_with("floating_date", ThemeMode::Dark, true);
        let start = Instant::now();
        let first = state.messages.first().cloned().expect("message");
        let last = state.messages.last().cloned().expect("message");
        let label_of = |timestamp: i64| {
            Some(timefmt::date_separator(
                timefmt::wall_clock(timestamp),
                timefmt::wall_clock(wacore::time::now_secs()),
            ))
        };
        assert_ne!(label_of(first.timestamp), label_of(last.timestamp));
        shown(&mut state, TimelineRow::Message(last.id.clone()), start);
        assert_eq!(state.floating_date_label(), None, "no scroll yet");

        let _ = state.update(Message::TimelineScrolled(500.0));
        assert_eq!(state.floating_date_label(), label_of(last.timestamp));
        shown(&mut state, TimelineRow::Message(first.id.clone()), start);
        let expected = label_of(first.timestamp);
        assert_eq!(state.floating_date_label(), expected);

        let scrolled = state.floating_date.scrolled_at.expect("scroll time");
        state.handle_timeline_action(
            TimelineAction::Tick,
            scrolled + FLOATING_DATE_IDLE - Duration::from_millis(1),
        );
        assert_eq!(state.floating_date_label(), expected);
        state.handle_timeline_action(TimelineAction::Tick, scrolled + FLOATING_DATE_IDLE);
        assert_eq!(state.floating_date_label(), None);
        assert!(!state.floating_date.is_counting_down());
    }

    #[test]
    fn only_the_rows_on_screen_decide_the_floating_date() {
        let mut state = demo_state_with("floating_date_view", ThemeMode::Dark, true);
        let first = state.messages.first().cloned().expect("message");
        let last = state.messages.last().cloned().expect("message");
        let later = (0..30).map(|n| UiMessage {
            id: Arc::from(format!("later-{n}")),
            ..last.clone()
        });
        state.messages = state.messages.iter().cloned().chain(later).collect();
        let _ = state.update(Message::TimelineScrolled(1.0));
        let theme = state.theme();
        interact(&mut state, crate::views::root, |ui| {
            ui.snapshot(&theme).expect("redraw");
        });

        assert!(
            state
                .floating_date
                .shows(&TimelineRow::Message(Arc::from("later-29")))
        );
        assert!(
            !state
                .floating_date
                .shows(&TimelineRow::Message(first.id.clone()))
        );
        let today = timefmt::date_separator(
            timefmt::wall_clock(last.timestamp),
            timefmt::wall_clock(wacore::time::now_secs()),
        );
        assert_eq!(state.floating_date_label(), Some(today));
    }

    #[test]
    fn the_floating_date_steps_aside_for_its_own_inline_separator() {
        let mut state = demo_state_with("floating_date_inline", ThemeMode::Dark, true);
        let now = Instant::now();
        let first = state.messages.first().cloned().expect("message");
        let _ = state.update(Message::TimelineScrolled(500.0));
        shown(&mut state, TimelineRow::Message(first.id.clone()), now);
        assert!(state.floating_date_label().is_some());

        let day = timefmt::wall_clock(first.timestamp).date();
        shown(&mut state, TimelineRow::DateMarker(day), now);
        assert_eq!(state.floating_date_label(), None);

        state.handle_timeline_action(TimelineAction::Hidden(TimelineRow::DateMarker(day)), now);
        assert!(state.floating_date_label().is_some());
    }
}
