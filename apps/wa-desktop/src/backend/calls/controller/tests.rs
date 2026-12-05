use super::*;
use crate::backend::calls::audio::{AudioError, AudioPorts};
use crate::backend::calls::engine::EstablishFuture;
use crate::backend::calls::types::{CallDirection, CallLogEntry, CallOutcome};
use crate::backend::test_support::temp_dir;
use futures::FutureExt;
use futures::future::BoxFuture;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use wacore::types::call::CallAction;

const PEER: &str = "15550100001@s.whatsapp.net";
const WAIT: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Dial,
    Answer,
    Decline,
    Mute(bool),
    HangUp,
    AudioReleased,
}

type Journal = async_channel::Sender<Action>;

struct FakeCall {
    journal: Journal,
    muted: AtomicBool,
}

impl LiveCall for FakeCall {
    fn call_id(&self) -> Arc<str> {
        Arc::from("CALL-OUT")
    }

    fn set_muted(&self, muted: bool) -> BoxFuture<'_, Result<(), CallFailure>> {
        self.muted.store(muted, Ordering::Relaxed);
        let _ = self.journal.try_send(Action::Mute(muted));
        async { Ok(()) }.boxed()
    }

    fn is_muted(&self) -> bool {
        self.muted.load(Ordering::Relaxed)
    }

    fn hang_up(&self) -> BoxFuture<'_, ()> {
        let _ = self.journal.try_send(Action::HangUp);
        async {}.boxed()
    }
}

struct FakeEngine {
    journal: Journal,
    signals: Mutex<Option<async_channel::Sender<LiveSignal>>>,
    answer_gate: async_channel::Receiver<()>,
}

impl FakeEngine {
    fn establish(&self, action: Action, audio: AudioPorts) -> EstablishFuture {
        let (signals_tx, signals) = async_channel::bounded(8);
        *self.signals.lock().expect("signals") = Some(signals_tx);
        let journal = self.journal.clone();
        let gate = self.answer_gate.clone();
        async move {
            let _ = journal.try_send(action);
            let _ = gate.recv().await;
            drop(audio);
            Ok(EstablishedCall {
                call: Arc::new(FakeCall {
                    journal,
                    muted: AtomicBool::new(false),
                }),
                signals,
            })
        }
        .boxed()
    }

    fn signal(&self, signal: LiveSignal) {
        self.signals
            .lock()
            .expect("signals")
            .as_ref()
            .expect("a call was established")
            .try_send(signal)
            .expect("signal");
    }
}

impl CallEngine for FakeEngine {
    fn dial(&self, _peer: Jid, audio: AudioPorts) -> EstablishFuture {
        self.establish(Action::Dial, audio)
    }

    fn accept(&self, _offer: Arc<IncomingCall>, audio: AudioPorts) -> EstablishFuture {
        self.establish(Action::Answer, audio)
    }

    fn decline(&self, _offer: Arc<IncomingCall>) -> BoxFuture<'static, Result<(), CallFailure>> {
        let _ = self.journal.try_send(Action::Decline);
        async { Ok(()) }.boxed()
    }
}

struct ReleaseProbe(Journal);

impl Drop for ReleaseProbe {
    fn drop(&mut self) {
        let _ = self.0.try_send(Action::AudioReleased);
    }
}

struct FakeAudio {
    journal: Journal,
    failure: Option<AudioError>,
}

impl AudioBackend for FakeAudio {
    fn open(&self) -> Result<AudioSession, AudioError> {
        if let Some(failure) = &self.failure {
            return Err(failure.clone());
        }
        let (_, microphone) = async_channel::bounded(1);
        let (speaker, _) = async_channel::bounded(1);
        Ok(AudioSession {
            ports: AudioPorts {
                microphone,
                speaker,
            },
            guard: Box::new(ReleaseProbe(self.journal.clone())),
        })
    }
}

struct Harness {
    controller: CallController,
    engine: Arc<FakeEngine>,
    events: async_channel::Receiver<CallEvent>,
    journal: async_channel::Receiver<Action>,
    answer: async_channel::Sender<()>,
}

impl Harness {
    async fn start(audio_failure: Option<AudioError>) -> Self {
        let (journal_tx, journal) = async_channel::unbounded();
        let (answer, answer_gate) = async_channel::unbounded();
        let (events_tx, events) = async_channel::unbounded();
        let engine = Arc::new(FakeEngine {
            journal: journal_tx.clone(),
            signals: Mutex::new(None),
            answer_gate,
        });
        let controller = CallController::spawn(
            engine.clone(),
            Arc::new(FakeAudio {
                journal: journal_tx,
                failure: audio_failure,
            }),
            LogStore::new(&temp_dir("calls")),
            Arc::new(move |event| {
                let _ = events_tx.try_send(event);
            }),
        );
        let harness = Self {
            controller,
            engine,
            events,
            journal,
            answer,
        };
        assert!(matches!(harness.event().await, CallEvent::LogLoaded(_)));
        harness
    }

    async fn event(&self) -> CallEvent {
        tokio::time::timeout(WAIT, self.events.recv())
            .await
            .expect("event in time")
            .expect("event")
    }

    async fn action(&self) -> Action {
        tokio::time::timeout(WAIT, self.journal.recv())
            .await
            .expect("action in time")
            .expect("action")
    }

    fn place(&self) -> CallKey {
        let key = CallKey::new("local-1");
        self.controller.command(CallCommand::Place {
            key: key.clone(),
            peer: ChatId::new(PEER),
        });
        key
    }

    fn ring(&self) -> CallKey {
        let from: Jid = PEER.parse().expect("jid");
        self.controller.sdk_event(&Event::IncomingCall(Box::new(
            IncomingCall::builder()
                .from(from.clone())
                .stanza_id("STANZA".to_string())
                .offline(false)
                .action(CallAction::Offer {
                    call_id: "CALL-IN".to_string(),
                    call_creator: from,
                    caller_pn: None,
                    caller_country_code: None,
                    device_class: None,
                    joinable: false,
                    is_video: false,
                    audio: Vec::new(),
                    group_jid: None,
                })
                .build(),
        )));
        CallKey::new("CALL-IN")
    }
}

#[tokio::test]
async fn outgoing_call_connects_mutes_and_releases_everything_on_hang_up() {
    let harness = Harness::start(None).await;
    let key = harness.place();
    harness.answer.send(()).await.expect("gate");

    assert_eq!(harness.action().await, Action::Dial);
    assert!(matches!(harness.event().await, CallEvent::Started { .. }));
    harness.engine.signal(LiveSignal::Connected);
    assert_eq!(
        harness.event().await,
        CallEvent::Connected { key: key.clone() }
    );

    harness.controller.command(CallCommand::SetMuted {
        key: key.clone(),
        muted: true,
    });
    assert_eq!(harness.action().await, Action::Mute(true));
    assert_eq!(
        harness.event().await,
        CallEvent::MuteChanged {
            key: key.clone(),
            muted: true
        }
    );

    harness
        .controller
        .command(CallCommand::HangUp { key: key.clone() });
    assert_eq!(
        harness.event().await,
        CallEvent::Ended {
            key,
            reason: EndReason::LocalHangUp
        }
    );
    let mut released = [harness.action().await, harness.action().await];
    released.sort_by_key(|action| format!("{action:?}"));
    assert_eq!(released, [Action::AudioReleased, Action::HangUp]);
}

#[tokio::test]
async fn hanging_up_during_setup_ends_the_call_once_it_is_established() {
    let harness = Harness::start(None).await;
    let key = harness.place();
    assert_eq!(harness.action().await, Action::Dial);

    harness.controller.command(CallCommand::HangUp { key });
    assert!(matches!(harness.event().await, CallEvent::Ended { .. }));
    harness.answer.send(()).await.expect("gate");

    let mut cleanup = [harness.action().await, harness.action().await];
    cleanup.sort_by_key(|action| format!("{action:?}"));
    assert_eq!(cleanup, [Action::AudioReleased, Action::HangUp]);
    assert!(harness.events.is_empty());
}

#[tokio::test]
async fn mute_chosen_while_ringing_is_applied_and_announced_after_connect() {
    let harness = Harness::start(None).await;
    let key = harness.place();
    assert_eq!(harness.action().await, Action::Dial);
    harness
        .controller
        .command(CallCommand::SetMuted { key, muted: true });
    harness.answer.send(()).await.expect("gate");

    assert_eq!(harness.action().await, Action::Mute(true));
    harness.engine.signal(LiveSignal::Connected);
    assert_eq!(harness.action().await, Action::Mute(true));
}

#[tokio::test]
async fn a_late_decline_still_reaches_the_ended_outgoing_call() {
    let harness = Harness::start(None).await;
    let key = harness.place();
    harness.answer.send(()).await.expect("gate");
    assert!(matches!(harness.event().await, CallEvent::Started { .. }));

    harness.engine.signal(LiveSignal::Ended);
    assert_eq!(
        harness.event().await,
        CallEvent::Ended {
            key: key.clone(),
            reason: EndReason::RemoteHangUp
        }
    );
    harness.controller.send(Input::Sdk(SdkSignal::PeerDeclined {
        call_id: "CALL-OUT".to_string(),
    }));

    assert_eq!(
        harness.event().await,
        CallEvent::Ended {
            key,
            reason: EndReason::DeclinedByPeer
        }
    );
}

#[tokio::test]
async fn ringing_offers_can_be_declined_or_answered() {
    let harness = Harness::start(None).await;

    let key = harness.ring();
    assert!(matches!(harness.event().await, CallEvent::Incoming(_)));
    harness.controller.command(CallCommand::Decline { key });
    assert_eq!(harness.action().await, Action::Decline);

    let key = harness.ring();
    assert!(matches!(harness.event().await, CallEvent::Incoming(_)));
    harness.answer.send(()).await.expect("gate");
    harness.controller.command(CallCommand::Accept { key });
    assert_eq!(harness.action().await, Action::Answer);
    assert!(matches!(harness.event().await, CallEvent::Started { .. }));
}

#[tokio::test]
async fn an_offer_resolved_elsewhere_can_no_longer_be_answered() {
    let harness = Harness::start(None).await;
    let key = harness.ring();
    assert!(matches!(harness.event().await, CallEvent::Incoming(_)));

    harness
        .controller
        .send(Input::Sdk(SdkSignal::Resolved(CallLogEntry {
            call_id: "CALL-IN".to_string(),
            peer: ChatId::new(PEER),
            name_hint: None,
            direction: CallDirection::Incoming,
            video: false,
            outcome: CallOutcome::AnsweredElsewhere,
            started_at: 1,
            duration_secs: 0,
        })));
    assert!(matches!(harness.event().await, CallEvent::Resolved(_)));
    harness
        .controller
        .command(CallCommand::Accept { key: key.clone() });

    assert_eq!(
        harness.event().await,
        CallEvent::Ended {
            key,
            reason: EndReason::Failed(CallFailure::UnknownCall)
        }
    );
}

#[tokio::test]
async fn a_missing_microphone_fails_the_call_before_any_signaling() {
    let harness = Harness::start(Some(AudioError::NoMicrophone)).await;
    let key = harness.place();

    assert_eq!(
        harness.event().await,
        CallEvent::Ended {
            key,
            reason: EndReason::Failed(CallFailure::Audio(AudioError::NoMicrophone))
        }
    );
    assert!(harness.journal.is_empty());
}

#[tokio::test]
async fn group_chats_are_refused_and_a_second_call_is_busy() {
    let harness = Harness::start(None).await;
    harness.controller.command(CallCommand::Place {
        key: CallKey::new("local-group"),
        peer: ChatId::new("120363000000000001@g.us"),
    });
    assert!(matches!(
        harness.event().await,
        CallEvent::Ended {
            reason: EndReason::Failed(CallFailure::UnsupportedPeer),
            ..
        }
    ));

    harness.place();
    harness.controller.command(CallCommand::Place {
        key: CallKey::new("local-2"),
        peer: ChatId::new(PEER),
    });
    assert_eq!(
        harness.event().await,
        CallEvent::Ended {
            key: CallKey::new("local-2"),
            reason: EndReason::Failed(CallFailure::Busy)
        }
    );
}

#[tokio::test]
async fn shutdown_hangs_up_the_live_call_and_the_log_survives_a_restart() {
    let dir = temp_dir("calls_log");
    let store = LogStore::new(&dir);
    assert_eq!(store.load(), Ok(Vec::new()));
    let entry = CallLogEntry {
        call_id: "CALL-1".to_string(),
        peer: ChatId::new(PEER),
        name_hint: Some("Sample".to_string()),
        direction: CallDirection::Outgoing,
        video: false,
        outcome: CallOutcome::Answered,
        started_at: 1_700_000_000,
        duration_secs: 42,
    };
    store.save(std::slice::from_ref(&entry)).expect("save");
    assert_eq!(LogStore::new(&dir).load(), Ok(vec![entry]));
    store.clear().expect("clear");
    assert_eq!(store.load(), Ok(Vec::new()));

    let harness = Harness::start(None).await;
    harness.place();
    harness.answer.send(()).await.expect("gate");
    assert_eq!(harness.action().await, Action::Dial);
    assert!(matches!(harness.event().await, CallEvent::Started { .. }));
    let journal = harness.journal.clone();
    harness.controller.shutdown().await;

    let mut cleanup = [
        journal.try_recv().expect("first"),
        journal.try_recv().expect("second"),
    ];
    cleanup.sort_by_key(|action| format!("{action:?}"));
    assert_eq!(cleanup, [Action::AudioReleased, Action::HangUp]);
}
