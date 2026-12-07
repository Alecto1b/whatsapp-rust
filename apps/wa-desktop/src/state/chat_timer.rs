use super::AppState;
use crate::backend::api::{DisappearingTimer, FeatureCommand};
use crate::model::ChatId;

impl AppState {
    /// The timer of the open chat, when it is one WhatsApp Web lets the user pick.
    pub fn active_chat_timer(&self) -> Option<DisappearingTimer> {
        let secs = self
            .active_details
            .as_ref()
            .and_then(|details| details.ephemeral_secs)
            .unwrap_or(0);
        DisappearingTimer::ALL
            .into_iter()
            .find(|timer| timer.secs() == secs)
    }

    pub(super) fn set_chat_timer(&mut self, chat_id: ChatId, timer: DisappearingTimer) {
        if self.demo_store.is_some() {
            self.chat_timer_changed(&chat_id, timer);
            return;
        }
        self.send_feature(FeatureCommand::SetChatTimer { chat_id, timer });
    }

    pub(super) fn chat_timer_changed(&mut self, chat_id: &ChatId, timer: DisappearingTimer) {
        if let Some(details) = self.active_details.as_mut()
            && &details.chat_id == chat_id
        {
            details.ephemeral_secs = (timer != DisappearingTimer::Off).then_some(timer.secs());
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::backend::BackendHandle;
    use crate::backend::api::{DisappearingTimer, FeatureCommand, FeatureEvent};
    use crate::backend::test_support::temp_dir;
    use crate::model::{BackendCommand, BackendEvent, ChatId, RightDrawerMode, ThemeMode};
    use crate::state::Message;
    use crate::state::demo_seed::CHAT_OWEN;
    use crate::views::test_support::demo_state_with;

    #[test]
    fn picking_a_timer_asks_whatsapp_and_shows_it_once_confirmed() {
        let mut state = demo_state_with("chat-timer", ThemeMode::Dark, false);
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_OWEN)));
        let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));
        if let Some(details) = state.active_details.as_mut() {
            details.ephemeral_secs = None;
        }
        assert!(state.active_details.is_some());
        let dir = temp_dir("chat-timer-backend");
        let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
        state.backend = Some(backend);
        state.demo_store = None;
        let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::Disappearing));
        assert_eq!(state.active_chat_timer(), Some(DisappearingTimer::Off));

        let _ = state.update(Message::SetChatTimer(
            ChatId::from(CHAT_OWEN),
            DisappearingTimer::Week,
        ));
        let sent = std::iter::from_fn(|| commands.try_recv().ok()).any(|command| {
            matches!(command, BackendCommand::Feature(feature)
                if matches!(*feature, FeatureCommand::SetChatTimer {
                    ref chat_id,
                    timer: DisappearingTimer::Week,
                } if chat_id.as_str() == CHAT_OWEN))
        });
        assert!(sent);
        assert_eq!(state.active_chat_timer(), Some(DisappearingTimer::Off));

        let confirmed = |chat: &str, timer| {
            Message::BackendEvent(Box::new(BackendEvent::Feature(Box::new(
                FeatureEvent::ChatTimerChanged {
                    chat_id: ChatId::from(chat),
                    timer,
                },
            ))))
        };
        let _ = state.update(confirmed(
            "15550100777@s.whatsapp.net",
            DisappearingTimer::Day,
        ));
        assert_eq!(state.active_chat_timer(), Some(DisappearingTimer::Off));
        let _ = state.update(confirmed(CHAT_OWEN, DisappearingTimer::Week));
        assert_eq!(state.active_chat_timer(), Some(DisappearingTimer::Week));
        let _ = state.update(confirmed(CHAT_OWEN, DisappearingTimer::Off));
        assert_eq!(state.active_chat_timer(), Some(DisappearingTimer::Off));
    }
}
