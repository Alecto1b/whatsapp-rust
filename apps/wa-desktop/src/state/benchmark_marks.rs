//! Ordered phase observations for the diagnostic process sampler.
//! A phase boundary is not evidence that its actions or checks passed.
use super::{AppState, Message};
use crate::benchmark::Plan;
use iced::Task;
use std::fs::File;
use std::io::{self, Write};
use std::time::Duration;
use wacore::time::Instant;

const MAX_BOUNDARY_LATE: Duration = Duration::from_millis(500);

struct PhaseClock {
    epoch: Instant,
    next: usize,
}

impl PhaseClock {
    fn due(&self) -> Option<Duration> {
        Plan::ZEUS
            .phases
            .get(self.next)
            .map(|phase| Duration::from_millis(phase.from_ms))
    }

    fn accept(&mut self, elapsed: Duration) -> io::Result<Option<&'static str>> {
        let Some(due) = self.due() else {
            return Ok(None);
        };
        if elapsed < due {
            return Ok(None);
        }
        if elapsed - due > MAX_BOUNDARY_LATE {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "phase boundary was late; refusing to batch or backdate observations",
            ));
        }
        let name = Plan::ZEUS.phases[self.next].name;
        self.next += 1;
        Ok(Some(name))
    }
}

pub(super) struct Marks {
    trace: File,
    clock: PhaseClock,
}

impl Marks {
    pub(super) fn start(trace: File, epoch: Instant) -> io::Result<(Self, Task<Message>)> {
        let mut marks = Self {
            trace,
            clock: PhaseClock { epoch, next: 0 },
        };
        marks.record_due(Duration::ZERO)?;
        let task = marks.wait();
        Ok((marks, task))
    }

    fn record_due(&mut self, elapsed: Duration) -> io::Result<()> {
        if let Some(name) = self.clock.accept(elapsed)? {
            write_phase(&mut self.trace, name, elapsed)?;
        }
        Ok(())
    }

    fn wait(&self) -> Task<Message> {
        let Some(due) = self.clock.due() else {
            return Task::none();
        };
        let delay = due.saturating_sub(self.clock.epoch.elapsed());
        Task::perform(async move { tokio::time::sleep(delay).await }, |()| {
            Message::BenchmarkPhaseTick
        })
    }
}

fn write_phase(mut trace: impl Write, phase: &str, elapsed: Duration) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(&serde_json::json!({
        "event": "phase",
        "phase": phase,
        "elapsed_ms": elapsed.as_millis(),
    }))
    .map_err(io::Error::other)?;
    bytes.push(b'\n');
    trace.write_all(&bytes)
}

impl AppState {
    pub(super) fn advance_benchmark_phase(&mut self, now: Instant) -> Task<Message> {
        let Some(marks) = self.benchmark_marks.as_mut() else {
            return Task::none();
        };
        let elapsed = now.saturating_duration_since(marks.clock.epoch);
        if let Err(error) = marks.record_due(elapsed) {
            log::error!("Offline benchmark phase telemetry failed: {error}; elapsed={elapsed:?}");
            self.benchmark_marks = None;
            return iced::exit();
        }
        marks.wait()
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, Instant, PhaseClock, write_phase};

    #[test]
    fn phase_clock_ignores_early_ticks_and_never_backdates_late_ones() {
        let mut clock = PhaseClock {
            epoch: Instant::now(),
            next: 0,
        };
        assert_eq!(clock.accept(Duration::ZERO).unwrap(), Some("settle"));
        assert_eq!(clock.accept(Duration::from_millis(9_999)).unwrap(), None);
        assert!(clock.accept(Duration::from_millis(10_501)).is_err());
        assert_eq!(clock.next, 1);
    }

    #[test]
    fn final_phase_observation_is_not_end_or_frame_telemetry() {
        let mut clock = PhaseClock {
            epoch: Instant::now(),
            next: 0,
        };
        let mut trace = Vec::new();
        for ms in [0, 10_025, 44_031, 74_637, 92_205, 111_711, 120_743] {
            let elapsed = Duration::from_millis(ms);
            write_phase(&mut trace, clock.accept(elapsed).unwrap().unwrap(), elapsed).unwrap();
        }
        assert_eq!(clock.accept(Duration::from_millis(161_000)).unwrap(), None);
        let last = trace.split(|byte| *byte == b'\n').nth(6).unwrap();
        let mark: serde_json::Value = serde_json::from_slice(last).unwrap();
        assert_eq!(mark["event"], "phase");
        assert_eq!(mark["phase"], "settle-again");
        assert_eq!(mark["elapsed_ms"], 120_743);
        assert!(mark.get("frames").is_none());
    }
}
