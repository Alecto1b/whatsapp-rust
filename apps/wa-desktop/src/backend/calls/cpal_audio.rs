use crate::backend::calls::audio::{
    AudioBackend, AudioError, AudioPorts, AudioSession, CALL_SAMPLE_RATE, MIC_QUEUE_FRAMES,
    SPEAKER_QUEUE_FRAMES,
};
use crate::backend::calls::framing::{Framer, RateConverter, downmix};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, I24, SampleFormat, SizedSample, StreamConfig, U24};
use ringbuf::HeapRb;
use ringbuf::traits::{Consumer, Producer, Split};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

const PUMP_INTERVAL: Duration = Duration::from_millis(5);
const DEVICE_START_TIMEOUT: Duration = Duration::from_secs(10);

/// The system default microphone and speaker.
#[derive(Debug, Clone, Copy, Default)]
pub struct CpalAudio;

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
        spawn_device_thread("wa-call-mic", move |ready| {
            run_microphone(microphone_tx, &mic_stop, ready);
        })?;
        spawn_device_thread("wa-call-speaker", move |ready| {
            run_speaker(speaker_rx, &stop, ready);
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

fn run_microphone(frames: async_channel::Sender<Vec<i16>>, stop: &AtomicBool, ready: Ready) {
    let opened = (|| {
        let device = cpal::default_host()
            .default_input_device()
            .ok_or(AudioError::NoMicrophone)?;
        let supported = device.default_input_config().map_err(device_error)?;
        let format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let framer = Framer::new(config.sample_rate, CALL_SAMPLE_RATE)?;
        let (producer, consumer) = HeapRb::<i16>::new(config.sample_rate as usize).split();
        let stream = input_stream(&device, config, format, producer)?;
        stream.play().map_err(device_error)?;
        Ok((stream, framer, consumer))
    })();
    let (_stream, mut framer, mut consumer) = match opened {
        Ok(opened) => opened,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let _ = ready.send(Ok(()));

    let mut block = vec![0i16; 4_096];
    while !stop.load(Ordering::Relaxed) && !frames.is_closed() {
        let read = consumer.pop_slice(&mut block);
        if read == 0 {
            std::thread::sleep(PUMP_INTERVAL);
            continue;
        }
        match framer.push(&block[..read]) {
            Ok(ready_frames) => {
                for frame in ready_frames {
                    // A full queue means the call cannot keep up; late audio is worthless.
                    let _ = frames.try_send(frame);
                }
            }
            Err(error) => {
                log::error!("call microphone stopped: {error}");
                return;
            }
        }
    }
}

fn run_speaker(frames: async_channel::Receiver<Vec<i16>>, stop: &AtomicBool, ready: Ready) {
    let opened = (|| {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or(AudioError::NoSpeaker)?;
        let supported = device.default_output_config().map_err(device_error)?;
        let format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let converter = RateConverter::new(CALL_SAMPLE_RATE, config.sample_rate)?;
        let (producer, consumer) = HeapRb::<i16>::new(config.sample_rate as usize).split();
        let stream = output_stream(&device, config, format, consumer)?;
        stream.play().map_err(device_error)?;
        Ok((stream, converter, producer))
    })();
    let (_stream, mut converter, mut producer) = match opened {
        Ok(opened) => opened,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let _ = ready.send(Ok(()));

    while !stop.load(Ordering::Relaxed) {
        let frame = match frames.try_recv() {
            Ok(frame) => frame,
            Err(async_channel::TryRecvError::Empty) => {
                std::thread::sleep(PUMP_INTERVAL);
                continue;
            }
            Err(async_channel::TryRecvError::Closed) => return,
        };
        match converter.push(&frame) {
            Ok(samples) => {
                let _ = producer.push_slice(&samples);
            }
            Err(error) => {
                log::error!("call speaker stopped: {error}");
                return;
            }
        }
    }
}

fn input_stream<P>(
    device: &cpal::Device,
    config: StreamConfig,
    format: SampleFormat,
    producer: P,
) -> Result<cpal::Stream, AudioError>
where
    P: Producer<Item = i16> + Send + 'static,
{
    fn build<T, P>(
        device: &cpal::Device,
        config: StreamConfig,
        mut producer: P,
    ) -> Result<cpal::Stream, AudioError>
    where
        T: SizedSample,
        i16: FromSample<T>,
        P: Producer<Item = i16> + Send + 'static,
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
                |error| log::warn!("call microphone stream error: {error}"),
                None,
            )
            .map_err(device_error)
    }

    match format {
        SampleFormat::I8 => build::<i8, P>(device, config, producer),
        SampleFormat::I16 => build::<i16, P>(device, config, producer),
        SampleFormat::I24 => build::<I24, P>(device, config, producer),
        SampleFormat::I32 => build::<i32, P>(device, config, producer),
        SampleFormat::U8 => build::<u8, P>(device, config, producer),
        SampleFormat::U16 => build::<u16, P>(device, config, producer),
        SampleFormat::U24 => build::<U24, P>(device, config, producer),
        SampleFormat::U32 => build::<u32, P>(device, config, producer),
        SampleFormat::F32 => build::<f32, P>(device, config, producer),
        SampleFormat::F64 => build::<f64, P>(device, config, producer),
        _ => Err(AudioError::UnsupportedFormat),
    }
}

pub(crate) fn output_stream<C>(
    device: &cpal::Device,
    config: StreamConfig,
    format: SampleFormat,
    consumer: C,
) -> Result<cpal::Stream, AudioError>
where
    C: Consumer<Item = i16> + Send + 'static,
{
    output_stream_with_layout(device, config, format, consumer, false)
}

/// Stereo is enabled only when the device exposes a conventional two-channel
/// layout. Calls continue using the mono wrapper, including on stereo hardware.
pub(crate) fn output_stream_with_layout<C>(
    device: &cpal::Device,
    config: StreamConfig,
    format: SampleFormat,
    consumer: C,
    stereo: bool,
) -> Result<cpal::Stream, AudioError>
where
    C: Consumer<Item = i16> + Send + 'static,
{
    debug_assert!(!stereo || config.channels == 2);
    fn build<T, C>(
        device: &cpal::Device,
        config: StreamConfig,
        mut consumer: C,
        stereo: bool,
    ) -> Result<cpal::Stream, AudioError>
    where
        T: SizedSample + FromSample<i16>,
        C: Consumer<Item = i16> + Send + 'static,
    {
        let channels = usize::from(config.channels).max(1);
        device
            .build_output_stream(
                config,
                move |data: &mut [T], _| {
                    write_output_frames(data, channels, stereo, &mut consumer);
                },
                |error| log::warn!("call speaker stream error: {error}"),
                None,
            )
            .map_err(device_error)
    }

    match format {
        SampleFormat::I8 => build::<i8, C>(device, config, consumer, stereo),
        SampleFormat::I16 => build::<i16, C>(device, config, consumer, stereo),
        SampleFormat::I24 => build::<I24, C>(device, config, consumer, stereo),
        SampleFormat::I32 => build::<i32, C>(device, config, consumer, stereo),
        SampleFormat::U8 => build::<u8, C>(device, config, consumer, stereo),
        SampleFormat::U16 => build::<u16, C>(device, config, consumer, stereo),
        SampleFormat::U24 => build::<U24, C>(device, config, consumer, stereo),
        SampleFormat::U32 => build::<u32, C>(device, config, consumer, stereo),
        SampleFormat::F32 => build::<f32, C>(device, config, consumer, stereo),
        SampleFormat::F64 => build::<f64, C>(device, config, consumer, stereo),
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
