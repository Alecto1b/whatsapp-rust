//! Offline window lifecycle. Only the native window manager can verify minimized state.
use super::{AppState, CHAT_SEARCH_ID, Message};
use crate::benchmark::{MINIMIZED_CHECK, Plan};
use iced::widget::{Id, selector};
use iced::{Task, window};
use std::time::Duration;
use wacore::time::Instant;

#[derive(Clone, Copy, Eq, PartialEq)]
enum Stage {
    RequestMinimize,
    ReadMinimized,
    AwaitMinimized,
    RequestRestore,
    ReadRestored,
    AwaitRestored,
    AwaitRedraw,
    VerifySettled,
    AwaitSettled,
}

impl Stage {
    fn due(self) -> Option<Duration> {
        let plan = Plan::ZEUS;
        let ms = match self {
            Self::RequestMinimize => plan.window_minimize_ms,
            Self::ReadMinimized => plan.window_minimize_ms + 1_400,
            Self::RequestRestore => plan.window_restore_ms,
            // This is an adapter-specific confirmation, not a reference phase mark.
            Self::ReadRestored => plan.window_restore_ms + 500,
            Self::AwaitRedraw => plan.window_restore_ms + 1_500,
            Self::VerifySettled => plan.duration_ms,
            Self::AwaitMinimized | Self::AwaitRestored | Self::AwaitSettled => return None,
        };
        Some(Duration::from_millis(ms))
    }
}

pub(super) struct Driver {
    epoch: Instant,
    stage: Stage,
}

impl Driver {
    pub(super) fn start(epoch: Instant) -> (Self, Task<Message>) {
        let driver = Self {
            epoch,
            stage: Stage::RequestMinimize,
        };
        let task = driver.wait();
        (driver, task)
    }

    pub(super) fn awaiting_redraw(&self) -> bool {
        self.stage == Stage::AwaitRedraw
    }

    fn wait(&self) -> Task<Message> {
        let Some(due) = self.stage.due() else {
            return Task::none();
        };
        let delay = due.saturating_sub(self.epoch.elapsed());
        Task::perform(async move { tokio::time::sleep(delay).await }, |()| {
            Message::BenchmarkWindowTick
        })
    }
}

impl AppState {
    pub(super) fn advance_benchmark_window(&mut self, now: Instant) -> Task<Message> {
        let Some(mut driver) = self.benchmark_window.take() else {
            return Task::none();
        };
        let Some(due) = driver.stage.due() else {
            self.benchmark_window = Some(driver);
            return Task::none();
        };
        let elapsed = now.saturating_duration_since(driver.epoch);
        if elapsed < due {
            let wait = driver.wait();
            self.benchmark_window = Some(driver);
            return wait;
        }
        if elapsed.saturating_sub(due) > Duration::from_millis(250) {
            log::error!("Offline benchmark window cue was late: {elapsed:?} vs {due:?}");
            return iced::exit();
        }

        let (next, action) = match driver.stage {
            Stage::RequestMinimize => (Stage::ReadMinimized, request_minimized(true)),
            Stage::ReadMinimized => (Stage::AwaitMinimized, read_minimized(true)),
            Stage::RequestRestore => (Stage::ReadRestored, request_minimized(false)),
            Stage::ReadRestored => (Stage::AwaitRestored, read_minimized(false)),
            Stage::AwaitRedraw => {
                log::error!("Offline benchmark window had no redraw after confirmed restore");
                return iced::exit();
            }
            Stage::VerifySettled => (Stage::AwaitSettled, read_settled()),
            Stage::AwaitMinimized | Stage::AwaitRestored | Stage::AwaitSettled => {
                return Task::none();
            }
        };
        driver.stage = next;
        let wait = driver.wait();
        self.benchmark_window = Some(driver);
        action.chain(wait)
    }

    pub(super) fn observe_benchmark_window(
        &mut self,
        expected: bool,
        minimized: Option<bool>,
        now: Instant,
    ) -> Task<Message> {
        let Some(driver) = &mut self.benchmark_window else {
            return Task::none();
        };
        let awaiting = if expected {
            Stage::AwaitMinimized
        } else {
            Stage::AwaitRestored
        };
        if driver.stage != awaiting {
            return Task::none();
        }
        if minimized != Some(expected) {
            log::error!(
                "Offline benchmark window manager reported minimized={minimized:?}, expected {expected}"
            );
            self.benchmark_window = None;
            return iced::exit();
        }

        let elapsed = now.saturating_duration_since(driver.epoch);
        log::info!(
            "Offline benchmark native window state: minimized={expected}, elapsed_ms={}",
            elapsed.as_millis()
        );
        driver.stage = if expected {
            Stage::RequestRestore
        } else {
            Stage::AwaitRedraw
        };
        let wait = driver.wait();
        if expected && !self.record_benchmark_check(MINIMIZED_CHECK, now) {
            return iced::exit();
        }
        wait
    }

    pub(super) fn observe_benchmark_restore_redraw(&mut self, now: Instant) -> Task<Message> {
        let Some(driver) = &mut self.benchmark_window else {
            return Task::none();
        };
        if !driver.awaiting_redraw() {
            return Task::none();
        }
        let elapsed = now.saturating_duration_since(driver.epoch);
        if driver
            .stage
            .due()
            .is_some_and(|deadline| elapsed >= deadline)
        {
            log::error!("Offline benchmark redraw arrived outside the restored-window deadline");
            self.benchmark_window = None;
            return iced::exit();
        }
        // This subscription is installed only after the native restored state,
        // so it cannot observe the earlier opening or hidden-window redraw.
        log::info!(
            "Offline benchmark restored redraw observed: elapsed_ms={}",
            elapsed.as_millis()
        );
        driver.stage = Stage::VerifySettled;
        driver.wait()
    }

    pub(super) fn observe_benchmark_settled(
        &mut self,
        observed: bool,
        now: Instant,
    ) -> Task<Message> {
        let Some(driver) = self.benchmark_window.as_ref() else {
            return Task::none();
        };
        if driver.stage != Stage::AwaitSettled {
            return Task::none();
        }
        let elapsed = now.saturating_duration_since(driver.epoch);
        self.benchmark_window = None;
        if !observed || self.active_chat_id.is_none() || !self.search_query.is_empty() {
            log::error!("Offline benchmark did not remain visible with a cleared search at settle");
            return iced::exit();
        }
        // A completed workload is not proof of frame presentation or parity.
        log::info!(
            "Offline benchmark restored window settled: elapsed_ms={}",
            elapsed.as_millis()
        );
        // Write the terminal mark last: the external sampler can now stop this child.
        if !self.finish_benchmark_marks(now) {
            return iced::exit();
        }
        Task::none()
    }
}

fn read_settled() -> Task<Message> {
    window::oldest().then(|id| match id {
        Some(id) => window::is_minimized(id).then(|minimized| {
            selector::find(Id::new(CHAT_SEARCH_ID)).map(move |input| {
                Message::BenchmarkWindowSettled(
                    minimized == Some(false)
                        && input.is_some_and(|item| item.visible_bounds().is_some()),
                )
            })
        }),
        None => {
            log::error!("Offline benchmark window not found at settle");
            iced::exit()
        }
    })
}

fn request_minimized(minimized: bool) -> Task<Message> {
    window::oldest().then(move |id| match id {
        Some(id) => window::minimize(id, minimized),
        None => {
            log::error!("Offline benchmark window not found");
            iced::exit()
        }
    })
}

fn read_minimized(expected: bool) -> Task<Message> {
    window::oldest().then(move |id| match id {
        Some(id) => window::is_minimized(id)
            .map(move |value| Message::BenchmarkWindowObserved(expected, value)),
        None => {
            log::error!("Offline benchmark window not found");
            iced::exit()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::{Duration, Stage};

    #[test]
    fn native_window_observation_follows_reference_minimize_and_restore() {
        assert_eq!(
            Stage::RequestMinimize.due(),
            Some(Duration::from_millis(111_800))
        );
        assert_eq!(
            Stage::ReadMinimized.due(),
            Some(Duration::from_millis(113_200))
        );
        assert_eq!(
            Stage::RequestRestore.due(),
            Some(Duration::from_millis(121_700))
        );
        assert_eq!(
            Stage::ReadRestored.due(),
            Some(Duration::from_millis(122_200))
        );
        assert_eq!(Stage::AwaitMinimized.due(), None);
        assert_eq!(Stage::AwaitRestored.due(), None);
        assert_eq!(
            Stage::AwaitRedraw.due(),
            Some(Duration::from_millis(123_200))
        );
        assert_eq!(
            Stage::VerifySettled.due(),
            Some(Duration::from_millis(161_000))
        );
        assert_eq!(Stage::AwaitSettled.due(), None);
    }
}
