use crate::backend::calls::{
    CallCommand, CallDirection, CallEvent, CallFailure, CallKey, CallLogEntry, CallOutcome,
    EndReason, IncomingOffer,
};
use crate::model::{BackendCommand, ChatId};
use crate::state::{AppState, Message};
use iced::Subscription;
use std::sync::Arc;
use std::time::Duration;

const TICK: Duration = Duration::from_millis(500);
const LOG_LIMIT: usize = 200;
const OUTGOING_RING_LIMIT_MS: i64 = 60_000;
const INCOMING_RING_LIMIT_MS: i64 = 90_000;
const ANSWER_LIMIT_MS: i64 = 45_000;
const ENDED_BANNER_MS: i64 = 4_000;
const DEMO_PEER_RINGING_MS: i64 = 1_500;
const DEMO_PEER_ANSWERS_MS: i64 = 4_000;
const DEMO_MEDIA_MS: i64 = 800;
const DEMO_TALK_MS: i64 = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallsMode {
    Live,
    /// Simulates the other side and never emits commands.
    Demo,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallInfo {
    pub key: CallKey,
    pub call_id: Option<Arc<str>>,
    pub peer: ChatId,
    pub name_hint: Option<String>,
    pub direction: CallDirection,
    pub video: bool,
    pub group: bool,
    pub started_at: i64,
    since_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallState {
    Idle,
    Incoming(CallInfo),
    Dialing {
        info: CallInfo,
        muted: bool,
        peer_ringing: bool,
    },
    Answering {
        info: CallInfo,
        muted: bool,
    },
    Active {
        info: CallInfo,
        muted: bool,
        connected_ms: i64,
    },
    Ended {
        info: CallInfo,
        outcome: CallOutcome,
        failure: Option<CallFailure>,
        duration_secs: u32,
        ended_ms: i64,
    },
}

impl CallState {
    pub fn info(&self) -> Option<&CallInfo> {
        match self {
            Self::Idle => None,
            Self::Incoming(info)
            | Self::Dialing { info, .. }
            | Self::Answering { info, .. }
            | Self::Active { info, .. }
            | Self::Ended { info, .. } => Some(info),
        }
    }

    pub(super) fn is_busy(&self) -> bool {
        !matches!(self, Self::Idle | Self::Ended { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallsMessage {
    Place(ChatId),
    Accept,
    Decline,
    HangUp,
    ToggleMute,
    Dismiss,
    Tick,
    SimulateIncoming(ChatId),
}

pub fn can_call(peer: &ChatId) -> bool {
    !peer.is_group() && !peer.is_newsletter() && peer.as_str() != "status@broadcast"
}

#[derive(Debug, Clone)]
pub struct CallsModel {
    mode: CallsMode,
    state: CallState,
    log: Vec<CallLogEntry>,
    log_loaded: bool,
    log_dirty: bool,
    warning: Option<CallFailure>,
    now_ms: i64,
    sequence: u64,
}

impl CallsModel {
    pub fn new(mode: CallsMode) -> Self {
        Self {
            mode,
            state: CallState::Idle,
            log: Vec::new(),
            log_loaded: matches!(mode, CallsMode::Demo),
            log_dirty: false,
            warning: None,
            now_ms: 0,
            sequence: 0,
        }
    }

    pub const fn mode(&self) -> CallsMode {
        self.mode
    }

    pub fn state(&self) -> &CallState {
        &self.state
    }

    /// Newest first.
    pub fn log(&self) -> &[CallLogEntry] {
        &self.log
    }

    pub fn warning(&self) -> Option<&CallFailure> {
        self.warning.as_ref()
    }

    pub fn active_duration_secs(&self) -> Option<u32> {
        match &self.state {
            CallState::Active { connected_ms, .. } => Some(seconds_between(
                *connected_ms,
                self.now_ms.max(*connected_ms),
            )),
            _ => None,
        }
    }

    /// Whether the host should keep sending [`CallsMessage::Tick`].
    pub fn needs_tick(&self) -> bool {
        self.state != CallState::Idle || (self.log_dirty && self.log_loaded)
    }

    /// Forgets the history, for logout.
    pub fn reset(&mut self) -> Vec<CallCommand> {
        let hang_up = self
            .state
            .info()
            .filter(|_| self.state.is_busy())
            .map(|info| CallCommand::HangUp {
                key: info.key.clone(),
            });
        let mode = self.mode;
        let sequence = self.sequence;
        *self = Self {
            sequence,
            ..Self::new(mode)
        };
        self.outbound(hang_up.into_iter().chain([CallCommand::ClearLog]).collect())
    }

    pub fn update(&mut self, message: CallsMessage, now_ms: i64) -> Vec<CallCommand> {
        self.now_ms = now_ms;
        let commands = match message {
            CallsMessage::Place(peer) => self.place(peer).into_iter().collect(),
            CallsMessage::Accept => self.accept().into_iter().collect(),
            CallsMessage::Decline => self.decline().into_iter().collect(),
            CallsMessage::HangUp => self.hang_up().into_iter().collect(),
            CallsMessage::ToggleMute => self.toggle_mute().into_iter().collect(),
            CallsMessage::Dismiss => {
                self.dismiss();
                Vec::new()
            }
            CallsMessage::Tick => self.tick(),
            CallsMessage::SimulateIncoming(peer) => {
                self.simulate_incoming(peer);
                Vec::new()
            }
        };
        self.outbound(commands)
    }

    pub fn apply(&mut self, event: CallEvent, now_ms: i64) {
        self.now_ms = now_ms;
        match event {
            CallEvent::Incoming(offer) => self.ring(offer),
            CallEvent::Started { key, call_id } => {
                if let Some(info) = self.live_info_mut(&key) {
                    info.call_id = Some(call_id);
                }
            }
            CallEvent::PeerRinging { key } => {
                if let CallState::Dialing {
                    info, peer_ringing, ..
                } = &mut self.state
                    && info.key == key
                {
                    *peer_ringing = true;
                }
            }
            CallEvent::Connected { key } => self.connected(&key),
            CallEvent::MuteChanged { key, muted } => {
                if self.state.info().is_some_and(|info| info.key == key) {
                    self.set_muted(muted);
                }
            }
            CallEvent::Ended { key, reason } => self.ended(&key, reason),
            CallEvent::Resolved(entry) => self.resolved(entry),
            CallEvent::LogLoaded(entries) => self.load_log(entries),
            CallEvent::Warning(failure) => self.warning = Some(failure),
        }
    }

    fn outbound(&self, commands: Vec<CallCommand>) -> Vec<CallCommand> {
        match self.mode {
            CallsMode::Live => commands,
            CallsMode::Demo => Vec::new(),
        }
    }

    fn new_info(
        &self,
        key: CallKey,
        peer: ChatId,
        direction: CallDirection,
        name_hint: Option<String>,
    ) -> CallInfo {
        CallInfo {
            key,
            call_id: None,
            peer,
            name_hint,
            direction,
            video: false,
            group: false,
            started_at: self.now_ms / 1_000,
            since_ms: self.now_ms,
        }
    }

    fn next_key(&mut self, prefix: &str) -> CallKey {
        self.sequence += 1;
        CallKey::new(format!("{prefix}-{}-{}", self.now_ms, self.sequence))
    }

    fn place(&mut self, peer: ChatId) -> Option<CallCommand> {
        if self.state.is_busy() || !can_call(&peer) {
            return None;
        }
        let key = self.next_key("local");
        self.warning = None;
        self.state = CallState::Dialing {
            info: self.new_info(key.clone(), peer.clone(), CallDirection::Outgoing, None),
            muted: false,
            peer_ringing: false,
        };
        Some(CallCommand::Place { key, peer })
    }

    fn ring(&mut self, offer: IncomingOffer) {
        // A second caller keeps ringing on the phone and is logged once it resolves.
        if self.state.is_busy() {
            return;
        }
        self.warning = None;
        let mut info = self.new_info(
            offer.key.clone(),
            offer.peer,
            CallDirection::Incoming,
            offer.name_hint,
        );
        info.call_id = Some(offer.key.0);
        info.video = offer.video;
        info.group = offer.group;
        self.state = CallState::Incoming(info);
    }

    fn simulate_incoming(&mut self, peer: ChatId) {
        if self.mode != CallsMode::Demo {
            return;
        }
        let key = self.next_key("demo");
        self.ring(IncomingOffer {
            key,
            peer,
            name_hint: None,
            video: false,
            group: false,
        });
    }

    fn accept(&mut self) -> Option<CallCommand> {
        let CallState::Incoming(info) = &self.state else {
            return None;
        };
        if info.group {
            return None;
        }
        let mut info = info.clone();
        info.since_ms = self.now_ms;
        let key = info.key.clone();
        self.state = CallState::Answering { info, muted: false };
        Some(CallCommand::Accept { key })
    }

    fn decline(&mut self) -> Option<CallCommand> {
        let CallState::Incoming(info) = &self.state else {
            return None;
        };
        let key = info.key.clone();
        self.finish(CallOutcome::Declined, None);
        Some(CallCommand::Decline { key })
    }

    fn hang_up(&mut self) -> Option<CallCommand> {
        let (key, outcome) = match &self.state {
            CallState::Dialing { info, .. } => (info.key.clone(), CallOutcome::Cancelled),
            CallState::Answering { info, .. } => (info.key.clone(), CallOutcome::Declined),
            CallState::Active { info, .. } => (info.key.clone(), CallOutcome::Answered),
            CallState::Idle | CallState::Incoming(_) | CallState::Ended { .. } => return None,
        };
        self.finish(outcome, None);
        Some(CallCommand::HangUp { key })
    }

    fn toggle_mute(&mut self) -> Option<CallCommand> {
        let (key, muted) = match &self.state {
            CallState::Dialing { info, muted, .. }
            | CallState::Answering { info, muted }
            | CallState::Active { info, muted, .. } => (info.key.clone(), !muted),
            CallState::Idle | CallState::Incoming(_) | CallState::Ended { .. } => return None,
        };
        self.set_muted(muted);
        Some(CallCommand::SetMuted { key, muted })
    }

    fn set_muted(&mut self, value: bool) {
        if let CallState::Dialing { muted, .. }
        | CallState::Answering { muted, .. }
        | CallState::Active { muted, .. } = &mut self.state
        {
            *muted = value;
        }
    }

    fn dismiss(&mut self) {
        match &self.state {
            CallState::Ended { .. } => self.state = CallState::Idle,
            // Ignoring a group call sends nothing, so it keeps ringing on the phone.
            CallState::Incoming(info) if info.group => self.state = CallState::Idle,
            _ => {}
        }
    }

    fn live_info_mut(&mut self, key: &CallKey) -> Option<&mut CallInfo> {
        match &mut self.state {
            CallState::Incoming(info)
            | CallState::Dialing { info, .. }
            | CallState::Answering { info, .. }
            | CallState::Active { info, .. }
                if &info.key == key =>
            {
                Some(info)
            }
            _ => None,
        }
    }

    fn connected(&mut self, key: &CallKey) {
        let (info, muted) = match &self.state {
            CallState::Dialing { info, muted, .. } | CallState::Answering { info, muted }
                if &info.key == key =>
            {
                (info.clone(), *muted)
            }
            _ => return,
        };
        self.state = CallState::Active {
            info,
            muted,
            connected_ms: self.now_ms,
        };
    }

    fn ended(&mut self, key: &CallKey, reason: EndReason) {
        if self.state.info().is_none_or(|info| &info.key != key) {
            return;
        }
        // The peer's decline can arrive after its hang up already closed the call.
        if let CallState::Ended { outcome, .. } = &mut self.state {
            if reason == EndReason::DeclinedByPeer && *outcome == CallOutcome::NoAnswer {
                *outcome = CallOutcome::Declined;
                self.record_current();
            }
            return;
        }
        let (outcome, failure) = match (&self.state, reason) {
            (CallState::Active { .. }, EndReason::Failed(failure)) => {
                (CallOutcome::Answered, Some(failure))
            }
            (_, EndReason::Failed(failure)) => (CallOutcome::Failed, Some(failure)),
            (CallState::Active { .. }, _) => (CallOutcome::Answered, None),
            (_, EndReason::DeclinedByPeer) => (CallOutcome::Declined, None),
            (CallState::Incoming(_), EndReason::RemoteHangUp) => (CallOutcome::Missed, None),
            (CallState::Answering { .. }, EndReason::RemoteHangUp) => (CallOutcome::Missed, None),
            (CallState::Dialing { .. }, EndReason::RemoteHangUp) => (CallOutcome::NoAnswer, None),
            (CallState::Dialing { .. }, EndReason::LocalHangUp) => (CallOutcome::Cancelled, None),
            (_, EndReason::LocalHangUp) => (CallOutcome::Declined, None),
            (CallState::Idle | CallState::Ended { .. }, EndReason::RemoteHangUp) => return,
        };
        self.finish(outcome, failure);
    }

    fn finish(&mut self, outcome: CallOutcome, failure: Option<CallFailure>) {
        let Some(info) = self.state.info().cloned() else {
            return;
        };
        let duration_secs = self.active_duration_secs().unwrap_or(0);
        self.state = CallState::Ended {
            info,
            outcome,
            failure,
            duration_secs,
            ended_ms: self.now_ms,
        };
        self.record_current();
    }

    fn record_current(&mut self) {
        let CallState::Ended {
            info,
            outcome,
            duration_secs,
            ..
        } = &self.state
        else {
            return;
        };
        let entry = CallLogEntry {
            call_id: info
                .call_id
                .as_deref()
                .unwrap_or(info.key.as_str())
                .to_string(),
            peer: info.peer.clone(),
            name_hint: info.name_hint.clone(),
            direction: info.direction,
            video: info.video,
            outcome: *outcome,
            started_at: info.started_at,
            duration_secs: *duration_secs,
        };
        self.upsert(entry);
    }

    fn resolved(&mut self, entry: CallLogEntry) {
        let ringing = matches!(
            self.state,
            CallState::Incoming(_) | CallState::Answering { .. }
        ) && self
            .state
            .info()
            .is_some_and(|info| info.key.as_str() == entry.call_id);
        if ringing {
            self.finish(entry.outcome, None);
        }
        self.upsert(entry);
    }

    fn upsert(&mut self, entry: CallLogEntry) {
        let existing = self.log.iter().position(|e| e.call_id == entry.call_id);
        match existing {
            Some(index) => {
                let merged = merge(&self.log[index], entry);
                if merged == self.log[index] {
                    return;
                }
                self.log[index] = merged;
            }
            None => self.log.push(entry),
        }
        self.log
            .sort_by_key(|entry| std::cmp::Reverse(entry.started_at));
        self.log.truncate(LOG_LIMIT);
        self.log_dirty = true;
    }

    fn load_log(&mut self, stored: Vec<CallLogEntry>) {
        let fresh = std::mem::replace(&mut self.log, stored);
        self.log
            .sort_by_key(|entry| std::cmp::Reverse(entry.started_at));
        self.log_dirty = false;
        self.log_loaded = true;
        for entry in fresh {
            self.upsert(entry);
        }
    }

    fn tick(&mut self) -> Vec<CallCommand> {
        if self.mode == CallsMode::Demo {
            self.simulate_peer();
        }
        let timeout = self.expire();
        // Saving before the stored history arrived would overwrite it.
        let save = (self.log_dirty && self.log_loaded).then(|| {
            self.log_dirty = false;
            CallCommand::SaveLog(self.log.clone())
        });
        timeout.into_iter().chain(save).collect()
    }

    fn expire(&mut self) -> Option<CallCommand> {
        let now = self.now_ms;
        let elapsed = |since: i64| now.saturating_sub(since);
        match &self.state {
            CallState::Dialing { info, .. } if elapsed(info.since_ms) >= OUTGOING_RING_LIMIT_MS => {
                let key = info.key.clone();
                self.finish(CallOutcome::NoAnswer, None);
                Some(CallCommand::HangUp { key })
            }
            CallState::Incoming(info) if elapsed(info.since_ms) >= INCOMING_RING_LIMIT_MS => {
                self.finish(CallOutcome::Missed, None);
                None
            }
            CallState::Answering { info, .. } if elapsed(info.since_ms) >= ANSWER_LIMIT_MS => {
                let key = info.key.clone();
                self.finish(CallOutcome::Failed, Some(CallFailure::Media));
                Some(CallCommand::HangUp { key })
            }
            CallState::Ended { ended_ms, .. } if elapsed(*ended_ms) >= ENDED_BANNER_MS => {
                self.state = CallState::Idle;
                None
            }
            _ => None,
        }
    }

    fn simulate_peer(&mut self) {
        let now = self.now_ms;
        let event = match &self.state {
            CallState::Dialing {
                info, peer_ringing, ..
            } => {
                let waited = now - info.since_ms;
                let key = info.key.clone();
                if waited >= DEMO_PEER_ANSWERS_MS {
                    Some(CallEvent::Connected { key })
                } else {
                    (waited >= DEMO_PEER_RINGING_MS && !peer_ringing)
                        .then_some(CallEvent::PeerRinging { key })
                }
            }
            CallState::Answering { info, .. } => {
                (now - info.since_ms >= DEMO_MEDIA_MS).then(|| CallEvent::Connected {
                    key: info.key.clone(),
                })
            }
            CallState::Active {
                info, connected_ms, ..
            } => (now - connected_ms >= DEMO_TALK_MS).then(|| CallEvent::Ended {
                key: info.key.clone(),
                reason: EndReason::RemoteHangUp,
            }),
            CallState::Idle | CallState::Incoming(_) | CallState::Ended { .. } => None,
        };
        if let Some(event) = event {
            self.apply(event, now);
        }
    }
}

fn seconds_between(start_ms: i64, end_ms: i64) -> u32 {
    u32::try_from(end_ms.saturating_sub(start_ms) / 1_000).unwrap_or(0)
}

/// Combines what this device saw with what the phone later synced about one call.
fn merge(old: &CallLogEntry, new: CallLogEntry) -> CallLogEntry {
    CallLogEntry {
        call_id: new.call_id,
        peer: old.peer.clone(),
        name_hint: old.name_hint.clone().or(new.name_hint),
        direction: old.direction,
        video: old.video || new.video,
        outcome: if old.outcome == CallOutcome::Answered {
            CallOutcome::Answered
        } else {
            new.outcome
        },
        started_at: old.started_at,
        duration_secs: old.duration_secs.max(new.duration_secs),
    }
}

impl AppState {
    pub(super) fn handle_calls(&mut self, action: CallsMessage) {
        let commands = self.calls.update(action, wacore::time::now_millis());
        self.send_calls(commands);
        self.release_call_devices();
    }

    pub(super) fn apply_call_event(&mut self, event: CallEvent) {
        self.calls.apply(event, wacore::time::now_millis());
        self.release_call_devices();
    }

    pub(super) fn reset_calls(&mut self) {
        let commands = self.calls.reset();
        self.send_calls(commands);
        self.release_call_devices();
    }

    pub(super) fn call_ticks(&self) -> Option<Subscription<Message>> {
        self.calls
            .needs_tick()
            .then(|| iced::time::every(TICK).map(|_| Message::Calls(CallsMessage::Tick)))
    }

    fn send_calls(&self, commands: Vec<CallCommand>) {
        for command in commands {
            self.send_backend(BackendCommand::Call(Box::new(command)));
        }
    }
}

#[cfg(test)]
mod tests;
