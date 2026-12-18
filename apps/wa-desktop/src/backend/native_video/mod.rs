//! Building blocks for the native H.264 decoder. The desktop still uses its
//! existing playback path until native packet timing, audio and seek pass QA.
mod avcc;
pub use avcc::{PacketError, annex_b};
