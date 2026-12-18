//! Ordered phase observations for the diagnostic process sampler.
//! A phase boundary is not evidence that its actions or checks passed.
use super::{AppState, Message};
use crate::benchmark::{EXPECTED_CHECKS, Plan};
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

pub(super) struct Marks<W = File> {
    trace: W,
    clock: PhaseClock,
    checks: usize,
    ended: bool,
}

impl<W: Write> Marks<W> {
    pub(super) fn start(trace: W, epoch: Instant) -> io::Result<(Self, Task<Message>)> {
        let mut marks = Self {
            trace,
            clock: PhaseClock { epoch, next: 0 },
            checks: 0,
            ended: false,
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

    fn expected_check(&self) -> Option<(&'static str, &'static str)> {
        EXPECTED_CHECKS
            .into_iter()
            .flat_map(|(phase, name, count)| std::iter::repeat_n((phase, name), count))
            .nth(self.checks)
    }

    fn record_check(&mut self, name: &'static str, elapsed: Duration) -> io::Result<()> {
        let active = self
            .clock
            .next
            .checked_sub(1)
            .and_then(|idx| Plan::ZEUS.phases.get(idx));
        let valid = active.is_some_and(|phase| {
            self.expected_check() == Some((phase.name, name))
                && (u128::from(phase.from_ms)..u128::from(phase.until_ms))
                    .contains(&elapsed.as_millis())
        });
        if self.ended || !valid {
            return Err(io::Error::other(format!(
                "unexpected or mistimed check: {name}"
            )));
        }
        write_mark(
            &mut self.trace,
            &serde_json::json!({
                "event": "check",
                "name": name,
                "ok": true,
                "elapsed_ms": elapsed.as_millis(),
            }),
        )?;
        self.checks += 1;
        Ok(())
    }

    fn end(&mut self, elapsed: Duration) -> io::Result<()> {
        let due = Duration::from_millis(Plan::ZEUS.duration_ms);
        if self.ended
            || self.clock.due().is_some()
            || self.expected_check().is_some()
            || elapsed < due
            || elapsed - due >= Duration::from_secs(1)
        {
            return Err(io::Error::other(
                "end requires all verified checks and the final settle",
            ));
        }
        write_mark(
            &mut self.trace,
            &serde_json::json!({
                "event": "end",
                "elapsed_ms": elapsed.as_millis(),
            }),
        )?;
        self.ended = true;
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

fn write_phase(trace: impl Write, phase: &str, elapsed: Duration) -> io::Result<()> {
    write_mark(
        trace,
        &serde_json::json!({
            "event": "phase",
            "phase": phase,
            "elapsed_ms": elapsed.as_millis(),
        }),
    )
}

fn write_mark(mut trace: impl Write, mark: &serde_json::Value) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(mark).map_err(io::Error::other)?;
    bytes.push(b'\n');
    trace.write_all(&bytes)
}

impl AppState {
    pub(super) fn record_benchmark_check(&mut self, name: &'static str, now: Instant) -> bool {
        let Some(marks) = self.benchmark_marks.as_mut() else {
            return true;
        };
        let elapsed = now.saturating_duration_since(marks.clock.epoch);
        if let Err(error) = marks.record_check(name, elapsed) {
            log::error!("Offline benchmark check telemetry failed: {error}; elapsed={elapsed:?}");
            return false;
        }
        true
    }

    pub(super) fn finish_benchmark_marks(&mut self, now: Instant) -> bool {
        let Some(marks) = self.benchmark_marks.as_mut() else {
            return true;
        };
        let elapsed = now.saturating_duration_since(marks.clock.epoch);
        if let Err(error) = marks.end(elapsed) {
            log::error!("Offline benchmark end telemetry failed: {error}; elapsed={elapsed:?}");
            return false;
        }
        true
    }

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
    use super::{Duration, Instant, Marks, PhaseClock, write_phase};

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
    fn diagnostic_end_requires_all_observed_checks_in_order_and_in_phase() {
        let epoch = Instant::now();
        let (mut marks, _wait) = Marks::start(Vec::new(), epoch).unwrap();
        let ms = Duration::from_millis;
        assert!(
            marks
                .record_check(crate::benchmark::SEARCH_CHECK, ms(9_000))
                .is_err()
        );
        marks
            .record_check(crate::benchmark::SETTLE_CHECK, ms(9_000))
            .unwrap();
        assert!(
            marks
                .record_check(crate::benchmark::SETTLE_CHECK, ms(9_001))
                .is_err()
        );
        for (index, (phase_at, checks)) in [
            (10_000, &crate::benchmark::SWEEP_CHECKS[..]),
            (44_000, &[][..]),
            (74_600, &[][..]),
            (92_200, &[crate::benchmark::SEARCH_CHECK; 3][..]),
            (111_700, &[crate::benchmark::MINIMIZED_CHECK][..]),
            (120_700, &[][..]),
        ]
        .into_iter()
        .enumerate()
        {
            marks.record_due(ms(phase_at)).unwrap();
            for (offset, name) in checks.iter().enumerate() {
                assert!(marks.record_check(name, ms(phase_at - 1)).is_err());
                marks
                    .record_check(name, ms(phase_at + 50 + offset as u64))
                    .unwrap();
            }
            if index < 5 {
                assert!(marks.end(ms(161_000)).is_err());
            }
        }
        assert!(marks.end(ms(160_999)).is_err());
        marks.end(ms(161_001)).unwrap();
        assert!(marks.end(ms(161_002)).is_err());
        let marks = String::from_utf8(marks.trace).unwrap();
        let events: Vec<serde_json::Value> = marks
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(
            events
                .iter()
                .filter(|event| event["event"] == "check")
                .count(),
            9
        );
        assert_eq!(events.last().unwrap()["event"], "end");
        assert!(!events.iter().any(|event| event["event"] == "frames"));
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
