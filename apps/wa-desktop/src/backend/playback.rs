use crate::backend::audio_devices::system::{open_device, stream_config};
use crate::backend::audio_devices::{AudioRouter, DeviceId, DeviceKind};
use crate::backend::calls::cpal_audio::output_stream_with_layout;
use cpal::traits::{DeviceTrait, StreamTrait};
use portable_atomic::{AtomicU64, Ordering};
use ringbuf::traits::{Observer, Producer, Split};
use ringbuf::{HeapProd, HeapRb};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, mpsc};
use std::time::Duration;
use wacore::time::Instant;

const PUMP_INTERVAL: Duration = Duration::from_millis(10);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
const DECODED_CHUNK_BYTES: usize = 8_192;
const DECODED_CHUNK_QUEUE: usize = 8;
const PLAYBACK_PERIODS_PER_SECOND: u32 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlaybackSpeed {
    #[default]
    X1,
    X1_5,
    X2,
}

impl PlaybackSpeed {
    pub fn next(self) -> Self {
        match self {
            Self::X1 => Self::X1_5,
            Self::X1_5 => Self::X2,
            Self::X2 => Self::X1,
        }
    }

    pub fn factor(self) -> f32 {
        match self {
            Self::X1 => 1.0,
            Self::X1_5 => 1.5,
            Self::X2 => 2.0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::X1 => "1×",
            Self::X1_5 => "1.5×",
            Self::X2 => "2×",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlaybackError {
    #[error("Could not play the audio. Check that ffmpeg is installed")]
    MissingFfmpeg,
    #[error("Could not play the audio: {0}")]
    Decode(String),
    #[error("No audio output is available: {0}")]
    Device(String),
    #[error("The audio file is not on this device")]
    FileMissing,
    #[error("Audio playback is unavailable")]
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaybackEvent {
    Progress { session: u64, position_ms: u64 },
    Finished { session: u64 },
    Failed { session: u64, error: PlaybackError },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlaybackChannels {
    #[default]
    Mono,
    Stereo,
}

impl PlaybackChannels {
    const fn for_device(channels: u16) -> Self {
        if channels == 2 {
            Self::Stereo
        } else {
            Self::Mono
        }
    }

    const fn count(self) -> usize {
        match self {
            Self::Mono => 1,
            Self::Stereo => 2,
        }
    }

    fn frames(self, samples: u64) -> u64 {
        samples / self.count() as u64
    }
}

#[derive(Debug, Clone, Copy)]
pub struct DecodeRequest<'a> {
    pub path: &'a Path,
    pub start_ms: u64,
    pub speed: PlaybackSpeed,
    pub sample_rate: u32,
    pub channels: PlaybackChannels,
}

pub enum Pull {
    Samples(Vec<i16>),
    Pending,
    Finished,
    Failed(PlaybackError),
}

pub trait PcmStream {
    fn pull(&mut self) -> Pull;
}

pub trait Decoder: Send {
    fn open(&self, request: DecodeRequest<'_>) -> Result<Box<dyn PcmStream>, PlaybackError>;
}

pub trait AudioSink {
    fn sample_rate(&self) -> u32;
    fn channels(&self) -> PlaybackChannels {
        PlaybackChannels::Mono
    }
    fn write(&mut self, samples: &[i16]) -> usize;
    fn queued(&self) -> usize;
}

pub trait AudioOutput: Send {
    fn open(&self) -> Result<Box<dyn AudioSink>, PlaybackError>;
}

pub fn position_ms(
    start_ms: u64,
    played_frames: u64,
    sample_rate: u32,
    speed: PlaybackSpeed,
) -> u64 {
    let played_ms =
        played_frames as f64 * 1_000.0 * f64::from(speed.factor()) / f64::from(sample_rate.max(1));
    start_ms.saturating_add(played_ms as u64)
}

enum EngineCommand {
    Play {
        session: u64,
        path: PathBuf,
        start_ms: u64,
        speed: PlaybackSpeed,
    },
    Pause,
    Stop,
}

pub struct PlaybackEngine {
    commands: mpsc::Sender<EngineCommand>,
    events: async_channel::Receiver<PlaybackEvent>,
    session: AtomicU64,
}

impl PlaybackEngine {
    pub fn new(decoder: Box<dyn Decoder>, output: Box<dyn AudioOutput>) -> Self {
        let (commands, command_rx) = mpsc::channel();
        let (event_tx, events) = async_channel::unbounded();
        let spawned = std::thread::Builder::new()
            .name("wa-playback".to_string())
            .spawn(move || run(command_rx, event_tx, decoder.as_ref(), output.as_ref()));
        if let Err(err) = spawned {
            log::error!("could not start the playback thread: {err}");
        }
        Self {
            commands,
            events,
            session: AtomicU64::new(0),
        }
    }

    pub fn system(router: AudioRouter) -> Self {
        Self::new(
            Box::new(FfmpegDecoder::default()),
            Box::new(CpalOutput(router)),
        )
    }

    pub fn play(
        &self,
        path: &Path,
        start_ms: u64,
        speed: PlaybackSpeed,
    ) -> Result<(), PlaybackError> {
        let session = self.session.fetch_add(1, Ordering::Relaxed) + 1;
        self.commands
            .send(EngineCommand::Play {
                session,
                path: path.to_path_buf(),
                start_ms,
                speed,
            })
            .map_err(|_| PlaybackError::Unavailable)
    }

    pub fn pause(&self) {
        let _ = self.commands.send(EngineCommand::Pause);
    }

    pub fn stop(&self) {
        let _ = self.commands.send(EngineCommand::Stop);
    }

    pub fn session(&self) -> u64 {
        self.session.load(Ordering::Relaxed)
    }

    /// Makes every report still queued for the current session stale.
    pub fn retire_session(&self) {
        self.session.fetch_add(1, Ordering::Relaxed);
    }

    pub fn events(&self) -> async_channel::Receiver<PlaybackEvent> {
        self.events.clone()
    }
}

fn run(
    commands: mpsc::Receiver<EngineCommand>,
    events: async_channel::Sender<PlaybackEvent>,
    decoder: &dyn Decoder,
    output: &dyn AudioOutput,
) {
    let emit = |event: PlaybackEvent| {
        let _ = events.try_send(event);
    };
    let mut current: Option<Active> = None;
    loop {
        let command = if current.is_some() {
            match commands.recv_timeout(PUMP_INTERVAL) {
                Ok(command) => Some(command),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match commands.recv() {
                Ok(command) => Some(command),
                Err(mpsc::RecvError) => return,
            }
        };
        match command {
            Some(EngineCommand::Play {
                session,
                path,
                start_ms,
                speed,
            }) => {
                drop(current.take());
                match Active::start(decoder, output, session, &path, start_ms, speed) {
                    Ok(active) => current = Some(active),
                    Err(error) => emit(PlaybackEvent::Failed { session, error }),
                }
            }
            Some(EngineCommand::Pause) => {
                if let Some(active) = current.take() {
                    emit(active.progress());
                }
            }
            Some(EngineCommand::Stop) => current = None,
            None => {}
        }
        let Some(active) = current.as_mut() else {
            continue;
        };
        match active.pump() {
            Ok(false) => {
                if active.reported_at.elapsed() >= PROGRESS_INTERVAL {
                    active.reported_at = Instant::now();
                    emit(active.progress());
                }
            }
            Ok(true) => {
                let session = active.session;
                current = None;
                emit(PlaybackEvent::Finished { session });
            }
            Err(error) => {
                let session = active.session;
                current = None;
                emit(PlaybackEvent::Failed { session, error });
            }
        }
    }
}

/// Field order matters: the decoder is dropped, and its process killed, before the device closes.
struct Active {
    stream: Box<dyn PcmStream>,
    sink: Box<dyn AudioSink>,
    session: u64,
    start_ms: u64,
    speed: PlaybackSpeed,
    pending: Vec<i16>,
    offset: usize,
    written: u64,
    decoded: bool,
    reported_at: Instant,
}

impl Active {
    fn start(
        decoder: &dyn Decoder,
        output: &dyn AudioOutput,
        session: u64,
        path: &Path,
        start_ms: u64,
        speed: PlaybackSpeed,
    ) -> Result<Self, PlaybackError> {
        let sink = output.open()?;
        let stream = decoder.open(DecodeRequest {
            path,
            start_ms,
            speed,
            sample_rate: sink.sample_rate(),
            channels: sink.channels(),
        })?;
        Ok(Self {
            stream,
            sink,
            session,
            start_ms,
            speed,
            pending: Vec::new(),
            offset: 0,
            written: 0,
            decoded: false,
            reported_at: Instant::now(),
        })
    }

    fn progress(&self) -> PlaybackEvent {
        let samples = self.written.saturating_sub(self.sink.queued() as u64);
        let played = self.sink.channels().frames(samples);
        PlaybackEvent::Progress {
            session: self.session,
            position_ms: position_ms(self.start_ms, played, self.sink.sample_rate(), self.speed),
        }
    }

    fn pump(&mut self) -> Result<bool, PlaybackError> {
        loop {
            if let Some(rest) = self.pending.get(self.offset..)
                && !rest.is_empty()
            {
                let taken = self.sink.write(rest);
                self.offset += taken;
                self.written += taken as u64;
                if taken == 0 {
                    break;
                }
                continue;
            }
            if self.decoded {
                break;
            }
            match self.stream.pull() {
                Pull::Samples(samples) => {
                    if !samples.len().is_multiple_of(self.sink.channels().count()) {
                        return Err(PlaybackError::Decode("partial PCM frame".to_owned()));
                    }
                    self.pending = samples;
                    self.offset = 0;
                }
                Pull::Pending => break,
                Pull::Finished => self.decoded = true,
                Pull::Failed(error) => return Err(error),
            }
        }
        Ok(self.decoded && self.offset >= self.pending.len() && self.sink.queued() == 0)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FfmpegDecoder {
    program: &'static str,
}

impl Default for FfmpegDecoder {
    fn default() -> Self {
        Self { program: "ffmpeg" }
    }
}

impl FfmpegDecoder {
    fn spawn(&self, request: DecodeRequest<'_>) -> Result<FfmpegStream, PlaybackError> {
        let seconds = format!("{:.3}", request.start_ms as f64 / 1_000.0);
        let tempo = format!("atempo={}", request.speed.factor());
        let rate = request.sample_rate.to_string();
        let channels = request.channels;
        let channel_arg = channels.count().to_string();
        let mut child = Command::new(self.program)
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-ss",
                &seconds,
                "-i",
            ])
            .arg(request.path)
            .args([
                "-filter:a",
                &tempo,
                "-f",
                "s16le",
                "-ac",
                &channel_arg,
                "-ar",
                &rate,
                "-",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| match err.kind() {
                io::ErrorKind::NotFound => PlaybackError::MissingFfmpeg,
                _ => PlaybackError::Decode(err.to_string()),
            })?;
        let stdout = child.stdout.take();
        let (sender, chunks) = mpsc::sync_channel(DECODED_CHUNK_QUEUE);
        let stream = FfmpegStream { child, chunks };
        let stdout =
            stdout.ok_or_else(|| PlaybackError::Decode("ffmpeg has no output".to_string()))?;
        std::thread::Builder::new()
            .name("wa-playback-decode".to_string())
            .spawn(move || read_pcm(stdout, channels, &sender))
            .map_err(|err| PlaybackError::Decode(err.to_string()))?;
        Ok(stream)
    }
}

impl Decoder for FfmpegDecoder {
    fn open(&self, request: DecodeRequest<'_>) -> Result<Box<dyn PcmStream>, PlaybackError> {
        if !request.path.is_file() {
            return Err(PlaybackError::FileMissing);
        }
        Ok(Box::new(self.spawn(request)?))
    }
}

struct FfmpegStream {
    child: Child,
    chunks: mpsc::Receiver<Result<Vec<i16>, PlaybackError>>,
}

impl FfmpegStream {
    #[cfg(test)]
    fn pid(&self) -> u32 {
        self.child.id()
    }
}

impl PcmStream for FfmpegStream {
    fn pull(&mut self) -> Pull {
        match self.chunks.try_recv() {
            Ok(Ok(samples)) => Pull::Samples(samples),
            Ok(Err(error)) => Pull::Failed(error),
            Err(mpsc::TryRecvError::Empty) => Pull::Pending,
            Err(mpsc::TryRecvError::Disconnected) => match self.child.wait() {
                Ok(status) if status.success() => Pull::Finished,
                Ok(status) => Pull::Failed(PlaybackError::Decode(format!("ffmpeg {status}"))),
                Err(err) => Pull::Failed(PlaybackError::Decode(err.to_string())),
            },
        }
    }
}

impl Drop for FfmpegStream {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn read_pcm(
    mut stdout: impl Read,
    channels: PlaybackChannels,
    chunks: &mpsc::SyncSender<Result<Vec<i16>, PlaybackError>>,
) {
    let mut buf = vec![0u8; DECODED_CHUNK_BYTES];
    let frame_bytes = size_of::<i16>() * channels.count();
    let mut filled = 0;
    loop {
        let read = match stdout.read(&mut buf[filled..]) {
            Ok(0) => {
                if filled != 0 {
                    let _ = chunks.send(Err(PlaybackError::Decode("partial PCM frame".to_owned())));
                }
                return;
            }
            Ok(read) => read,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => {
                let _ = chunks.send(Err(PlaybackError::Decode(err.to_string())));
                return;
            }
        };
        let total = filled + read;
        let complete = total / frame_bytes * frame_bytes;
        let (pairs, _) = buf[..complete].as_chunks::<2>();
        let samples: Vec<i16> = pairs.iter().map(|pair| i16::from_le_bytes(*pair)).collect();
        filled = total - complete;
        buf.copy_within(complete..total, 0);
        if !samples.is_empty() && chunks.send(Ok(samples)).is_err() {
            return;
        }
    }
}

#[derive(Debug, Clone)]
pub struct CpalOutput(AudioRouter);

impl AudioOutput for CpalOutput {
    fn open(&self) -> Result<Box<dyn AudioSink>, PlaybackError> {
        let target = self.0.target(DeviceKind::Speaker);
        open_sink(target.as_ref()).or_else(|error| match target {
            Some(_) => open_sink(None),
            None => Err(error),
        })
    }
}

pub(super) struct SendToneQueue {
    sender: mpsc::SyncSender<u64>,
    generation: Arc<AtomicU64>,
}

impl SendToneQueue {
    pub(super) fn enqueue(&self) {
        let _ = self
            .sender
            .try_send(self.generation.load(Ordering::Acquire));
    }

    pub(super) fn invalidate(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }
}

/// Keep tone playback separate from voice notes and coalesce bursts of sends.
pub(super) fn send_tone_worker(router: AudioRouter) -> SendToneQueue {
    let (sender, rx) = mpsc::sync_channel(1);
    let generation = Arc::new(AtomicU64::new(1));
    let worker_generation = Arc::clone(&generation);
    let started = std::thread::Builder::new()
        .name("wa-send-tone".into())
        .spawn(move || {
            let output = CpalOutput(router);
            while let Ok(ticket) = rx.recv() {
                let is_current = || worker_generation.load(Ordering::Acquire) == ticket;
                if let Err(error) = play_send_tone(&output, is_current) {
                    log::debug!("outgoing tone unavailable: {error}");
                }
                // Do not replay a backlog after a slow device open.
                let _ = rx.try_recv();
            }
        });
    if let Err(error) = started {
        log::debug!("outgoing tone thread unavailable: {error}");
    }
    SendToneQueue { sender, generation }
}

fn play_send_tone(
    output: &dyn AudioOutput,
    is_current: impl Fn() -> bool,
) -> Result<(), PlaybackError> {
    if !is_current() {
        return Ok(());
    }
    let mut sink = output.open()?;
    // Opening a device may block while the setting or linked account changes.
    if !is_current() {
        return Ok(());
    }
    let channels = sink.channels().count();
    let frames = (sink.sample_rate() as usize * 72 / 1_000).max(1);
    // Original short sine cue, with fade-in/out and quiet amplitude.
    let pcm: Vec<i16> = (0..frames)
        .flat_map(|frame| {
            let phase = frame as f32 / frames as f32;
            let envelope = (phase * std::f32::consts::PI).sin().powi(2);
            let wave = (std::f32::consts::TAU * 48.0 * phase).sin();
            std::iter::repeat_n((1_800.0 * envelope * wave) as i16, channels)
        })
        .collect();
    let until = Instant::now() + Duration::from_millis(180);
    let mut consumed = 0;
    while is_current() && Instant::now() < until {
        if consumed < pcm.len() {
            consumed += sink.write(&pcm[consumed..]);
        }
        if consumed == pcm.len() && sink.queued() == 0 {
            // Let the host deliver the final buffered period.
            std::thread::sleep(Duration::from_millis(50));
            break;
        }
        std::thread::sleep(PUMP_INTERVAL);
    }
    Ok(())
}

fn open_sink(target: Option<&DeviceId>) -> Result<Box<dyn AudioSink>, PlaybackError> {
    let device = open_device(DeviceKind::Speaker, target)
        .ok_or_else(|| PlaybackError::Device("no speaker was found".to_string()))?;
    let supported = device
        .default_output_config()
        .map_err(|e| PlaybackError::Device(e.to_string()))?;
    let format = supported.sample_format();
    let config = stream_config(supported, target, PLAYBACK_PERIODS_PER_SECOND);
    let sample_rate = config.sample_rate;
    let channels = PlaybackChannels::for_device(config.channels);
    let frame_capacity = (sample_rate as usize / 2).max(1);
    let (producer, consumer) = HeapRb::<i16>::new(frame_capacity * channels.count()).split();
    let stream = output_stream_with_layout(
        &device,
        config,
        format,
        consumer,
        channels == PlaybackChannels::Stereo,
        |error| log::warn!("playback stream error: {error}"),
    )
    .map_err(|e| PlaybackError::Device(e.to_string()))?;
    stream
        .play()
        .map_err(|e| PlaybackError::Device(e.to_string()))?;
    Ok(Box::new(CpalSink {
        producer,
        sample_rate,
        channels,
        _stream: stream,
    }))
}

struct CpalSink {
    producer: HeapProd<i16>,
    sample_rate: u32,
    channels: PlaybackChannels,
    _stream: cpal::Stream,
}

impl AudioSink for CpalSink {
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn channels(&self) -> PlaybackChannels {
        self.channels
    }

    fn write(&mut self, samples: &[i16]) -> usize {
        let count = self.channels.count();
        let writable = samples.len().min(self.producer.vacant_len()) / count * count;
        self.producer.push_slice(&samples[..writable])
    }

    fn queued(&self) -> usize {
        self.producer.occupied_len()
    }
}

#[cfg(test)]
pub mod fake {
    use super::*;
    use std::sync::{Arc, Mutex};

    pub const FAKE_RATE: u32 = 48_000;

    /// Endless streams stay open until dropped, finite ones end after `samples`.
    #[derive(Debug, Clone, Default)]
    pub struct FakeDecoder {
        pub samples: Option<usize>,
        pub missing: bool,
        pub opened: Arc<Mutex<Vec<(PathBuf, u64, PlaybackSpeed)>>>,
        pub live: Arc<Mutex<Vec<PathBuf>>>,
    }

    impl FakeDecoder {
        pub fn live_paths(&self) -> Vec<PathBuf> {
            self.live
                .lock()
                .map(|live| live.clone())
                .unwrap_or_default()
        }

        pub fn opened(&self) -> Vec<(PathBuf, u64, PlaybackSpeed)> {
            self.opened.lock().map(|o| o.clone()).unwrap_or_default()
        }
    }

    struct FakeStream {
        path: PathBuf,
        remaining: Option<usize>,
        live: Arc<Mutex<Vec<PathBuf>>>,
    }

    impl PcmStream for FakeStream {
        fn pull(&mut self) -> Pull {
            match self.remaining {
                None => Pull::Pending,
                Some(0) => Pull::Finished,
                Some(left) => {
                    let take = left.min(4_800);
                    self.remaining = Some(left - take);
                    Pull::Samples(vec![0; take])
                }
            }
        }
    }

    impl Drop for FakeStream {
        fn drop(&mut self) {
            if let Ok(mut live) = self.live.lock()
                && let Some(index) = live.iter().position(|p| *p == self.path)
            {
                live.remove(index);
            }
        }
    }

    impl Decoder for FakeDecoder {
        fn open(&self, request: DecodeRequest<'_>) -> Result<Box<dyn PcmStream>, PlaybackError> {
            if self.missing {
                return Err(PlaybackError::FileMissing);
            }
            let path = request.path.to_path_buf();
            if let Ok(mut opened) = self.opened.lock() {
                opened.push((path.clone(), request.start_ms, request.speed));
            }
            if let Ok(mut live) = self.live.lock() {
                live.push(path.clone());
            }
            Ok(Box::new(FakeStream {
                path,
                remaining: self.samples,
                live: Arc::clone(&self.live),
            }))
        }
    }

    #[derive(Debug, Clone, Copy, Default)]
    pub struct FakeOutput;

    struct FakeSink;

    impl AudioSink for FakeSink {
        fn sample_rate(&self) -> u32 {
            FAKE_RATE
        }

        fn write(&mut self, samples: &[i16]) -> usize {
            samples.len()
        }

        fn queued(&self) -> usize {
            0
        }
    }

    impl AudioOutput for FakeOutput {
        fn open(&self) -> Result<Box<dyn AudioSink>, PlaybackError> {
            Ok(Box::new(FakeSink))
        }
    }

    pub fn engine(decoder: &FakeDecoder) -> PlaybackEngine {
        PlaybackEngine::new(Box::new(decoder.clone()), Box::new(FakeOutput))
    }

    pub fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if condition() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        condition()
    }
}

#[cfg(test)]
mod tests {
    use super::fake::{FAKE_RATE, FakeDecoder, FakeOutput, engine, wait_until};
    use super::*;

    fn next_event(engine: &PlaybackEngine) -> Option<PlaybackEvent> {
        let events = engine.events();
        let mut found = None;
        wait_until(|| {
            found = events.try_recv().ok();
            found.is_some()
        });
        found
    }

    fn events_until_end(engine: &PlaybackEngine) -> Vec<PlaybackEvent> {
        std::iter::from_fn(|| next_event(engine))
            .scan(false, |done, event| {
                if *done {
                    return None;
                }
                *done = !matches!(event, PlaybackEvent::Progress { .. });
                Some(event)
            })
            .collect()
    }

    #[test]
    fn invalidated_send_cue_never_opens_output_or_writes_after_an_open_race() {
        struct DisablingOutput {
            epoch: Arc<AtomicU64>,
            opens: AtomicU64,
        }

        impl AudioOutput for DisablingOutput {
            fn open(&self) -> Result<Box<dyn AudioSink>, PlaybackError> {
                self.opens.fetch_add(1, Ordering::Relaxed);
                self.epoch.fetch_add(1, Ordering::AcqRel);
                Ok(Box::new(SilentUntilCancelled))
            }
        }

        struct SilentUntilCancelled;
        impl AudioSink for SilentUntilCancelled {
            fn sample_rate(&self) -> u32 {
                FAKE_RATE
            }

            fn write(&mut self, _: &[i16]) -> usize {
                panic!("stale cue reached the audio sink");
            }

            fn queued(&self) -> usize {
                0
            }
        }

        let (sender, tickets) = mpsc::sync_channel(1);
        let generation = Arc::new(AtomicU64::new(1));
        let queue = SendToneQueue {
            sender,
            generation: Arc::clone(&generation),
        };
        let output = DisablingOutput {
            epoch: generation,
            opens: AtomicU64::new(0),
        };
        queue.enqueue();
        queue.invalidate();
        let queued_before_disable = tickets.recv().unwrap();
        assert_eq!(queued_before_disable, 1);
        play_send_tone(&output, || {
            output.epoch.load(Ordering::Acquire) == queued_before_disable
        })
        .unwrap();
        assert_eq!(output.opens.load(Ordering::Relaxed), 0);

        queue.enqueue();
        let queued_before_open = tickets.recv().unwrap();
        play_send_tone(&output, || {
            output.epoch.load(Ordering::Acquire) == queued_before_open
        })
        .unwrap();
        assert_eq!(output.opens.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn speed_cycles_one_one_and_a_half_two_and_back() {
        assert_eq!(PlaybackSpeed::X1.next(), PlaybackSpeed::X1_5);
        assert_eq!(PlaybackSpeed::X1_5.next(), PlaybackSpeed::X2);
        assert_eq!(PlaybackSpeed::X2.next(), PlaybackSpeed::X1);
        assert_eq!(
            [PlaybackSpeed::X1, PlaybackSpeed::X1_5, PlaybackSpeed::X2].map(PlaybackSpeed::factor),
            [1.0, 1.5, 2.0]
        );
    }

    #[test]
    fn position_counts_played_samples_at_the_playback_speed_from_the_start_offset() {
        assert_eq!(position_ms(0, 48_000, 48_000, PlaybackSpeed::X1), 1_000);
        assert_eq!(position_ms(2_000, 24_000, 48_000, PlaybackSpeed::X2), 3_000);
        assert_eq!(position_ms(500, 44_100, 44_100, PlaybackSpeed::X1_5), 2_000);
    }

    #[test]
    fn stereo_position_counts_frames_not_interleaved_samples() {
        assert_eq!(PlaybackChannels::for_device(2), PlaybackChannels::Stereo);
        assert_eq!(PlaybackChannels::for_device(1), PlaybackChannels::Mono);
        assert_eq!(PlaybackChannels::for_device(6), PlaybackChannels::Mono);
        let played = PlaybackChannels::Stereo.frames(96_000 - 48_000);
        assert_eq!(position_ms(300, played, 48_000, PlaybackSpeed::X1_5), 1_050);
    }

    #[test]
    fn pcm_reader_keeps_stereo_frames_aligned_across_short_reads() {
        struct Bytewise<'a>(&'a [u8]);
        impl Read for Bytewise<'_> {
            fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
                if let Some((&byte, rest)) = self.0.split_first() {
                    output[0] = byte;
                    self.0 = rest;
                    Ok(1)
                } else {
                    Ok(0)
                }
            }
        }

        let samples = [11i16, -22, 33, -44];
        let bytes: Vec<_> = samples.into_iter().flat_map(i16::to_le_bytes).collect();
        let (tx, rx) = mpsc::sync_channel(3);
        read_pcm(Bytewise(&bytes), PlaybackChannels::Stereo, &tx);
        assert_eq!(rx.try_recv().unwrap().unwrap(), [11, -22]);
        assert_eq!(rx.try_recv().unwrap().unwrap(), [33, -44]);

        read_pcm(Bytewise(&bytes[..6]), PlaybackChannels::Stereo, &tx);
        assert_eq!(rx.try_recv().unwrap().unwrap(), [11, -22]);
        assert!(matches!(
            rx.try_recv().unwrap(),
            Err(PlaybackError::Decode(_))
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn stereo_decoder_preserves_distinct_channels_in_a_real_wav() {
        if !Command::new("ffmpeg")
            .arg("-version")
            .output()
            .is_ok_and(|output| output.status.success())
        {
            return;
        }
        let dir = crate::backend::test_support::temp_dir("stereo-wav");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("channels.wav");
        let n = 9_600u32 * 4;
        let mut wav = b"RIFF".to_vec();
        wav.extend_from_slice(&(36 + n).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&FAKE_RATE.to_le_bytes());
        wav.extend_from_slice(&(FAKE_RATE * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&n.to_le_bytes());
        for _ in 0..9_600 {
            wav.extend_from_slice(&8_000i16.to_le_bytes());
            wav.extend_from_slice(&(-5_000i16).to_le_bytes());
        }
        std::fs::write(&path, wav).unwrap();
        let mut decoded = FfmpegDecoder::default()
            .open(DecodeRequest {
                path: &path,
                start_ms: 0,
                speed: PlaybackSpeed::X1,
                sample_rate: FAKE_RATE,
                channels: PlaybackChannels::Stereo,
            })
            .unwrap();
        let mut distinct = false;
        assert!(wait_until(|| match decoded.pull() {
            Pull::Samples(samples) => {
                assert!(samples.len().is_multiple_of(2));
                distinct = samples
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .any(|frame| frame[0] > 1_000 && frame[1] < -1_000);
                distinct
            }
            Pull::Pending => false,
            Pull::Finished => panic!("decoder finished without distinct stereo"),
            Pull::Failed(error) => panic!("{error}"),
        }));
        assert!(distinct);
        drop(decoded);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn playing_a_second_file_ends_the_first_decoder() {
        let decoder = FakeDecoder::default();
        let engine = engine(&decoder);
        let first = PathBuf::from("/tmp/first.ogg");
        let second = PathBuf::from("/tmp/second.ogg");

        engine.play(&first, 0, PlaybackSpeed::X1).expect("play");
        assert!(wait_until(|| decoder.live_paths() == [first.clone()]));
        engine.play(&second, 0, PlaybackSpeed::X1).expect("play");
        assert!(wait_until(|| decoder.live_paths() == [second.clone()]));

        engine.stop();
        assert!(wait_until(|| decoder.live_paths().is_empty()));
    }

    #[test]
    fn a_finished_file_reports_progress_then_finished_for_its_session() {
        let decoder = FakeDecoder {
            samples: Some(FAKE_RATE as usize * 2),
            ..FakeDecoder::default()
        };
        let engine = engine(&decoder);
        engine
            .play(Path::new("/tmp/clip.ogg"), 1_000, PlaybackSpeed::X2)
            .expect("play");
        let session = engine.session();

        let events = events_until_end(&engine);

        assert_eq!(events.last(), Some(&PlaybackEvent::Finished { session }));
        assert!(decoder.live_paths().is_empty());
    }

    #[test]
    fn pausing_reports_the_reached_position_and_ends_the_decoder() {
        let decoder = FakeDecoder::default();
        let engine = engine(&decoder);
        let path = PathBuf::from("/tmp/paused.ogg");
        engine
            .play(&path, 4_000, PlaybackSpeed::X1_5)
            .expect("play");
        assert!(wait_until(|| !decoder.live_paths().is_empty()));

        engine.pause();

        assert_eq!(
            next_event(&engine),
            Some(PlaybackEvent::Progress {
                session: engine.session(),
                position_ms: 4_000
            })
        );
        assert!(wait_until(|| decoder.live_paths().is_empty()));
        assert_eq!(decoder.opened(), [(path, 4_000, PlaybackSpeed::X1_5)]);
    }

    #[test]
    fn a_missing_ffmpeg_is_reported_as_an_error_event() {
        let engine = PlaybackEngine::new(
            Box::new(FfmpegDecoder {
                program: "wa-desktop-missing-ffmpeg",
            }),
            Box::new(FakeOutput),
        );
        engine
            .play(
                &std::env::current_exe().expect("test binary path"),
                0,
                PlaybackSpeed::X1,
            )
            .expect("play");

        assert_eq!(
            next_event(&engine),
            Some(PlaybackEvent::Failed {
                session: engine.session(),
                error: PlaybackError::MissingFfmpeg
            })
        );
    }

    #[test]
    fn a_file_missing_on_disk_is_reported_before_ffmpeg_runs() {
        let engine = PlaybackEngine::new(Box::new(FfmpegDecoder::default()), Box::new(FakeOutput));
        engine
            .play(
                Path::new("/tmp/wa-desktop-no-such-voice-note.ogg"),
                0,
                PlaybackSpeed::X1,
            )
            .expect("play");

        assert_eq!(
            next_event(&engine),
            Some(PlaybackEvent::Failed {
                session: engine.session(),
                error: PlaybackError::FileMissing
            })
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn dropping_a_decoder_stream_kills_and_reaps_the_process() {
        let child = Command::new("sleep")
            .arg("30")
            .stdout(Stdio::null())
            .spawn()
            .expect("spawn");
        let (_sender, chunks) = mpsc::sync_channel(1);
        let stream = FfmpegStream { child, chunks };
        let proc_dir = PathBuf::from(format!("/proc/{}", stream.pid()));
        assert!(proc_dir.exists());

        drop(stream);

        assert!(!proc_dir.exists());
    }
}
