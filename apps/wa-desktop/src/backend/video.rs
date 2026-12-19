use crate::backend::media_prep::{MEDIA_THUMB_DIM, VisualMeta};
use bytes::Bytes;
use portable_atomic::{AtomicBool, Ordering};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use wacore::time::Instant;

const MAX_FPS: f64 = 60.0;
const RGBA_BYTES: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VideoError {
    #[error("Could not play the video. Check that ffmpeg is installed")]
    MissingFfmpeg,
    #[error("Could not read the video: {0}")]
    Probe(String),
    #[error("Could not play the video: {0}")]
    Decode(String),
    #[error("The video file is not on this device")]
    FileMissing,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration_ms: u64,
    pub has_audio: bool,
}

#[derive(Debug, Clone)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Bytes,
    pub position_ms: u64,
}

#[derive(Debug, Clone)]
pub enum VideoEvent {
    Ready { session: u64, info: VideoInfo },
    FrameReady { session: u64 },
    Ended { session: u64 },
    Failed { session: u64, error: VideoError },
}

impl VideoEvent {
    pub fn session(&self) -> u64 {
        match self {
            Self::Ready { session, .. }
            | Self::FrameReady { session }
            | Self::Ended { session }
            | Self::Failed { session, .. } => *session,
        }
    }
}

const DEFAULT_FPS: f64 = 25.0;

fn is_stream(line: &str, kind: &str) -> bool {
    line.trim_start().starts_with("Stream #") && line.contains(kind)
}

fn parse_duration_ms(output: &str) -> u64 {
    output
        .lines()
        .find_map(|line| line.trim_start().strip_prefix("Duration: "))
        .and_then(|rest| rest.split(',').next())
        .and_then(|clock| {
            let mut parts = clock.trim().splitn(3, ':');
            let hours: f64 = parts.next()?.parse().ok()?;
            let minutes: f64 = parts.next()?.parse().ok()?;
            let seconds: f64 = parts.next()?.parse().ok()?;
            Some(((hours * 3_600.0 + minutes * 60.0 + seconds) * 1_000.0).round() as u64)
        })
        .unwrap_or(0)
}

fn parse_size(token: &str) -> Option<(u32, u32)> {
    let (width, height) = token.trim_end_matches(',').split_once('x')?;
    let all_digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    if !all_digits(width) || !all_digits(height) {
        return None;
    }
    let size = (width.parse().ok()?, height.parse().ok()?);
    (size.0 > 0 && size.1 > 0).then_some(size)
}

fn parse_rate(stream: &str, unit: &str) -> Option<f64> {
    stream.split(", ").find_map(|segment| {
        let value = segment.trim().strip_suffix(unit)?.trim_end();
        value.parse::<f64>().ok().filter(|fps| *fps > 0.0)
    })
}

fn parse_rotation(lines: &[&str]) -> Option<f64> {
    lines
        .iter()
        .take_while(|line| !line.trim_start().starts_with("Stream #"))
        .find_map(|line| line.split_once("rotation of "))
        .and_then(|(_, rest)| rest.split_whitespace().next()?.parse().ok())
}

/// Reads `ffmpeg -i` stderr, which reports a video in the same lines `ffprobe` would.
pub fn parse_probe(output: &str) -> Result<VideoInfo, VideoError> {
    let lines: Vec<&str> = output.lines().collect();
    let Some(index) = lines.iter().position(|line| is_stream(line, "Video:")) else {
        return Err(VideoError::Probe("no video stream".to_string()));
    };
    let stream = lines[index];
    let Some((width, height)) = stream.split_whitespace().find_map(parse_size) else {
        return Err(VideoError::Probe("no video size".to_string()));
    };
    let quarter_turn = parse_rotation(&lines[index + 1..])
        .is_some_and(|degrees| (degrees.abs().round() as u64) % 180 == 90);
    let (width, height) = if quarter_turn {
        (height, width)
    } else {
        (width, height)
    };
    Ok(VideoInfo {
        width,
        height,
        fps: parse_rate(stream, "fps")
            .or_else(|| parse_rate(stream, "tbr"))
            .unwrap_or(DEFAULT_FPS),
        duration_ms: parse_duration_ms(output),
        has_audio: lines.iter().any(|line| is_stream(line, "Audio:")),
    })
}

fn scaled(length: u32, numerator: u32, denominator: u32) -> u32 {
    let denominator = u64::from(denominator.max(1));
    let value = (u64::from(length) * u64::from(numerator) + denominator / 2) / denominator;
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// Largest size with the source aspect ratio that fits inside `bounds`.
pub fn fit_within(source: (u32, u32), bounds: (u32, u32)) -> (u32, u32) {
    let (width, height) = (source.0.max(1), source.1.max(1));
    let (max_width, max_height) = (bounds.0.max(1), bounds.1.max(1));
    let width_limited =
        u64::from(width) * u64::from(max_height) >= u64::from(max_width) * u64::from(height);
    let fitted = if width_limited {
        (max_width, scaled(height, max_width, width))
    } else {
        (scaled(width, max_height, height), max_height)
    };
    (fitted.0.clamp(1, max_width), fitted.1.clamp(1, max_height))
}

/// Playback position that runs on the wall clock between corrections from the audio track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoClock {
    position_ms: u64,
    anchor: Instant,
    running: bool,
}

impl VideoClock {
    pub fn started(position_ms: u64, now: Instant) -> Self {
        Self {
            position_ms,
            anchor: now,
            running: true,
        }
    }

    pub fn at(&self, now: Instant) -> u64 {
        if !self.running {
            return self.position_ms;
        }
        let elapsed = now.saturating_duration_since(self.anchor).as_millis();
        self.position_ms
            .saturating_add(u64::try_from(elapsed).unwrap_or(u64::MAX))
    }

    pub fn synced(self, position_ms: u64, now: Instant) -> Self {
        Self {
            position_ms,
            anchor: now,
            running: self.running,
        }
    }

    pub fn paused(self, now: Instant) -> Self {
        Self {
            position_ms: self.at(now),
            anchor: now,
            running: false,
        }
    }

    pub fn resumed(self, position_ms: u64, now: Instant) -> Self {
        Self {
            position_ms,
            anchor: now,
            running: true,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct VideoDecoder {
    program: &'static str,
}

impl Default for VideoDecoder {
    fn default() -> Self {
        Self { program: "ffmpeg" }
    }
}

impl VideoDecoder {
    #[cfg(test)]
    pub fn missing() -> Self {
        Self {
            program: "wa-desktop-missing-ffmpeg",
        }
    }
}

#[derive(Debug, Clone)]
pub struct VideoRequest {
    pub session: u64,
    pub path: PathBuf,
    pub bounds: (u32, u32),
    pub start_ms: u64,
}

#[cfg(test)]
#[derive(Debug, PartialEq, Eq)]
enum PauseReadTrace {
    Waiting(u64),
    ReadWhilePaused,
}

struct Shared {
    stop: AtomicBool,
    clock: Mutex<VideoClock>,
    clock_changed: Condvar,
    child: Mutex<Option<Child>>,
    frame: Mutex<Option<VideoFrame>>,
    #[cfg(test)]
    pause_read_trace: Mutex<Option<std::sync::mpsc::SyncSender<PauseReadTrace>>>,
}

impl Shared {
    fn new(start_ms: u64) -> Self {
        Self {
            stop: AtomicBool::new(false),
            clock: Mutex::new(VideoClock::started(start_ms, Instant::now())),
            clock_changed: Condvar::new(),
            child: Mutex::new(None),
            frame: Mutex::new(None),
            #[cfg(test)]
            pause_read_trace: Mutex::new(None),
        }
    }

    fn clock(&self) -> MutexGuard<'_, VideoClock> {
        self.clock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn child(&self) -> MutexGuard<'_, Option<Child>> {
        self.child.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn frame(&self) -> MutexGuard<'_, Option<VideoFrame>> {
        self.frame.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn update_clock(&self, change: impl FnOnce(VideoClock, Instant) -> VideoClock) {
        let mut clock = self.clock();
        *clock = change(*clock, Instant::now());
        self.clock_changed.notify_all();
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn request_stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        let _clock = self.clock();
        self.clock_changed.notify_all();
    }

    /// Replaces any frame the UI has not taken yet. Returns whether the slot was empty, the only
    /// case that needs a `FrameReady`, so the UI never has more than one tick and one frame
    /// waiting however far it lags behind.
    fn offer_frame(&self, frame: VideoFrame) -> bool {
        self.frame().replace(frame).is_none()
    }

    fn take_frame(&self) -> Option<VideoFrame> {
        self.frame().take()
    }
}

/// Kills and reaps the decoder process on every exit path of the decode thread.
struct Reaper(Arc<Shared>);

impl Drop for Reaper {
    fn drop(&mut self) {
        let child = self.0.child().take();
        if let Some(mut child) = child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[derive(Clone)]
pub struct VideoEvents {
    session: u64,
    events: async_channel::Receiver<VideoEvent>,
}

impl VideoEvents {
    pub fn session(&self) -> u64 {
        self.session
    }

    pub fn stream(&self) -> impl futures::Stream<Item = VideoEvent> + Send + use<> {
        self.events.clone()
    }

    #[cfg(test)]
    pub fn try_recv(&self) -> Option<VideoEvent> {
        self.events.try_recv().ok()
    }
}

/// Dropping it stops decoding and kills the ffmpeg process.
pub struct VideoPlayback {
    shared: Arc<Shared>,
    events: VideoEvents,
}

#[derive(Clone)]
struct Senders {
    session: u64,
    events: async_channel::Sender<VideoEvent>,
}

impl Senders {
    fn send(&self, event: VideoEvent) -> bool {
        self.events.try_send(event).is_ok()
    }

    fn fail(&self, error: VideoError) {
        self.send(VideoEvent::Failed {
            session: self.session,
            error,
        });
    }

    fn ended(&self) {
        self.send(VideoEvent::Ended {
            session: self.session,
        });
    }
}

fn channels(session: u64) -> (Senders, VideoEvents) {
    let (sender, events) = async_channel::unbounded();
    (
        Senders {
            session,
            events: sender,
        },
        VideoEvents { session, events },
    )
}

impl VideoPlayback {
    pub fn open(decoder: VideoDecoder, request: VideoRequest) -> Self {
        let shared = Arc::new(Shared::new(request.start_ms));
        let (senders, events) = channels(request.session);
        let on_spawn_error = senders.clone();
        let worker = Arc::clone(&shared);
        let spawned = std::thread::Builder::new()
            .name("wa-video-decode".to_string())
            .spawn(move || decode(decoder, &request, worker, &senders));
        if let Err(err) = spawned {
            log::error!("could not start the video decode thread: {err}");
            on_spawn_error.fail(VideoError::Decode(err.to_string()));
        }
        Self { shared, events }
    }

    pub fn session(&self) -> u64 {
        self.events.session
    }

    pub fn events(&self) -> VideoEvents {
        self.events.clone()
    }

    pub fn take_frame(&self) -> Option<VideoFrame> {
        self.shared.take_frame()
    }

    #[cfg(test)]
    pub fn offer_frame(&self, frame: VideoFrame) -> bool {
        self.shared.offer_frame(frame)
    }

    pub fn sync(&self, position_ms: u64) {
        self.shared
            .update_clock(|clock, now| clock.synced(position_ms, now));
    }

    pub fn pause(&self) {
        self.shared.update_clock(VideoClock::paused);
    }

    pub fn resume(&self, position_ms: u64) {
        self.shared
            .update_clock(|clock, now| clock.resumed(position_ms, now));
    }
}

impl Drop for VideoPlayback {
    fn drop(&mut self) {
        self.shared.request_stop();
        if let Some(child) = self.shared.child().as_mut() {
            let _ = child.kill();
        }
    }
}

fn spawn_error(err: &io::Error) -> VideoError {
    match err.kind() {
        io::ErrorKind::NotFound => VideoError::MissingFfmpeg,
        _ => VideoError::Decode(err.to_string()),
    }
}

fn probe(program: &str, path: &Path) -> Result<VideoInfo, VideoError> {
    let output = Command::new(program)
        .args(["-nostdin", "-hide_banner", "-i"])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|err| spawn_error(&err))?;
    parse_probe(&String::from_utf8_lossy(&output.stderr))
}

/// One ffmpeg run reads the stream info from stderr and writes the first frame,
/// already upright and scaled to the thumbnail size, as a JPEG on stdout.
pub fn video_meta(decoder: VideoDecoder, path: &Path) -> Result<(VisualMeta, u32), VideoError> {
    let scale =
        format!("scale={MEDIA_THUMB_DIM}:{MEDIA_THUMB_DIM}:force_original_aspect_ratio=decrease");
    let output = Command::new(decoder.program)
        .args(["-nostdin", "-hide_banner", "-i"])
        .arg(path)
        .args([
            "-frames:v",
            "1",
            "-an",
            "-vf",
            &scale,
            "-c:v",
            "mjpeg",
            "-q:v",
            "5",
            "-f",
            "image2pipe",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|err| spawn_error(&err))?;
    video_meta_from(&String::from_utf8_lossy(&output.stderr), output.stdout)
}

fn video_meta_from(probe_output: &str, jpeg: Vec<u8>) -> Result<(VisualMeta, u32), VideoError> {
    let info = parse_probe(probe_output)?;
    if jpeg.is_empty() {
        return Err(VideoError::Decode("no frame for the thumbnail".to_string()));
    }
    let seconds = u32::try_from(info.duration_ms.div_ceil(1_000)).unwrap_or(u32::MAX);
    let meta = VisualMeta {
        width: info.width,
        height: info.height,
        jpeg_thumbnail: jpeg,
    };
    Ok((meta, seconds))
}

fn decode_size(info: VideoInfo, bounds: (u32, u32)) -> (u32, u32) {
    let source = (info.width, info.height);
    fit_within(
        source,
        (bounds.0.min(source.0).max(1), bounds.1.min(source.1).max(1)),
    )
}

fn spawn_decoder(
    program: &str,
    request: &VideoRequest,
    size: (u32, u32),
    fps: f64,
    shared: &Shared,
) -> Result<Option<ChildStdout>, VideoError> {
    let seconds = format!("{:.3}", request.start_ms as f64 / 1_000.0);
    let scale = format!("scale={}:{}:flags=bilinear", size.0, size.1);
    let rate = format!("{fps:.3}");
    let mut child = Command::new(program)
        .args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-ss",
            &seconds,
            "-i",
        ])
        .arg(&request.path)
        .args([
            "-an", "-sn", "-dn", "-vf", &scale, "-r", &rate, "-pix_fmt", "rgba", "-f", "rawvideo",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| spawn_error(&err))?;
    let stdout = child.stdout.take();
    let mut slot = shared.child();
    if shared.stopped() {
        let _ = child.kill();
    }
    *slot = Some(child);
    Ok(stdout)
}

fn decode(decoder: VideoDecoder, request: &VideoRequest, shared: Arc<Shared>, senders: &Senders) {
    let reaper = Reaper(shared);
    let shared = &reaper.0;
    if !request.path.is_file() {
        return senders.fail(VideoError::FileMissing);
    }
    let info = match probe(decoder.program, &request.path) {
        Ok(info) => info,
        Err(error) => return senders.fail(error),
    };
    senders.send(VideoEvent::Ready {
        session: request.session,
        info,
    });
    let size = decode_size(info, request.bounds);
    let fps = info.fps.clamp(1.0, MAX_FPS);
    let stdout = match spawn_decoder(decoder.program, request, size, fps, shared) {
        Ok(Some(stdout)) => stdout,
        Ok(None) => return senders.fail(VideoError::Decode("ffmpeg has no output".to_string())),
        Err(error) => return senders.fail(error),
    };
    shared.update_clock(|clock, now| clock.synced(request.start_ms, now));
    let outcome = pump_frames(stdout, size, fps, request.start_ms, shared, senders);
    finish(outcome, shared, senders);
}

fn finish(outcome: Pumped, shared: &Shared, senders: &Senders) {
    if shared.stopped() {
        return;
    }
    match outcome {
        Pumped::Ended { frames: 0 } => {
            let child = shared.child().take();
            match child.map(|mut child| child.wait()) {
                Some(Ok(status)) if !status.success() => senders.fail(decode_failure(status)),
                _ => senders.ended(),
            }
        }
        Pumped::Ended { .. } => senders.ended(),
        Pumped::Stopped => {}
        Pumped::Failed(error) => senders.fail(error),
    }
}

fn decode_failure(status: ExitStatus) -> VideoError {
    VideoError::Decode(format!("ffmpeg {status}"))
}

enum Pumped {
    Ended { frames: u64 },
    Stopped,
    Failed(VideoError),
}

fn frame_due_ms(start_ms: u64, index: u64, fps: f64) -> u64 {
    start_ms.saturating_add((index as f64 * 1_000.0 / fps) as u64)
}

fn wait_until_due(shared: &Shared, due_ms: u64) -> bool {
    let mut clock = shared.clock();
    loop {
        if shared.stopped() {
            return false;
        }
        let now_ms = clock.at(Instant::now());
        if clock.running && now_ms >= due_ms {
            return true;
        }
        clock = if clock.running {
            let wait = Duration::from_millis(due_ms - now_ms);
            shared
                .clock_changed
                .wait_timeout(clock, wait)
                .unwrap_or_else(PoisonError::into_inner)
                .0
        } else {
            #[cfg(test)]
            if let Some(trace) = shared
                .pause_read_trace
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
            {
                let _ = trace.try_send(PauseReadTrace::Waiting(due_ms));
            }
            shared
                .clock_changed
                .wait(clock)
                .unwrap_or_else(PoisonError::into_inner)
        };
    }
}

/// Reads each frame only once it is due and leaves it in the shared slot, replacing a frame the
/// UI has not taken yet, so at most that frame and the one on screen are held in memory.
fn pump_frames(
    mut stdout: impl Read,
    size: (u32, u32),
    fps: f64,
    start_ms: u64,
    shared: &Shared,
    senders: &Senders,
) -> Pumped {
    let frame_len = size.0 as usize * size.1 as usize * RGBA_BYTES;
    let mut frames = 0;
    loop {
        let position_ms = frame_due_ms(start_ms, frames, fps);
        if !wait_until_due(shared, position_ms) {
            return Pumped::Stopped;
        }
        let mut rgba = vec![0; frame_len];
        match stdout.read_exact(&mut rgba) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => {
                return Pumped::Ended { frames };
            }
            Err(err) => return Pumped::Failed(VideoError::Decode(err.to_string())),
        }
        let frame = VideoFrame {
            width: size.0,
            height: size.1,
            rgba: Bytes::from(rgba),
            position_ms,
        };
        let ready = VideoEvent::FrameReady {
            session: senders.session,
        };
        if shared.offer_frame(frame) && !senders.send(ready) {
            return Pumped::Stopped;
        }
        frames += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::playback::fake::wait_until;

    const PROBE_SAMPLE: &str = "\
Input #0, mov,mp4,m4a,3gp,3g2,mj2, from '/tmp/sample.mp4':
  Metadata:
    major_brand     : isom
    encoder         : Lavf63.16.100
  Duration: 00:01:03.48, start: 0.000000, bitrate: 131 kb/s
  Stream #0:0[0x1](und): Video: h264 (High 4:4:4 Predictive) (avc1 / 0x31637661), yuv444p(progressive), 640x360 [SAR 1:1 DAR 16:9], 51 kb/s, 29.97 fps, 29.97 tbr, 12800 tbn (default)
    Metadata:
      handler_name    : VideoHandler
  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 44100 Hz, mono, fltp, 68 kb/s (default)
    Metadata:
      handler_name    : SoundHandler
At least one output file must be specified
";

    #[test]
    fn probe_output_gives_size_frame_rate_duration_and_audio() {
        let info = parse_probe(PROBE_SAMPLE).expect("probe");

        assert_eq!((info.width, info.height), (640, 360));
        assert!((info.fps - 29.97).abs() < 1e-9);
        assert_eq!(info.duration_ms, 63_480);
        assert!(info.has_audio);
    }

    #[test]
    fn video_meta_gives_upright_size_whole_seconds_and_the_frame() {
        let (meta, seconds) = video_meta_from(PROBE_SAMPLE, vec![0xFF, 0xD8]).expect("meta");

        assert_eq!((meta.width, meta.height), (640, 360));
        assert_eq!(seconds, 64);
        assert_eq!(meta.jpeg_thumbnail, vec![0xFF, 0xD8]);
    }

    #[test]
    fn video_meta_without_a_frame_is_an_error() {
        assert!(matches!(
            video_meta_from(PROBE_SAMPLE, Vec::new()),
            Err(VideoError::Decode(_))
        ));
    }

    #[test]
    fn video_meta_without_ffmpeg_reports_it() {
        assert_eq!(
            video_meta(VideoDecoder::missing(), Path::new("clip.mp4")).map(|_| ()),
            Err(VideoError::MissingFfmpeg)
        );
    }

    #[test]
    fn a_rotated_phone_video_reports_its_upright_size() {
        let rotated = PROBE_SAMPLE.replace(
            "      handler_name    : VideoHandler\n",
            "      handler_name    : VideoHandler\n    Side data:\n      Display Matrix: rotation of -90.00 degrees\n",
        );

        let info = parse_probe(&rotated).expect("probe");

        assert_eq!((info.width, info.height), (360, 640));
    }

    #[test]
    fn a_silent_clip_without_a_duration_still_probes() {
        let silent: String = PROBE_SAMPLE
            .lines()
            .filter(|line| !line.contains("Audio:"))
            .map(|line| line.replace("00:01:03.48", "N/A") + "\n")
            .collect();

        let info = parse_probe(&silent).expect("probe");

        assert!(!info.has_audio);
        assert_eq!(info.duration_ms, 0);
        assert_eq!(info.width, 640);
    }

    #[test]
    fn output_without_a_video_stream_is_an_error() {
        let audio_only: String = PROBE_SAMPLE
            .lines()
            .filter(|line| !line.contains("Video:"))
            .map(|line| format!("{line}\n"))
            .collect();

        assert!(matches!(
            parse_probe(&audio_only),
            Err(VideoError::Probe(_))
        ));
    }

    #[test]
    fn fitting_keeps_the_aspect_ratio_inside_the_box() {
        assert_eq!(fit_within((1920, 1080), (1280, 1280)), (1280, 720));
        assert_eq!(fit_within((1080, 1920), (1280, 720)), (405, 720));
        assert_eq!(fit_within((640, 360), (1280, 1280)), (1280, 720));
        assert_eq!(fit_within((400, 400), (300, 200)), (200, 200));
    }

    #[test]
    fn fitting_never_exceeds_the_box() {
        let sources = [
            (1, 1),
            (3, 7),
            (641, 359),
            (1080, 1920),
            (4000, 3),
            (2, 5000),
        ];
        let boxes = [(1, 1), (5, 3), (300, 200), (1366, 768), (1, 900)];
        for source in sources {
            for bounds in boxes {
                let (w, h) = fit_within(source, bounds);
                assert!(w >= 1 && h >= 1, "{source:?} in {bounds:?}");
                assert!(w <= bounds.0 && h <= bounds.1, "{source:?} in {bounds:?}");
            }
        }
    }

    #[test]
    fn decoding_never_upscales_a_small_video() {
        let small = VideoInfo {
            width: 320,
            height: 240,
            fps: 25.0,
            duration_ms: 1_000,
            has_audio: false,
        };

        assert_eq!(decode_size(small, (1280, 720)), (320, 240));
        assert_eq!(decode_size(small, (160, 720)), (160, 120));
    }

    #[test]
    fn the_clock_runs_from_its_last_correction_and_freezes_while_paused() {
        let start = Instant::now();
        let later = |ms| start + Duration::from_millis(ms);
        let clock = VideoClock::started(1_000, start);
        assert_eq!(clock.at(later(400)), 1_400);

        let corrected = clock.synced(1_300, later(400));
        assert_eq!(corrected.at(later(500)), 1_400);

        let paused = corrected.paused(later(600));
        assert_eq!(paused.at(later(5_000)), 1_500);

        let resumed = paused.resumed(1_480, later(5_000));
        assert_eq!(resumed.at(later(5_020)), 1_500);

        assert_eq!(paused.synced(900, later(6_000)).at(later(9_000)), 900);
    }

    #[test]
    fn frames_are_due_at_the_frame_rate_from_the_start_offset() {
        assert_eq!(frame_due_ms(0, 0, 25.0), 0);
        assert_eq!(frame_due_ms(2_000, 25, 25.0), 3_000);
        assert_eq!(frame_due_ms(0, 3, 29.97), 100);
    }

    #[test]
    fn a_missing_ffmpeg_is_reported_as_an_error() {
        let playback = VideoPlayback::open(
            VideoDecoder::missing(),
            VideoRequest {
                session: 7,
                path: std::env::current_exe().expect("test binary path"),
                bounds: (640, 360),
                start_ms: 0,
            },
        );
        let events = playback.events();
        let mut event = None;
        assert!(wait_until(|| {
            event = events.try_recv();
            event.is_some()
        }));

        assert!(matches!(
            event,
            Some(VideoEvent::Failed {
                session: 7,
                error: VideoError::MissingFfmpeg
            })
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn dropping_the_playback_kills_and_reaps_a_stalled_decoder() {
        let shared = Arc::new(Shared::new(0));
        let mut child = Command::new("sleep")
            .arg("30")
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn");
        let stdout = child.stdout.take().expect("stdout");
        let proc_dir = PathBuf::from(format!("/proc/{}", child.id()));
        *shared.child() = Some(child);
        let (senders, events) = channels(1);
        let worker = Arc::clone(&shared);
        let thread = std::thread::spawn(move || {
            let reaper = Reaper(worker);
            pump_frames(stdout, (2, 2), 25.0, 0, &reaper.0, &senders)
        });
        assert!(proc_dir.exists());

        drop(VideoPlayback { shared, events });

        assert!(wait_until(|| thread.is_finished()));
        assert!(!proc_dir.exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn dropping_the_playback_does_not_wait_for_a_decoder_that_is_exiting() {
        let shared = Arc::new(Shared::new(0));
        let mut child = Command::new("sh")
            .args(["-c", "exec 1>&-; sleep 2"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn");
        let stdout = child.stdout.take().expect("stdout");
        *shared.child() = Some(child);
        let (senders, events) = channels(1);
        let worker = Arc::clone(&shared);
        std::thread::spawn(move || {
            let reaper = Reaper(worker);
            let outcome = pump_frames(stdout, (2, 2), 25.0, 0, &reaper.0, &senders);
            finish(outcome, &reaper.0, &senders);
        });
        std::thread::sleep(Duration::from_millis(300));

        let dropping = Instant::now();
        drop(VideoPlayback { shared, events });

        assert!(dropping.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn frames_nobody_takes_leave_one_tick_and_only_the_latest_frame() {
        let shared = Shared::new(10_000);
        let (senders, events) = channels(3);
        let frame_len = 2 * 2 * RGBA_BYTES;
        let decoded: Vec<u8> = (0..5u8)
            .flat_map(|index| std::iter::repeat_n(index, frame_len))
            .collect();

        let outcome = pump_frames(decoded.as_slice(), (2, 2), 25.0, 0, &shared, &senders);

        assert!(matches!(outcome, Pumped::Ended { frames: 5 }));
        assert!(matches!(
            events.try_recv(),
            Some(VideoEvent::FrameReady { session: 3 })
        ));
        assert!(events.try_recv().is_none());
        let latest = shared.take_frame().expect("pending frame");
        assert_eq!(latest.rgba.as_ref(), [4; 16]);
        assert_eq!(latest.position_ms, frame_due_ms(0, 4, 25.0));
        assert!(shared.take_frame().is_none());
    }

    #[test]
    fn already_due_frame_does_not_begin_a_new_read_after_pause() {
        struct PausingRead<'a> {
            shared: &'a Shared,
            trace: std::sync::mpsc::SyncSender<PauseReadTrace>,
            calls: usize,
        }

        impl Read for PausingRead<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.calls += 1;
                if self.calls == 1 {
                    self.shared.update_clock(|_, now| VideoClock {
                        position_ms: 80,
                        anchor: now,
                        running: false,
                    });
                    // This frame was authorized before Pause; do not drop it.
                    assert_eq!(buf.len(), 16);
                    buf.fill(0xca);
                    return Ok(buf.len());
                }
                if !self.shared.clock().running {
                    let _ = self.trace.try_send(PauseReadTrace::ReadWhilePaused);
                }
                Ok(0)
            }
        }

        for resume in [true, false] {
            let shared = Arc::new(Shared::new(0));
            let (tx, rx) = std::sync::mpsc::sync_channel(4);
            *shared.pause_read_trace.lock().unwrap() = Some(tx.clone());
            let (senders, events) = channels(7);
            let worker_shared = Arc::clone(&shared);
            let worker = std::thread::spawn(move || {
                let mut input = PausingRead {
                    shared: &worker_shared,
                    trace: tx,
                    calls: 0,
                };
                let outcome = pump_frames(&mut input, (2, 2), 25.0, 0, &worker_shared, &senders);
                let stopped = matches!(&outcome, Pumped::Stopped);
                finish(outcome, &worker_shared, &senders);
                (input.calls, stopped)
            });

            // The worker notifies exactly at the paused Condvar wait, or from
            // a bad second Read. The observer avoids sleep-based races.
            let gate = rx.recv_timeout(Duration::from_secs(5));
            let in_flight_event = events.try_recv();
            let in_flight_frame = shared.take_frame();
            let event_before_release = events.try_recv();
            if resume && matches!(&gate, Ok(PauseReadTrace::Waiting(40))) {
                shared.update_clock(|clock, now| clock.resumed(80, now));
            } else {
                shared.request_stop();
            }
            // A failed resume must also wake any still-paused worker before we fail.
            if !wait_until(|| worker.is_finished()) {
                shared.request_stop();
                if wait_until(|| worker.is_finished()) {
                    let _ = worker.join();
                }
                panic!("frame worker failed to exit after release");
            }
            let (calls, stopped) = worker.join().unwrap();
            assert_eq!(gate, Ok(PauseReadTrace::Waiting(40)));
            assert!(matches!(
                in_flight_event,
                Some(VideoEvent::FrameReady { session: 7 })
            ));
            let frame = in_flight_frame.expect("the in-flight frame was lost");
            assert_eq!(frame.position_ms, 0);
            assert_eq!(frame.rgba.as_ref(), [0xca; 16]);
            assert!(
                event_before_release.is_none(),
                "terminal event before release"
            );
            if resume {
                assert_eq!(calls, 2);
                assert!(!stopped);
                assert!(matches!(
                    events.try_recv(),
                    Some(VideoEvent::Ended { session: 7 })
                ));
            } else {
                assert_eq!(calls, 1);
                assert!(stopped);
            }
            assert!(events.try_recv().is_none());
        }
    }

    #[test]
    fn dropping_a_paused_playback_wakes_the_decoder_waiting_for_its_next_frame() {
        let shared = Arc::new(Shared::new(0));
        shared.update_clock(VideoClock::paused);
        let (_senders, events) = channels(1);
        let worker = Arc::clone(&shared);
        let thread = std::thread::spawn(move || wait_until_due(&worker, 1_000));
        std::thread::sleep(Duration::from_millis(50));

        drop(VideoPlayback { shared, events });

        assert!(wait_until(|| thread.is_finished()));
        assert!(!thread.join().expect("decoder thread"));
    }
}
