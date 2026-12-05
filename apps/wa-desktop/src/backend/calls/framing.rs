use crate::backend::calls::audio::{AudioError, FRAME_SAMPLES};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};

pub fn downmix(frame: &[i16]) -> i16 {
    let sum: i32 = frame.iter().map(|&sample| i32::from(sample)).sum();
    let channels = i32::try_from(frame.len()).unwrap_or(i32::MAX).max(1);
    i16::try_from(sum / channels).unwrap_or_default()
}

fn to_pcm(sample: f32) -> i16 {
    (sample * 32_768.0)
        .round()
        .clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16
}

/// Streaming mono sample-rate conversion over arbitrary block sizes.
pub struct RateConverter {
    resampler: Option<Fft<f32>>,
    pending: Vec<f32>,
}

impl RateConverter {
    pub fn new(from_hz: u32, to_hz: u32) -> Result<Self, AudioError> {
        if from_hz == to_hz {
            return Ok(Self {
                resampler: None,
                pending: Vec::new(),
            });
        }
        let chunk = (from_hz / 100).max(1);
        let resampler = Fft::<f32>::new(
            from_hz as usize,
            to_hz as usize,
            chunk as usize,
            1,
            FixedSync::Input,
        )
        .map_err(|e| AudioError::Device(format!("resampler: {e}")))?;
        Ok(Self {
            resampler: Some(resampler),
            pending: Vec::new(),
        })
    }

    pub fn push(&mut self, input: &[i16]) -> Result<Vec<i16>, AudioError> {
        let Some(resampler) = self.resampler.as_mut() else {
            return Ok(input.to_vec());
        };
        self.pending
            .extend(input.iter().map(|&s| f32::from(s) / 32_768.0));

        let mut output = Vec::new();
        let mut consumed = 0;
        loop {
            let needed = resampler.input_frames_next();
            let Some(chunk) = self.pending.get(consumed..consumed + needed) else {
                break;
            };
            let adapter = InterleavedSlice::new(chunk, 1, needed)
                .map_err(|e| AudioError::Device(format!("resampler input: {e}")))?;
            let converted = resampler
                .process(&adapter, None)
                .map_err(|e| AudioError::Device(format!("resample: {e}")))?;
            output.extend(converted.take_data().into_iter().map(to_pcm));
            consumed += needed;
        }
        self.pending.drain(..consumed);
        Ok(output)
    }
}

/// Turns device-rate mono PCM into the 960-sample 16 kHz frames a call sends.
pub struct Framer {
    converter: RateConverter,
    pending: Vec<i16>,
}

impl Framer {
    pub fn new(device_hz: u32, call_hz: u32) -> Result<Self, AudioError> {
        Ok(Self {
            converter: RateConverter::new(device_hz, call_hz)?,
            pending: Vec::with_capacity(FRAME_SAMPLES * 2),
        })
    }

    pub fn push(&mut self, input: &[i16]) -> Result<Vec<Vec<i16>>, AudioError> {
        self.pending.extend(self.converter.push(input)?);
        let (complete, _) = self.pending.as_chunks::<FRAME_SAMPLES>();
        let frames: Vec<Vec<i16>> = complete.iter().map(|frame| frame.to_vec()).collect();
        self.pending.drain(..frames.len() * FRAME_SAMPLES);
        Ok(frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::calls::audio::CALL_SAMPLE_RATE;
    use std::f64::consts::TAU;

    fn tone(rate: u32, hz: f64, seconds: f64) -> Vec<i16> {
        (0..(f64::from(rate) * seconds) as usize)
            .map(|n| ((TAU * hz * n as f64 / f64::from(rate)).sin() * 16_000.0) as i16)
            .collect()
    }

    fn rms(samples: &[i16]) -> f64 {
        let energy: f64 = samples.iter().map(|&s| f64::from(s).powi(2)).sum();
        (energy / samples.len().max(1) as f64).sqrt()
    }

    fn frame_in_blocks(rate: u32, input: &[i16], block: usize) -> Vec<Vec<i16>> {
        let mut framer = Framer::new(rate, CALL_SAMPLE_RATE).expect("framer");
        input
            .chunks(block)
            .flat_map(|chunk| framer.push(chunk).expect("push"))
            .collect()
    }

    #[test]
    fn device_audio_becomes_whole_call_frames_at_the_right_pace() {
        for rate in [8_000, 16_000, 44_100, 48_000, 96_000] {
            let frames = frame_in_blocks(rate, &tone(rate, 440.0, 3.0), 443);

            assert!(frames.iter().all(|f| f.len() == FRAME_SAMPLES), "{rate}");
            let produced = frames.len() * FRAME_SAMPLES;
            let expected = 3 * CALL_SAMPLE_RATE as usize;
            assert!(
                expected - produced <= 3 * FRAME_SAMPLES,
                "{rate} Hz produced {produced} of {expected}"
            );
            let middle: Vec<i16> = frames[10..20].concat();
            let level = rms(&middle);
            assert!((10_000.0..13_000.0).contains(&level), "{rate}: {level}");
        }
    }

    #[test]
    fn tones_above_the_call_band_are_filtered_instead_of_aliasing() {
        let frames = frame_in_blocks(48_000, &tone(48_000, 11_000.0, 1.0), 480);

        let level = rms(&frames[2..].concat());

        assert!(level < 500.0, "aliased energy {level}");
    }

    #[test]
    fn playback_conversion_upsamples_to_the_device_rate() {
        let mut converter = RateConverter::new(CALL_SAMPLE_RATE, 48_000).expect("converter");

        let output: usize = (0..50)
            .map(|_| converter.push(&[1_000; FRAME_SAMPLES]).expect("push").len())
            .sum();

        let expected = 50 * FRAME_SAMPLES * 3;
        assert!(expected.abs_diff(output) <= 3 * FRAME_SAMPLES, "{output}");
    }

    #[test]
    fn downmix_averages_channels_without_overflow() {
        assert_eq!(downmix(&[i16::MAX, i16::MAX]), i16::MAX);
        assert_eq!(downmix(&[100, -300]), -100);
        assert_eq!(downmix(&[7]), 7);
    }
}
