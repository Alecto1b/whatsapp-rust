use super::AppState;
use crate::backend::api::{DisappearingTimer, FeatureCommand};
use crate::model::{BackendCommand, ChatId};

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
        let allowed = self
            .active_details
            .as_ref()
            .is_some_and(|details| details.chat_id == chat_id && details.can_change_settings);
        if !allowed
            || self.active_chat_timer() == Some(timer)
            || self.pending_chat_timers.contains_key(&chat_id)
        {
            return;
        }
        if self.demo_store.is_some() {
            self.chat_timer_changed(&chat_id, timer);
            return;
        }
        let command = BackendCommand::Feature(Box::new(FeatureCommand::SetChatTimer {
            chat_id: chat_id.clone(),
            timer,
        }));
        if !self
            .backend
            .as_ref()
            .is_some_and(|backend| backend.try_send(command))
        {
            self.toast_error = Some("Couldn't send the timer change. Try again.".into());
            return;
        }
        self.pending_chat_timers.insert(chat_id, timer);
    }

    /// The timer the user picked for the open chat that WhatsApp has not confirmed yet.
    pub fn pending_chat_timer(&self) -> Option<DisappearingTimer> {
        let chat_id = self.active_chat_id.as_ref()?;
        self.pending_chat_timers.get(chat_id).copied()
    }

    pub fn can_change_chat_timer(&self) -> bool {
        self.active_details
            .as_ref()
            .is_some_and(|details| details.can_change_settings)
    }

    pub(super) fn chat_timer_failed(&mut self, chat_id: &ChatId) {
        self.pending_chat_timers.remove(chat_id);
    }

    pub(super) fn chat_timer_changed(&mut self, chat_id: &ChatId, timer: DisappearingTimer) {
        self.chat_timer_failed(chat_id);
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
    use crate::state::demo_seed::CHAT_OWEN;
    use crate::state::{AppState, Message};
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
        assert_eq!(state.pending_chat_timer(), Some(DisappearingTimer::Week));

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
        assert_eq!(state.pending_chat_timer(), None);
        let _ = state.update(confirmed(CHAT_OWEN, DisappearingTimer::Off));
        assert_eq!(state.active_chat_timer(), Some(DisappearingTimer::Off));
    }

    fn live_owen_timer(label: &str) -> (AppState, async_channel::Receiver<BackendCommand>) {
        let mut state = demo_state_with(label, ThemeMode::Dark, false);
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_OWEN)));
        let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));
        if let Some(details) = state.active_details.as_mut() {
            details.ephemeral_secs = None;
        }
        let (backend, commands) =
            BackendHandle::with_command_receiver(&temp_dir(&format!("{label}-backend")))
                .expect("backend");
        state.backend = Some(backend);
        state.demo_store = None;
        let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::Disappearing));
        (state, commands)
    }

    fn timer_requests(commands: &async_channel::Receiver<BackendCommand>) -> usize {
        std::iter::from_fn(|| commands.try_recv().ok())
            .filter(|command| {
                matches!(command, BackendCommand::Feature(feature)
                    if matches!(**feature, FeatureCommand::SetChatTimer { .. }))
            })
            .count()
    }

    #[test]
    fn closed_timer_queue_keeps_the_current_timer_and_allows_retry() {
        let (mut state, commands) = live_owen_timer("chat-timer-closed");
        let owen = ChatId::from(CHAT_OWEN);
        commands.close();

        state.set_chat_timer(owen.clone(), DisappearingTimer::Day);

        assert_eq!(state.active_chat_timer(), Some(DisappearingTimer::Off));
        assert_eq!(state.pending_chat_timer(), None);
        assert!(state.toast_error.is_some());

        let (backend, commands) =
            BackendHandle::with_command_receiver(&temp_dir("chat-timer-retry")).expect("backend");
        state.backend = Some(backend);
        state.set_chat_timer(owen, DisappearingTimer::Day);
        assert_eq!(timer_requests(&commands), 1);
        assert_eq!(state.pending_chat_timer(), Some(DisappearingTimer::Day));
    }

    #[test]
    fn pending_timers_are_serialized_per_chat() {
        let (mut state, commands) = live_owen_timer("chat-timer-concurrent");
        let owen = ChatId::from(CHAT_OWEN);
        let other = ChatId::from("15550100777@s.whatsapp.net");

        state.set_chat_timer(owen.clone(), DisappearingTimer::Day);
        state.set_chat_timer(owen.clone(), DisappearingTimer::Week);
        assert_eq!(timer_requests(&commands), 1);
        assert_eq!(state.pending_chat_timer(), Some(DisappearingTimer::Day));

        state.active_chat_id = Some(other.clone());
        state.active_details.as_mut().expect("details").chat_id = other.clone();
        state.set_chat_timer(other.clone(), DisappearingTimer::Week);
        assert_eq!(timer_requests(&commands), 1);
        assert_eq!(state.pending_chat_timer(), Some(DisappearingTimer::Week));

        state.chat_timer_changed(&owen, DisappearingTimer::Day);
        assert_eq!(state.pending_chat_timer(), Some(DisappearingTimer::Week));
        state.chat_timer_failed(&other);
        assert_eq!(state.pending_chat_timer(), None);

        state.set_chat_timer(other, DisappearingTimer::NinetyDays);
        assert_eq!(timer_requests(&commands), 1);
        assert_eq!(
            state.pending_chat_timer(),
            Some(DisappearingTimer::NinetyDays)
        );
    }

    #[test]
    fn a_refused_timer_change_goes_back_to_the_timer_the_chat_had() {
        let (mut state, commands) = live_owen_timer("chat-timer-refused");
        let _ = state.update(Message::SetChatTimer(
            ChatId::from(CHAT_OWEN),
            DisappearingTimer::Day,
        ));
        assert_eq!(timer_requests(&commands), 1);
        assert_eq!(state.pending_chat_timer(), Some(DisappearingTimer::Day));

        let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::Feature(
            Box::new(FeatureEvent::ChatTimerFailed {
                chat_id: ChatId::from(CHAT_OWEN),
            }),
        ))));
        assert_eq!(state.pending_chat_timer(), None);
        assert_eq!(state.active_chat_timer(), Some(DisappearingTimer::Off));
    }

    #[test]
    fn a_member_who_is_not_an_admin_cannot_change_a_locked_group_timer() {
        let (mut state, commands) = live_owen_timer("chat-timer-locked");
        if let Some(details) = state.active_details.as_mut() {
            details.can_change_settings = false;
        }
        let mut ui = iced_test::simulator(crate::views::disappearing_drawer::view(&state));
        assert!(
            ui.find(DisappearingTimer::Off.label()).is_ok(),
            "the current timer is shown as plain text"
        );
        drop(ui);
        let _ = state.update(Message::SetChatTimer(
            ChatId::from(CHAT_OWEN),
            DisappearingTimer::Day,
        ));
        assert_eq!(timer_requests(&commands), 0);
        assert_eq!(state.pending_chat_timer(), None);
    }
}
