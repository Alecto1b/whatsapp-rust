pub const CALL_SAMPLE_RATE: u32 = 16_000;
pub const FRAME_SAMPLES: usize = 960;
pub const MIC_QUEUE_FRAMES: usize = 3;
pub const SPEAKER_QUEUE_FRAMES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AudioError {
    #[error("no microphone was found")]
    NoMicrophone,
    #[error("no speaker was found")]
    NoSpeaker,
    #[error("unsupported audio device format")]
    UnsupportedFormat,
    #[error("audio device error: {0}")]
    Device(String),
}

/// Both ends carry 16 kHz mono PCM; the microphone side sends exactly
/// [`FRAME_SAMPLES`] per item.
#[derive(Clone)]
pub struct AudioPorts {
    pub microphone: async_channel::Receiver<Vec<i16>>,
    pub speaker: async_channel::Sender<Vec<i16>>,
}

/// Dropping this releases the devices.
pub type AudioGuard = Box<dyn Send + Sync>;

pub struct AudioSession {
    pub ports: AudioPorts,
    pub guard: AudioGuard,
}

pub trait AudioBackend: Send + Sync + 'static {
    /// Blocks while the devices start.
    fn open(&self) -> Result<AudioSession, AudioError>;
}
