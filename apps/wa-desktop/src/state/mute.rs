use super::AppState;
use super::chats::LibraryDialog;
use crate::model::{BackendCommand, ChatId, ChatMute};

const HOUR_MS: i64 = 60 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MuteDuration {
    EightHours,
    OneWeek,
    Always,
}

impl MuteDuration {
    pub const ALL: [Self; 3] = [Self::EightHours, Self::OneWeek, Self::Always];

    pub const fn label(self) -> &'static str {
        match self {
            Self::EightHours => "8 hours",
            Self::OneWeek => "1 week",
            Self::Always => "Always",
        }
    }

    const fn mute_from(self, now_ms: i64) -> ChatMute {
        match self {
            Self::EightHours => ChatMute::Until {
                epoch_ms: now_ms + 8 * HOUR_MS,
            },
            Self::OneWeek => ChatMute::Until {
                epoch_ms: now_ms + 7 * 24 * HOUR_MS,
            },
            Self::Always => ChatMute::Always,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MuteDialog {
    pub chat_id: ChatId,
    pub duration: MuteDuration,
}

#[derive(Debug, Clone)]
pub enum MuteAction {
    Choose(MuteDuration),
    Confirm,
}

impl AppState {
    /// Unmuting is immediate; muting asks for how long first.
    pub(super) fn toggle_mute_chat(&mut self, chat_id: ChatId) {
        let Some(chat) = self.chats.iter().find(|c| c.id == chat_id) else {
            return;
        };
        if chat.is_muted_at(wacore::time::now_secs()) {
            self.apply_mute(chat_id, ChatMute::Off);
            return;
        }
        self.library.dialog = Some(LibraryDialog::Mute(MuteDialog {
            chat_id,
            duration: MuteDuration::EightHours,
        }));
    }

    pub(super) fn handle_mute(&mut self, action: MuteAction) {
        match action {
            MuteAction::Choose(choice) => {
                if let Some(LibraryDialog::Mute(dialog)) = &mut self.library.dialog {
                    dialog.duration = choice;
                }
            }
            MuteAction::Confirm => {
                let Some(LibraryDialog::Mute(dialog)) = self.library.dialog.take() else {
                    return;
                };
                let mute = dialog.duration.mute_from(wacore::time::now_millis());
                self.apply_mute(dialog.chat_id, mute);
            }
        }
    }

    fn apply_mute(&mut self, chat_id: ChatId, mute: ChatMute) {
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == chat_id) else {
            return;
        };
        let (muted, until) = match mute {
            ChatMute::Off => (false, None),
            ChatMute::Always => (true, None),
            ChatMute::Until { epoch_ms } => (true, Some(epoch_ms)),
        };
        chat.is_muted = muted;
        chat.mute_until_ts = until;
        let details = self
            .active_details
            .iter_mut()
            .chain(
                self.demo_store
                    .iter_mut()
                    .filter_map(|store| store.details_by_chat.get_mut(&chat_id)),
            )
            .filter(|details| details.chat_id == chat_id);
        for details in details {
            details.is_muted = muted;
        }
        if !self.is_demo_mode() {
            self.send_backend(BackendCommand::SetMute { chat_id, mute });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::BackendHandle;
    use crate::backend::test_support::temp_dir;
    use crate::model::{DemoMode, ThemeMode};
    use crate::state::Message;
    use crate::state::demo_seed::CHAT_OWEN;
    use crate::views::test_support::demo_state_with;

    fn press(state: &mut AppState, label: &str) {
        let messages: Vec<_> = {
            let mut ui = iced_test::simulator(crate::views::root(state));
            ui.click(label).expect(label);
            ui.into_messages().collect()
        };
        for message in messages {
            let _ = state.update(message);
        }
    }

    fn owen(state: &AppState) -> &crate::model::ChatSummary {
        state
            .chats
            .iter()
            .find(|c| c.id.as_str() == CHAT_OWEN)
            .expect("owen")
    }

    #[test]
    fn muting_for_eight_hours_sends_the_end_time_and_unmutes_after_it() {
        let mut state = demo_state_with("mute_8h", ThemeMode::Light, false);
        let dir = temp_dir("mute_8h_backend");
        let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
        state.backend = Some(backend);
        state.demo_store = None;
        state.config.demo_mode = DemoMode::Live;
        let chat_id = ChatId::from(CHAT_OWEN);
        let before_ms = wacore::time::now_millis();

        let _ = state.update(Message::ToggleMuteChat(chat_id.clone()));
        press(&mut state, "8 hours");
        press(&mut state, "Mute");

        let Ok(BackendCommand::SetMute {
            chat_id: sent,
            mute: ChatMute::Until { epoch_ms },
        }) = commands.try_recv()
        else {
            panic!("expected a timed mute");
        };
        assert_eq!(sent, chat_id);
        let eight_hours = 8 * HOUR_MS;
        assert!(
            (before_ms + eight_hours..=wacore::time::now_millis() + eight_hours)
                .contains(&epoch_ms)
        );
        let now_secs = epoch_ms / 1000;
        assert!(owen(&state).is_muted_at(now_secs - 60));
        assert!(!owen(&state).is_muted_at(now_secs + 1));

        let _ = state.update(Message::ToggleMuteChat(chat_id.clone()));
        assert!(matches!(
            commands.try_recv(),
            Ok(BackendCommand::SetMute {
                mute: ChatMute::Off,
                ..
            })
        ));
        assert!(state.library.dialog.is_none());
    }

    #[test]
    fn always_mutes_without_an_end_and_cancel_leaves_the_chat_alone() {
        let mut state = demo_state_with("mute_always", ThemeMode::Light, false);
        let chat_id = ChatId::from(CHAT_OWEN);

        let _ = state.update(Message::ToggleMuteChat(chat_id.clone()));
        press(&mut state, "Cancel");
        assert!(!owen(&state).is_muted);

        let _ = state.update(Message::ToggleMuteChat(chat_id));
        press(&mut state, "Always");
        press(&mut state, "Mute");
        assert!(owen(&state).is_muted_at(i64::MAX / 1000));
        assert_eq!(owen(&state).mute_until_ts, None);
    }

    #[test]
    fn an_expired_timed_mute_offers_to_mute_again() {
        let mut state = demo_state_with("mute_expired", ThemeMode::Light, false);
        let chat_id = ChatId::from(CHAT_OWEN);
        if let Some(chat) = state.chats.iter_mut().find(|c| c.id == chat_id) {
            chat.is_muted = true;
            chat.mute_until_ts = Some(1_600_000_000_000);
        }

        let _ = state.update(Message::ToggleMuteChat(chat_id));

        assert!(matches!(state.library.dialog, Some(LibraryDialog::Mute(_))));
    }
}
