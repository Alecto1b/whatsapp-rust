//! Linux process telemetry, adapted from Zeus's MIT-licensed benchmark probe.
//! A missing sensor is not a zero sample. See LICENSE-ZEUS-MIT.

use serde::Serialize;
use std::collections::HashMap;
use std::io;
use std::path::Path;
use wacore::time::Instant;

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Sample {
    pub pss_bytes: u64,
    pub pss_anon_bytes: Option<u64>,
    pub pss_file_bytes: Option<u64>,
    pub pss_shmem_bytes: Option<u64>,
    pub rss_bytes: u64,
    pub peak_rss_bytes: Option<u64>,
    pub cpu_time_ms: f64,
    pub gpu_3d_pct: Option<f64>,
}

pub struct Probe {
    pid: u32,
    last_gpu: Option<(Instant, HashMap<Engine, u64>)>,
}

type Engine = (String, String, String);

impl Probe {
    pub const fn for_pid(pid: u32) -> Self {
        Self {
            pid,
            last_gpu: None,
        }
    }

    pub fn sample(&mut self) -> io::Result<Sample> {
        let root = Path::new("/proc").join(self.pid.to_string());
        let mem = std::fs::read_to_string(root.join("smaps_rollup"))?;
        let stat = std::fs::read_to_string(root.join("stat"))?;
        let status = std::fs::read_to_string(root.join("status")).ok();
        let now = Instant::now();
        let gpu = std::fs::read_dir(root.join("fdinfo")).ok().map(|files| {
            drm_counters(files.filter_map(|file| std::fs::read_to_string(file.ok()?.path()).ok()))
        });
        let gpu_3d_pct = observe_gpu(&mut self.last_gpu, now, gpu);
        let required = |value: Option<u64>, label: &'static str| {
            value.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, label))
        };
        let ticks = rustix::param::clock_ticks_per_second();
        if ticks == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "zero clock ticks per second",
            ));
        }
        let cpu = cpu_ticks(&stat).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "missing process CPU ticks")
        })?;
        Ok(Sample {
            pss_bytes: required(kib_field(&mem, "Pss:"), "missing process PSS")?,
            pss_anon_bytes: kib_field(&mem, "Pss_Anon:"),
            pss_file_bytes: kib_field(&mem, "Pss_File:"),
            pss_shmem_bytes: kib_field(&mem, "Pss_Shmem:"),
            rss_bytes: required(kib_field(&mem, "Rss:"), "missing process RSS")?,
            peak_rss_bytes: status.and_then(|s| kib_field(&s, "VmHWM:")),
            cpu_time_ms: cpu as f64 * 1000.0 / ticks as f64,
            gpu_3d_pct,
        })
    }
}

fn kib_field(data: &str, name: &str) -> Option<u64> {
    let mut fields = data
        .lines()
        .find_map(|line| line.strip_prefix(name))?
        .split_whitespace();
    let value = fields.next()?.parse::<u64>().ok()?;
    (fields.next()? == "kB").then_some(())?;
    value.checked_mul(1024)
}

fn cpu_ticks(stat: &str) -> Option<u64> {
    // /proc stat comm can include whitespace and closing parentheses.
    let (_, after_comm) = stat.rsplit_once(')')?;
    let mut fields = after_comm.split_whitespace();
    let user = fields.nth(11)?.parse::<u64>().ok()?;
    user.checked_add(fields.next()?.parse::<u64>().ok()?)
}

fn drm_counters(records: impl IntoIterator<Item = String>) -> HashMap<Engine, u64> {
    let mut counters = HashMap::<Engine, u64>::new();
    for record in records {
        let value = |key: &str| {
            record
                .lines()
                .find_map(|line| line.strip_prefix(key))
                .map(str::trim)
        };
        let Some(client) = value("drm-client-id:") else {
            continue;
        };
        let device = value("drm-pdev:")
            .or_else(|| value("drm-driver:"))
            .unwrap_or_default();
        for name in ["drm-engine-render:", "drm-engine-gfx:"] {
            let Some((value, units)) = value(name).and_then(|v| v.split_once(char::is_whitespace))
            else {
                continue;
            };
            if units.trim() != "ns" {
                continue;
            }
            if let Ok(value) = value.parse::<u64>() {
                counters
                    .entry((device.to_owned(), client.to_owned(), name.to_owned()))
                    .and_modify(|old| *old = (*old).max(value))
                    .or_insert(value);
            }
        }
    }
    counters
}

fn observe_gpu(
    last: &mut Option<(Instant, HashMap<Engine, u64>)>,
    now: Instant,
    gpu: Option<HashMap<Engine, u64>>,
) -> Option<f64> {
    let Some(mut current) = gpu.filter(|counters| !counters.is_empty()) else {
        *last = None;
        return None;
    };
    let measured = last.as_ref().and_then(|(before, previous)| {
        let secs = now.saturating_duration_since(*before).as_secs_f64();
        let interval = gpu_interval(previous, &current, secs);
        // DRM busy counters can temporarily fall. Keep a floor per surviving
        // engine, even when another client appears or disappears. Do not
        // invent a percentage for a partial or regressed interval.
        for (engine, value) in &mut current {
            if let Some(floor) = previous.get(engine) {
                *value = (*value).max(*floor);
            }
        }
        interval
    });
    *last = Some((now, current));
    measured
}

fn gpu_interval(
    before: &HashMap<Engine, u64>,
    after: &HashMap<Engine, u64>,
    secs: f64,
) -> Option<f64> {
    // A new or closed client changes what is observable. Don't report a fake
    // drop/spike until the set of sampled engines is stable again.
    if before.len() != after.len() || before.is_empty() || secs <= 0.0 {
        return None;
    }
    let nanos = after.iter().try_fold(0u64, |sum, (engine, current)| {
        sum.checked_add(current.checked_sub(*before.get(engine)?)?)
    })?;
    Some((nanos as f64 / (secs * 10_000_000.0)).min(100.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_process_produces_ram_and_cpu_readings() {
        let mut probe = Probe::for_pid(std::process::id());
        let first = probe.sample().unwrap();
        let second = probe.sample().unwrap();
        assert!(first.pss_bytes > 0);
        assert!(first.pss_bytes <= first.rss_bytes);
        assert!(first.cpu_time_ms <= second.cpu_time_ms);
        assert_eq!(first.gpu_3d_pct, None);
    }

    #[test]
    fn handles_complex_process_names_and_rejects_missing_metrics() {
        let stat = "42 (a b ) name) S 0 0 0 0 0 0 0 0 0 0 41 32";
        assert_eq!(cpu_ticks(stat), Some(73));
        assert_eq!(cpu_ticks("42 (broken) S 0"), None);
        let rollup = "Pss: 14 kB\nPss_Anon: 10 kB\nPss_File: 4 kB\nPss_Shmem: 0 kB";
        assert_eq!(kib_field(rollup, "Pss:"), Some(14 * 1024));
        assert_eq!(kib_field(rollup, "Pss_Anon:"), Some(10 * 1024));
        assert_eq!(kib_field(rollup, "Pss_File:"), Some(4 * 1024));
        assert_eq!(kib_field(rollup, "Pss_Shmem:"), Some(0));
        assert_eq!(kib_field("Pss: 14 kB", "Pss_Shmem:"), None);
        assert_eq!(kib_field("Pss: 14 KiB", "Pss:"), None);
        assert_eq!(
            Probe::for_pid(u32::MAX).sample().unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn never_counts_duplicate_drm_fds_or_turns_a_missing_sensor_into_zero() {
        let record = |device, ns| {
            format!("drm-client-id: 1\ndrm-pdev: {device}\ndrm-engine-render: {ns} ns")
        };
        let a = drm_counters([record("a", 10), record("a", 12), record("b", 10)]);
        let b = drm_counters([record("a", 40_000_012), record("b", 10)]);
        assert_eq!(a.len(), 2);
        assert_eq!(gpu_interval(&a, &b, 2.0), Some(2.0));
        assert_eq!(gpu_interval(&b, &a, 2.0), None);
        assert_eq!(
            gpu_interval(&a, &drm_counters([record("a", 30)]), 2.0),
            None
        );
        assert_eq!(gpu_interval(&HashMap::new(), &HashMap::new(), 2.0), None);
        assert!(drm_counters(["drm-client-id: 1\n".to_owned()]).is_empty());
    }
}

#[cfg(test)]
mod drm_history_tests {
    use super::*;
    use std::time::Duration;

    fn trace(samples: &[&[(&str, u64)]]) -> Vec<Option<f64>> {
        let mut last = None;
        let start = Instant::now();
        samples
            .iter()
            .enumerate()
            .map(|(sec, counters)| {
                let records = counters.iter().map(|(client, ms)| {
                    format!(
                        "drm-client-id: {client}\ndrm-pdev: 0000:01:00.0\ndrm-engine-render: {} ns",
                        ms * 1_000_000
                    )
                });
                observe_gpu(
                    &mut last,
                    start + Duration::from_secs(sec as u64),
                    Some(drm_counters(records)),
                )
            })
            .collect()
    }

    #[test]
    fn lower_counter_is_not_recounted_even_after_partial_catch_up() {
        let samples: &[&[(&str, u64)]] =
            &[&[("1", 1000)], &[("1", 700)], &[("1", 900)], &[("1", 1100)]];
        assert_eq!(trace(samples), [None, None, None, Some(10.0)]);
    }

    #[test]
    fn surviving_counter_keeps_watermark_across_join_replace_and_leave() {
        let samples: &[&[(&str, u64)]] = &[
            &[("1", 1000)],
            &[("1", 700), ("2", 0)],
            &[("1", 800), ("2", 10)],
            &[("1", 850), ("3", 100)],
            &[("1", 900), ("3", 110)],
            &[("1", 950)],
            &[("1", 975)],
            &[("1", 1100)],
        ];
        assert_eq!(
            trace(samples),
            [None, None, None, None, None, None, None, Some(10.0)]
        );
    }

    #[test]
    fn absent_client_restarts_even_when_another_client_stays_visible() {
        let samples: &[&[(&str, u64)]] = &[
            &[("1", 1000), ("2", 0)],
            &[("2", 100)],
            &[("1", 10), ("2", 200)],
            &[("1", 20), ("2", 250)],
            &[],
            &[("1", 5)],
            &[("1", 35)],
        ];
        assert_eq!(
            trace(samples),
            [None, None, None, Some(6.0), None, None, Some(3.0)]
        );
    }

    #[test]
    fn engine_names_have_independent_floors_for_the_same_client() {
        let start = Instant::now();
        let mut last = None;
        let samples = [(1000, 1000), (700, 1200), (1100, 1250)];
        for (i, (render, gfx)) in samples.into_iter().enumerate() {
            let counters = drm_counters([format!(
                "drm-client-id: 3\ndrm-pdev: 0000:01:00.0\ndrm-engine-render: {} ns\ndrm-engine-gfx: {} ns",
                render * 1_000_000u64,
                gfx * 1_000_000u64
            )]);
            assert_eq!(
                observe_gpu(
                    &mut last,
                    start + Duration::from_secs(i as u64),
                    Some(counters),
                ),
                [None, None, Some(15.0)][i]
            );
        }
    }
}
