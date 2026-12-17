use crate::backend::audio_devices::deadline::within;
use crate::backend::audio_devices::follow::{Pumped, follow};
use crate::backend::audio_devices::system::{open_device, stream_config};
use crate::backend::audio_devices::{AudioRouter, DeviceId, DeviceKind};
use crate::backend::calls::audio::{
    AudioBackend, AudioError, AudioPorts, AudioSession, CALL_SAMPLE_RATE, MIC_QUEUE_FRAMES,
    SPEAKER_QUEUE_FRAMES,
};
use crate::backend::calls::framing::{Framer, RateConverter, downmix};
use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{FromSample, I24, SampleFormat, SizedSample, StreamConfig, U24};
use ringbuf::traits::{Consumer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;
use wacore::time::Instant;

const PUMP_INTERVAL: Duration = Duration::from_millis(5);
const DEVICE_START_TIMEOUT: Duration = Duration::from_secs(10);
const ROUTE_POLL: Duration = Duration::from_secs(1);
/// Short enough that the default still opens within [`DEVICE_START_TIMEOUT`] after
/// the chosen device did not.
const DEVICE_OPEN_TIMEOUT: Duration = Duration::from_secs(4);
const CALL_PERIODS_PER_SECOND: u32 = 50;

/// The chosen microphone and speaker, or the system defaults.
#[derive(Debug, Clone)]
pub struct CpalAudio {
    router: AudioRouter,
}

impl CpalAudio {
    pub fn new(router: AudioRouter) -> Self {
        Self { router }
    }
}

struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl AudioBackend for CpalAudio {
    fn open(&self) -> Result<AudioSession, AudioError> {
        let (microphone_tx, microphone) = async_channel::bounded(MIC_QUEUE_FRAMES);
        let (speaker, speaker_rx) = async_channel::bounded(SPEAKER_QUEUE_FRAMES);
        let stop = Arc::new(AtomicBool::new(false));
        let guard = StopOnDrop(stop.clone());

        let mic_stop = stop.clone();
        let mic_router = self.router.clone();
        spawn_device_thread("wa-call-mic", move |ready| {
            run_microphone(&mic_router, microphone_tx, &mic_stop, ready);
        })?;
        let router = self.router.clone();
        spawn_device_thread("wa-call-speaker", move |ready| {
            run_speaker(&router, speaker_rx, &stop, ready);
        })?;

        Ok(AudioSession {
            ports: AudioPorts {
                microphone,
                speaker,
            },
            guard: Box::new(guard),
        })
    }
}

type Ready = mpsc::SyncSender<Result<(), AudioError>>;

/// `cpal::Stream` is not `Send` on every host, so each stream lives and dies on
/// its own thread.
fn spawn_device_thread(
    name: &str,
    body: impl FnOnce(Ready) + Send + 'static,
) -> Result<(), AudioError> {
    let (ready, started) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name(name.to_string())
        .spawn(move || body(ready))
        .map_err(|e| AudioError::Device(e.to_string()))?;
    started
        .recv_timeout(DEVICE_START_TIMEOUT)
        .map_err(|_| AudioError::Device("device did not start".to_string()))?
}

fn device_error(error: cpal::Error) -> AudioError {
    AudioError::Device(error.to_string())
}

/// Opening or starting a stream can block for good, which must not keep the call
/// thread, and the stream it already holds, from seeing the hang-up.
fn open_in_time<S: Send + 'static>(
    target: Option<&DeviceId>,
    stop: &AtomicBool,
    open: fn(Option<&DeviceId>) -> Result<S, AudioError>,
) -> Result<S, AudioError> {
    let target = target.cloned();
    within(
        DEVICE_OPEN_TIMEOUT,
        || stop.load(Ordering::Relaxed),
        move || open(target.as_ref()),
    )
    .unwrap_or_else(|| Err(AudioError::Device("device did not start".to_string())))
}

fn stream_lost(error: cpal::ErrorKind) -> bool {
    use cpal::ErrorKind;
    matches!(
        error,
        ErrorKind::DeviceNotAvailable
            | ErrorKind::HostUnavailable
            | ErrorKind::StreamInvalidated
            | ErrorKind::BackendError
    )
}

/// Marks `lost` once the stream will not carry audio again.
fn watch_stream(
    name: &'static str,
    lost: Arc<AtomicBool>,
) -> impl FnMut(cpal::Error) + Send + 'static {
    move |error| {
        log::warn!("call {name} stream error: {error}");
        if stream_lost(error.kind()) {
            lost.store(true, Ordering::Relaxed);
        }
    }
}

struct Microphone {
    _stream: cpal::Stream,
    framer: Framer,
    captured: HeapCons<i16>,
    lost: Arc<AtomicBool>,
}

fn open_microphone(target: Option<&DeviceId>) -> Result<Microphone, AudioError> {
    let device = open_device(DeviceKind::Microphone, target).ok_or(AudioError::NoMicrophone)?;
    let supported = device.default_input_config().map_err(device_error)?;
    let format = supported.sample_format();
    let config = stream_config(supported, target, CALL_PERIODS_PER_SECOND);
    let framer = Framer::new(config.sample_rate, CALL_SAMPLE_RATE)?;
    let (producer, captured) = HeapRb::<i16>::new(config.sample_rate as usize).split();
    let lost = Arc::new(AtomicBool::new(false));
    let on_error = watch_stream("microphone", lost.clone());
    let stream = input_stream(&device, config, format, producer, on_error)?;
    stream.play().map_err(device_error)?;
    Ok(Microphone {
        _stream: stream,
        framer,
        captured,
        lost,
    })
}

fn run_microphone(
    router: &AudioRouter,
    frames: async_channel::Sender<Vec<i16>>,
    stop: &AtomicBool,
    ready: Ready,
) {
    let mut block = vec![0i16; 4_096];
    let started_at = Instant::now();
    follow(
        router,
        DeviceKind::Microphone,
        ROUTE_POLL,
        || started_at.elapsed(),
        |target| open_in_time(target, stop, open_microphone),
        |started| {
            let _ = ready.send(started);
        },
        |microphone| {
            if stop.load(Ordering::Relaxed) || frames.is_closed() {
                return Pumped::Done;
            }
            let state = pumped(&microphone.lost);
            let read = microphone.captured.pop_slice(&mut block);
            if read == 0 {
                std::thread::sleep(PUMP_INTERVAL);
                return state;
            }
            match microphone.framer.push(&block[..read]) {
                Ok(ready_frames) => {
                    for frame in ready_frames {
                        // A full queue means the call cannot keep up; late audio is worthless.
                        let _ = frames.try_send(frame);
                    }
                    state
                }
                Err(error) => {
                    log::error!("call microphone stopped: {error}");
                    Pumped::Done
                }
            }
        },
    );
}

struct Speaker {
    _stream: cpal::Stream,
    converter: RateConverter,
    queue: HeapProd<i16>,
    lost: Arc<AtomicBool>,
}

fn pumped(lost: &AtomicBool) -> Pumped {
    if lost.load(Ordering::Relaxed) {
        Pumped::Lost
    } else {
        Pumped::Streaming
    }
}

fn open_speaker(target: Option<&DeviceId>) -> Result<Speaker, AudioError> {
    let device = open_device(DeviceKind::Speaker, target).ok_or(AudioError::NoSpeaker)?;
    let supported = device.default_output_config().map_err(device_error)?;
    let format = supported.sample_format();
    let config = stream_config(supported, target, CALL_PERIODS_PER_SECOND);
    let converter = RateConverter::new(CALL_SAMPLE_RATE, config.sample_rate)?;
    let (queue, consumer) = HeapRb::<i16>::new(config.sample_rate as usize).split();
    let lost = Arc::new(AtomicBool::new(false));
    let on_error = watch_stream("speaker", lost.clone());
    let stream = output_stream(&device, config, format, consumer, on_error)?;
    stream.play().map_err(device_error)?;
    Ok(Speaker {
        _stream: stream,
        converter,
        queue,
        lost,
    })
}

fn run_speaker(
    router: &AudioRouter,
    frames: async_channel::Receiver<Vec<i16>>,
    stop: &AtomicBool,
    ready: Ready,
) {
    let started_at = Instant::now();
    follow(
        router,
        DeviceKind::Speaker,
        ROUTE_POLL,
        || started_at.elapsed(),
        |target| open_in_time(target, stop, open_speaker),
        |started| {
            let _ = ready.send(started);
        },
        |speaker| {
            if stop.load(Ordering::Relaxed) {
                return Pumped::Done;
            }
            let frame = match frames.try_recv() {
                Ok(frame) => frame,
                Err(async_channel::TryRecvError::Empty) => {
                    std::thread::sleep(PUMP_INTERVAL);
                    return pumped(&speaker.lost);
                }
                Err(async_channel::TryRecvError::Closed) => return Pumped::Done,
            };
            match speaker.converter.push(&frame) {
                Ok(samples) => {
                    let _ = speaker.queue.push_slice(&samples);
                    pumped(&speaker.lost)
                }
                Err(error) => {
                    log::error!("call speaker stopped: {error}");
                    Pumped::Done
                }
            }
        },
    );
}

fn input_stream<P, F>(
    device: &cpal::Device,
    config: StreamConfig,
    format: SampleFormat,
    producer: P,
    on_error: F,
) -> Result<cpal::Stream, AudioError>
where
    P: Producer<Item = i16> + Send + 'static,
    F: FnMut(cpal::Error) + Send + 'static,
{
    fn build<T, P, F>(
        device: &cpal::Device,
        config: StreamConfig,
        mut producer: P,
        on_error: F,
    ) -> Result<cpal::Stream, AudioError>
    where
        T: SizedSample,
        i16: FromSample<T>,
        P: Producer<Item = i16> + Send + 'static,
        F: FnMut(cpal::Error) + Send + 'static,
    {
        let channels = usize::from(config.channels).max(1);
        // Pre-sized so the realtime callback does not allocate for any usual device channel count.
        let mut scratch = vec![0i16; channels];
        device
            .build_input_stream(
                config,
                move |data: &[T], _| {
                    for frame in data.chunks_exact(channels) {
                        for (slot, &sample) in scratch.iter_mut().zip(frame) {
                            *slot = <i16 as FromSample<T>>::from_sample_(sample);
                        }
                        let _ = producer.try_push(downmix(&scratch));
                    }
                },
                on_error,
                None,
            )
            .map_err(device_error)
    }

    match format {
        SampleFormat::I8 => build::<i8, P, F>(device, config, producer, on_error),
        SampleFormat::I16 => build::<i16, P, F>(device, config, producer, on_error),
        SampleFormat::I24 => build::<I24, P, F>(device, config, producer, on_error),
        SampleFormat::I32 => build::<i32, P, F>(device, config, producer, on_error),
        SampleFormat::U8 => build::<u8, P, F>(device, config, producer, on_error),
        SampleFormat::U16 => build::<u16, P, F>(device, config, producer, on_error),
        SampleFormat::U24 => build::<U24, P, F>(device, config, producer, on_error),
        SampleFormat::U32 => build::<u32, P, F>(device, config, producer, on_error),
        SampleFormat::F32 => build::<f32, P, F>(device, config, producer, on_error),
        SampleFormat::F64 => build::<f64, P, F>(device, config, producer, on_error),
        _ => Err(AudioError::UnsupportedFormat),
    }
}

pub(crate) fn output_stream<C, F>(
    device: &cpal::Device,
    config: StreamConfig,
    format: SampleFormat,
    consumer: C,
    on_error: F,
) -> Result<cpal::Stream, AudioError>
where
    C: Consumer<Item = i16> + Send + 'static,
    F: FnMut(cpal::Error) + Send + 'static,
{
    output_stream_with_layout(device, config, format, consumer, false, on_error)
}

/// Stereo is enabled only when the device exposes a conventional two-channel
/// layout. Calls continue using the mono wrapper, including on stereo hardware.
pub(crate) fn output_stream_with_layout<C, F>(
    device: &cpal::Device,
    config: StreamConfig,
    format: SampleFormat,
    consumer: C,
    stereo: bool,
    on_error: F,
) -> Result<cpal::Stream, AudioError>
where
    C: Consumer<Item = i16> + Send + 'static,
    F: FnMut(cpal::Error) + Send + 'static,
{
    debug_assert!(!stereo || config.channels == 2);
    fn build<T, C, F>(
        device: &cpal::Device,
        config: StreamConfig,
        mut consumer: C,
        stereo: bool,
        on_error: F,
    ) -> Result<cpal::Stream, AudioError>
    where
        T: SizedSample + FromSample<i16>,
        C: Consumer<Item = i16> + Send + 'static,
        F: FnMut(cpal::Error) + Send + 'static,
    {
        let channels = usize::from(config.channels).max(1);
        device
            .build_output_stream(
                config,
                move |data: &mut [T], _| {
                    write_output_frames(data, channels, stereo, &mut consumer);
                },
                on_error,
                None,
            )
            .map_err(device_error)
    }

    match format {
        SampleFormat::I8 => build::<i8, C, F>(device, config, consumer, stereo, on_error),
        SampleFormat::I16 => build::<i16, C, F>(device, config, consumer, stereo, on_error),
        SampleFormat::I24 => build::<I24, C, F>(device, config, consumer, stereo, on_error),
        SampleFormat::I32 => build::<i32, C, F>(device, config, consumer, stereo, on_error),
        SampleFormat::U8 => build::<u8, C, F>(device, config, consumer, stereo, on_error),
        SampleFormat::U16 => build::<u16, C, F>(device, config, consumer, stereo, on_error),
        SampleFormat::U24 => build::<U24, C, F>(device, config, consumer, stereo, on_error),
        SampleFormat::U32 => build::<u32, C, F>(device, config, consumer, stereo, on_error),
        SampleFormat::F32 => build::<f32, C, F>(device, config, consumer, stereo, on_error),
        SampleFormat::F64 => build::<f64, C, F>(device, config, consumer, stereo, on_error),
        _ => Err(AudioError::UnsupportedFormat),
    }
}

fn write_output_frames<T, C>(data: &mut [T], channels: usize, stereo: bool, consumer: &mut C)
where
    T: Copy + FromSample<i16>,
    C: Consumer<Item = i16>,
{
    if !stereo {
        for frame in data.chunks_mut(channels) {
            frame.fill(T::from_sample_(consumer.try_pop().unwrap_or(0)));
        }
        return;
    }
    let (frames, trailing) = data.as_chunks_mut::<2>();
    for frame in frames {
        // Consume a whole frame or none so an underrun never shifts L into R.
        let samples = if consumer.occupied_len() >= 2 {
            [
                consumer.try_pop().unwrap_or(0),
                consumer.try_pop().unwrap_or(0),
            ]
        } else {
            [0, 0]
        };
        *frame = samples.map(T::from_sample_);
    }
    trailing.fill(T::from_sample_(0));
}

#[cfg(test)]
mod stereo_tests {
    use super::*;
    use ringbuf::traits::Observer;

    #[test]
    fn stereo_keeps_left_and_right_and_underruns_with_whole_frames() {
        let (mut tx, mut rx) = HeapRb::<i16>::new(4).split();
        assert_eq!(tx.push_slice(&[123, -456, 789]), 3);
        let mut out = [1i16; 5];
        write_output_frames(&mut out, 2, true, &mut rx);
        assert_eq!(out, [123, -456, 0, 0, 0]);
        assert_eq!(rx.occupied_len(), 1);
        assert_eq!(tx.push_slice(&[-111]), 1);
        write_output_frames(&mut out[..2], 2, true, &mut rx);
        assert_eq!(&out[..2], &[789, -111]);
    }

    #[test]
    fn mono_compatibility_still_duplicates_to_all_device_channels() {
        let (mut tx, mut rx) = HeapRb::<i16>::new(4).split();
        assert_eq!(tx.push_slice(&[12, -25]), 2);
        let mut out = [1i16; 6];
        write_output_frames(&mut out, 3, false, &mut rx);
        assert_eq!(out, [12, 12, 12, -25, -25, -25]);
    }
}
