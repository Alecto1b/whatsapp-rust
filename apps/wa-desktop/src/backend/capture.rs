use crate::backend::api::VoiceClip;
use std::ffi::OsString;
use std::fmt;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;

const SAMPLE_RATE: u32 = 16_000;
const BYTES_PER_SECOND: u32 = SAMPLE_RATE * 2;
pub const WAVEFORM_LEN: usize = 64;
const WAVEFORM_PEAK: u64 = 100;
const STOP_POLL: Duration = Duration::from_millis(20);
const STOP_ATTEMPTS: u32 = 100;
const CAMERA_DEVICE: &str = "/dev/video0";

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CaptureError {
    #[error("No audio recorder found. Install pw-record or arecord")]
    NoRecorder,
    #[error("No audio was captured. Check your microphone")]
    NoAudio,
    #[error("Could not encode the recording. Check that ffmpeg is installed")]
    Encoder,
    #[error("Could not take a photo from the camera")]
    Camera,
    #[error("capture file error: {0}")]
    Io(String),
}

impl From<io::Error> for CaptureError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: &'static str,
    pub args: Vec<OsString>,
}

impl CommandSpec {
    fn new(program: &'static str, args: &[&str]) -> Self {
        Self {
            program,
            args: args.iter().map(OsString::from).collect(),
        }
    }

    fn with_path(self, path: &Path) -> Self {
        Self {
            program: self.program,
            args: self
                .args
                .into_iter()
                .chain([path.as_os_str().to_os_string()])
                .collect(),
        }
    }
}

pub trait RunningProcess: Send {
    /// Asks the process to finish its output and waits for it to exit.
    fn stop(self: Box<Self>) -> io::Result<()>;
}

pub trait ProcessLauncher: Send + Sync + fmt::Debug {
    fn spawn_to_file(
        &self,
        spec: &CommandSpec,
        stdout: &Path,
    ) -> io::Result<Box<dyn RunningProcess>>;

    /// Runs to completion and reports whether it succeeded.
    fn run(&self, spec: &CommandSpec) -> io::Result<bool>;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemLauncher;

impl ProcessLauncher for SystemLauncher {
    fn spawn_to_file(
        &self,
        spec: &CommandSpec,
        stdout: &Path,
    ) -> io::Result<Box<dyn RunningProcess>> {
        let child = Command::new(spec.program)
            .args(&spec.args)
            .stdin(Stdio::null())
            .stdout(File::create(stdout)?)
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Box::new(SystemProcess(Some(child))))
    }

    fn run(&self, spec: &CommandSpec) -> io::Result<bool> {
        Command::new(spec.program)
            .args(&spec.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
    }
}

struct SystemProcess(Option<Child>);

#[cfg(unix)]
fn interrupt(child: &Child) {
    let pid = rustix::process::Pid::from_child(child);
    let _ = rustix::process::kill_process(pid, rustix::process::Signal::INT);
}

#[cfg(not(unix))]
fn interrupt(_child: &Child) {}

impl RunningProcess for SystemProcess {
    fn stop(mut self: Box<Self>) -> io::Result<()> {
        let Some(child) = self.0.as_mut() else {
            return Ok(());
        };
        interrupt(child);
        for _ in 0..STOP_ATTEMPTS {
            if child.try_wait()?.is_some() {
                self.0 = None;
                return Ok(());
            }
            std::thread::sleep(STOP_POLL);
        }
        Ok(())
    }
}

impl Drop for SystemProcess {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawVoice {
    pcm_path: PathBuf,
    ogg_path: PathBuf,
    microphone: Option<String>,
}

impl RawVoice {
    fn segment_path(&self) -> PathBuf {
        self.pcm_path.with_extension("pcm.part")
    }

    fn remove_capture(&self) {
        let _ = std::fs::remove_file(&self.pcm_path);
        let _ = std::fs::remove_file(self.segment_path());
    }

    /// Blocking: deletes the audio captured so far and any encoded draft.
    pub fn discard(&self) {
        self.remove_capture();
        let _ = std::fs::remove_file(&self.ogg_path);
    }

    /// Blocking: deletes the captured audio once its encoded draft is sent.
    pub fn release_capture(&self) {
        self.remove_capture();
    }

    fn append_segment(&self) -> Result<(), CaptureError> {
        let segment = self.segment_path();
        let audio = std::fs::read(&segment)?;
        let mut pcm = std::fs::OpenOptions::new()
            .append(true)
            .open(&self.pcm_path)?;
        io::Write::write_all(&mut pcm, &audio)?;
        std::fs::remove_file(segment)?;
        Ok(())
    }
}

/// A live microphone capture. Dropping it releases the microphone and deletes
/// the audio, including what was captured before a pause.
pub struct VoiceRecording {
    process: Option<Box<dyn RunningProcess>>,
    raw: RawVoice,
    resumed: bool,
}

fn spawn_recorder(
    launcher: &dyn ProcessLauncher,
    output: &Path,
    microphone: Option<&str>,
) -> Result<Box<dyn RunningProcess>, CaptureError> {
    recorders(microphone)
        .iter()
        .find_map(|spec| launcher.spawn_to_file(spec, output).ok())
        .ok_or(CaptureError::NoRecorder)
}

impl fmt::Debug for VoiceRecording {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("VoiceRecording")
    }
}

impl VoiceRecording {
    /// `microphone` is the sound server's name for it, `None` records the default one.
    pub fn start(
        launcher: &dyn ProcessLauncher,
        dir: &Path,
        stem: &str,
        microphone: Option<&str>,
    ) -> Result<Self, CaptureError> {
        std::fs::create_dir_all(dir)?;
        let raw = RawVoice {
            pcm_path: dir.join(format!("{stem}.pcm")),
            ogg_path: dir.join(format!("{stem}.ogg")),
            microphone: microphone.map(str::to_owned),
        };
        let process = spawn_recorder(launcher, &raw.pcm_path, raw.microphone.as_deref())?;
        Ok(Self {
            process: Some(process),
            raw,
            resumed: false,
        })
    }

    /// Records more audio after a pause; stopping adds it to what came before.
    pub fn resume(launcher: &dyn ProcessLauncher, raw: RawVoice) -> Result<Self, CaptureError> {
        let process = spawn_recorder(launcher, &raw.segment_path(), raw.microphone.as_deref())?;
        Ok(Self {
            process: Some(process),
            raw,
            resumed: true,
        })
    }

    /// Blocking: waits for the recorder to finish writing.
    pub fn stop(mut self) -> Result<RawVoice, CaptureError> {
        if let Some(process) = self.process.take() {
            process.stop()?;
        }
        if self.resumed {
            self.raw.append_segment()?;
        }
        Ok(self.raw.clone())
    }
}

impl Drop for VoiceRecording {
    fn drop(&mut self) {
        if let Some(process) = self.process.take() {
            let _ = process.stop();
            self.raw.discard();
        }
    }
}

/// In the order they are tried.
fn recorders(microphone: Option<&str>) -> [CommandSpec; 2] {
    let rate = SAMPLE_RATE.to_string();
    let target = microphone.map(|name| ["--target", name]);
    let pipewire: Vec<&str> = [
        "--raw",
        "--rate",
        &rate,
        "--channels",
        "1",
        "--format",
        "s16",
    ]
    .into_iter()
    .chain(target.into_iter().flatten())
    .chain(["-"])
    .collect();
    let device = microphone.map(|name| format!("pulse:DEVICE={name}"));
    let alsa: Vec<&str> = ["-q", "-t", "raw", "-f", "S16_LE", "-r", &rate, "-c", "1"]
        .into_iter()
        .chain(device.iter().flat_map(|device| ["-D", device]))
        .collect();
    [
        CommandSpec::new("pw-record", &pipewire),
        CommandSpec::new("arecord", &alsa),
    ]
}

pub fn duration_secs(pcm_bytes: usize) -> u32 {
    u32::try_from(pcm_bytes)
        .unwrap_or(u32::MAX)
        .div_ceil(BYTES_PER_SECOND)
        .max(1)
}

/// 64 loudness buckets of signed 16-bit little-endian mono audio, scaled so the
/// loudest bucket is 100.
pub fn waveform(pcm: &[u8]) -> Vec<u8> {
    let samples: Vec<u64> = pcm
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u64::from(i16::from_le_bytes(*pair).unsigned_abs()))
        .collect();
    let averages: Vec<u64> = (0..WAVEFORM_LEN)
        .map(|bucket| {
            let start = bucket * samples.len() / WAVEFORM_LEN;
            let end = (bucket + 1) * samples.len() / WAVEFORM_LEN;
            let slice = &samples[start..end];
            slice
                .iter()
                .sum::<u64>()
                .checked_div(slice.len() as u64)
                .unwrap_or(0)
        })
        .collect();
    let peak = averages.iter().copied().max().unwrap_or(0).max(1);
    averages
        .into_iter()
        .map(|average| u8::try_from(average * WAVEFORM_PEAK / peak).unwrap_or(u8::MAX))
        .collect()
}

/// Blocking: encodes the capture and then deletes the raw audio.
pub fn encode_voice(
    launcher: &Arc<dyn ProcessLauncher>,
    raw: &RawVoice,
) -> Result<VoiceClip, CaptureError> {
    let clip = encode_draft(launcher, raw);
    raw.release_capture();
    clip
}

/// Blocking: encodes what was captured so far and keeps the raw audio, so the
/// recording can go on after the draft is played back.
pub fn encode_draft(
    launcher: &Arc<dyn ProcessLauncher>,
    raw: &RawVoice,
) -> Result<VoiceClip, CaptureError> {
    let pcm = std::fs::read(&raw.pcm_path).map_err(|_| CaptureError::NoAudio)?;
    if pcm.len() < 2 {
        return Err(CaptureError::NoAudio);
    }
    let rate = SAMPLE_RATE.to_string();
    let input = CommandSpec::new(
        "ffmpeg",
        &[
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "s16le",
            "-ar",
            &rate,
            "-ac",
            "1",
            "-i",
        ],
    )
    .with_path(&raw.pcm_path);
    let spec = CommandSpec {
        program: input.program,
        args: input
            .args
            .into_iter()
            .chain(["-c:a", "libopus", "-b:a", "32k", "-application", "voip"].map(OsString::from))
            .collect(),
    }
    .with_path(&raw.ogg_path);
    let encoded = launcher.run(&spec);
    if !matches!(encoded, Ok(true)) {
        return Err(CaptureError::Encoder);
    }
    Ok(VoiceClip {
        path: raw.ogg_path.clone(),
        duration_secs: duration_secs(pcm.len()),
        waveform: waveform(&pcm),
    })
}

/// Blocking: grabs one camera frame into a JPEG.
pub fn capture_photo(
    launcher: &Arc<dyn ProcessLauncher>,
    dir: &Path,
    stem: &str,
) -> Result<PathBuf, CaptureError> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("{stem}.jpg"));
    let spec = CommandSpec::new(
        "ffmpeg",
        &[
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "v4l2",
            "-i",
            CAMERA_DEVICE,
            "-frames:v",
            "1",
        ],
    )
    .with_path(&path);
    if !matches!(launcher.run(&spec), Ok(true)) || !path.exists() {
        return Err(CaptureError::Camera);
    }
    Ok(path)
}

/// Stands in for the recorder and encoder so tests never open a real device.
#[cfg(test)]
pub mod fake {
    use super::*;
    use std::sync::Mutex;

    #[derive(Debug, Default)]
    pub struct FakeLauncher {
        pub missing: Vec<&'static str>,
        pub pcm: Vec<u8>,
        pub log: Arc<Mutex<Vec<String>>>,
        pub spawned: Arc<Mutex<Vec<CommandSpec>>>,
    }

    struct FakeProcess(Arc<Mutex<Vec<String>>>);

    impl RunningProcess for FakeProcess {
        fn stop(self: Box<Self>) -> io::Result<()> {
            if let Ok(mut log) = self.0.lock() {
                log.push("stop".to_string());
            }
            Ok(())
        }
    }

    impl FakeLauncher {
        fn record(&self, program: &str) {
            if let Ok(mut log) = self.log.lock() {
                log.push(program.to_string());
            }
        }
    }

    impl ProcessLauncher for FakeLauncher {
        fn spawn_to_file(
            &self,
            spec: &CommandSpec,
            stdout: &Path,
        ) -> io::Result<Box<dyn RunningProcess>> {
            if self.missing.contains(&spec.program) {
                return Err(io::ErrorKind::NotFound.into());
            }
            self.record(spec.program);
            if let Ok(mut spawned) = self.spawned.lock() {
                spawned.push(spec.clone());
            }
            std::fs::write(stdout, &self.pcm)?;
            Ok(Box::new(FakeProcess(Arc::clone(&self.log))))
        }

        fn run(&self, spec: &CommandSpec) -> io::Result<bool> {
            if self.missing.contains(&spec.program) {
                return Err(io::ErrorKind::NotFound.into());
            }
            self.record(spec.program);
            if let Some(output) = spec.args.last() {
                std::fs::write(output, b"fake")?;
            }
            Ok(true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::FakeLauncher;
    use super::*;

    fn pcm(samples: impl Iterator<Item = i16>) -> Vec<u8> {
        samples.flat_map(i16::to_le_bytes).collect()
    }

    #[test]
    fn waveform_has_64_buckets_scaled_to_the_loudest() {
        let audio =
            pcm(std::iter::repeat_n(1_000, 3_200).chain(std::iter::repeat_n(-4_000, 3_200)));
        let wave = waveform(&audio);
        assert_eq!(wave.len(), WAVEFORM_LEN);
        assert_eq!((wave[0], wave[63]), (25, 100));
        assert_eq!(waveform(&[]), vec![0; WAVEFORM_LEN]);
    }

    #[test]
    fn duration_rounds_up_to_whole_seconds() {
        assert_eq!(duration_secs(10), 1);
        assert_eq!(duration_secs(32_000 * 3), 3);
        assert_eq!(duration_secs(32_000 * 3 + 2), 4);
    }

    #[test]
    fn recording_falls_back_to_arecord_and_encodes() {
        let dir = crate::backend::test_support::temp_dir("voice");
        let launcher: Arc<dyn ProcessLauncher> = Arc::new(FakeLauncher {
            missing: vec!["pw-record"],
            pcm: pcm(std::iter::repeat_n(500, 32_000)),
            ..FakeLauncher::default()
        });
        let recording =
            VoiceRecording::start(launcher.as_ref(), &dir, "note", None).expect("start");
        let clip = encode_voice(&launcher, &recording.stop().expect("stop")).expect("encode");
        assert_eq!(clip.duration_secs, 2);
        assert_eq!(clip.path, dir.join("note.ogg"));
        assert!(!dir.join("note.pcm").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn dropping_a_recording_stops_the_recorder_and_discards_audio() {
        let dir = crate::backend::test_support::temp_dir("voice-drop");
        let launcher = FakeLauncher::default();
        let log = Arc::clone(&launcher.log);
        drop(VoiceRecording::start(&launcher, &dir, "note", None).expect("start"));
        assert_eq!(*log.lock().expect("log"), ["pw-record", "stop"]);
        assert!(!dir.join("note.pcm").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_resumed_recording_is_added_to_the_audio_before_the_pause() {
        let dir = crate::backend::test_support::temp_dir("voice-resume");
        let launcher: Arc<dyn ProcessLauncher> = Arc::new(FakeLauncher {
            pcm: pcm(std::iter::repeat_n(500, 16_000)),
            ..FakeLauncher::default()
        });
        let raw = VoiceRecording::start(launcher.as_ref(), &dir, "note", None)
            .and_then(VoiceRecording::stop)
            .expect("first part");
        let draft = encode_draft(&launcher, &raw).expect("draft");
        assert_eq!(draft.duration_secs, 1);

        let raw = VoiceRecording::resume(launcher.as_ref(), raw)
            .and_then(VoiceRecording::stop)
            .expect("second part");
        let clip = encode_voice(&launcher, &raw).expect("encode");

        assert_eq!(clip.duration_secs, 2);
        assert!(!dir.join("note.pcm").exists());
        assert!(!dir.join("note.pcm.part").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn dropping_a_resumed_recording_deletes_the_audio_from_before_the_pause() {
        let dir = crate::backend::test_support::temp_dir("voice-resume-drop");
        let launcher: Arc<dyn ProcessLauncher> = Arc::new(FakeLauncher {
            pcm: pcm(std::iter::repeat_n(500, 16_000)),
            ..FakeLauncher::default()
        });
        let raw = VoiceRecording::start(launcher.as_ref(), &dir, "note", None)
            .and_then(VoiceRecording::stop)
            .expect("first part");
        let draft = encode_draft(&launcher, &raw).expect("draft");

        drop(VoiceRecording::resume(launcher.as_ref(), raw).expect("resume"));

        assert!(!dir.join("note.pcm").exists());
        assert!(!dir.join("note.pcm.part").exists());
        assert!(!draft.path.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn either_recorder_is_pointed_at_the_chosen_microphone() {
        let dir = crate::backend::test_support::temp_dir("voice-device");
        let args = |missing: Vec<&'static str>, microphone| {
            let launcher = FakeLauncher {
                missing,
                ..FakeLauncher::default()
            };
            drop(VoiceRecording::start(&launcher, &dir, "note", microphone).expect("start"));
            let spawned = launcher.spawned.lock().expect("spawned");
            let args: Vec<String> = spawned[0]
                .args
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            args.join(" ")
        };

        let chosen = args(Vec::new(), Some("usb_mic"));
        assert!(
            chosen.contains("--target usb_mic") && chosen.ends_with(" -"),
            "{chosen}"
        );
        let fallback = args(vec!["pw-record"], Some("usb_mic"));
        assert!(fallback.contains("-D pulse:DEVICE=usb_mic"), "{fallback}");
        assert!(!args(Vec::new(), None).contains("--target"));
        assert!(!args(vec!["pw-record"], None).contains("-D"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn resuming_keeps_the_chosen_microphone_on_both_recorders() {
        for (missing, target) in [
            (vec![], "--target usb_mic"),
            (vec!["pw-record"], "-D pulse:DEVICE=usb_mic"),
        ] {
            let dir = crate::backend::test_support::temp_dir("voice-resume-device");
            let launcher = FakeLauncher {
                missing,
                ..FakeLauncher::default()
            };
            let raw = VoiceRecording::start(&launcher, &dir, "note", Some("usb_mic"))
                .and_then(VoiceRecording::stop)
                .expect("first part");
            drop(VoiceRecording::resume(&launcher, raw).expect("resume"));

            let spawned = launcher.spawned.lock().expect("spawned");
            assert_eq!(spawned.len(), 2);
            for command in spawned.iter() {
                let args = command
                    .args
                    .iter()
                    .map(|arg| arg.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join(" ");
                assert!(args.contains(target), "{args}");
            }
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn missing_recorders_and_silence_are_reported() {
        let dir = crate::backend::test_support::temp_dir("voice-none");
        let none = FakeLauncher {
            missing: vec!["pw-record", "arecord"],
            ..FakeLauncher::default()
        };
        assert_eq!(
            VoiceRecording::start(&none, &dir, "a", None).err(),
            Some(CaptureError::NoRecorder)
        );
        let silent: Arc<dyn ProcessLauncher> = Arc::new(FakeLauncher::default());
        let recording = VoiceRecording::start(silent.as_ref(), &dir, "b", None).expect("start");
        assert_eq!(
            encode_voice(&silent, &recording.stop().expect("stop")),
            Err(CaptureError::NoAudio)
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
