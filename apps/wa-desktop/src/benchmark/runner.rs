//! External sampler for the offline demo child. Both app drivers emit the
//! same JSONL marks; keeping the sampler outside the child avoids timing it
//! as part of the UI being compared.

use super::{
    Plan,
    probe::Probe,
    report::{Metadata, Recorder, Report},
};
use serde_json::Value;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use wacore::time::{Instant, now_utc};

const POLL: Duration = Duration::from_millis(250);
const MAX_MARKS_BYTES: u64 = 2 * 1024 * 1024;

struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

#[derive(Default)]
struct Marks {
    offset: u64,
    partial: Vec<u8>,
}

impl Marks {
    fn next(&mut self, path: &Path) -> io::Result<Vec<Value>> {
        let mut file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        if file.metadata()?.len() < self.offset {
            return Err(invalid("the child truncated its benchmark marks"));
        }
        file.seek(SeekFrom::Start(self.offset))?;
        self.append(file)
    }

    fn require_clean_end(&self, has_more_marks: bool) -> io::Result<()> {
        if has_more_marks || !self.partial.is_empty() {
            return Err(invalid("unexpected telemetry after benchmark end"));
        }
        Ok(())
    }

    fn append(&mut self, source: impl Read) -> io::Result<Vec<Value>> {
        let limit = MAX_MARKS_BYTES.saturating_sub(self.offset);
        let read = source.take(limit + 1).read_to_end(&mut self.partial)? as u64;
        if read > limit {
            return Err(invalid("the child exceeded the benchmark marks limit"));
        }
        self.offset += read;
        let Some(last_newline) = self.partial.iter().rposition(|&byte| byte == b'\n') else {
            return Ok(Vec::new());
        };
        let complete: Vec<_> = self.partial.drain(..=last_newline).collect();
        complete
            .split(|&byte| byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_slice(line).map_err(io::Error::other))
            .collect()
    }
}

fn invalid(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

const MARKS_FILE: &str = "desktop-benchmark-marks.jsonl";

fn prepare_run(run: &Path) -> io::Result<std::path::PathBuf> {
    // Refuse an existing path (even an empty folder or symlink); never touch
    // the active profile or reuse a previous run's samples.
    fs::DirBuilder::new().mode(0o700).create(run)?;
    run.canonicalize()
}

/// Launch a child of this executable with isolated, offline fixture data.
/// An invalid comparison can still produce a useful diagnostic report.
pub fn measure_offline(reference_demo: &Path, run: &Path) -> io::Result<()> {
    let fixtures = reference_demo.canonicalize()?;
    if !fixtures.is_dir() {
        return Err(invalid("reference demo must be a directory"));
    }
    let run = prepare_run(run)?;
    let cache = run.join("fixture-cache");
    let mut child = Command::new(std::env::current_exe()?);
    child
        .arg("--benchmark-child")
        .arg(fixtures)
        .arg(&cache)
        .stdin(Stdio::null());
    for (key, name) in [
        ("XDG_DATA_HOME", "data"),
        ("XDG_CACHE_HOME", "cache"),
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_STATE_HOME", "state"),
    ] {
        let dir = run.join(name);
        fs::create_dir(&dir)?;
        child.env(key, dir);
    }
    let report = measure(
        &mut child,
        &cache.join(MARKS_FILE),
        Metadata {
            label: "WA Desktop offline diagnostic".into(),
            run: 1,
            commit: option_env!("GITHUB_SHA").unwrap_or("unknown").into(),
            changes: "adapted workload; not a parity claim".into(),
            started: chrono::DateTime::from_timestamp_millis(now_utc().as_millis())
                .ok_or_else(|| invalid("invalid benchmark wall clock"))?
                .to_rfc3339(),
            os: std::env::consts::OS.into(),
            hardware: Value::Null,
            power: Value::Null,
            renderer: "verify in the child log".into(),
            source: "external Linux process sampler".into(),
        },
        || false,
    )?;
    let mut out = File::create_new(run.join("diagnostic.json"))?;
    writeln!(out, "{}", report.to_json().map_err(io::Error::other)?)
}

/// Run on a background worker. The caller supplies the command for a trusted
/// offline, fresh-profile demo, never a logged-in instance. The marks path
/// must be inside the isolated run directory and must not yet exist.
pub fn measure(
    command: &mut Command,
    marks_path: &Path,
    meta: Metadata,
    cancelled: impl Fn() -> bool,
) -> io::Result<Report> {
    if marks_path.try_exists()? {
        return Err(invalid("benchmark marks path must be fresh"));
    }
    let before = Instant::now();
    let mut child = Worker(command.spawn()?);
    let mut probe = Probe::for_pid(child.0.id());
    let mut marks = Marks::default();
    let mut recorder = Recorder::default();
    let mut phase: Option<usize> = None;
    let mut next_sample = Duration::ZERO;
    let batch = Duration::from_millis(Plan::ZEUS.sample_interval_ms);
    let deadline = Duration::from_millis(Plan::ZEUS.timeout_ms);
    loop {
        if cancelled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "benchmark cancelled",
            ));
        }
        let now = before.elapsed();
        if now >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "benchmark timed out",
            ));
        }
        let mut boundary_sample = false;
        let mut batch_marks = marks.next(marks_path)?.into_iter().peekable();
        while let Some(mark) = batch_marks.next() {
            match mark["event"].as_str() {
                Some("start") if recorder.startup.is_none() => {
                    recorder.startup = Some(before.elapsed());
                    recorder.app = mark;
                }
                Some("phase") => {
                    let next = phase.map_or(0, |n| n + 1);
                    if boundary_sample
                        || recorder.startup.is_none()
                        || Plan::ZEUS
                            .phases
                            .get(next)
                            .is_none_or(|p| mark["phase"] != p.name)
                    {
                        return Err(invalid("unexpected or batched benchmark phase transition"));
                    }
                    if let Some(previous) = phase {
                        let reading = probe.sample()?;
                        recorder
                            .record(
                                Plan::ZEUS.phases[previous].name,
                                before.elapsed(),
                                reading,
                                true,
                            )
                            .map_err(invalid)?;
                        boundary_sample = true;
                    }
                    phase = Some(next);
                    next_sample = now + batch;
                }
                Some("check") => {
                    let active = phase.ok_or_else(|| invalid("check arrived before a phase"))?;
                    let mut observed = mark;
                    // Do not trust a phase name supplied by the child. Attribute
                    // the check to the phase actually open in the mark stream.
                    observed["phase"] = Value::from(Plan::ZEUS.phases[active].name);
                    recorder.checks.push(observed);
                }
                Some("frames") => {
                    let active = phase.ok_or_else(|| invalid("frames arrived before a phase"))?;
                    let expected = Plan::ZEUS.phases[active];
                    if !expected.record_frames
                        || mark["phase"] != expected.name
                        || recorder.frames.contains_key(expected.name)
                    {
                        return Err(invalid("unexpected or duplicate frame mark"));
                    }
                    recorder.frames.insert(expected.name.to_owned(), mark);
                }
                Some("end") => {
                    marks.require_clean_end(batch_marks.peek().is_some())?;
                    let last = Plan::ZEUS.phases.len() - 1;
                    if phase != Some(last) || boundary_sample {
                        return Err(invalid(
                            "benchmark ended before its final phase could be sampled",
                        ));
                    }
                    let reading = probe.sample()?;
                    recorder
                        .record(
                            Plan::ZEUS.phases[last].name,
                            before.elapsed(),
                            reading,
                            true,
                        )
                        .map_err(invalid)?;
                    return Ok(recorder.finish(meta));
                }
                Some("failed") => return Err(invalid("benchmark child reported a failed tour")),
                _ => return Err(invalid("unexpected benchmark mark")),
            }
        }
        if let Some(status) = child.0.try_wait()? {
            return Err(io::Error::other(format!(
                "benchmark child exited before end: {status}"
            )));
        }
        if let Some(active) = phase
            && !boundary_sample
            && now >= next_sample
        {
            let reading = probe.sample()?;
            recorder
                .record(
                    Plan::ZEUS.phases[active].name,
                    before.elapsed(),
                    reading,
                    false,
                )
                .map_err(invalid)?;
            while next_sample <= now {
                next_sample += batch;
            }
        }
        std::thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_never_reuses_an_existing_directory() {
        let existing = std::env::temp_dir();
        let before = existing.metadata().unwrap();
        let error = prepare_run(&existing).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert!(before.is_dir() && existing.is_dir());
    }

    #[test]
    fn incomplete_lines_are_not_published_or_parsed_twice() {
        let mut reader = Marks::default();
        assert!(reader.append(&b"{\"event\":\"pha"[..]).unwrap().is_empty());
        let result = reader
            .append(&b"se\"}\n{\"event\":\"start\"}\n"[..])
            .unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(result[0]["event"], "phase");
        assert_eq!(result[1]["event"], "start");
        assert!(reader.append(&b""[..]).unwrap().is_empty());
    }

    #[test]
    fn complete_or_partial_telemetry_after_end_invalidates_the_run() {
        let mut reader = Marks::default();
        let complete = reader
            .append(&b"{\"event\":\"end\"}\n{\"event\":\"failed\"}\n"[..])
            .unwrap();
        assert!(reader.require_clean_end(complete.len() > 1).is_err());

        let mut reader = Marks::default();
        let complete = reader
            .append(&b"{\"event\":\"end\"}\n{\"event\""[..])
            .unwrap();
        assert_eq!(complete.len(), 1);
        assert!(reader.require_clean_end(false).is_err());

        let mut reader = Marks::default();
        let complete = reader.append(&b"{\"event\":\"end\"}\n"[..]).unwrap();
        assert_eq!(complete.len(), 1);
        assert!(reader.require_clean_end(false).is_ok());
    }

    #[test]
    fn corrupted_or_oversized_telemetry_is_not_counted() {
        let mut reader = Marks::default();
        assert!(reader.append(&b"bad line\n"[..]).is_err());
        let mut reader = Marks {
            offset: MAX_MARKS_BYTES,
            partial: Vec::new(),
        };
        assert!(reader.append(&b"1"[..]).is_err());
    }
}
