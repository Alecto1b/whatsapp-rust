//! Adapted benchmark search phase. Widget operations verify layout, not presentation.
use super::{AppState, CHAT_SEARCH_ID, COMPOSER_ID, Message};
use crate::benchmark::Plan;
use crate::views::chat_list::BENCHMARK_SEARCH_FIRST_ID;
use iced::Task;
use iced::widget::{Id, operation, selector};
use std::time::Duration;
use wacore::time::Instant;

const OFFSETS_MS: [u64; 8] = [100, 400, 520, 640, 1_600, 6_000, 6_050, 6_200];
const MAX_LATE: Duration = Duration::from_millis(250);

pub(super) struct Driver {
    epoch: Instant,
    step: usize,
    observed: bool,
}

impl Driver {
    pub(super) fn start(epoch: Instant) -> (Self, Task<Message>) {
        let state = Self {
            epoch,
            step: 0,
            observed: false,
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

    fn wait(&self) -> Task<Message> {
        let delay = self.due().saturating_sub(self.epoch.elapsed());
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
        if elapsed < due {
            let task = search.wait();
            self.benchmark_search = Some(search);
            return task;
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
            5 if search.observed && self.search_query == query => {
                operation::select_all(CHAT_SEARCH_ID)
            }
            6 if search.observed && self.search_query == query => {
                self.handle_message(Message::SearchChatsChanged(String::new()))
            }
            7 if search.observed && self.search_query.is_empty() => operation::focus(COMPOSER_ID),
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
            if search.round() == Plan::ZEUS.search_queries.len() {
                log::info!(
                    "Offline benchmark verified three visible search result lists and cleared the queries"
                );
                return action;
            }
        }
        let next = search.wait();
        self.benchmark_search = Some(search);
        Task::batch([action, next])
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
        log::info!("Offline benchmark visible search results: {query}, {total} matches");
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::{Driver, Duration, Instant, OFFSETS_MS};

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
        driver.step = 2 * OFFSETS_MS.len() + 7;
        assert_eq!(driver.due(), Duration::from_millis(111_400));
    }
}
