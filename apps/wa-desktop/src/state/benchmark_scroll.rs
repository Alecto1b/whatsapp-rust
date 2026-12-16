//! Offline benchmark page turns. Selectors measure the same retained row
//! before and after replacing the bounded page; an old callback cannot unlock
//! a newer turn.

use super::{AppState, Message, TIMELINE_ID};
use crate::model::ChatId;
use iced::widget::operation::{self, AbsoluteOffset};
use iced::widget::{Id, selector};
use iced::{Rectangle, Task};
use std::sync::Arc;
use std::time::Duration;
use wacore::time::Instant;

pub const BENCHMARK_SCROLL_ANCHOR_ID: &str = "benchmark-scroll-anchor";
const POSITION_TOLERANCE: f32 = 1.0;

#[derive(Debug, Clone)]
pub struct MeasureTicket(Arc<()>);

#[derive(Debug, Clone, Copy)]
pub struct AnchorLayout {
    pub row: Rectangle,
    pub viewport: Rectangle,
    pub content: Rectangle,
    pub from_top: f32,
}

impl AnchorLayout {
    fn viewport_y(self) -> f32 {
        self.row.y - self.content.y - self.from_top
    }

    fn visible(self) -> bool {
        let top = self.viewport_y();
        top.is_finite() && top < self.viewport.height && top + self.row.height > 0.0
    }

    fn restore(self, viewport_y: f32) -> Option<f32> {
        let max_scroll = self.content.height - self.viewport.height;
        let wanted = self.row.y - self.content.y - viewport_y;
        if !wanted.is_finite() || !max_scroll.is_finite() {
            return None;
        }
        let max_scroll = max_scroll.max(0.0);
        let clamped = wanted.clamp(0.0, max_scroll);
        ((clamped - wanted).abs() <= POSITION_TOLERANCE).then_some(max_scroll - clamped)
    }
}

#[derive(Debug, Clone)]
pub enum ScrollAction {
    Measured(MeasureTicket, Option<AnchorLayout>),
    Repositioned(MeasureTicket),
}

#[derive(Debug, Clone, Copy)]
enum Phase {
    Before,
    After { viewport_y: f32 },
    Repositioning { viewport_y: f32 },
    Verify { viewport_y: f32 },
}

pub(super) struct PageTurn {
    chat_id: ChatId,
    anchor: Arc<str>,
    sweep: u128,
    phase: Phase,
    ticket: Option<MeasureTicket>,
}

fn measure(ticket: MeasureTicket) -> Task<Message> {
    selector::find(Id::new(BENCHMARK_SCROLL_ANCHOR_ID)).then(move |row| {
        let ticket = ticket.clone();
        selector::find(Id::new(TIMELINE_ID)).map(move |timeline| {
            let layout = row.as_ref().and_then(|row| match &timeline {
                Some(selector::Target::Scrollable {
                    bounds,
                    content_bounds,
                    translation,
                    ..
                }) => Some(AnchorLayout {
                    row: row.bounds(),
                    viewport: *bounds,
                    content: *content_bounds,
                    from_top: translation.y,
                }),
                _ => None,
            });
            Message::BenchmarkScroll(ScrollAction::Measured(ticket.clone(), layout))
        })
    })
}

impl AppState {
    fn benchmark_sweep(&self, now: Instant) -> Option<(&ChatId, u128)> {
        let churn = self.benchmark_churn.as_ref()?;
        if churn.completed != 0 || self.active_chat_id.as_ref() != Some(&churn.initial_chat) {
            return None;
        }
        let plan = crate::benchmark::Plan::ZEUS;
        let elapsed = now.saturating_duration_since(churn.epoch);
        let since_start = elapsed.checked_sub(Duration::from_millis(plan.phases[1].from_ms))?;
        let span = u128::from(plan.sweep_ms + plan.sweep_pause_ms);
        let millis = since_start.as_millis();
        let sweep = millis / span;
        (sweep < u128::from(plan.scroll_sweeps) && millis % span < u128::from(plan.sweep_ms))
            .then_some((&churn.initial_chat, sweep))
    }

    pub(super) fn queue_benchmark_page_turn(&mut self, anchor: Arc<str>, now: Instant) {
        if self.benchmark_scroll_unverified || self.benchmark_page_turn.is_some() {
            return;
        }
        let Some((chat_id, sweep)) = self.benchmark_sweep(now) else {
            return;
        };
        if !self.benchmark_anchor_visible(chat_id, &anchor) {
            return;
        }
        let row = if sweep.is_multiple_of(2) {
            self.messages.first()
        } else {
            self.messages.last()
        };
        if row.is_none_or(|message| message.id != anchor) {
            return;
        }
        self.benchmark_page_turn = Some(PageTurn {
            chat_id: chat_id.clone(),
            anchor,
            sweep,
            phase: Phase::Before,
            ticket: None,
        });
    }

    pub fn benchmark_page_anchor(&self, message_id: &str) -> bool {
        self.benchmark_page_turn.as_ref().is_some_and(|turn| {
            self.active_chat_id.as_ref() == Some(&turn.chat_id)
                && turn.anchor.as_ref() == message_id
        })
    }

    pub(super) fn take_benchmark_page_measure(&mut self) -> Option<Task<Message>> {
        let turn = self.benchmark_page_turn.as_mut()?;
        if turn.ticket.is_some() {
            return None;
        }
        let ticket = MeasureTicket(Arc::new(()));
        turn.ticket = Some(ticket.clone());
        Some(measure(ticket))
    }

    pub(super) fn benchmark_scroll_action(
        &mut self,
        action: ScrollAction,
        now: Instant,
    ) -> Task<Message> {
        let (ticket, measurement) = match action {
            ScrollAction::Measured(ticket, layout) => (ticket, Some(layout)),
            ScrollAction::Repositioned(ticket) => (ticket, None),
        };
        let Some(mut turn) = self.benchmark_page_turn.take() else {
            return Task::none();
        };
        if !turn
            .ticket
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(&active.0, &ticket.0))
        {
            self.benchmark_page_turn = Some(turn);
            return Task::none();
        }
        let page_replaced = !matches!(turn.phase, Phase::Before);
        if self.benchmark_sweep(now) != Some((&turn.chat_id, turn.sweep)) {
            self.benchmark_scroll_unverified |= page_replaced;
            return Task::none();
        }

        match (turn.phase, measurement) {
            (Phase::Before, Some(Some(layout))) if layout.visible() => {
                let Some((page, has_older)) = self.demo_store.as_ref().and_then(|store| {
                    store.benchmark_adjacent_page(
                        &turn.chat_id,
                        &self.messages,
                        &turn.anchor,
                        turn.sweep.is_multiple_of(2),
                    )
                }) else {
                    return Task::none();
                };
                let loaded = self
                    .with_chat_window(|win| win.load_page(&turn.chat_id, page, has_older, false));
                if !loaded {
                    return Task::none();
                }
                self.prune_benchmark_timeline_rows();
                self.refresh_local_memory_stats();
                turn.phase = Phase::After {
                    viewport_y: layout.viewport_y(),
                };
                turn.ticket = None;
                self.benchmark_page_turn = Some(turn);
                Task::none()
            }
            (Phase::After { viewport_y }, Some(Some(layout))) => {
                let Some(offset) = layout.restore(viewport_y) else {
                    self.benchmark_scroll_unverified = true;
                    log::warn!("Offline benchmark could not preserve the paging anchor position");
                    return Task::none();
                };
                turn.phase = Phase::Repositioning { viewport_y };
                self.benchmark_page_turn = Some(turn);
                operation::scroll_to(
                    TIMELINE_ID,
                    AbsoluteOffset {
                        x: None,
                        y: Some(offset),
                    },
                )
                .chain(Task::done(Message::BenchmarkScroll(
                    ScrollAction::Repositioned(ticket),
                )))
            }
            (Phase::Repositioning { viewport_y }, None) => {
                turn.phase = Phase::Verify { viewport_y };
                turn.ticket = None;
                self.benchmark_page_turn = Some(turn);
                Task::none()
            }
            (Phase::Verify { viewport_y }, Some(Some(layout))) => {
                if !layout.visible()
                    || (layout.viewport_y() - viewport_y).abs() > POSITION_TOLERANCE
                {
                    self.benchmark_scroll_unverified = true;
                    log::warn!("Offline benchmark paging did not confirm the restored position");
                }
                Task::none()
            }
            _ => {
                self.benchmark_scroll_unverified |= page_replaced;
                log::warn!("Offline benchmark paging did not confirm the retained row");
                Task::none()
            }
        }
    }
    #[cfg(test)]
    pub(super) fn complete_benchmark_page_turn_for_test(&mut self, now: Instant) {
        use iced::{Point, Size};

        let layout = AnchorLayout {
            row: Rectangle::new(Point::new(0.0, 420.0), Size::new(120.0, 40.0)),
            viewport: Rectangle::new(Point::ORIGIN, Size::new(300.0, 200.0)),
            content: Rectangle::new(Point::ORIGIN, Size::new(300.0, 1000.0)),
            from_top: 400.0,
        };
        assert!(self.take_benchmark_page_measure().is_some());
        let before = self
            .benchmark_page_turn
            .as_ref()
            .unwrap()
            .ticket
            .clone()
            .unwrap();
        let _ =
            self.benchmark_scroll_action(ScrollAction::Measured(before.clone(), Some(layout)), now);

        assert!(self.take_benchmark_page_measure().is_some());
        let after = self
            .benchmark_page_turn
            .as_ref()
            .unwrap()
            .ticket
            .clone()
            .unwrap();
        let _ = self.benchmark_scroll_action(ScrollAction::Repositioned(before), now);
        assert!(matches!(
            self.benchmark_page_turn.as_ref().unwrap().phase,
            Phase::After { .. }
        ));
        let _ =
            self.benchmark_scroll_action(ScrollAction::Measured(after.clone(), Some(layout)), now);
        let _ = self.benchmark_scroll_action(ScrollAction::Repositioned(after), now);

        assert!(self.take_benchmark_page_measure().is_some());
        let verify = self
            .benchmark_page_turn
            .as_ref()
            .unwrap()
            .ticket
            .clone()
            .unwrap();
        let _ = self.benchmark_scroll_action(ScrollAction::Measured(verify, Some(layout)), now);
        assert!(self.benchmark_page_turn.is_none());
        assert!(!self.benchmark_scroll_unverified);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restoring_keeps_the_rows_viewport_offset_and_rejects_clamping() {
        let layout = AnchorLayout {
            row: Rectangle::new(iced::Point::new(0.0, 420.0), iced::Size::new(120.0, 40.0)),
            viewport: Rectangle::new(iced::Point::ORIGIN, iced::Size::new(300.0, 200.0)),
            content: Rectangle::new(iced::Point::ORIGIN, iced::Size::new(300.0, 1000.0)),
            from_top: 400.0,
        };
        assert!(layout.visible());
        assert_eq!(layout.viewport_y(), 20.0);
        assert_eq!(layout.restore(20.0), Some(400.0));
        assert_eq!(layout.restore(-500.0), None);
        assert_eq!(layout.restore(f32::NAN), None);
    }
}
