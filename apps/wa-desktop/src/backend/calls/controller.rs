use crate::backend::calls::audio::{AudioBackend, AudioGuard, AudioSession};
use crate::backend::calls::engine::{CallEngine, EstablishedCall, LiveCall, LiveSignal};
use crate::backend::calls::log_store::LogStore;
use crate::backend::calls::translate::{SdkSignal, translate};
use crate::backend::calls::types::{CallCommand, CallEvent, CallFailure, CallKey, EndReason};
use crate::model::ChatId;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;
use wacore::types::call::IncomingCall;
use wacore::types::events::Event;
use wacore_binary::{Jid, JidExt};

const MAX_RINGING_OFFERS: usize = 8;
const MUTE_TIMEOUT: Duration = Duration::from_secs(5);
const HANG_UP_TIMEOUT: Duration = Duration::from_secs(3);

pub type CallEventSink = Arc<dyn Fn(CallEvent) + Send + Sync>;

enum Input {
    Command(CallCommand),
    Sdk(SdkSignal),
    Shutdown,
}

/// Owns the live call, its audio devices and the offers still ringing. Dropping
/// it hangs up.
pub struct CallController {
    inputs: async_channel::Sender<Input>,
    worker: JoinHandle<()>,
}

impl CallController {
    /// Must run inside a tokio runtime. Emits [`CallEvent::LogLoaded`] first.
    pub fn spawn(
        engine: Arc<dyn CallEngine>,
        audio: Arc<dyn AudioBackend>,
        log: LogStore,
        sink: CallEventSink,
    ) -> Self {
        let (inputs, receiver) = async_channel::unbounded();
        let (internal, internal_rx) = async_channel::unbounded();
        let actor = Actor {
            engine,
            audio,
            log,
            sink,
            internal,
            offers: VecDeque::new(),
            session: None,
            finished: None,
            next_generation: 0,
        };
        let worker = tokio::spawn(actor.run(receiver, internal_rx));
        Self { inputs, worker }
    }

    pub fn command(&self, command: CallCommand) {
        self.send(Input::Command(command));
    }

    /// Accepts any SDK event and ignores the ones unrelated to calls.
    pub fn sdk_event(&self, event: &Event) {
        if let Some(signal) = translate(event) {
            self.send(Input::Sdk(signal));
        }
    }

    pub async fn shutdown(self) {
        self.send(Input::Shutdown);
        if let Err(error) = self.worker.await {
            log::warn!("call controller did not stop cleanly: {error}");
        }
    }

    fn send(&self, input: Input) {
        if self.inputs.try_send(input).is_err() {
            log::warn!("call controller is not running");
        }
    }
}

enum Internal {
    Established {
        generation: u64,
        result: Result<(EstablishedCall, AudioGuard), CallFailure>,
    },
    Signal {
        generation: u64,
        signal: LiveSignal,
    },
}

enum Stage {
    Starting,
    Live {
        call: Arc<dyn LiveCall>,
        _audio: AudioGuard,
    },
}

struct Session {
    key: CallKey,
    generation: u64,
    muted: bool,
    stage: Stage,
}

enum Target {
    Dial(Jid),
    Answer(Arc<IncomingCall>),
}

struct Actor {
    engine: Arc<dyn CallEngine>,
    audio: Arc<dyn AudioBackend>,
    log: LogStore,
    sink: CallEventSink,
    internal: async_channel::Sender<Internal>,
    offers: VecDeque<(CallKey, Arc<IncomingCall>)>,
    session: Option<Session>,
    /// Lets a peer's late decline still find the call it belongs to.
    finished: Option<(Arc<str>, CallKey)>,
    next_generation: u64,
}

fn dialable(peer: &ChatId) -> Result<Jid, CallFailure> {
    let jid: Jid = peer
        .as_str()
        .parse()
        .map_err(|_| CallFailure::UnsupportedPeer)?;
    if peer.is_group() || peer.is_newsletter() || jid.is_status_broadcast() {
        return Err(CallFailure::UnsupportedPeer);
    }
    Ok(jid)
}

fn hang_up_in_background(call: Arc<dyn LiveCall>) {
    tokio::spawn(async move { call.hang_up().await });
}

impl Actor {
    async fn run(
        mut self,
        inputs: async_channel::Receiver<Input>,
        internal: async_channel::Receiver<Internal>,
    ) {
        self.load_log().await;
        loop {
            tokio::select! {
                input = inputs.recv() => match input {
                    Ok(Input::Command(command)) => self.on_command(command).await,
                    Ok(Input::Sdk(signal)) => self.on_sdk(signal),
                    Ok(Input::Shutdown) | Err(_) => break,
                },
                Ok(message) = internal.recv() => self.on_internal(message).await,
            }
        }
        if let Some(Session {
            stage: Stage::Live { call, .. },
            ..
        }) = self.session.take()
            && tokio::time::timeout(HANG_UP_TIMEOUT, call.hang_up())
                .await
                .is_err()
        {
            log::warn!("call hang up timed out during shutdown");
        }
    }

    fn emit(&self, event: CallEvent) {
        (self.sink)(event);
    }

    fn end(&self, key: CallKey, reason: EndReason) {
        self.emit(CallEvent::Ended { key, reason });
    }

    async fn load_log(&self) {
        let log = self.log.clone();
        match tokio::task::spawn_blocking(move || log.load()).await {
            Ok(Ok(entries)) => self.emit(CallEvent::LogLoaded(entries)),
            Ok(Err(error)) => self.emit(CallEvent::Warning(error)),
            Err(error) => self.emit(CallEvent::Warning(CallFailure::Log(error.to_string()))),
        }
    }

    async fn with_log(
        &self,
        work: impl FnOnce(&LogStore) -> Result<(), CallFailure> + Send + 'static,
    ) {
        let log = self.log.clone();
        let result = tokio::task::spawn_blocking(move || work(&log))
            .await
            .unwrap_or_else(|error| Err(CallFailure::Log(error.to_string())));
        if let Err(error) = result {
            self.emit(CallEvent::Warning(error));
        }
    }

    fn take_offer(&mut self, key: &CallKey) -> Option<Arc<IncomingCall>> {
        let index = self.offers.iter().position(|(held, _)| held == key)?;
        self.offers.remove(index).map(|(_, offer)| offer)
    }

    async fn on_command(&mut self, command: CallCommand) {
        match command {
            CallCommand::Place { key, peer } => match dialable(&peer) {
                Ok(jid) => self.start(key, Target::Dial(jid)),
                Err(error) => self.end(key, EndReason::Failed(error)),
            },
            CallCommand::Accept { key } => match self.take_offer(&key) {
                Some(offer) => self.start(key, Target::Answer(offer)),
                None => self.end(key, EndReason::Failed(CallFailure::UnknownCall)),
            },
            CallCommand::Decline { key } => {
                let Some(offer) = self.take_offer(&key) else {
                    return;
                };
                let decline = self.engine.decline(offer);
                let sink = self.sink.clone();
                tokio::spawn(async move {
                    if let Err(error) = decline.await {
                        sink(CallEvent::Warning(error));
                    }
                });
            }
            CallCommand::HangUp { key } => self.finish(&key, EndReason::LocalHangUp),
            CallCommand::SetMuted { key, muted } => self.set_muted(&key, muted).await,
            CallCommand::SaveLog(entries) => self.with_log(move |log| log.save(&entries)).await,
            CallCommand::ClearLog => self.with_log(LogStore::clear).await,
        }
    }

    fn start(&mut self, key: CallKey, target: Target) {
        if self.session.is_some() {
            self.end(key, EndReason::Failed(CallFailure::Busy));
            return;
        }
        self.next_generation += 1;
        let generation = self.next_generation;
        self.session = Some(Session {
            key,
            generation,
            muted: false,
            stage: Stage::Starting,
        });

        let audio = self.audio.clone();
        let engine = self.engine.clone();
        let internal = self.internal.clone();
        tokio::spawn(async move {
            let result = async {
                let AudioSession { ports, guard } =
                    tokio::task::spawn_blocking(move || audio.open())
                        .await
                        .map_err(|e| CallFailure::Signaling(e.to_string()))??;
                let established = match target {
                    Target::Dial(peer) => engine.dial(peer, ports).await,
                    Target::Answer(offer) => engine.accept(offer, ports).await,
                }?;
                Ok((established, guard))
            }
            .await;
            if let Err(async_channel::SendError(Internal::Established {
                result: Ok((established, _)),
                ..
            })) = internal
                .send(Internal::Established { generation, result })
                .await
            {
                established.call.hang_up().await;
            }
        });
    }

    async fn set_muted(&mut self, key: &CallKey, muted: bool) {
        let Some(session) = self.session.as_mut().filter(|s| &s.key == key) else {
            return;
        };
        session.muted = muted;
        let Stage::Live { call, .. } = &session.stage else {
            return;
        };
        let call = call.clone();
        self.apply_mute(key.clone(), call, muted).await;
    }

    async fn apply_mute(&self, key: CallKey, call: Arc<dyn LiveCall>, muted: bool) {
        match tokio::time::timeout(MUTE_TIMEOUT, call.set_muted(muted)).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => self.emit(CallEvent::Warning(error)),
            Err(_) => self.emit(CallEvent::Warning(CallFailure::Signaling(
                "mute timed out".to_string(),
            ))),
        }
        self.emit(CallEvent::MuteChanged {
            key,
            muted: call.is_muted(),
        });
    }

    fn finish(&mut self, key: &CallKey, reason: EndReason) {
        if self.session.as_ref().is_none_or(|s| &s.key != key) {
            return;
        }
        let Some(session) = self.session.take() else {
            return;
        };
        if let Stage::Live { call, .. } = session.stage {
            self.finished = Some((call.call_id(), session.key.clone()));
            hang_up_in_background(call);
        }
        self.end(session.key, reason);
    }

    /// The key of the current call when `call_id` is its protocol id.
    fn live_key(&self, call_id: &str) -> Option<CallKey> {
        let session = self.session.as_ref()?;
        let matches = match &session.stage {
            Stage::Starting => session.key.as_str() == call_id,
            Stage::Live { call, .. } => call.call_id().as_ref() == call_id,
        };
        matches.then(|| session.key.clone())
    }

    fn on_sdk(&mut self, signal: SdkSignal) {
        match signal {
            SdkSignal::Offer { offer, raw } => {
                self.take_offer(&offer.key);
                if self.offers.len() == MAX_RINGING_OFFERS {
                    self.offers.pop_front();
                }
                self.offers.push_back((offer.key.clone(), raw));
                self.emit(CallEvent::Incoming(offer));
            }
            SdkSignal::PeerRinging { call_id } => {
                if let Some(key) = self.live_key(&call_id) {
                    self.emit(CallEvent::PeerRinging { key });
                }
            }
            SdkSignal::PeerDeclined { call_id } => {
                if let Some(key) = self.live_key(&call_id) {
                    self.finish(&key, EndReason::DeclinedByPeer);
                    return;
                }
                if let Some((finished, key)) = &self.finished
                    && finished.as_ref() == call_id
                {
                    self.end(key.clone(), EndReason::DeclinedByPeer);
                }
            }
            SdkSignal::PeerTerminated { call_id } => {
                if let Some(key) = self.live_key(&call_id) {
                    self.finish(&key, EndReason::RemoteHangUp);
                    return;
                }
                let key = CallKey::new(call_id);
                if self.take_offer(&key).is_some() {
                    self.end(key, EndReason::RemoteHangUp);
                }
            }
            SdkSignal::Resolved(entry) => {
                let key = CallKey::new(entry.call_id.as_str());
                self.take_offer(&key);
                // Resolved while we were still answering. A running call ends by its own signals.
                if let Some(Session {
                    key: current,
                    stage: Stage::Starting,
                    ..
                }) = &self.session
                    && current == &key
                {
                    self.session = None;
                }
                self.emit(CallEvent::Resolved(entry));
            }
        }
    }

    async fn on_internal(&mut self, message: Internal) {
        match message {
            Internal::Established { generation, result } => {
                self.on_established(generation, result).await;
            }
            Internal::Signal { generation, signal } => {
                let Some(key) = self
                    .session
                    .as_ref()
                    .filter(|s| s.generation == generation)
                    .map(|s| s.key.clone())
                else {
                    return;
                };
                match signal {
                    LiveSignal::Connected => self.on_connected(key).await,
                    LiveSignal::Ended => self.finish(&key, EndReason::RemoteHangUp),
                    LiveSignal::Failed(error) => self.finish(&key, EndReason::Failed(error)),
                }
            }
        }
    }

    async fn on_established(
        &mut self,
        generation: u64,
        result: Result<(EstablishedCall, AudioGuard), CallFailure>,
    ) {
        let Some(session) = self.session.as_mut().filter(|s| s.generation == generation) else {
            // Hung up while the call was still being set up.
            if let Ok((established, _)) = result {
                hang_up_in_background(established.call);
            }
            return;
        };
        let (EstablishedCall { call, signals }, guard) = match result {
            Ok(established) => established,
            Err(error) => {
                let key = session.key.clone();
                self.finish(&key, EndReason::Failed(error));
                return;
            }
        };
        let key = session.key.clone();
        let muted = session.muted;
        session.stage = Stage::Live {
            call: call.clone(),
            _audio: guard,
        };
        let internal = self.internal.clone();
        tokio::spawn(async move {
            while let Ok(signal) = signals.recv().await {
                if internal
                    .send(Internal::Signal { generation, signal })
                    .await
                    .is_err()
                {
                    return;
                }
            }
        });
        self.emit(CallEvent::Started {
            key: key.clone(),
            call_id: call.call_id(),
        });
        if muted {
            self.apply_mute(key, call, true).await;
        }
    }

    async fn on_connected(&mut self, key: CallKey) {
        self.emit(CallEvent::Connected { key: key.clone() });
        // A mute chosen while the call rang was never announced to the peer.
        if let Some(Session {
            muted: true,
            stage: Stage::Live { call, .. },
            ..
        }) = &self.session
        {
            let call = call.clone();
            self.apply_mute(key, call, true).await;
        }
    }
}

#[cfg(test)]
mod tests;
