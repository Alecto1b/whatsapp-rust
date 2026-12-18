//! Test model for a paginated benchmark-only scroll driver. A real driver
//! must supply the edge ID from a visible widget, not from the loaded page.

use super::fixture::{self, Row};
use crate::model::ACTIVE_MESSAGE_WINDOW_LIMIT;
use std::ops::Range;

const OVERLAP: usize = 40;

#[derive(Clone, Copy)]
enum Toward {
    Oldest,
    Newest,
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    AwaitVisibleEdge,
    Page(Range<usize>),
    ReachedFixtureEdge,
}

struct Traversal<'a> {
    rows: &'a [Row],
    window: Range<usize>,
}

impl<'a> Traversal<'a> {
    fn at_newest(rows: &'a [Row]) -> Self {
        Self {
            rows,
            window: rows.len().saturating_sub(ACTIVE_MESSAGE_WINDOW_LIMIT)..rows.len(),
        }
    }

    fn observe(&mut self, toward: Toward, observed_edge: &str) -> Step {
        let expected = match toward {
            Toward::Oldest => self.rows[self.window.clone()].first(),
            Toward::Newest => self.rows[self.window.clone()].last(),
        };
        if expected.is_none_or(|row| row.id != observed_edge) {
            return Step::AwaitVisibleEdge;
        }

        let stride = ACTIVE_MESSAGE_WINDOW_LIMIT - OVERLAP;
        let end_start = self.rows.len().saturating_sub(ACTIVE_MESSAGE_WINDOW_LIMIT);
        let start = match toward {
            Toward::Oldest => self.window.start.saturating_sub(stride),
            Toward::Newest => (self.window.start + stride).min(end_start),
        };
        if start == self.window.start {
            return Step::ReachedFixtureEdge;
        }
        self.window = start..(start + ACTIVE_MESSAGE_WINDOW_LIMIT).min(self.rows.len());
        Step::Page(self.window.clone())
    }
}

#[test]
fn four_sweeps_preserve_overlap_and_reach_both_fixture_anchors() {
    let chats = fixture::core_chats();
    let rows = &chats[0].rows;
    let mut scroll = Traversal::at_newest(rows);

    for (toward, anchor) in [
        (Toward::Oldest, "bench-photo-000"),
        (Toward::Newest, "bench-last"),
        (Toward::Oldest, "bench-photo-000"),
        (Toward::Newest, "bench-last"),
    ] {
        let mut reached = false;
        for _ in 0..rows.len() {
            let before = scroll.window.clone();
            // Model a widget showing the appropriate edge of this page.
            let index = match toward {
                Toward::Oldest => before.start,
                Toward::Newest => before.end - 1,
            };
            match scroll.observe(toward, &rows[index].id) {
                Step::Page(next) => {
                    assert!(next.len() <= ACTIVE_MESSAGE_WINDOW_LIMIT);
                    assert!(before.end.min(next.end) - before.start.max(next.start) >= OVERLAP);
                }
                Step::ReachedFixtureEdge => {
                    assert_eq!(rows[index].id, anchor);
                    reached = true;
                    break;
                }
                Step::AwaitVisibleEdge => panic!("the simulated widget showed the page edge"),
            }
        }
        assert!(reached);
    }
}

#[test]
fn unseen_or_stale_reports_cannot_advance_the_page() {
    let chats = fixture::core_chats();
    let mut scroll = Traversal::at_newest(&chats[0].rows);
    let start = scroll.window.clone();

    for unexpected in ["", "bench-photo-000", "bench-last"] {
        assert_eq!(
            scroll.observe(Toward::Oldest, unexpected),
            Step::AwaitVisibleEdge
        );
        assert_eq!(scroll.window, start);
    }

    let former_edge = &chats[0].rows[start.start].id;
    assert!(matches!(
        scroll.observe(Toward::Oldest, former_edge),
        Step::Page(_)
    ));
    let next = scroll.window.clone();
    assert_eq!(
        scroll.observe(Toward::Oldest, former_edge),
        Step::AwaitVisibleEdge
    );
    assert_eq!(scroll.window, next);
}

#[test]
fn empty_and_short_transcripts_do_not_request_more_pages() {
    let mut empty = Traversal::at_newest(&[]);
    assert_eq!(empty.observe(Toward::Oldest, ""), Step::AwaitVisibleEdge);

    let chats = fixture::core_chats();
    let rows = &chats[1].rows;
    let mut short = Traversal::at_newest(rows);
    assert_eq!(
        short.observe(Toward::Oldest, &rows.first().unwrap().id),
        Step::ReachedFixtureEdge
    );
    assert_eq!(
        short.observe(Toward::Newest, &rows.last().unwrap().id),
        Step::ReachedFixtureEdge
    );
}
