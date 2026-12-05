use crate::backend::calls::audio::AudioError;
use crate::model::ChatId;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::Arc;

/// Identifies one call between the UI and the controller. Incoming calls use the
/// protocol call id; outgoing calls use a local key because the protocol id only
/// exists once the offer is sent.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CallKey(pub Arc<str>);

impl CallKey {
    pub fn new(raw: impl Into<Arc<str>>) -> Self {
        Self(raw.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CallKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CallDirection {
    Incoming,
    Outgoing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CallOutcome {
    Answered,
    Missed,
    Declined,
    Cancelled,
    NoAnswer,
    Failed,
    AnsweredElsewhere,
    DeclinedElsewhere,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallLogEntry {
    pub call_id: String,
    pub peer: ChatId,
    pub name_hint: Option<String>,
    pub direction: CallDirection,
    pub video: bool,
    pub outcome: CallOutcome,
    pub started_at: i64,
    pub duration_secs: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingOffer {
    pub key: CallKey,
    pub peer: ChatId,
    pub name_hint: Option<String>,
    pub video: bool,
    pub group: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CallFailure {
    #[error("another call is already in progress")]
    Busy,
    #[error("this chat cannot be called")]
    UnsupportedPeer,
    #[error("the call is no longer available")]
    UnknownCall,
    #[error(transparent)]
    Audio(#[from] AudioError),
    #[error("call signaling failed: {0}")]
    Signaling(String),
    #[error("the call media connection failed")]
    Media,
    #[error("call history error: {0}")]
    Log(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndReason {
    LocalHangUp,
    RemoteHangUp,
    DeclinedByPeer,
    Failed(CallFailure),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallCommand {
    Place { key: CallKey, peer: ChatId },
    Accept { key: CallKey },
    Decline { key: CallKey },
    HangUp { key: CallKey },
    SetMuted { key: CallKey, muted: bool },
    SaveLog(Vec<CallLogEntry>),
    ClearLog,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallEvent {
    Incoming(IncomingOffer),
    Started { key: CallKey, call_id: Arc<str> },
    PeerRinging { key: CallKey },
    Connected { key: CallKey },
    MuteChanged { key: CallKey, muted: bool },
    Ended { key: CallKey, reason: EndReason },
    Resolved(CallLogEntry),
    LogLoaded(Vec<CallLogEntry>),
    Warning(CallFailure),
}
