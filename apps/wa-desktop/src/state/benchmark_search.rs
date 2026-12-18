//! Adapted benchmark search phase. Widget operations verify layout, not presentation.
use super::{AppState, CHAT_SEARCH_ID, COMPOSER_ID, Message};
use crate::benchmark::{Plan, SEARCH_CHECK};
use crate::views::chat_list::{BENCHMARK_SEARCH_FIRST_ID, BENCHMARK_SEARCH_RESULTS_ID};
use iced::Task;
use iced::widget::{Id, operation, selector};
use std::time::Duration;
use wacore::time::Instant;

// Finish the full second wheel window before selecting and clearing text.
const OFFSETS_MS: [u64; 10] = [100, 400, 520, 640, 1_600, 4_100, 6_200, 6_240, 6_290, 6_440];
const WHEEL_DURATION: Duration = Duration::from_secs(2);
const WHEEL_TICK: Duration = Duration::from_millis(16);
const WHEEL_POINTS_PER_SECOND: f32 = 1_500.0;
const MAX_LATE: Duration = Duration::from_millis(250);

pub(super) struct Driver {
    epoch: Instant,
    step: usize,
    observed: bool,
    wheel_observed: u8,
    wheel_through: Duration,
}

impl Driver {
    pub(super) fn start(epoch: Instant) -> (Self, Task<Message>) {
        let state = Self {
            epoch,
            step: 0,
            observed: false,
            wheel_observed: 0,
            wheel_through: Duration::ZERO,
        };
        let task = state.wait();
        (state, task)
    }

    fn round(&self) -> usize {
        self.step / OFFSETS_MS.len()
    }

    fn cue(&self) -> usize {
        self.step % OFFSETS_MS.len()
    }

    fn due(&self) -> Duration {
        let plan = Plan::ZEUS;
        Duration::from_millis(
            plan.phases[4].from_ms
                + self.round() as u64 * plan.search_step_ms
                + OFFSETS_MS[self.cue()],
        )
    }

    fn wheel_start(&self) -> Option<Duration> {
        matches!(self.cue(), 5 | 6).then(|| self.due() - WHEEL_DURATION)
    }

    fn wheel_delta(&mut self, elapsed: Duration) -> f32 {
        let Some(start) = self.wheel_start().filter(|_| self.observed) else {
            return 0.0;
        };
        let through = elapsed.saturating_sub(start).min(WHEEL_DURATION);
        let slice = through.saturating_sub(self.wheel_through);
        self.wheel_through = self.wheel_through.max(through);
        let direction = if self.cue() == 5 { 1.0 } else { -1.0 };
        direction * slice.as_secs_f32() * WHEEL_POINTS_PER_SECOND
    }

    fn wait(&self) -> Task<Message> {
        let target = self.wheel_start().map_or_else(
            || self.due(),
            |start| (start + self.wheel_through + WHEEL_TICK).min(self.due()),
        );
        let delay = target.saturating_sub(self.epoch.elapsed());
        Task::perform(async move { tokio::time::sleep(delay).await }, |()| {
            Message::BenchmarkSearchTick
        })
    }

    fn observation_pending(&self, round: usize) -> bool {
        self.round() == round && self.cue() == 5 && !self.observed
    }
}

impl AppState {
    pub(super) fn advance_benchmark_search(&mut self, now: Instant) -> Task<Message> {
        let Some(mut search) = self.benchmark_search.take() else {
            return Task::none();
        };
        let elapsed = now.saturating_duration_since(search.epoch);
        let due = search.due();
        let delta = search.wheel_delta(elapsed);
        let wheel = if delta == 0.0 {
            Task::none()
        } else {
            operation::scroll_by(
                BENCHMARK_SEARCH_RESULTS_ID,
                operation::AbsoluteOffset { x: 0.0, y: delta },
            )
        };
        if elapsed < due {
            let task = search.wait();
            self.benchmark_search = Some(search);
            return wheel.chain(task);
        }

        let round = search.round();
        let cue = search.cue();
        if elapsed.saturating_sub(due) > MAX_LATE {
            log::error!(
                "Offline benchmark search round {round} cue {cue} late: {elapsed:?} vs {due:?}"
            );
            return iced::exit();
        }

        let query = Plan::ZEUS.search_queries[round];
        let action = match cue {
            0 if self.search_query.is_empty() => operation::focus(CHAT_SEARCH_ID),
            // Feed one character at a time through the production input reducer.
            // This is not OS keyboard injection.
            1..=3 if self.search_query.as_str() == &query[..cue - 1] => {
                self.handle_message(Message::SearchChatsChanged(query[..cue].to_owned()))
            }
            4 if self.search_query == query => {
                let Some((total, rows)) = self.benchmark_sidebar_matches() else {
                    log::error!("Offline benchmark search did not read the offline fixture");
                    return iced::exit();
                };
                if total == 0 || rows.is_empty() {
                    log::error!(
                        "Offline benchmark search fixture did not contain expected matches"
                    );
                    return iced::exit();
                }
                operation::is_focused(CHAT_SEARCH_ID).then(move |focused| {
                    selector::find(format!("{total} matching messages")).then(move |heading| {
                        let heading_visible =
                            heading.is_some_and(|item| item.visible_bounds().is_some());
                        selector::find(Id::new(BENCHMARK_SEARCH_FIRST_ID)).map(move |first| {
                            Message::BenchmarkSearchObserved(
                                round,
                                total,
                                focused
                                    && heading_visible
                                    && first.is_some_and(|item| item.visible_bounds().is_some()),
                            )
                        })
                    })
                })
            }
            5 | 6
                if search.observed
                    && search.wheel_observed as usize == cue - 5
                    && self.search_query == query =>
            {
                let returned = cue == 6;
                selector::find(Id::new(BENCHMARK_SEARCH_FIRST_ID)).map(move |first| {
                    Message::BenchmarkSearchWheelObserved(
                        round,
                        returned,
                        first.is_some_and(|item| item.visible_bounds().is_some() == returned),
                    )
                })
            }
            7 if search.wheel_observed == 2 && self.search_query == query => {
                operation::select_all(CHAT_SEARCH_ID)
            }
            8 if search.wheel_observed == 2 && self.search_query == query => {
                self.handle_message(Message::SearchChatsChanged(String::new()))
            }
            9 if search.wheel_observed == 2 && self.search_query.is_empty() => {
                operation::focus(COMPOSER_ID)
            }
            _ => {
                log::error!(
                    "Offline benchmark search round {round} cue {cue} had unexpected state"
                );
                return iced::exit();
            }
        };
        search.step += 1;
        if search.cue() == 0 {
            search.observed = false;
            search.wheel_observed = 0;
            if search.round() == Plan::ZEUS.search_queries.len() {
                log::info!(
                    "Offline benchmark verified three visible search result lists, both scroll directions and cleared the queries"
                );
                let (window, next) = super::benchmark_window::Driver::start(search.epoch);
                self.benchmark_window = Some(window);
                return action.chain(next);
            }
        }
        search.wheel_through = Duration::ZERO;
        let sampled = matches!(cue, 4..=6);
        let next = if sampled { Task::none() } else { search.wait() };
        self.benchmark_search = Some(search);
        wheel.chain(Task::batch([action, next]))
    }

    pub(super) fn observe_benchmark_search_wheel(
        &mut self,
        round: usize,
        returned: bool,
        verified: bool,
    ) -> Task<Message> {
        let Some(search) = self.benchmark_search.as_mut() else {
            return Task::none();
        };
        let pending_cue = if returned { 7 } else { 6 };
        if search.round() != round
            || search.cue() != pending_cue
            || search.wheel_observed != u8::from(returned)
        {
            return Task::none();
        }
        let query = Plan::ZEUS.search_queries[round];
        if !verified || self.search_query != query {
            log::error!(
                "Offline benchmark search scroll did not change first-row visibility for {query:?}, returned={returned}"
            );
            self.benchmark_search = None;
            return iced::exit();
        }
        search.wheel_observed += 1;
        let direction = if returned { "up" } else { "down" };
        log::info!("Offline benchmark verified search scroll: {query}, {direction}");
        search.wait()
    }

    pub(super) fn observe_benchmark_search(
        &mut self,
        round: usize,
        total: usize,
        visible: bool,
    ) -> Task<Message> {
        let Some(search) = self.benchmark_search.as_mut() else {
            return Task::none();
        };
        // Ignore delayed or duplicate callbacks once this exact check is no longer pending.
        if !search.observation_pending(round) {
            return Task::none();
        }
        let query = Plan::ZEUS.search_queries[round];
        if !visible || total == 0 || self.search_query != query {
            log::error!(
                "Offline benchmark search did not show the focused input and results for {query:?}"
            );
            self.benchmark_search = None;
            return iced::exit();
        }
        search.observed = true;
        let wait = search.wait();
        if !self.record_benchmark_check(SEARCH_CHECK, Instant::now()) {
            return iced::exit();
        }
        log::info!("Offline benchmark visible search results: {query}, {total} matches");
        wait
    }
}

#[cfg(test)]
mod tests {
    use super::{Driver, Duration, Instant, OFFSETS_MS};

    #[test]
    fn wheel_integrates_only_the_two_active_windows_despite_late_ticks() {
        let (mut driver, _) = Driver::start(Instant::now());
        driver.step = 5;
        driver.observed = true;
        let down = driver.wheel_start().unwrap();
        assert_eq!(driver.wheel_delta(down - Duration::from_millis(10)), 0.0);
        let one = driver.wheel_delta(down + Duration::from_millis(500));
        let two = driver.wheel_delta(down + Duration::from_millis(2_050));
        assert!((one + two - 3_000.0).abs() < 0.01);
        assert_eq!(driver.wheel_delta(down + Duration::from_millis(2_200)), 0.0);
        driver.step += 1;
        driver.wheel_through = Duration::ZERO;
        let up = driver.wheel_start().unwrap();
        assert_eq!(up - down, Duration::from_millis(2_100));
        assert!((driver.wheel_delta(up + Duration::from_secs(3)) + 3_000.0).abs() < 0.01);
    }

    #[test]
    fn search_driver_reuses_reference_clock_and_rejects_stale_observations() {
        let (mut driver, _) = Driver::start(Instant::now());
        assert_eq!(driver.due(), Duration::from_millis(92_300));
        assert!(!driver.observation_pending(0));
        driver.step = 5;
        assert!(driver.observation_pending(0));
        assert!(!driver.observation_pending(1));
        driver.observed = true;
        assert!(!driver.observation_pending(0));
        driver.step = 2 * OFFSETS_MS.len() + 9;
        assert_eq!(driver.due(), Duration::from_millis(111_640));
    }
}
