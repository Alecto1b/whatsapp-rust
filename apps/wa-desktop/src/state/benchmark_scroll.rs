//! Offline benchmark page turns. Selectors measure the same retained row
//! before and after replacing the bounded page; an old callback cannot unlock
//! a newer turn.

use super::{AppState, Message, TIMELINE_ID};
use crate::benchmark::{SETTLE_CHECK, SWEEP_CHECKS};
use crate::model::ChatId;
use iced::widget::operation::{self, AbsoluteOffset};
use iced::widget::{Id, selector};
use iced::{Rectangle, Subscription, Task};
use std::sync::Arc;
use std::time::Duration;
use wacore::time::Instant;

pub const BENCHMARK_SCROLL_ANCHOR_ID: &str = "benchmark-scroll-anchor";
const POSITION_TOLERANCE: f32 = 1.0;
const DRIVE_TICK: Duration = Duration::from_millis(16);
const PAGE_HINT_RETRY_DELAY: Duration = Duration::from_millis(96);
const TICK_GAP_DIAGNOSTIC_THRESHOLD: Duration = Duration::from_millis(24);
const SETTLE_CHECK_LEAD_MS: u64 = 1_000;

#[derive(Debug, Default)]
pub(super) struct ScrollDriver {
    last_tick: Option<Instant>,
    rejected_page_hint_at: Option<Instant>,
    settled: bool,
    checked_sweeps: u64,
    diagnostics: SweepDiagnostics,
}

// Aggregate only; avoid per-frame logging on the timed path. Requested
// distance is not viewport displacement, and a tick is not a presented frame.
#[derive(Debug, Default, Clone, Copy)]
struct SweepDiagnostics {
    ticks: u64,
    gaps_above_24ms: u64,
    longest_gap: Duration,
    scroll_commands: u64,
    requested_points: f64,
    page_wait_ticks: u64,
    rejected_page_hints: u64,
    restored_pages: u64,
}

impl SweepDiagnostics {
    fn observe_tick(&mut self, gap: Option<Duration>) {
        self.ticks += 1;
        if let Some(gap) = gap {
            self.gaps_above_24ms += u64::from(gap > TICK_GAP_DIAGNOSTIC_THRESHOLD);
            self.longest_gap = self.longest_gap.max(gap);
        }
    }

    fn observe_command(&mut self, delta: f32) {
        self.scroll_commands += 1;
        self.requested_points += f64::from(delta.abs());
    }
}

#[derive(Debug, PartialEq)]
enum DriveCue {
    Idle,
    Missed,
    Settle,
    Move { sweep: u64, delta: f32 },
    Check { sweep: u64 },
}

fn drive_cue(driver: &mut ScrollDriver, elapsed: Duration, now: Instant) -> DriveCue {
    let plan = crate::benchmark::Plan::ZEUS;
    let elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
    let start = plan.phases[1].from_ms;
    let span = plan.sweep_ms + plan.sweep_pause_ms;
    let last_tick = driver.last_tick.replace(now);
    if !driver.settled {
        return if elapsed_ms < start - SETTLE_CHECK_LEAD_MS {
            DriveCue::Idle
        } else if elapsed_ms < start {
            DriveCue::Settle
        } else {
            DriveCue::Missed
        };
    }
    if elapsed_ms < start || driver.checked_sweeps == plan.scroll_sweeps {
        return DriveCue::Idle;
    }
    let sweep = driver.checked_sweeps;
    let since_start = elapsed_ms - start;
    let phase_start = sweep * span;
    if since_start < phase_start {
        return DriveCue::Idle;
    }
    let phase_ms = since_start - phase_start;
    if phase_ms >= span {
        return DriveCue::Missed;
    }
    if phase_ms >= plan.sweep_ms + plan.sweep_pause_ms / 2 {
        return DriveCue::Check { sweep };
    }
    let Some(last_tick) = last_tick else {
        return DriveCue::Idle;
    };
    // The reference integrates only elapsed time overlapping this sweep.
    // Do not shorten late in-phase ticks, or replay time from an earlier
    // phase after the visibility check. Retain the pause to render the result.
    let from = Duration::from_millis(start + phase_start);
    let until = from + Duration::from_millis(plan.sweep_ms);
    let previous = elapsed.saturating_sub(now.saturating_duration_since(last_tick));
    let overlap = elapsed.min(until).saturating_sub(previous.max(from));
    if overlap.is_zero() {
        return DriveCue::Idle;
    }
    let distance = plan.scroll_points_per_second as f32 * overlap.as_secs_f32();
    DriveCue::Move {
        sweep,
        delta: if sweep.is_multiple_of(2) {
            distance
        } else {
            -distance
        },
    }
}

fn fixture_anchor(sweep: u64) -> Arc<str> {
    Arc::from(if sweep.is_multiple_of(2) {
        "bench-photo-000"
    } else {
        "bench-last"
    })
}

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
    pub(super) fn benchmark_scroll_ticks(&self) -> Option<Subscription<Message>> {
        let driver = self.benchmark_scroll_driver.as_ref()?;
        (!self.benchmark_scroll_unverified
            && driver.checked_sweeps < crate::benchmark::Plan::ZEUS.scroll_sweeps)
            .then(|| iced::time::every(DRIVE_TICK).map(|_| Message::BenchmarkScrollTick))
    }

    pub(super) fn benchmark_scroll_driver_complete(&self) -> bool {
        self.benchmark_scroll_driver.as_ref().is_none_or(|driver| {
            driver.settled && driver.checked_sweeps == crate::benchmark::Plan::ZEUS.scroll_sweeps
        })
    }

    pub(super) fn tick_benchmark_scroll(&mut self, now: Instant) -> Task<Message> {
        if self.benchmark_scroll_unverified {
            return Task::none();
        }
        let (Some(churn), Some(driver)) =
            (&self.benchmark_churn, &mut self.benchmark_scroll_driver)
        else {
            return Task::none();
        };
        if churn.completed != 0 {
            return Task::none();
        }
        let chat_id = churn.initial_chat.clone();
        let elapsed = now.saturating_duration_since(churn.epoch);
        let tick_gap = driver
            .last_tick
            .map(|last| now.saturating_duration_since(last));
        driver.diagnostics.observe_tick(tick_gap);
        let cue = drive_cue(driver, elapsed, now);
        match cue {
            DriveCue::Idle => Task::none(),
            DriveCue::Move { sweep, delta } => {
                if self.benchmark_page_turn.is_some() {
                    if let Some(driver) = &mut self.benchmark_scroll_driver {
                        driver.diagnostics.page_wait_ticks += 1;
                    }
                    return Task::none();
                }
                if self.benchmark_anchor_visible(&chat_id, &fixture_anchor(sweep))
                    || self.active_chat_id.as_ref() != Some(&chat_id)
                {
                    return Task::none();
                }

                let edge = if sweep.is_multiple_of(2) {
                    self.messages.first()
                } else {
                    self.messages.last()
                };
                if let Some(edge) = edge.map(|message| Arc::clone(&message.id)) {
                    // This only rechecks cached sensor visibility, not membership.
                    // The before selector must still confirm the position is on-screen.
                    self.queue_benchmark_page_turn(edge, now);
                }
                if self.benchmark_page_turn.is_some() {
                    return Task::none();
                }
                if let Some(driver) = &mut self.benchmark_scroll_driver {
                    driver.diagnostics.observe_command(delta);
                }
                // Iced's bottom-anchored offset increases toward the oldest row.
                operation::scroll_by(TIMELINE_ID, AbsoluteOffset { x: 0.0, y: delta })
            }
            DriveCue::Settle | DriveCue::Check { .. } => {
                let anchor = match cue {
                    DriveCue::Settle => Arc::from("bench-last"),
                    DriveCue::Check { sweep } => fixture_anchor(sweep),
                    _ => unreachable!(),
                };
                let pending_turn = self.benchmark_page_turn.is_some();
                let visible = self.benchmark_anchor_visible(&chat_id, &anchor);
                let first = self.messages.first().map(|row| row.id.as_ref());
                let last = self.messages.last().map(|row| row.id.as_ref());
                let diagnostics = self
                    .benchmark_scroll_driver
                    .as_ref()
                    .map(|driver| driver.diagnostics);
                if pending_turn || !visible {
                    self.benchmark_scroll_unverified = true;
                    log::warn!(
                        "Adapted offline scroll {cue:?} failed: anchor={anchor}, visible={visible}, page_pending={pending_turn}, rows={first:?}..{last:?}, elapsed={elapsed:?}, diagnostics={diagnostics:?}",
                    );
                } else if let Some(driver) = &mut self.benchmark_scroll_driver {
                    log::info!(
                        "Adapted offline scroll observed {anchor} at {cue:?}: elapsed={elapsed:?}, diagnostics={diagnostics:?}"
                    );
                    driver.diagnostics = SweepDiagnostics::default();
                    driver.rejected_page_hint_at = None;
                    match cue {
                        DriveCue::Settle => driver.settled = true,
                        DriveCue::Check { .. } => driver.checked_sweeps += 1,
                        _ => unreachable!(),
                    }
                    let name = match cue {
                        DriveCue::Settle => SETTLE_CHECK,
                        DriveCue::Check { sweep } => SWEEP_CHECKS[sweep as usize],
                        _ => unreachable!(),
                    };
                    if !self.record_benchmark_check(name, now) {
                        return iced::exit();
                    }
                }
                Task::none()
            }
            DriveCue::Missed => {
                self.benchmark_scroll_unverified = true;
                let diagnostics = self
                    .benchmark_scroll_driver
                    .as_ref()
                    .map(|driver| driver.diagnostics);
                log::warn!(
                    "Adapted offline scroll missed a scheduled viewport check: elapsed={elapsed:?}, tick_gap={tick_gap:?}, diagnostics={diagnostics:?}"
                );
                Task::none()
            }
        }
    }

    fn reject_benchmark_page_hint(&mut self, now: Instant) {
        if let Some(driver) = &mut self.benchmark_scroll_driver {
            // A visibility event and a selector may see different layouts.
            // Give normal scroll steps time to move the viewport instead of
            // using the same cached hint to block every following tick.
            driver.rejected_page_hint_at = Some(now);
            driver.diagnostics.rejected_page_hints += 1;
        }
    }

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
        if self.benchmark_scroll_unverified
            || self.benchmark_page_turn.is_some()
            || self
                .benchmark_scroll_driver
                .as_ref()
                .and_then(|driver| driver.rejected_page_hint_at)
                .is_some_and(|at| now.saturating_duration_since(at) < PAGE_HINT_RETRY_DELAY)
        {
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
        let Some(row) = row.filter(|message| message.id == anchor) else {
            return;
        };
        let Some(all) = self
            .demo_store
            .as_ref()
            .and_then(|store| store.messages_by_chat.get(chat_id))
        else {
            return;
        };
        let terminal = if sweep.is_multiple_of(2) {
            all.first()
        } else {
            all.last()
        };
        if terminal.is_none_or(|message| message.id == row.id) {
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
            (Phase::Before, observed) => {
                self.reject_benchmark_page_hint(now);
                log::debug!(
                    "Offline benchmark rejected paging hint: anchor={}, sweep={}, measurement={observed:?}",
                    turn.anchor,
                    turn.sweep
                );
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
                } else if let Some(driver) = &mut self.benchmark_scroll_driver {
                    driver.diagnostics.restored_pages += 1;
                }
                Task::none()
            }
            _ => {
                self.benchmark_scroll_unverified = true;
                log::warn!(
                    "Offline benchmark paging lost the retained row: anchor={}, sweep={}, phase={:?}",
                    turn.anchor,
                    turn.sweep,
                    turn.phase
                );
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
    fn diagnostic_totals_distinguish_timer_gaps_from_requested_scroll() {
        let mut stats = SweepDiagnostics::default();
        stats.observe_tick(None);
        stats.observe_tick(Some(TICK_GAP_DIAGNOSTIC_THRESHOLD));
        stats.observe_tick(Some(Duration::from_millis(75)));
        stats.observe_command(16.0);
        stats.observe_command(-4.0);

        assert_eq!(stats.ticks, 3);
        assert_eq!(stats.gaps_above_24ms, 1);
        assert_eq!(stats.longest_gap, Duration::from_millis(75));
        assert_eq!(stats.scroll_commands, 2);
        assert!((stats.requested_points - 20.0).abs() < f64::EPSILON);
        assert_eq!(stats.page_wait_ticks, 0);
        assert_eq!(stats.restored_pages, 0);
    }

    #[test]
    fn adapted_driver_integrates_each_sweep_without_replaying_a_missed_check() {
        let epoch = Instant::now();
        let mut driver = ScrollDriver::default();
        let decide = |driver: &mut ScrollDriver, ms| {
            let elapsed = Duration::from_millis(ms);
            drive_cue(driver, elapsed, epoch + elapsed)
        };
        assert_eq!(decide(&mut driver, 8_999), DriveCue::Idle);
        assert_eq!(decide(&mut driver, 9_000), DriveCue::Settle);
        driver.settled = true;

        for sweep in 0..4 {
            let start = 10_000 + sweep * 8_500;
            assert_eq!(decide(&mut driver, start), DriveCue::Idle);
            let DriveCue::Move {
                sweep: observed,
                delta,
            } = decide(&mut driver, start + 100)
            else {
                panic!("expected scroll step");
            };
            assert_eq!(observed, sweep);
            assert_eq!(delta.is_sign_positive(), sweep.is_multiple_of(2));
            assert!((delta.abs() - 2_160.0).abs() < 0.001);

            let _ = decide(&mut driver, start + 7_925);
            let DriveCue::Move { delta, .. } = decide(&mut driver, start + 8_075) else {
                panic!("expected only the remainder of the active sweep");
            };
            assert!((delta.abs() - 1_620.0).abs() < 0.001);
            assert_eq!(decide(&mut driver, start + 8_249), DriveCue::Idle);
            assert_eq!(
                decide(&mut driver, start + 8_250),
                DriveCue::Check { sweep }
            );
            driver.checked_sweeps += 1;
        }
        assert_eq!(decide(&mut driver, 44_000), DriveCue::Idle);

        let mut stalled = ScrollDriver {
            settled: true,
            ..ScrollDriver::default()
        };
        assert_eq!(decide(&mut stalled, 10_000), DriveCue::Idle);
        assert_eq!(decide(&mut stalled, 18_500), DriveCue::Missed);
    }

    #[test]
    fn first_sweep_does_not_count_time_before_its_start() {
        let epoch = Instant::now();
        let mut driver = ScrollDriver {
            settled: true,
            ..ScrollDriver::default()
        };
        let elapsed = Duration::from_millis(9_900);
        assert_eq!(
            drive_cue(&mut driver, elapsed, epoch + elapsed),
            DriveCue::Idle
        );
        let elapsed = Duration::from_millis(10_100);
        let DriveCue::Move { sweep: 0, delta } = drive_cue(&mut driver, elapsed, epoch + elapsed)
        else {
            panic!("expected a clipped interval in the first sweep");
        };
        assert!((delta - 2_160.0).abs() < 0.001);
    }

    #[test]
    fn settling_requires_a_visible_widget_not_just_the_latest_loaded_message() {
        use super::super::BenchmarkChurn;
        use crate::state::demo_seed;
        use crate::state::floating_date::{TimelineAction, TimelineRow};

        let dataset = demo_seed::build_demo_dataset();
        let initial_chat = dataset.initial_active_chat.clone();
        let cache = std::path::Path::new("disposable-benchmark-cache");
        let mut state = AppState::boot_benchmark_dataset(cache, dataset, 0);
        state
            .complete_benchmark_first_redraw(Vec::new(), initial_chat.clone())
            .unwrap();
        let anchor = Arc::from("bench-last");
        state.messages.last_mut().unwrap().id = Arc::clone(&anchor);
        let epoch = Instant::now();
        state.benchmark_churn = Some(BenchmarkChurn {
            epoch,
            initial_chat,
            initial_anchor: Arc::clone(&anchor),
            targets: Vec::new().into_iter(),
            completed: 0,
        });
        state.benchmark_scroll_driver = Some(ScrollDriver::default());
        let due = epoch + Duration::from_millis(9_000);
        let _ = state.tick_benchmark_scroll(due);
        assert!(state.benchmark_scroll_unverified);
        assert!(!state.benchmark_scroll_driver_complete());

        state.benchmark_scroll_unverified = false;
        state.benchmark_scroll_driver = Some(ScrollDriver::default());
        state.handle_timeline_action(TimelineAction::Shown(TimelineRow::Message(anchor)), due);
        let _ = state.tick_benchmark_scroll(due);
        assert!(state.benchmark_scroll_driver.as_ref().unwrap().settled);
        assert!(!state.benchmark_scroll_driver_complete());
    }

    fn run_layout_operations(
        state: &AppState,
        renderer: &mut iced::Renderer,
        cache: iced_test::runtime::user_interface::Cache,
        task: Task<Message>,
        redraws: Option<iced::time::Instant>,
    ) -> (iced_test::runtime::user_interface::Cache, Vec<Message>) {
        use futures::StreamExt;
        use iced::advanced::widget::operation::Outcome;
        use iced_test::runtime::{Action, UserInterface, task};

        let mut ui = UserInterface::build(
            crate::views::conversation::view(state),
            iced::Size::new(1280.0, 800.0),
            cache,
            renderer,
        );
        let mut messages = Vec::new();
        if let Some(mut actions) = task::into_stream(task) {
            futures::executor::block_on(async {
                while let Some(action) = actions.next().await {
                    match action {
                        Action::Widget(mut operation) => loop {
                            ui.operate(renderer, &mut operation);
                            match operation.finish() {
                                Outcome::Chain(next) => operation = next,
                                Outcome::None | Outcome::Some(()) => break,
                            }
                        },
                        Action::Output(message) => messages.push(message),
                        _ => panic!("unexpected action in offline layout test"),
                    }
                }
            });
        }
        if let Some(at) = redraws {
            let _ = ui.update(
                &[iced::Event::Window(iced::window::Event::RedrawRequested(
                    at,
                ))],
                iced::mouse::Cursor::Unavailable,
                renderer,
                &mut iced_test::core::clipboard::Null,
                &mut messages,
            );
        }
        (ui.into_cache(), messages)
    }

    #[test]
    fn headless_timeline_sensor_and_selectors_restore_a_real_row_in_both_directions() {
        use super::super::BenchmarkChurn;
        use crate::model::ACTIVE_MESSAGE_WINDOW_LIMIT;
        use crate::state::demo_seed;
        use crate::state::floating_date::{TimelineAction, TimelineRow};
        use iced::advanced::renderer::Headless;
        use iced::widget::operation::RelativeOffset;
        use iced_test::runtime::user_interface::Cache;

        let path = std::path::Path::new("layout-only-benchmark-fixture");
        // The layout keeps synthetic row and attachment dimensions, but no
        // media is fetched or decoded in this widget test.
        let dataset = demo_seed::core_benchmark_dataset(path, 1_704_067_200_000, &[]);
        let chat_id = dataset.initial_active_chat.clone();
        let mut state = AppState::boot_benchmark_dataset(path, dataset, 0);
        state
            .complete_benchmark_first_redraw(Vec::new(), chat_id.clone())
            .unwrap();
        let initial_first = state.messages.first().unwrap().id.clone();
        let epoch = Instant::now();
        state.benchmark_churn = Some(BenchmarkChurn {
            epoch,
            initial_chat: chat_id,
            initial_anchor: Arc::from("bench-last"),
            targets: Vec::new().into_iter(),
            completed: 0,
        });

        let mut renderer = futures::executor::block_on(<iced::Renderer as Headless>::new(
            crate::theme::UI_FONT,
            iced::Pixels(16.0),
            None,
        ))
        .expect("headless renderer");
        let mut cache = Cache::default();
        // Iced's redraw event takes a native instant. The benchmark clock
        // below still uses the portable clock and advances independently.
        #[expect(clippy::disallowed_methods)]
        let redraw_at = iced::time::Instant::now();

        for (toward_oldest, ms, snap) in [
            (true, 10_000, RelativeOffset::END),
            (false, 18_500, RelativeOffset::START),
        ] {
            let now = epoch + Duration::from_millis(ms);
            let prior_first = state.messages.first().unwrap().id.clone();
            let edge = if toward_oldest {
                state.messages.first().unwrap().id.clone()
            } else {
                state.messages.last().unwrap().id.clone()
            };
            let (next_cache, events) = run_layout_operations(
                &state,
                &mut renderer,
                cache,
                operation::snap_to(TIMELINE_ID, snap),
                Some(redraw_at + Duration::from_millis(ms)),
            );
            cache = next_cache;
            assert!(
                events.iter().any(|event| matches!(
                    event,
                    Message::Timeline(TimelineAction::Shown(TimelineRow::Message(id)))
                        if *id == edge
                )),
                "Iced did not observe the expected page edge {edge}"
            );
            for event in events {
                if let Message::Timeline(action) = event {
                    state.observe_benchmark_scroll_edge(action, now);
                }
            }
            assert!(state.benchmark_page_anchor(&edge));
            // Run pre-layout measurement, post-layout measurement, scroll
            // action, and fresh post-scroll verification without mocks.
            let mut next = state.take_benchmark_page_measure().unwrap();
            for _ in 0..4 {
                let (next_cache, messages) =
                    run_layout_operations(&state, &mut renderer, cache, next, None);
                cache = next_cache;
                let [message] = <[Message; 1]>::try_from(messages)
                    .expect("expected exactly one benchmark layout response");
                let Message::BenchmarkScroll(action) = message else {
                    panic!("unexpected benchmark layout response");
                };
                let task = state.benchmark_scroll_action(action, now);
                next = task.chain(
                    state
                        .take_benchmark_page_measure()
                        .unwrap_or_else(Task::none),
                );
            }

            assert!(state.benchmark_page_turn.is_none());
            assert!(!state.benchmark_scroll_unverified);
            assert_eq!(state.messages.len(), ACTIVE_MESSAGE_WINDOW_LIMIT);
            assert_ne!(state.messages.first().unwrap().id, prior_first);
        }
        assert_eq!(state.messages.first().unwrap().id, initial_first);
        assert_eq!(state.messages.last().unwrap().id.as_ref(), "bench-last");
    }

    #[test]
    fn stale_edge_hint_does_not_starve_scroll_until_the_sweep_deadline() {
        use super::super::BenchmarkChurn;
        use crate::state::{
            demo_seed,
            floating_date::{TimelineAction, TimelineRow},
        };
        use iced::advanced::renderer::Headless;
        use iced::widget::operation::RelativeOffset;
        use iced_test::runtime::user_interface::Cache;

        let path = std::path::Path::new("layout-only-benchmark-fixture");
        let dataset = demo_seed::core_benchmark_dataset(path, 1_704_067_200_000, &[]);
        let chat_id = dataset.initial_active_chat.clone();
        let mut state = AppState::boot_benchmark_dataset(path, dataset, 0);
        state
            .complete_benchmark_first_redraw(Vec::new(), chat_id.clone())
            .unwrap();
        let edge = state.messages.first().unwrap().id.clone();
        let epoch = Instant::now();
        state.benchmark_churn = Some(BenchmarkChurn {
            epoch,
            initial_chat: chat_id,
            initial_anchor: Arc::from("bench-last"),
            targets: Vec::new().into_iter(),
            completed: 0,
        });
        let now = epoch + Duration::from_millis(10_100);
        state.benchmark_scroll_driver = Some(ScrollDriver {
            last_tick: Some(now),
            settled: true,
            ..ScrollDriver::default()
        });

        let mut renderer = futures::executor::block_on(<iced::Renderer as Headless>::new(
            crate::theme::UI_FONT,
            iced::Pixels(16.0),
            None,
        ))
        .expect("headless renderer");
        let (cache, _) = run_layout_operations(
            &state,
            &mut renderer,
            Cache::default(),
            operation::snap_to(TIMELINE_ID, RelativeOffset::START),
            None,
        );
        state.observe_benchmark_scroll_edge(
            TimelineAction::Shown(TimelineRow::Message(edge.clone())),
            now,
        );
        let measure = state.take_benchmark_page_measure().unwrap();
        let (_, evidence) = run_layout_operations(&state, &mut renderer, cache, measure, None);
        let [Message::BenchmarkScroll(action)] =
            <[Message; 1]>::try_from(evidence).expect("expected exactly one benchmark measurement")
        else {
            panic!("unexpected benchmark measurement");
        };
        assert!(matches!(&action, ScrollAction::Measured(_, observed)
            if observed.is_none_or(|layout| !layout.visible())));
        let _ = state.benchmark_scroll_action(action, now);
        assert!(state.benchmark_page_turn.is_none());
        assert!(!state.benchmark_scroll_unverified);
        assert_eq!(state.messages.first().unwrap().id, edge);

        let next = now + DRIVE_TICK;
        let _ = state.tick_benchmark_scroll(next);
        let driver = state.benchmark_scroll_driver.as_ref().unwrap();
        assert_eq!(driver.diagnostics.rejected_page_hints, 1);
        assert_eq!(driver.diagnostics.scroll_commands, 1);
        assert!(state.benchmark_page_turn.is_none());

        state.queue_benchmark_page_turn(edge, now + PAGE_HINT_RETRY_DELAY);
        assert!(state.benchmark_page_turn.is_some());
    }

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
