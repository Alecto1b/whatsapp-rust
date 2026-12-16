//! Voice calling: a [`CallController`] driven by [`CallCommand`]s and SDK events,
//! reporting [`CallEvent`]s.

pub mod audio;
pub mod controller;
pub mod cpal_audio;
pub mod engine;
pub mod framing;
pub mod log_store;
pub mod translate;
pub mod types;

pub use controller::CallController;
pub use types::{
    CallCommand, CallDirection, CallEvent, CallFailure, CallKey, CallLogEntry, CallOutcome,
    EndReason, IncomingOffer,
};

use crate::backend::audio_devices::AudioRouter;
use std::path::Path;
use std::sync::Arc;
use whatsapp_rust::Client;

/// A controller on the real library and the system's audio devices, which are
/// only opened once a call starts.
pub fn live_controller(
    client: Arc<Client>,
    data_dir: &Path,
    router: AudioRouter,
    emit: impl Fn(CallEvent) + Send + Sync + 'static,
) -> CallController {
    CallController::spawn(
        Arc::new(engine::VoipEngine::new(client)),
        Arc::new(cpal_audio::CpalAudio::new(router)),
        log_store::LogStore::new(data_dir),
        Arc::new(emit),
    )
}
