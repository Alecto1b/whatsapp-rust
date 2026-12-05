use crate::backend::calls::audio::AudioPorts;
use crate::backend::calls::types::CallFailure;
use futures::FutureExt;
use futures::future::BoxFuture;
use std::sync::Arc;
use wacore::types::call::IncomingCall;
use wacore_binary::Jid;
use whatsapp_rust::Client;
use whatsapp_rust::voip::audio::WaOpusDecoder;
use whatsapp_rust::voip::{CallEvent as MediaEvent, CallHandle};

const SIGNAL_QUEUE: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveSignal {
    Connected,
    Ended,
    Failed(CallFailure),
}

pub trait LiveCall: Send + Sync + 'static {
    fn call_id(&self) -> Arc<str>;
    fn set_muted(&self, muted: bool) -> BoxFuture<'_, Result<(), CallFailure>>;
    fn is_muted(&self) -> bool;
    fn hang_up(&self) -> BoxFuture<'_, ()>;
}

pub struct EstablishedCall {
    pub call: Arc<dyn LiveCall>,
    pub signals: async_channel::Receiver<LiveSignal>,
}

pub type EstablishFuture = BoxFuture<'static, Result<EstablishedCall, CallFailure>>;

pub trait CallEngine: Send + Sync + 'static {
    fn dial(&self, peer: Jid, audio: AudioPorts) -> EstablishFuture;
    fn accept(&self, offer: Arc<IncomingCall>, audio: AudioPorts) -> EstablishFuture;
    fn decline(&self, offer: Arc<IncomingCall>) -> BoxFuture<'static, Result<(), CallFailure>>;
}

fn signaling_failure(error: impl std::fmt::Display) -> CallFailure {
    CallFailure::Signaling(error.to_string())
}

/// The `whatsapp-rust` VoIP stack.
pub struct VoipEngine {
    client: Arc<Client>,
}

impl VoipEngine {
    pub fn new(client: Arc<Client>) -> Self {
        Self { client }
    }
}

impl CallEngine for VoipEngine {
    fn dial(&self, peer: Jid, audio: AudioPorts) -> EstablishFuture {
        let client = self.client.clone();
        async move {
            let handle = client
                .voip()
                .call(&peer)
                .audio(audio.microphone, audio.speaker.clone())
                .start()
                .await
                .map_err(signaling_failure)?;
            Ok(establish(handle, audio.speaker))
        }
        .boxed()
    }

    fn accept(&self, offer: Arc<IncomingCall>, audio: AudioPorts) -> EstablishFuture {
        let client = self.client.clone();
        async move {
            let handle = client
                .voip()
                .accept(&offer)
                .audio(audio.microphone, audio.speaker.clone())
                .start()
                .await
                .map_err(signaling_failure)?;
            Ok(establish(handle, audio.speaker))
        }
        .boxed()
    }

    fn decline(&self, offer: Arc<IncomingCall>) -> BoxFuture<'static, Result<(), CallFailure>> {
        let client = self.client.clone();
        async move {
            client
                .voip()
                .reject(&offer)
                .await
                .map_err(signaling_failure)
        }
        .boxed()
    }
}

struct VoipCall {
    handle: CallHandle,
}

impl LiveCall for VoipCall {
    fn call_id(&self) -> Arc<str> {
        Arc::from(self.handle.call_id())
    }

    fn set_muted(&self, muted: bool) -> BoxFuture<'_, Result<(), CallFailure>> {
        async move {
            self.handle
                .set_muted(muted)
                .await
                .map_err(signaling_failure)
        }
        .boxed()
    }

    fn is_muted(&self) -> bool {
        self.handle.is_muted()
    }

    fn hang_up(&self) -> BoxFuture<'_, ()> {
        async move {
            let outcome = self.handle.terminate().await;
            log::debug!("call hang up notified peer: {}", outcome.peer_notified());
        }
        .boxed()
    }
}

fn signal_for(event: &MediaEvent) -> Option<LiveSignal> {
    match event {
        MediaEvent::MediaConnected => Some(LiveSignal::Connected),
        MediaEvent::RelayAllocateFailed(_)
        | MediaEvent::RelayAllocateTimedOut
        | MediaEvent::RelayReconnectTimedOut
        | MediaEvent::MediaSetupFailed(_) => Some(LiveSignal::Failed(CallFailure::Media)),
        _ => None,
    }
}

fn establish(handle: CallHandle, speaker: async_channel::Sender<Vec<i16>>) -> EstablishedCall {
    let (signals_tx, signals) = async_channel::bounded(SIGNAL_QUEUE);
    tokio::spawn(forward_signals(handle.clone(), speaker, signals_tx));
    EstablishedCall {
        call: Arc::new(VoipCall { handle }),
        signals,
    }
}

async fn forward_signals(
    handle: CallHandle,
    speaker: async_channel::Sender<Vec<i16>>,
    signals: async_channel::Sender<LiveSignal>,
) {
    let Some(mut events) = handle.take_events() else {
        handle.wait_ended().await;
        let _ = signals.send(LiveSignal::Ended).await;
        return;
    };
    // Some peers fall back to Opus inside the MLOW stream; the library hands those packets out.
    let mut fallback = match WaOpusDecoder::new() {
        Ok(decoder) => Some(decoder),
        Err(error) => {
            log::warn!("call fallback decoder unavailable: {error}");
            None
        }
    };
    let ended = handle.wait_ended();
    tokio::pin!(ended);
    loop {
        let event = tokio::select! {
            biased;
            Ok(event) = events.recv() => event,
            () = &mut ended => break,
        };
        if let MediaEvent::ForeignAudio(packet) = &event
            && let Some(decoder) = fallback.as_mut()
            && let Ok(pcm) = decoder.decode_mlow_escape(packet)
        {
            let _ = speaker.try_send(pcm.to_vec());
            continue;
        }
        if let Some(signal) = signal_for(&event)
            && signals.send(signal).await.is_err()
        {
            return;
        }
    }
    let _ = signals.send(LiveSignal::Ended).await;
}
