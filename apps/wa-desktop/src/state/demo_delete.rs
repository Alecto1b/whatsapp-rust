//! Undo for fictional messages created in the offline chat demo.
use super::*;
use std::collections::VecDeque;
use std::sync::Weak;

const GRACE: Duration = Duration::from_secs(5);
const RECENT_TEXT_LIMIT: usize = 32;

#[derive(Debug, Clone)]
struct Target {
    chat: ChatId,
    id: Arc<str>,
}

pub(crate) enum DemoDeleteOffer {
    Ready(Message),
    Waiting { undo_available: bool },
}

struct MenuOffer {
    target: Target,
    token: Arc<()>,
}

struct Pending {
    target: Target,
    ticket: Arc<()>,
    deadline: Instant,
    _timer: ScheduledTimer,
}

struct ScheduledTimer {
    _on_drop: iced::task::Handle,
    // Unlike cloning the abort-on-drop owner, a manual clone does not keep
    // the deadline running after the pending entry is discarded.
    #[cfg(test)]
    probe: iced::task::Handle,
}

#[derive(Default)]
pub(super) struct DemoDelete {
    recent_text: VecDeque<Weak<str>>,
    offer: Option<MenuOffer>,
    pending: Option<Pending>,
    #[cfg(test)]
    clock: Option<Instant>,
}

impl DemoDelete {
    fn now(&self) -> Instant {
        #[cfg(test)]
        if let Some(at) = self.clock {
            return at;
        }
        Instant::now()
    }
}

async fn wait_for_due(ticket: Arc<()>, deadline: Instant) -> Arc<()> {
    tokio::time::sleep(deadline.saturating_duration_since(Instant::now())).await;
    ticket
}

fn schedule(ticket: Arc<()>, deadline: Instant) -> (Task<Message>, ScheduledTimer) {
    let (task, handle) =
        Task::perform(wait_for_due(ticket, deadline), Message::DemoDeleteDue).abortable();
    let timer = ScheduledTimer {
        #[cfg(test)]
        probe: handle.clone(),
        _on_drop: handle.abort_on_drop(),
    };
    (task, timer)
}

impl AppState {
    fn demo_delete_offline(&self) -> bool {
        matches!(self.config.demo_mode, DemoMode::DemoChats)
            && self.backend.is_none()
            && self.demo_store.is_some()
            && matches!(&self.auth, AuthState::Connected { self_jid, .. }
                if self_jid.as_ref() == demo_seed::DEMO_SELF_JID)
    }

    pub(super) fn remember_demo_text(&mut self, id: &Arc<str>) {
        if self.demo_delete_offline() {
            self.demo_delete.recent_text.push_back(Arc::downgrade(id));
            if self.demo_delete.recent_text.len() > RECENT_TEXT_LIMIT {
                self.demo_delete.recent_text.pop_front();
            }
        }
    }

    fn demo_delete_foreground(&self, chat: &ChatId) -> bool {
        self.demo_delete_offline()
            && self.nav_tab == NavTab::Chats
            && self.active_chat_id.as_ref() == Some(chat)
            && self.right_drawer == RightDrawerMode::Closed
            && self.search_query.is_empty()
            && self.compose_block().is_none()
            && matches!(self.composer_mode, ComposerMode::Normal)
            && !self.has_non_popup_modal()
            && matches!(self.voice, VoiceState::Idle)
            && matches!(self.popup, Popup::None | Popup::MessageMenu(_))
            && self.active_attach_preview().is_none()
            && matches!(self.calls.state(), calls::CallState::Idle)
    }

    fn eligible_demo_delete(&self, target: &Target) -> bool {
        if !self.demo_delete_foreground(&target.chat) {
            return false;
        }
        let Some(rows) = self
            .demo_store
            .as_ref()
            .and_then(|store| store.messages_by_chat.get(&target.chat))
        else {
            return false;
        };
        // An older row avoids presenting its hidden body in the cached sidebar.
        if !rows.last().is_some_and(|row| row.id != target.id)
            || rows.iter().any(|row| {
                row.quoted.as_ref().is_some_and(|quote| {
                    quote.message_id == target.id
                        && quote
                            .origin_chat
                            .as_ref()
                            .is_none_or(|chat| chat == &target.chat)
                })
            })
        {
            return false;
        }
        let eligible_in = |rows: &[UiMessage]| {
            let mut matches = rows.iter().filter(|row| row.id == target.id);
            matches.next().is_some_and(|row| {
                row.chat_id == target.chat
                    && Arc::ptr_eq(&row.id, &target.id)
                    && row.from_me
                    && row.sender_jid.as_ref() == demo_seed::DEMO_SELF_JID
                    && matches!(&row.content, MessageContent::Text(_))
                    && row.quoted.is_none()
                    && !row.is_starred
                    && !row.is_edited
                    && !row.is_forwarded
            }) && matches.next().is_none()
        };
        eligible_in(rows) && eligible_in(&self.messages)
    }

    pub(super) fn refresh_demo_delete_offer(&mut self) {
        self.demo_delete.offer = None;
        if !self.demo_delete_offline() {
            return;
        }
        let (Some(chat), Popup::MessageMenu(id)) = (&self.active_chat_id, &self.popup) else {
            return;
        };
        let weak = Arc::downgrade(id);
        if !self
            .demo_delete
            .recent_text
            .iter()
            .any(|known| known.ptr_eq(&weak))
        {
            return;
        }
        let target = Target {
            chat: chat.clone(),
            id: Arc::clone(id),
        };
        if self.eligible_demo_delete(&target) {
            self.demo_delete.offer = Some(MenuOffer {
                target,
                token: Arc::new(()),
            });
        }
    }

    pub(crate) fn demo_delete_menu_offer(&self, id: &Arc<str>) -> Option<DemoDeleteOffer> {
        let offer = self.demo_delete.offer.as_ref()?;
        if !Arc::ptr_eq(&offer.target.id, id) || !self.eligible_demo_delete(&offer.target) {
            return None;
        }
        Some(match &self.demo_delete.pending {
            // Waiting is not the legacy immediate-delete fallback.
            Some(current) => DemoDeleteOffer::Waiting {
                undo_available: self.demo_delete.now() < current.deadline,
            },
            None => DemoDeleteOffer::Ready(Message::BeginDemoDelete(Arc::clone(&offer.token))),
        })
    }

    pub(super) fn begin_demo_delete(&mut self, token: &Arc<()>) -> Task<Message> {
        let Some(offer) = self.demo_delete.offer.as_ref() else {
            return Task::none();
        };
        if !Arc::ptr_eq(&offer.token, token)
            || !matches!(&self.popup, Popup::MessageMenu(id) if Arc::ptr_eq(id, &offer.target.id))
        {
            return Task::none();
        }
        if self.demo_delete.pending.is_some() || !self.eligible_demo_delete(&offer.target) {
            return Task::none();
        }
        let Some(deadline) = self.demo_delete.now().checked_add(GRACE) else {
            return Task::none();
        };
        let target = offer.target.clone();
        self.demo_delete.offer = None;
        self.popup = Popup::None;
        let ticket = Arc::new(());
        let (task, timer) = schedule(Arc::clone(&ticket), deadline);
        self.demo_delete.pending = Some(Pending {
            target,
            ticket,
            deadline,
            _timer: timer,
        });
        task
    }

    pub(super) fn cancel_demo_delete(&mut self) {
        self.demo_delete.offer = None;
        self.demo_delete.pending = None;
    }

    pub(super) fn reconcile_demo_delete(&mut self) {
        if !self.demo_delete_offline() {
            self.cancel_demo_delete();
            self.demo_delete.recent_text.clear();
            return;
        }
        if self.demo_delete.offer.as_ref().is_some_and(|offer| {
            !matches!(&self.popup, Popup::MessageMenu(id) if Arc::ptr_eq(id, &offer.target.id))
                || !self.eligible_demo_delete(&offer.target)
        }) {
            self.demo_delete.offer = None;
        }
        if self
            .demo_delete
            .pending
            .as_ref()
            .is_some_and(|pending| !self.eligible_demo_delete(&pending.target))
        {
            self.demo_delete.pending = None;
        }
    }

    pub(super) fn undo_demo_delete(&mut self, ticket: &Arc<()>) {
        if self.demo_delete.pending.as_ref().is_some_and(|pending| {
            Arc::ptr_eq(&pending.ticket, ticket)
                && self.demo_delete.now() < pending.deadline
                && self.eligible_demo_delete(&pending.target)
        }) {
            self.demo_delete.pending = None;
        }
    }

    pub(super) fn demo_delete_due(&mut self, ticket: &Arc<()>) -> Task<Message> {
        let Some(pending) = self.demo_delete.pending.as_ref() else {
            return Task::none();
        };
        if !Arc::ptr_eq(&pending.ticket, ticket) {
            return Task::none();
        }
        if !self.eligible_demo_delete(&pending.target) {
            self.demo_delete.pending = None;
            return Task::none();
        }
        let now = self.demo_delete.now();
        if now < pending.deadline {
            let (task, timer) = schedule(Arc::clone(ticket), pending.deadline);
            if let Some(pending) = &mut self.demo_delete.pending {
                pending._timer = timer;
            }
            return task;
        }
        if let Some(pending) = self.demo_delete.pending.take() {
            self.commit_demo_delete(pending.target);
        }
        Task::none()
    }

    fn commit_demo_delete(&mut self, target: Target) {
        // Do not call the generic delete handler: it can queue a live command.
        if !self.eligible_demo_delete(&target) {
            return;
        }
        let Some(rows) = self
            .demo_store
            .as_mut()
            .and_then(|store| store.messages_by_chat.get_mut(&target.chat))
        else {
            return;
        };
        let Some(index) = rows.iter().position(|row| Arc::ptr_eq(&row.id, &target.id)) else {
            return;
        };
        rows.remove(index);
        self.with_chat_window(|window| window.remove_message(&target.chat, target.id.as_ref()));
        self.refresh_local_memory_stats();
        self.sync_demo_chat_summary_from_tail(&target.chat);
        self.sync_demo_starred();
    }

    pub(crate) fn demo_delete_hidden(&self) -> Option<&Arc<str>> {
        let pending = self.demo_delete.pending.as_ref()?;
        self.eligible_demo_delete(&pending.target)
            .then_some(&pending.target.id)
    }

    pub(crate) fn demo_delete_undo_action(&self) -> Option<Message> {
        let pending = self.demo_delete.pending.as_ref()?;
        (self.demo_delete.now() < pending.deadline && self.eligible_demo_delete(&pending.target))
            .then(|| Message::UndoDemoDelete(Arc::clone(&pending.ticket)))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::views::conversation::view;
    use crate::views::test_support::{click_label, demo_state, interact, send_text, shows_label};
    use iced::{Event, mouse};

    pub(in crate::state) const BODY: &str = "🦦🦝🦡";

    fn ready_action(state: &AppState, id: &Arc<str>) -> Option<Message> {
        match state.demo_delete_menu_offer(id)? {
            DemoDeleteOffer::Ready(action) => Some(action),
            DemoDeleteOffer::Waiting { .. } => None,
        }
    }

    fn setup(label: &str) -> (AppState, ChatId, Arc<str>) {
        let mut state = demo_state(label);
        let (chat, id) = seed(&mut state);
        (state, chat, id)
    }

    pub(in crate::state) fn seed(state: &mut AppState) -> (ChatId, Arc<str>) {
        assert!(state.backend.is_none());
        let chat = state.active_chat_id.clone().expect("fixture chat");
        let id = send_text(state, BODY);
        let tail = send_text(state, "Fictional unaffected sidebar preview");
        state.messages.retain(|row| row.id == id || row.id == tail);
        state.demo_delete.clock = Some(Instant::ZERO);
        (chat, id)
    }

    pub(in crate::state) fn abort_probe(state: &AppState) -> iced::task::Handle {
        state
            .demo_delete
            .pending
            .as_ref()
            .expect("pending")
            ._timer
            .probe
            .clone()
    }

    pub(in crate::state) fn row<'a>(
        state: &'a AppState,
        chat: &ChatId,
        id: &Arc<str>,
    ) -> Option<&'a MessageContent> {
        state
            .demo_store
            .as_ref()
            .expect("fictional store")
            .messages_by_chat[chat]
            .iter()
            .find(|row| &row.id == id)
            .map(|row| &row.content)
    }

    fn open_pointer_menu(state: &mut AppState, id: &Arc<str>, body: &str) {
        interact(state, view, |ui| {
            let at = ui
                .find(body)
                .expect("ordinary fixture bubble")
                .bounds()
                .center();
            ui.point_at(at);
            let _ = ui.simulate([
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Right)),
            ]);
        });
        assert_eq!(state.popup, Popup::MessageMenu(Arc::clone(id)));
    }

    pub(in crate::state) fn click_delete(state: &mut AppState, id: &Arc<str>) -> Arc<()> {
        open_pointer_menu(state, id, BODY);
        click_label(state, "Delete for me (Undo)");
        assert_eq!(state.popup, Popup::None);
        assert!(shows_label(state, "Undo"));
        interact(state, view, |ui| assert!(ui.find(BODY).is_err()));
        Arc::clone(
            &state
                .demo_delete
                .pending
                .as_ref()
                .expect("real pending")
                .ticket,
        )
    }

    pub(in crate::state) fn tick(state: &mut AppState, ticket: &Arc<()>, ms: u64) {
        let at = Instant::ZERO
            .checked_add(Duration::from_millis(ms))
            .unwrap();
        assert!(at >= state.demo_delete.now());
        state.demo_delete.clock = Some(at);
        let _ = state.update(Message::DemoDeleteDue(Arc::clone(ticket)));
    }

    #[test]
    fn ordinary_menu_undo_preserves_source_and_independent_footer_error() {
        let (mut state, chat, id) = setup("demo_runtime_undo_click");
        let original_tail = state.active_chat().unwrap().last_message_preview.clone();
        let original_count = state.messages.len();
        state.type_draft("unsent demo draft");
        let timer = click_delete(&mut state, &id);
        tick(&mut state, &timer, 4_999);
        state.toast_error = Some("Existing fixture warning".into());
        assert!(shows_label(&state, "Existing fixture warning"));
        assert!(shows_label(&state, "Undo"));
        click_label(&mut state, "Undo");
        assert_eq!(
            state.toast_error.as_deref(),
            Some("Existing fixture warning")
        );
        assert_eq!(state.composer.text().trim(), "unsent demo draft");
        assert_eq!(state.messages.len(), original_count);
        assert_eq!(
            state.active_chat().unwrap().last_message_preview,
            original_tail
        );
        tick(&mut state, &timer, 5_000);
        assert_eq!(
            row(&state, &chat, &id),
            Some(&MessageContent::Text(BODY.into()))
        );
        interact(&mut state, view, |ui| assert!(ui.find(BODY).is_ok()));
        assert!(!shows_label(&state, "Undo"));
    }

    #[test]
    fn deadline_hides_undo_and_expiry_only_removes_matching_pending_row() {
        let (mut state, chat, id) = setup("demo_runtime_expiry");
        let old = click_delete(&mut state, &id);
        click_label(&mut state, "Undo");
        let current = click_delete(&mut state, &id);
        let late_undo = state.demo_delete_undo_action().expect("initial Undo");
        tick(&mut state, &current, 4_999);
        tick(&mut state, &old, 5_000);
        assert!(!shows_label(&state, "Undo"));
        let _ = state.update(late_undo);
        assert!(row(&state, &chat, &id).is_some());
        tick(&mut state, &current, 5_001);
        assert!(row(&state, &chat, &id).is_none());
        tick(&mut state, &current, 5_002);
        assert_eq!(state.messages.len(), 1);
    }

    #[test]
    fn auth_loss_and_reconnect_do_not_retarget_old_demo_ticket() {
        let (mut state, chat, id) = setup("demo_runtime_auth_loss");
        let timer = click_delete(&mut state, &id);
        let old_auth = state.auth.clone();
        let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::AuthChanged(
            AuthState::Disconnected {
                reason: "fake disconnect".into(),
            },
        ))));
        assert!(state.demo_delete.pending.is_none());
        let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::AuthChanged(
            old_auth,
        ))));
        tick(&mut state, &timer, 5_000);
        assert_eq!(
            row(&state, &chat, &id),
            Some(&MessageContent::Text(BODY.into()))
        );
        assert!(!shows_label(&state, "Undo"));
    }

    #[test]
    fn drawer_or_revoke_cancels_before_expiry() {
        let (mut drawer, chat, id) = setup("demo_runtime_drawer");
        let timer = click_delete(&mut drawer, &id);
        let _ = drawer.update(Message::ToggleRightDrawer(RightDrawerMode::SearchInChat));
        assert!(drawer.demo_delete.pending.is_none());
        let _ = drawer.update(Message::ToggleRightDrawer(RightDrawerMode::SearchInChat));
        tick(&mut drawer, &timer, 5_000);
        assert_eq!(
            row(&drawer, &chat, &id),
            Some(&MessageContent::Text(BODY.into()))
        );

        let (mut revoked, chat, id) = setup("demo_runtime_revoke");
        let timer = click_delete(&mut revoked, &id);
        let _ = revoked.update(Message::RevokeMessage(Arc::clone(&id)));
        tick(&mut revoked, &timer, 5_000);
        assert_eq!(row(&revoked, &chat, &id), Some(&MessageContent::Revoked));
    }

    #[test]
    fn gates_outside_populated_demo_and_for_current_sidebar_tail() {
        let (mut state, _, id) = setup("demo_runtime_mode_gate");
        let tail = Arc::clone(&state.messages.last().unwrap().id);
        let _ = state.update(Message::TogglePopup(Popup::MessageMenu(tail.clone())));
        assert!(ready_action(&state, &tail).is_none());
        let _ = state.update(Message::TogglePopup(Popup::MessageMenu(id.clone())));
        let action = ready_action(&state, &id).expect("demo offer");
        for mode in [DemoMode::Live, DemoMode::DemoPairing] {
            state.config.demo_mode = mode;
            let _ = state.update(Message::PopupAction(Box::new(action.clone())));
            assert!(ready_action(&state, &id).is_none());
            assert!(state.demo_delete.pending.is_none());
        }
    }
    #[test]
    fn stale_click_does_not_consume_new_menu_offer_and_selection_footer_stays() {
        let (mut state, chat, id) = setup("demo_runtime_offer_lease");
        let _ = state.update(Message::TogglePopup(Popup::MessageMenu(Arc::clone(&id))));
        let old = ready_action(&state, &id).expect("first offer");
        let _ = state.update(Message::ClosePopup);
        let _ = state.update(Message::TogglePopup(Popup::MessageMenu(Arc::clone(&id))));
        let _ = state.update(Message::PopupAction(Box::new(old)));
        assert!(state.demo_delete.pending.is_none());
        assert!(ready_action(&state, &id).is_some());
        click_label(&mut state, "Delete for me (Undo)");
        let timer = Arc::clone(&state.demo_delete.pending.as_ref().expect("pending").ticket);
        let _ = state.update(Message::Selection(SelectionAction::Start(Some(
            Arc::clone(&id),
        ))));
        assert!(state.selection.is_some());
        assert!(shows_label(&state, "1 selected"));
        assert!(!shows_label(&state, "Undo"));
        tick(&mut state, &timer, 5_000);
        assert_eq!(
            row(&state, &chat, &id),
            Some(&MessageContent::Text(BODY.into()))
        );
    }

    #[tokio::test]
    async fn the_due_task_waits_for_its_real_monotonic_deadline() {
        let ticket = Arc::new(());
        let deadline = Instant::now()
            .checked_add(Duration::from_millis(25))
            .unwrap();
        let arrived = tokio::time::timeout(
            Duration::from_secs(2),
            wait_for_due(Arc::clone(&ticket), deadline),
        )
        .await
        .expect("short local scheduler deadline");
        assert!(Instant::now() >= deadline);
        assert!(Arc::ptr_eq(&ticket, &arrived));
    }
    #[test]
    fn overlay_and_chat_revisit_abort_current_timer_without_retargeting_new_grace() {
        let (mut state, chat, id) = setup("demo_undo_1901_overlay");
        let tail = Arc::clone(&state.messages.last().unwrap().id);
        let stale = click_delete(&mut state, &id);
        let replaced = abort_probe(&state);
        assert!(!replaced.is_aborted());
        // Simulate an early delivery; the old Iced handle must be aborted and
        // replaced with one using the original absolute deadline.
        tick(&mut state, &stale, 100);
        assert!(replaced.is_aborted());
        let current = abort_probe(&state);
        assert!(!current.is_aborted());
        let _ = state.update(Message::RequestConfirm(Confirmation::ClearChat(
            chat.clone(),
        )));
        assert!(shows_label(&state, "Clear this chat?"));
        assert!(!shows_label(&state, "Undo"));
        assert!(current.is_aborted());
        assert_eq!(
            row(&state, &chat, &id),
            Some(&MessageContent::Text(BODY.into()))
        );
        // Cancel the modal, leave the chat and revisit the same textual ID.
        let _ = state.update(Message::CancelConfirm);
        let _ = state.update(Message::CloseActiveChat);
        let _ = state.update(Message::SelectNavTab(NavTab::Settings));
        let _ = state.update(Message::SelectNavTab(NavTab::Chats));
        let _ = state.update(Message::SelectChat(chat.clone()));
        assert!(!shows_label(&state, "Undo"));
        state.messages.retain(|row| row.id == id || row.id == tail);
        let fresh = click_delete(&mut state, &id);
        let fresh_probe = abort_probe(&state);
        tick(&mut state, &stale, 5_000);
        assert!(!fresh_probe.is_aborted());
        assert!(shows_label(&state, "Undo"));
        click_label(&mut state, "Undo");
        assert!(fresh_probe.is_aborted());
        tick(&mut state, &fresh, 5_100);
        assert_eq!(
            row(&state, &chat, &id),
            Some(&MessageContent::Text(BODY.into()))
        );
    }
    #[test]
    fn another_navigation_tab_aborts_undo_even_when_the_active_chat_id_is_retained() {
        let (mut state, chat, id) = setup("demo_undo_1901_nav");
        let timer = click_delete(&mut state, &id);
        let probe = abort_probe(&state);
        let _ = state.update(Message::SelectNavTab(NavTab::Settings));
        assert_eq!(state.active_chat_id.as_ref(), Some(&chat));
        assert!(probe.is_aborted());
        assert!(!shows_label(&state, "Undo"));
        let _ = state.update(Message::SelectNavTab(NavTab::Chats));
        assert_eq!(state.active_chat_id.as_ref(), Some(&chat));
        assert!(!shows_label(&state, "Undo"));
        tick(&mut state, &timer, 5_000);
        assert_eq!(
            row(&state, &chat, &id),
            Some(&MessageContent::Text(BODY.into()))
        );
    }
    const SECOND_BODY: &str = "🦜🦙🐙";
    const UNFINISHED_DRAFT: &str = "Fictional unfinished draft";

    fn setup_two(label: &str) -> (AppState, ChatId, Arc<str>, Arc<str>, Arc<str>) {
        let mut state = demo_state(label);
        assert!(state.backend.is_none());
        let chat = state.active_chat_id.clone().expect("fixture chat");
        let first = send_text(&mut state, BODY);
        let second = send_text(&mut state, SECOND_BODY);
        let tail = send_text(&mut state, "Fictional sidebar preview");
        state
            .messages
            .retain(|row| row.id == first || row.id == second || row.id == tail);
        state.demo_delete.clock = Some(Instant::ZERO);
        state.type_draft(UNFINISHED_DRAFT);
        (state, chat, first, second, tail)
    }

    #[test]
    fn demo_delete_second_pointer_menu_waits_without_replacing_first_or_losing_draft() {
        let (mut state, chat, first, second, _) = setup_two("demo_delete_second_menu");
        let ticket = click_delete(&mut state, &first);
        let probe = abort_probe(&state);
        let deadline = state.demo_delete.pending.as_ref().unwrap().deadline;
        open_pointer_menu(&mut state, &second, SECOND_BODY);
        assert!(shows_label(&state, "Undo the first deletion or wait."));
        assert!(!shows_label(&state, "Delete for me (Undo)"));
        assert!(!shows_label(&state, "Delete for me"));

        // The explanation can be hit by a pointer, but publishes no action.
        interact(&mut state, crate::views::root, |ui| {
            assert!(ui.click("Undo the first deletion or wait.").is_ok());
        });
        assert_eq!(state.popup, Popup::MessageMenu(Arc::clone(&second)));
        let token = Arc::clone(&state.demo_delete.offer.as_ref().unwrap().token);
        let _ = state.update(Message::PopupAction(Box::new(Message::BeginDemoDelete(
            token,
        ))));
        assert_eq!(state.popup, Popup::MessageMenu(Arc::clone(&second)));
        assert!(!probe.is_aborted());
        let pending = state.demo_delete.pending.as_ref().unwrap();
        assert!(Arc::ptr_eq(&pending.ticket, &ticket));
        assert_eq!(pending.deadline, deadline);
        assert_eq!(state.composer.text().trim(), UNFINISHED_DRAFT);
        assert!(row(&state, &chat, &first).is_some());
        assert!(row(&state, &chat, &second).is_some());

        // Once Undo expires, the menu must no longer suggest Undo while the
        // genuine due callback is still queued.
        tick(&mut state, &Arc::new(()), 5_000);
        assert!(shows_label(
            &state,
            "The first deletion is finishing. Try again shortly."
        ));
        assert!(!shows_label(&state, "Undo the first deletion or wait."));
        assert!(!shows_label(&state, "Delete for me (Undo)"));
        assert!(!shows_label(&state, "Delete for me"));
        tick(&mut state, &ticket, 5_000);
        assert!(row(&state, &chat, &first).is_none());
        assert!(row(&state, &chat, &second).is_some());
        assert_eq!(state.popup, Popup::MessageMenu(Arc::clone(&second)));
        assert!(shows_label(&state, "Delete for me (Undo)"));
        click_label(&mut state, "Delete for me (Undo)");
        let next = state.demo_delete.pending.as_ref().unwrap();
        assert!(Arc::ptr_eq(&next.target.id, &second));
        assert_eq!(
            next.deadline,
            Instant::ZERO.checked_add(Duration::from_secs(10)).unwrap()
        );
        click_label(&mut state, "Undo");
        assert!(row(&state, &chat, &second).is_some());
        assert_eq!(state.composer.text().trim(), UNFINISHED_DRAFT);
    }

    #[test]
    fn demo_delete_blocked_second_revisit_keeps_both_rows_until_a_fresh_action() {
        let (mut state, chat, first, second, tail) = setup_two("demo_delete_second_revisit");
        let stale = click_delete(&mut state, &first);
        tick(&mut state, &stale, 100);
        let old_probe = abort_probe(&state);
        open_pointer_menu(&mut state, &second, SECOND_BODY);
        assert!(shows_label(&state, "Undo the first deletion or wait."));
        let _ = state.update(Message::CloseActiveChat);
        assert!(old_probe.is_aborted());
        let _ = state.update(Message::SelectChat(chat.clone()));
        assert_eq!(state.composer.text().trim(), UNFINISHED_DRAFT);
        assert!(state.demo_delete.pending.is_none());
        assert_eq!(state.popup, Popup::None);
        state
            .messages
            .retain(|row| row.id == first || row.id == second || row.id == tail);
        open_pointer_menu(&mut state, &second, SECOND_BODY);
        assert!(!shows_label(&state, "Undo the first deletion or wait."));
        assert!(shows_label(&state, "Delete for me (Undo)"));
        click_label(&mut state, "Delete for me (Undo)");

        let pending = state.demo_delete.pending.as_ref().unwrap();
        let fresh = Arc::clone(&pending.ticket);
        let fresh_deadline = pending.deadline;
        assert!(Arc::ptr_eq(&pending.target.id, &second));
        tick(&mut state, &stale, 5_000);
        assert_eq!(
            state.demo_delete.pending.as_ref().unwrap().deadline,
            fresh_deadline
        );
        assert!(shows_label(&state, "Undo"));
        assert!(row(&state, &chat, &first).is_some());
        assert!(row(&state, &chat, &second).is_some());
        tick(&mut state, &fresh, 5_100);
        assert!(row(&state, &chat, &first).is_some());
        assert!(row(&state, &chat, &second).is_none());
        assert_eq!(state.composer.text().trim(), UNFINISHED_DRAFT);
    }

    #[test]
    fn demo_delete_wait_state_never_replaces_ordinary_legacy_menu_rows() {
        let (mut state, _, first, second, tail) = setup_two("demo_delete_busy_legacy");
        let _ = click_delete(&mut state, &first);
        let _ = state.update(Message::TogglePopup(Popup::MessageMenu(Arc::clone(&tail))));
        assert!(shows_label(&state, "Delete for me"));
        assert!(!shows_label(&state, "Undo the first deletion or wait."));
        assert!(!shows_label(&state, "Delete for me (Undo)"));
        state.config.demo_mode = DemoMode::Live;
        let _ = state.update(Message::TogglePopup(Popup::MessageMenu(second)));
        assert!(shows_label(&state, "Delete for me"));
        assert!(state.demo_delete.pending.is_none());
        assert!(!shows_label(&state, "Undo the first deletion or wait."));
        assert!(!shows_label(&state, "Delete for me (Undo)"));
    }
}
