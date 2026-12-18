use super::AppState;
use super::demo_seed::{CHAT_RUST_CORE, DemoStore};
use crate::backend::api::FeatureCommand;
use crate::backend::pins::{ChatPins, MAX_PINS, PinChange, PinLength, PinTarget, PinnedMessage};
use crate::model::{
    AuthState, BackendCommand, ChatId, MediaKind, MessageContent, ReceiptStatus, UiMessage,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinDialog {
    LimitReached,
    Length {
        target: PinTarget,
        length: PinLength,
        may_disappear: bool,
    },
    UnkeepOwn(PinTarget),
}

#[derive(Debug, Clone, Default)]
pub struct Pins {
    pub(super) by_chat: HashMap<ChatId, ChatPins>,
    /// `None` shows the newest pin, as WhatsApp Web does whenever the pins change.
    banner_index: Option<usize>,
    pub dialog: Option<PinDialog>,
}

impl Pins {
    pub fn seeded(chats: impl IntoIterator<Item = ChatPins>) -> Self {
        Self {
            by_chat: chats
                .into_iter()
                .map(|pins| (pins.chat_id.clone(), pins))
                .collect(),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone)]
pub enum PinAction {
    Pin(Arc<str>),
    Unpin(Arc<str>),
    Keep(Arc<str>),
    Unkeep(Arc<str>),
    ChooseLength(PinLength),
    ConfirmPin,
    ConfirmUnkeep,
    Dismiss,
    NextInBanner,
    UnpinShown,
}

/// Which pin and keep entries a message's menu offers; `None` hides the entry and
/// `Some(on)` says whether it reads as the undo.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PinMenu {
    pub pin: Option<bool>,
    pub keep: Option<bool>,
}

/// What the banner shows: the pin in view, its place and how many there are.
pub struct BannerPin<'a> {
    pub pin: &'a PinnedMessage,
    pub message: &'a UiMessage,
    pub index: usize,
    pub count: usize,
}

impl AppState {
    fn open_chat_pins(&self) -> Option<&ChatPins> {
        self.pins.by_chat.get(self.active_chat_id.as_ref()?)
    }

    /// The open chat's pins that have not expired and whose message is known.
    fn shown_pins(&self, now_secs: i64) -> Vec<(&PinnedMessage, &UiMessage)> {
        self.open_chat_pins()
            .map(|pins| {
                pins.pins
                    .iter()
                    .filter(|pin| !pin.expired_at(now_secs))
                    .filter_map(|pin| Some((pin, pin.message.as_deref()?)))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn banner_pin(&self, now_secs: i64) -> Option<BannerPin<'_>> {
        let shown = self.shown_pins(now_secs);
        let count = shown.len();
        let newest = count.checked_sub(1)?;
        let index = self.pins.banner_index.map_or(newest, |i| i.min(newest));
        let (pin, message) = shown.get(index).copied()?;
        Some(BannerPin {
            pin,
            message,
            index,
            count,
        })
    }

    pub fn is_pinned(&self, message_id: &str, now_secs: i64) -> bool {
        self.open_chat_pins().is_some_and(|pins| {
            pins.pins
                .iter()
                .any(|pin| &*pin.target.message_id == message_id && !pin.expired_at(now_secs))
        })
    }

    pub fn is_kept(&self, message_id: &str) -> bool {
        self.open_chat_pins()
            .is_some_and(|pins| pins.is_kept(message_id))
    }

    fn chat_disappears(&self) -> Option<u32> {
        self.active_details
            .as_ref()
            .filter(|details| Some(&details.chat_id) == self.active_chat_id.as_ref())
            .and_then(|details| details.ephemeral_secs)
            .filter(|secs| *secs > 0)
    }

    pub fn pin_menu(&self, message: &UiMessage, now_secs: i64) -> PinMenu {
        let pinned = self.is_pinned(&message.id, now_secs);
        PinMenu {
            pin: (pinned || can_pin(message)).then_some(pinned),
            keep: self.keep_option(message),
        }
    }

    fn keep_option(&self, message: &UiMessage) -> Option<bool> {
        let kept = self.is_kept(&message.id);
        (self.chat_disappears().is_some() && (kept || can_keep(message))).then_some(kept)
    }

    pub(super) fn handle_pins(&mut self, action: PinAction) {
        match action {
            PinAction::Pin(id) => self.ask_to_pin(&id),
            PinAction::Unpin(id) => self.unpin(&id),
            PinAction::Keep(id) => self.set_keep(&id, true),
            PinAction::Unkeep(id) => self.ask_to_unkeep(&id),
            PinAction::ChooseLength(choice) => {
                if let Some(PinDialog::Length { length, .. }) = &mut self.pins.dialog {
                    *length = choice;
                }
            }
            PinAction::ConfirmPin => self.confirm_pin(),
            PinAction::ConfirmUnkeep => {
                if let Some(PinDialog::UnkeepOwn(target)) = self.pins.dialog.take() {
                    self.set_keep(&target.message_id, false);
                }
            }
            PinAction::Dismiss => self.pins.dialog = None,
            PinAction::NextInBanner => self.show_next_pin(),
            PinAction::UnpinShown => {
                if let Some(id) = self
                    .banner_pin(wacore::time::now_secs())
                    .map(|shown| Arc::clone(&shown.pin.target.message_id))
                {
                    self.unpin(&id);
                }
            }
        }
    }

    pub(super) fn pins_changed(&mut self, pins: ChatPins) {
        if self.active_chat_id.as_ref() == Some(&pins.chat_id) {
            self.pins.banner_index = None;
        }
        self.pins.by_chat.insert(pins.chat_id.clone(), pins);
    }

    pub(super) fn load_chat_pins(&mut self, chat_id: &ChatId) {
        self.pins.banner_index = None;
        if self.demo_store.is_none() {
            self.send_feature(FeatureCommand::LoadPins {
                chat_id: chat_id.clone(),
            });
        }
    }

    fn show_next_pin(&mut self) {
        let Some(shown) = self.banner_pin(wacore::time::now_secs()) else {
            return;
        };
        self.pins.banner_index = Some((shown.index + 1) % shown.count);
    }

    fn open_message(&self, id: &str) -> Option<&UiMessage> {
        self.messages.iter().find(|message| &*message.id == id)
    }

    fn ask_to_pin(&mut self, id: &str) {
        let Some(message) = self.open_message(id) else {
            return;
        };
        let target = PinTarget::of(message);
        self.pins.dialog = Some(if self.pin_limit_reached() {
            PinDialog::LimitReached
        } else {
            self.length_dialog(target)
        });
    }

    fn pin_limit_reached(&self) -> bool {
        let now_secs = wacore::time::now_secs();
        self.open_chat_pins().is_some_and(|pins| {
            pins.pins
                .iter()
                .filter(|pin| !pin.expired_at(now_secs))
                .count()
                >= MAX_PINS
        })
    }

    /// WhatsApp Web warns when the message's timer ends before the longest pin would.
    fn length_dialog(&self, target: PinTarget) -> PinDialog {
        let longest = PinLength::Month.secs();
        let may_disappear = self.chat_disappears().is_some_and(|secs| {
            self.open_message(&target.message_id)
                .is_some_and(|message| {
                    message.timestamp + i64::from(secs) < wacore::time::now_secs() + longest
                })
        });
        PinDialog::Length {
            target,
            length: PinLength::default(),
            may_disappear,
        }
    }

    fn confirm_pin(&mut self) {
        let Some(PinDialog::Length { target, length, .. }) = self.pins.dialog.take() else {
            return;
        };
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        if self.pin_limit_reached() {
            self.pins.dialog = Some(PinDialog::LimitReached);
            return;
        }
        if self.demo_store.is_none() {
            self.send_pin_feature(|owner| FeatureCommand::SetPin {
                owner,
                chat_id,
                change: PinChange::Pin { target, length },
            });
            return;
        }
        let now_ms = wacore::time::now_millis();
        let pinned = PinnedMessage {
            target: target.clone(),
            pinned_at_ms: now_ms,
            expires_at: Some(now_ms / 1000 + length.secs()),
            message: self.open_message(&target.message_id).cloned().map(Box::new),
        };
        self.edit_open_pins(&chat_id, |pins, kept| {
            let kept_pins = pins.into_iter().filter(|pin| pin.target != target);
            (kept_pins.chain([pinned]).collect(), kept)
        });
    }

    fn unpin(&mut self, id: &str) {
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        let Some(target) = self.open_chat_pins().and_then(|pins| {
            pins.pins
                .iter()
                .find(|pin| &*pin.target.message_id == id)
                .map(|pin| pin.target.clone())
        }) else {
            return;
        };
        if self.demo_store.is_none() {
            self.send_pin_feature(|owner| FeatureCommand::SetPin {
                owner,
                chat_id,
                change: PinChange::Unpin(target),
            });
            return;
        }
        self.edit_open_pins(&chat_id, |pins, kept| {
            (
                pins.into_iter()
                    .filter(|pin| pin.target != target)
                    .collect(),
                kept,
            )
        });
    }

    /// Unkeeping your own message stops everyone else from keeping it, so WhatsApp Web
    /// asks first.
    fn ask_to_unkeep(&mut self, id: &str) {
        let Some(message) = self.open_message(id) else {
            return;
        };
        if self.keep_option(message) != Some(true) {
            return;
        }
        if message.from_me {
            self.pins.dialog = Some(PinDialog::UnkeepOwn(PinTarget::of(message)));
            return;
        }
        self.set_keep(id, false);
    }

    fn set_keep(&mut self, id: &str, keep: bool) {
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        let Some(message) = self.open_message(id) else {
            return;
        };
        if message.chat_id != chat_id || self.keep_option(message) != Some(!keep) {
            return;
        }
        let target = PinTarget::of(message);
        if self.demo_store.is_none() {
            self.send_pin_feature(|owner| FeatureCommand::SetKeep {
                owner,
                chat_id,
                target,
                keep,
            });
            return;
        }
        self.edit_open_pins(&chat_id, |pins, kept| {
            let others = kept.into_iter().filter(|kept| *kept != target.message_id);
            let kept = match keep {
                true => others.chain([Arc::clone(&target.message_id)]).collect(),
                false => others.collect(),
            };
            (pins, kept)
        });
    }

    fn send_pin_feature(&mut self, command: impl FnOnce(Arc<str>) -> FeatureCommand) {
        let AuthState::Connected { self_jid, .. } = &self.auth else {
            self.toast_error = Some("Connect before changing pins or kept messages.".into());
            return;
        };
        let message = BackendCommand::Feature(Box::new(command(Arc::clone(self_jid))));
        if !self
            .backend
            .as_ref()
            .is_some_and(|backend| backend.try_send(message))
        {
            self.toast_error = Some("Could not send the pin or Keep change. Try again.".into());
        }
    }

    fn edit_open_pins(
        &mut self,
        chat_id: &ChatId,
        edit: impl FnOnce(
            Vec<PinnedMessage>,
            HashSet<Arc<str>>,
        ) -> (Vec<PinnedMessage>, HashSet<Arc<str>>),
    ) {
        let current = self
            .pins
            .by_chat
            .remove(chat_id)
            .unwrap_or_else(|| ChatPins::empty(chat_id.clone()));
        let (pins, kept) = edit(current.pins, current.kept);
        self.pins_changed(ChatPins::sorted(chat_id.clone(), pins, kept));
    }
}

/// Two pins and a kept message in the demo group, so the banner and markers show.
pub(super) fn demo_pins(store: &DemoStore) -> Vec<ChatPins> {
    let chat_id = ChatId::from(CHAT_RUST_CORE);
    let Some(messages) = store.messages_by_chat.get(&chat_id) else {
        return Vec::new();
    };
    let find = |id: &str| messages.iter().find(|message| &*message.id == id);
    let pins = ["rc-y-01", "rc-t-01"]
        .into_iter()
        .filter_map(find)
        .map(|message| PinnedMessage {
            target: PinTarget::of(message),
            pinned_at_ms: (message.timestamp + 60) * 1000,
            expires_at: Some(message.timestamp + PinLength::Week.secs()),
            message: Some(Box::new(message.clone())),
        })
        .collect();
    let kept = find("rc-t-02")
        .map(|message| Arc::clone(&message.id))
        .into_iter()
        .collect();
    vec![ChatPins::sorted(chat_id, pins, kept)]
}

/// WhatsApp Web's `canPinMsg`, without the group admin rules the app does not track.
fn can_pin(message: &UiMessage) -> bool {
    !message.chat_id.as_str().ends_with("@broadcast")
        && !matches!(
            message.receipt,
            ReceiptStatus::Pending | ReceiptStatus::Failed
        )
        && matches!(
            message.content,
            MessageContent::Text(_) | MessageContent::Media { .. } | MessageContent::Poll { .. }
        )
}

/// WhatsApp Web's `canShowKeepOption` for a message in a chat with a timer.
fn can_keep(message: &UiMessage) -> bool {
    !message.is_starred
        && match &message.content {
            MessageContent::Text(_) | MessageContent::Poll { .. } => true,
            MessageContent::Media { attachment, .. } => attachment.kind != MediaKind::Sticker,
            _ => false,
        }
}

#[cfg(test)]
mod tests {
    use super::{PinAction, PinDialog};
    use crate::backend::BackendHandle;
    use crate::backend::api::{FeatureCommand, FeatureEvent};
    use crate::backend::pins::{ChatPins, MAX_PINS, PinChange, PinLength};
    use crate::backend::test_support::temp_dir;
    use crate::model::{BackendCommand, BackendEvent, ChatId, DemoMode, ThemeMode};
    use crate::state::demo_seed::{CHAT_MAYA, CHAT_RUST_CORE};
    use crate::state::{AppState, Message};
    use crate::views::test_support::demo_state_with;
    use std::sync::Arc;

    fn pins(action: PinAction) -> Message {
        Message::Pins(action)
    }

    fn open(chat: &str) -> AppState {
        let mut state = demo_state_with("pins", ThemeMode::Dark, false);
        let _ = state.update(Message::SelectChat(ChatId::from(chat)));
        state
    }

    fn live(state: &mut AppState) -> async_channel::Receiver<BackendCommand> {
        let (backend, commands) =
            BackendHandle::with_command_receiver(&temp_dir("pins-backend")).expect("backend");
        state.backend = Some(backend);
        state.demo_store = None;
        state.config.demo_mode = DemoMode::Live;
        commands
    }

    fn features(commands: &async_channel::Receiver<BackendCommand>) -> Vec<FeatureCommand> {
        std::iter::from_fn(|| commands.try_recv().ok())
            .filter_map(|command| match command {
                BackendCommand::Feature(feature) => Some(*feature),
                _ => None,
            })
            .collect()
    }

    fn last_text_id(state: &AppState) -> Arc<str> {
        state
            .messages
            .iter()
            .rev()
            .find(|m| matches!(m.content, crate::model::MessageContent::Text(_)))
            .map(|m| Arc::clone(&m.id))
            .expect("a text message")
    }

    fn pin(state: &mut AppState, id: &Arc<str>) {
        let _ = state.update(pins(PinAction::Pin(Arc::clone(id))));
        let _ = state.update(pins(PinAction::ConfirmPin));
    }

    #[test]
    fn removing_the_open_chat_dismisses_its_pin_duration_picker() {
        use crate::model::Popup;
        use crate::views::test_support::{click_label, shows_label};

        let mut state = open(CHAT_MAYA);
        let id = last_text_id(&state);
        let commands = live(&mut state);
        let _ = state.update(Message::TogglePopup(Popup::MessageMenu(id)));
        click_label(&mut state, "Pin");
        click_label(&mut state, "24 hours");
        let removed = |chat: &str| {
            Message::BackendEvent(Box::new(BackendEvent::ChatRemoved(ChatId::from(chat))))
        };
        let _ = state.update(removed(CHAT_RUST_CORE));
        assert!(shows_label(&state, "Choose how long your pin lasts"));
        assert!(matches!(
            state.pins.dialog,
            Some(PinDialog::Length {
                length: PinLength::Day,
                ..
            })
        ));

        let _ = state.update(removed(CHAT_MAYA));
        assert!(state.active_chat_id.is_none());
        assert!(!shows_label(&state, "Choose how long your pin lasts"));
        assert!(state.pins.dialog.is_none());
        assert!(features(&commands).is_empty());
    }

    #[test]
    fn confirming_pin_sends_the_choice_but_waits_for_authoritative_state() {
        let mut state = open(CHAT_MAYA);
        let commands = live(&mut state);
        let id = last_text_id(&state);

        let _ = state.update(pins(PinAction::Pin(Arc::clone(&id))));
        assert!(matches!(
            state.pins.dialog,
            Some(PinDialog::Length {
                length: PinLength::Week,
                ..
            })
        ));
        let _ = state.update(pins(PinAction::ChooseLength(PinLength::Day)));
        let _ = state.update(pins(PinAction::ConfirmPin));

        let now = wacore::time::now_secs();
        assert!(!state.is_pinned(&id, now));
        assert!(state.banner_pin(now).is_none());
        assert!(features(&commands).iter().any(|command| matches!(
            command,
            FeatureCommand::SetPin {
                change: PinChange::Pin { target, length: PinLength::Day },
                ..
            } if target.message_id == id
        )));
    }

    #[test]
    fn a_pin_not_yet_confirmed_never_changes_the_open_chat_cache() {
        let mut state = open(CHAT_MAYA);
        let _commands = live(&mut state);
        let id = last_text_id(&state);
        pin(&mut state, &id);
        assert!(!state.is_pinned(&id, wacore::time::now_secs()));

        let owner = Some(state.self_sender().0);
        let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::Feature(
            Box::new(FeatureEvent::PinsChanged {
                owner,
                pins: ChatPins::empty(ChatId::from(CHAT_MAYA)),
            }),
        ))));
        assert!(!state.is_pinned(&id, wacore::time::now_secs()));
    }

    #[test]
    fn a_full_chat_preserves_existing_pins_even_if_a_dialog_was_open() {
        let mut state = open(CHAT_MAYA);
        let ids: Vec<Arc<str>> = state
            .messages
            .iter()
            .filter(|m| matches!(m.content, crate::model::MessageContent::Text(_)))
            .map(|m| Arc::clone(&m.id))
            .take(MAX_PINS + 1)
            .collect();
        assert_eq!(ids.len(), MAX_PINS + 1);
        let another = Arc::clone(&ids[MAX_PINS]);
        let _ = state.update(pins(PinAction::Pin(Arc::clone(&another))));
        let open_dialog = state.pins.dialog.take();
        assert!(matches!(open_dialog, Some(PinDialog::Length { .. })));
        for id in &ids[..MAX_PINS] {
            pin(&mut state, id);
        }
        let commands = live(&mut state);

        let _ = state.update(pins(PinAction::Pin(Arc::clone(&another))));
        assert_eq!(state.pins.dialog, Some(PinDialog::LimitReached));

        state.pins.dialog = open_dialog;
        let _ = state.update(pins(PinAction::ConfirmPin));
        assert_eq!(state.pins.dialog, Some(PinDialog::LimitReached));

        let now = wacore::time::now_secs();
        assert!(ids[..MAX_PINS].iter().all(|id| state.is_pinned(id, now)));
        assert!(!state.is_pinned(&another, now));
        assert!(features(&commands).is_empty());
    }

    #[test]
    fn keep_is_offered_only_where_messages_disappear_and_unkeeping_my_own_asks_first() {
        let mut state = open(CHAT_RUST_CORE);
        let commands = live(&mut state);
        let mine = state
            .messages
            .iter()
            .rev()
            .find(|m| m.from_me && matches!(m.content, crate::model::MessageContent::Text(_)))
            .cloned()
            .expect("own message");
        let now = wacore::time::now_secs();
        assert_eq!(state.pin_menu(&mine, now).keep, Some(false));

        let _ = state.update(pins(PinAction::Keep(Arc::clone(&mine.id))));
        assert!(!state.is_kept(&mine.id));
        let mut confirmed = state
            .pins
            .by_chat
            .get(&mine.chat_id)
            .cloned()
            .unwrap_or_else(|| ChatPins::empty(mine.chat_id.clone()));
        confirmed.kept.insert(Arc::clone(&mine.id));
        state.pins_changed(confirmed);
        assert_eq!(state.pin_menu(&mine, now).keep, Some(true));

        let _ = state.update(pins(PinAction::Unkeep(Arc::clone(&mine.id))));
        assert!(matches!(state.pins.dialog, Some(PinDialog::UnkeepOwn(_))));
        assert!(state.is_kept(&mine.id), "nothing changes before confirming");
        let _ = state.update(pins(PinAction::ConfirmUnkeep));
        assert!(state.is_kept(&mine.id), "wait for authoritative Unkeep");

        let sent: Vec<bool> = features(&commands)
            .into_iter()
            .filter_map(|command| match command {
                FeatureCommand::SetKeep { keep, .. } => Some(keep),
                _ => None,
            })
            .collect();
        assert_eq!(sent, [true, false]);

        if let Some(details) = state.active_details.as_mut() {
            details.ephemeral_secs = None;
        }
        assert_eq!(state.pin_menu(&mine, now).keep, None);
    }

    #[test]
    fn a_stale_keep_menu_or_dialog_does_not_send_after_the_timer_changes() {
        let mut state = open(CHAT_RUST_CORE);
        let commands = live(&mut state);
        let mine = state
            .messages
            .iter()
            .rev()
            .find(|m| m.from_me && matches!(m.content, crate::model::MessageContent::Text(_)))
            .cloned()
            .expect("own message");
        let now = wacore::time::now_secs();
        assert_eq!(state.pin_menu(&mine, now).keep, Some(false));
        let timer = state.active_details.as_ref().expect("chat").ephemeral_secs;
        state.active_details.as_mut().expect("chat").ephemeral_secs = None;

        let _ = state.update(pins(PinAction::Keep(Arc::clone(&mine.id))));
        assert!(
            features(&commands).is_empty(),
            "queued Keep must not send after the timer is disabled"
        );

        state.active_details.as_mut().expect("chat").ephemeral_secs = timer;
        let mut confirmed = ChatPins::empty(mine.chat_id.clone());
        confirmed.kept.insert(Arc::clone(&mine.id));
        state.pins_changed(confirmed);
        let _ = state.update(pins(PinAction::Unkeep(Arc::clone(&mine.id))));
        assert!(matches!(state.pins.dialog, Some(PinDialog::UnkeepOwn(_))));
        state.active_details.as_mut().expect("chat").ephemeral_secs = None;
        let _ = state.update(pins(PinAction::ConfirmUnkeep));
        assert!(state.is_kept(&mine.id));
        assert!(
            features(&commands).is_empty(),
            "an old Unkeep confirmation must not send after the timer is disabled"
        );
        let _ = state.update(pins(PinAction::Unkeep(Arc::clone(&mine.id))));
        assert!(
            state.pins.dialog.is_none(),
            "stale Unkeep cannot reopen the dialog"
        );
    }

    #[test]
    fn the_banner_starts_at_the_newest_pin_and_cycles_through_the_others() {
        let state_with_pins = |count: usize| {
            let mut state = open(CHAT_MAYA);
            let ids: Vec<Arc<str>> = state
                .messages
                .iter()
                .filter(|m| matches!(m.content, crate::model::MessageContent::Text(_)))
                .map(|m| Arc::clone(&m.id))
                .take(count)
                .collect();
            for id in &ids {
                pin(&mut state, id);
            }
            (state, ids)
        };
        let (mut state, ids) = state_with_pins(3);
        let now = wacore::time::now_secs();
        let shown = |state: &AppState| {
            state
                .banner_pin(now)
                .map(|shown| Arc::clone(&shown.message.id))
        };
        assert_eq!(shown(&state).as_ref(), Some(&ids[2]));
        let _ = state.update(pins(PinAction::NextInBanner));
        assert_eq!(shown(&state).as_ref(), Some(&ids[0]));
        let _ = state.update(pins(PinAction::NextInBanner));
        assert_eq!(shown(&state).as_ref(), Some(&ids[1]));

        let _ = state.update(pins(PinAction::UnpinShown));
        assert!(!state.is_pinned(&ids[1], now));
        assert_eq!(state.banner_pin(now).map(|shown| shown.count), Some(2));
        assert_eq!(
            shown(&state).as_ref(),
            Some(&ids[2]),
            "the banner goes back to the newest pin"
        );
    }

    #[test]
    fn reopening_a_chat_shows_no_pins_until_the_stored_ones_arrive() {
        let mut state = open(CHAT_MAYA);
        let _commands = live(&mut state);
        let id = last_text_id(&state);
        pin(&mut state, &id);
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_RUST_CORE)));
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
        assert!(!state.is_pinned(&id, wacore::time::now_secs()));
    }
}
