//! Zeus schema 2-compatible Linux process report. An app-specific driver
//! supplies *observed* phase transitions, frame marks, and functional checks.

use super::{Plan, plan::EXPECTED_CHECKS, probe::Sample};
use serde::Serialize;
use serde_json::{Map, Value};
use std::time::Duration;

fn passed_checks(checks: &[Value]) -> bool {
    // A passing check in the wrong phase cannot validate the intended tour.
    // Consume the expected names in order and reject extra observations.
    let mut actual = checks.iter();
    EXPECTED_CHECKS.into_iter().all(|(phase, name, count)| {
        (0..count).all(|_| {
            actual
                .next()
                .is_some_and(|c| c["phase"] == phase && c["name"] == name && c["ok"] == true)
        })
    }) && actual.next().is_none()
}

fn valid_frame_mark(mark: &Value) -> bool {
    // Zeus counts continuous intervals, not every redraw or UI work sample.
    // Its interval summary and frame count come from the same observations.
    let intervals = &mark["interval_ms"];
    let [Some(mean), Some(p50), Some(p95), Some(p99), Some(max)] =
        ["mean", "p50", "p95", "p99", "max"].map(|key| intervals[key].as_f64())
    else {
        return false;
    };
    mark["frames"]
        .as_u64()
        .is_some_and(|n| n > 0 && intervals["count"].as_u64() == Some(n))
        && mark["fps"].as_f64().is_some_and(|fps| fps > 0.0)
        && (0.0..=max).contains(&mean)
        && 0.0 <= p50
        && p50 <= p95
        && p95 <= p99
        && p99 <= max
}

fn expected_window(app: &Value) -> bool {
    app["window"].as_array().is_some_and(|dims| {
        dims.len() == 2
            && dims
                .iter()
                .zip(Plan::ZEUS.window_logical)
                .all(|(a, b)| a.as_f64() == Some(f64::from(b)))
    })
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Point {
    /// Seconds since the measured process launched.
    t: f64,
    mb: f64,
    other_mb: f64,
    // Optional Linux process categories. They do not assign memory ownership
    // to a component like the app, driver, or decoder.
    pss_anon_mb: Option<f64>,
    pss_file_mb: Option<f64>,
    pss_shmem_mb: Option<f64>,
    cpu_pct: Option<f64>,
    gpu_pct: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct Phase {
    name: &'static str,
    end: Option<Point>,
    max_mb: Option<f64>,
    cpu_pct: Option<f64>,
    gpu_pct: Option<f64>,
    samples: Vec<Point>,
}

#[derive(Debug, Serialize)]
pub struct Metadata {
    pub label: String,
    pub run: u32,
    pub commit: String,
    pub changes: String,
    pub started: String,
    pub os: String,
    pub hardware: Value,
    pub power: Value,
    pub renderer: String,
    pub source: String,
}

#[derive(Debug, Serialize)]
pub struct Report {
    schema: u32,
    #[serde(flatten)]
    meta: Metadata,
    status: &'static str,
    reason: &'static str,
    app: Value,
    metric: &'static str,
    metric_other: &'static str,
    gpu_metric: &'static str,
    os_peak_metric: &'static str,
    phases: Vec<Phase>,
    peak_mb: Option<f64>,
    os_peak_mb: Option<f64>,
    settled_mb: Option<f64>,
    avg_mb: Option<f64>,
    startup_ms: Option<f64>,
    frames: Map<String, Value>,
    checks: Vec<Value>,
}

#[derive(Default)]
pub struct Recorder {
    /// Launch to observation of the tour start mark, not a frame presentation timestamp.
    pub startup: Option<Duration>,
    pub app: Value,
    pub frames: Map<String, Value>,
    pub checks: Vec<Value>,
    readings: [Vec<(Duration, Sample)>; 7],
    end_seen: [bool; 7],
    previous: Option<Duration>,
    current: usize,
}

impl Recorder {
    /// Record measurements in order. The last reading in each phase is also
    /// sampled at its observed end, even when it doesn't fall on the cadence.
    pub fn record(
        &mut self,
        phase: &str,
        elapsed: Duration,
        sample: Sample,
        end: bool,
    ) -> Result<(), &'static str> {
        if self.current >= Plan::ZEUS.phases.len()
            || Plan::ZEUS.phases[self.current].name != phase
            || self.previous.is_some_and(|at| elapsed <= at)
        {
            return Err("out-of-sequence benchmark reading");
        }
        self.readings[self.current].push((elapsed, sample));
        self.previous = Some(elapsed);
        if end {
            self.end_seen[self.current] = true;
            self.current += 1;
        }
        Ok(())
    }

    /// An incomplete run is still useful for diagnosis, but cannot appear in
    /// a completed comparison report. Missing sensors remain JSON null.
    pub fn finish(self, meta: Metadata) -> Report {
        let peak = self
            .readings
            .iter()
            .flatten()
            .filter_map(|(_, s)| s.peak_rss_bytes)
            .max();
        let mut previous = None;
        let phases: Vec<_> = self
            .readings
            .into_iter()
            .enumerate()
            .map(|(i, samples)| {
                let baseline = previous.or_else(|| samples.first().copied());
                let final_reading = samples.last().copied();
                let phase_cpu = baseline.zip(final_reading).and_then(|(a, b)| percent(a, b));
                let readings: Vec<_> = samples
                    .into_iter()
                    .map(|(at, sample)| {
                        let pct = previous.and_then(|old| percent(old, (at, sample)));
                        previous = Some((at, sample));
                        Point {
                            t: at.as_secs_f64(),
                            mb: mb(sample.pss_bytes),
                            other_mb: mb(sample.rss_bytes),
                            pss_anon_mb: sample.pss_anon_bytes.map(mb),
                            pss_file_mb: sample.pss_file_bytes.map(mb),
                            pss_shmem_mb: sample.pss_shmem_bytes.map(mb),
                            cpu_pct: pct,
                            gpu_pct: sample.gpu_3d_pct,
                        }
                    })
                    .collect();
                let end = self.end_seen[i].then(|| readings.last().copied()).flatten();
                Phase {
                    name: Plan::ZEUS.phases[i].name,
                    end,
                    max_mb: readings.iter().map(|p| p.mb).reduce(f64::max),
                    cpu_pct: phase_cpu,
                    gpu_pct: mean(readings.iter().filter_map(|p| p.gpu_pct)),
                    samples: readings,
                }
            })
            .collect();
        let startup = self.startup.filter(|duration| !duration.is_zero());
        let reason = if !self.end_seen.iter().all(|&end| end) {
            "not all phases ended"
        } else if phases.iter().any(|phase| phase.samples.len() < 2) {
            "at least one phase has no in-phase telemetry"
        } else if !expected_window(&self.app) {
            "benchmark window is not 1280x800 logical pixels"
        } else if !passed_checks(&self.checks) {
            "scenario checks do not match the expected sequence"
        } else if startup.is_none() {
            "startup timing is missing or zero"
        } else if Plan::ZEUS
            .phases
            .iter()
            .filter(|p| p.record_frames)
            .any(|p| !self.frames.get(p.name).is_some_and(valid_frame_mark))
        {
            "timed frame marks are incomplete"
        } else {
            ""
        };
        Report {
            schema: 2,
            meta,
            status: if reason.is_empty() {
                "complete"
            } else {
                "invalid"
            },
            reason,
            app: self.app,
            metric: "pss",
            metric_other: "rss",
            gpu_metric: "process_3d_engine",
            os_peak_metric: "peak_rss",
            peak_mb: phases.iter().filter_map(|p| p.max_mb).reduce(f64::max),
            os_peak_mb: peak.map(mb),
            settled_mb: phases.last().and_then(|p| p.end).map(|p| p.mb),
            avg_mb: mean(phases.iter().flat_map(|p| &p.samples).map(|p| p.mb)),
            startup_ms: startup.map(|d| d.as_secs_f64() * 1000.0),
            phases,
            frames: self.frames,
            checks: self.checks,
        }
    }
}

impl Report {
    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string_pretty(self)
    }

    pub fn to_markdown(&self) -> String {
        let cell = |num: Option<f64>| num.map_or_else(|| "n/a".to_owned(), |v| format!("{v:.1}"));
        let mut out = format!(
            concat!(
                "## Desktop benchmark\n\nStatus: **{}**\n\n{}\n\n",
                "Launch to observed tour start: {} ms. Mean sampled PSS: {} MB. ",
                "Peak sampled PSS: {} MB. Final idle PSS: {} MB.\n\n",
                "CPU uses elapsed wall time between the previous phase's last reading and this ",
                "phase's last reading (from the first reading in the first phase; 100% = one core). ",
                "Mean PSS weights each reading equally. Mean process 3D weights each available, ",
                "capped DRM interval reading equally, not by interval duration; it is not ",
                "whole-device GPU utilization. Phase boundaries are observed by polling.\n\n",
                "| Phase | End PSS (MB) | Peak PSS (MB) | CPU over sampled span (%) | ",
                "Mean sampled process 3D (%) |\n|---|---:|---:|---:|---:|\n",
            ),
            self.status,
            self.reason,
            cell(self.startup_ms),
            cell(self.avg_mb),
            cell(self.peak_mb),
            cell(self.settled_mb),
        );
        use std::fmt::Write as _;
        for p in &self.phases {
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} |",
                p.name,
                cell(p.end.map(|v| v.mb)),
                cell(p.max_mb),
                cell(p.cpu_pct),
                cell(p.gpu_pct)
            );
        }
        out
    }
}

fn mb(bytes: u64) -> f64 {
    bytes as f64 / 1_000_000.0
}

fn mean(input: impl IntoIterator<Item = f64>) -> Option<f64> {
    let (sum, count) = input
        .into_iter()
        .fold((0.0, 0u32), |(sum, count), x| (sum + x, count + 1));
    (count > 0).then(|| sum / f64::from(count))
}

fn percent(before: (Duration, Sample), after: (Duration, Sample)) -> Option<f64> {
    let secs = after.0.checked_sub(before.0)?.as_secs_f64();
    let delta = after.1.cpu_time_ms - before.1.cpu_time_ms;
    (secs > 0.0 && delta >= 0.0).then(|| delta / (secs * 10.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn meta() -> Metadata {
        Metadata {
            label: "fixture".into(),
            run: 1,
            commit: "fixture".into(),
            changes: String::new(),
            started: "fixture".into(),
            os: "Linux".into(),
            hardware: Value::Null,
            power: Value::Null,
            renderer: "synthetic unit test".into(),
            source: "unit test".into(),
        }
    }

    fn reading(cpu_time_ms: f64) -> Sample {
        Sample {
            pss_bytes: 5_000_000,
            pss_anon_bytes: Some(4_000_000),
            pss_file_bytes: Some(1_000_000),
            pss_shmem_bytes: None,
            rss_bytes: 7_000_000,
            peak_rss_bytes: None,
            cpu_time_ms,
            gpu_3d_pct: None,
        }
    }

    #[test]
    fn missing_checks_or_phases_cannot_be_compared() {
        let mut recorder = Recorder::default();
        assert!(
            recorder
                .record("churn", Duration::ZERO, reading(0.0), false)
                .is_err()
        );
        recorder
            .record("settle", Duration::from_secs(1), reading(10.0), true)
            .unwrap();
        let r = serde_json::to_value(recorder.finish(meta())).unwrap();
        assert_eq!(r["status"], "invalid");
        assert_eq!(r["reason"], "not all phases ended");
        assert!(r["phases"][0]["end"]["gpu_pct"].is_null());
        assert_eq!(r["phases"][0]["end"]["pss_anon_mb"], 4.0);
        assert_eq!(r["phases"][0]["end"]["pss_file_mb"], 1.0);
        assert!(r["phases"][0]["end"]["pss_shmem_mb"].is_null());
        assert!(r["startup_ms"].is_null());
    }

    fn complete_recorder() -> Recorder {
        let mut recorder = Recorder {
            startup: Some(Duration::from_millis(250)),
            app: json!({"window":[1280.0,800.0]}),
            ..Recorder::default()
        };
        for (phase, name, count) in EXPECTED_CHECKS {
            for _ in 0..count {
                recorder
                    .checks
                    .push(json!({"phase": phase, "name": name, "ok": true}));
            }
        }
        for phase in Plan::ZEUS.phases {
            if phase.record_frames {
                recorder.frames.insert(
                    phase.name.into(),
                    json!({
                        "frames": 60, "fps": 60.0,
                        "interval_ms": {
                            "count": 60, "mean": 16.67, "p50": 16.67,
                            "p95": 16.67, "p99": 16.67, "max": 16.67
                        }
                    }),
                );
            }
            for (ms, end) in [(phase.from_ms + 2_000, false), (phase.until_ms, true)] {
                recorder
                    .record(
                        phase.name,
                        Duration::from_millis(ms),
                        reading(ms as f64 * 1.5),
                        end,
                    )
                    .unwrap();
            }
        }
        recorder
    }

    #[test]
    fn incomplete_or_inconsistent_frame_intervals_cannot_be_compared() {
        let mut empty = complete_recorder();
        empty.frames.get_mut("scroll").unwrap()["interval_ms"] = json!({});
        let report = empty.finish(meta());
        assert_eq!(report.status, "invalid");
        assert_eq!(report.frames["scroll"]["interval_ms"], json!({}));

        for (phase, field, value) in [
            ("scroll", "count", json!(59)),
            ("churn", "mean", Value::Null),
            ("picker", "p50", json!(-1)),
            ("search", "p95", json!(20)),
            ("scroll", "p99", json!("16.67")),
            ("search", "max", json!(15)),
        ] {
            let mut recorder = complete_recorder();
            recorder.frames.get_mut(phase).unwrap()["interval_ms"][field] = value;
            let report = recorder.finish(meta());
            assert_eq!(report.status, "invalid", "{phase} {field}");
            assert_eq!(report.reason, "timed frame marks are incomplete");
        }
    }

    #[test]
    fn checks_in_the_wrong_order_or_phase_cannot_be_compared() {
        let mut reordered = complete_recorder();
        reordered.checks.swap(0, 1);
        let mut extra = complete_recorder();
        extra
            .checks
            .push(json!({"name": "not in tour", "ok": true}));
        let mut wrong_phase = complete_recorder();
        wrong_phase.checks[1]["phase"] = json!("churn");
        let mut missing_phase = complete_recorder();
        missing_phase.checks[1]["phase"] = Value::Null;
        for recorder in [reordered, extra, wrong_phase, missing_phase] {
            let report = recorder.finish(meta());
            assert_eq!(report.status, "invalid");
            assert_eq!(
                report.reason,
                "scenario checks do not match the expected sequence"
            );
        }
    }

    #[test]
    fn incomplete_startup_cannot_be_compared() {
        for startup in [None, Some(Duration::ZERO)] {
            let mut recorder = complete_recorder();
            recorder.startup = startup;
            let value = serde_json::to_value(recorder.finish(meta())).unwrap();
            assert_eq!(value["status"], "invalid");
            assert_eq!(value["reason"], "startup timing is missing or zero");
            assert!(value["startup_ms"].is_null());
        }
    }

    #[test]
    fn a_boundary_only_phase_cannot_be_compared() {
        let mut recorder = complete_recorder();
        // A stalled or starved sampler may only catch the transition at
        // the end of a phase. That point is not a sample from activity.
        recorder.readings[1].remove(0);
        let value = serde_json::to_value(recorder.finish(meta())).unwrap();
        assert_eq!(value["status"], "invalid");
        assert_eq!(
            value["reason"],
            "at least one phase has no in-phase telemetry"
        );
        assert_eq!(value["phases"][1]["samples"].as_array().unwrap().len(), 1);
        assert!(!value["phases"][1]["end"].is_null());
    }

    #[test]
    fn comparison_schema_uses_decimal_units_and_does_not_cap_cpu_at_one_core() {
        let report = complete_recorder().finish(meta());
        assert!(
            report
                .to_markdown()
                .contains("| scroll | 5.0 | 5.0 | 150.0 | n/a |")
        );
        assert!(
            report
                .to_markdown()
                .contains("Launch to observed tour start: 250.0 ms")
        );
        let r: Value = serde_json::from_str(&report.to_json().unwrap()).unwrap();
        assert_eq!(r["schema"], 2);
        assert_eq!(r["status"], "complete");
        assert_eq!(r["peak_mb"], 5.0);
        assert_eq!(r["startup_ms"], 250.0);
        assert!(r["os_peak_mb"].is_null());
        assert_eq!(r["phases"][1]["cpu_pct"], 150.0);
    }

    #[test]
    fn markdown_distinguishes_elapsed_cpu_and_unweighted_sample_means() {
        let mut recorder = Recorder::default();
        for (ms, cpu, pss, gpu, end) in [
            (100, 0.0, 5_000_000, None, false),
            (1100, 1000.0, 7_000_000, Some(80.0), false),
            (4100, 2000.0, 6_000_000, Some(0.0), true),
        ] {
            let mut sample = reading(cpu);
            sample.pss_bytes = pss;
            sample.gpu_3d_pct = gpu;
            recorder
                .record("settle", Duration::from_millis(ms), sample, end)
                .unwrap();
        }
        let report = recorder.finish(meta());
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["schema"], 2);
        assert_eq!(json["avg_mb"], 6.0);
        assert_eq!(json["phases"][0]["cpu_pct"], 50.0);
        // The two GPU readings span one and three seconds. The sample mean
        // is 40%, not the elapsed-time-weighted 20%.
        assert_eq!(json["phases"][0]["gpu_pct"], 40.0);
        assert!(json["phases"][0]["samples"][0]["gpu_pct"].is_null());
        let markdown = report.to_markdown();
        assert!(markdown.contains("Mean sampled PSS: 6.0 MB"));
        assert!(markdown.contains("| settle | 6.0 | 7.0 | 50.0 | 40.0 |"));
        assert!(markdown.contains("CPU over sampled span (%)"));
        assert!(markdown.contains("Mean sampled process 3D (%)"));
        assert!(markdown.contains("not by interval duration"));
        assert!(markdown.contains("not whole-device GPU utilization"));
    }
}
