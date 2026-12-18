//! Status expiry is local to the view cache, independent of the persisted hide settings.

use super::{AppState, Message};
use crate::model::{STATUS_LIFETIME_SECS, StatusItem};
use iced::Subscription;
use std::time::Duration;

// A suspended process might resume without a window-focus event, while a monotonic
// sleep can pause during suspend. Bound the sleep and recheck only the wall clock;
// no UI update, cache scan or backend request is needed until the deadline.
const RESUME_RECHECK: Duration = Duration::from_secs(30);

fn expires_at(status: &StatusItem) -> i64 {
    status.timestamp.saturating_add(STATUS_LIFETIME_SECS)
}

fn expiry_delay(deadline_secs: i64, now_millis: i64) -> Duration {
    let remaining = deadline_secs
        .saturating_mul(1_000)
        .saturating_sub(now_millis);
    Duration::from_millis(u64::try_from(remaining).unwrap_or(0)).min(RESUME_RECHECK)
}

fn expiry_stream(deadline: &i64) -> impl futures::Stream<Item = Message> + Send + use<> {
    let deadline = *deadline;
    futures::stream::once(async move {
        loop {
            let now_millis = wacore::time::now_millis();
            let delay = expiry_delay(deadline, now_millis);
            if delay.is_zero() {
                return Message::ExpireStatuses(now_millis.div_euclid(1_000));
            }
            tokio::time::sleep(delay).await;
        }
    })
}

impl AppState {
    pub(super) fn status_expiry_subscription(&self) -> Subscription<Message> {
        let Some(deadline) = self.statuses.iter().map(expires_at).min() else {
            return Subscription::none();
        };
        Subscription::run_with(deadline, expiry_stream)
    }

    pub(super) fn expire_cached_statuses(&mut self, now_secs: i64) {
        self.statuses.retain(|status| expires_at(status) > now_secs);
        if self
            .active_status_id
            .as_ref()
            .is_some_and(|id| !self.statuses.iter().any(|status| &status.id == id))
        {
            // Do not advance to another status or mark it as seen on expiry.
            self.active_status_id = None;
            self.status_elapsed_ms = 0;
            self.status_reply.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{RESUME_RECHECK, expiry_delay};
    use crate::backend::BackendHandle;
    use crate::backend::test_support::temp_dir;
    use crate::model::{NavTab, STATUS_LIFETIME_SECS, StatusItem, ThemeMode};
    use crate::state::Message;
    use crate::views::test_support::demo_state_with;
    use std::sync::Arc;
    use std::time::Duration;

    fn status(id: &str, timestamp: i64) -> StatusItem {
        StatusItem {
            id: Arc::from(id),
            author_jid: Arc::from("15550100001@s.whatsapp.net"),
            author_name: Arc::from("Maya"),
            timestamp,
            text_preview: "Status update".into(),
            bg_color_hex: 0x103529,
            seen: false,
            avatar_color_idx: 0,
            has_media: false,
        }
    }

    #[test]
    fn status_cache_expires_at_24_hours_without_viewing_or_replying_to_another_status() {
        const NOW: i64 = 1_800_000_000;
        let mut state = demo_state_with("status-expiry-boundary", ThemeMode::Dark, false);
        state.statuses = vec![
            status("fresh", NOW - STATUS_LIFETIME_SECS + 1),
            status("at-limit", NOW - STATUS_LIFETIME_SECS),
            status("older", NOW - STATUS_LIFETIME_SECS - 1),
        ];
        state.active_status_id = Some(Arc::from("at-limit"));
        state.status_reply = "Not sent".into();
        state.status_elapsed_ms = 100;
        let (backend, commands) =
            BackendHandle::with_command_receiver(&temp_dir("status-expiry-backend"))
                .expect("backend");
        state.backend = Some(backend);
        state.demo_store = None;

        let _ = state.update(Message::ExpireStatuses(NOW - 1));
        assert_eq!(state.statuses.len(), 2);
        assert_eq!(state.active_status_id.as_deref(), Some("at-limit"));
        assert_eq!(state.status_reply, "Not sent");
        assert!(commands.try_recv().is_err());

        let _ = state.update(Message::ExpireStatuses(NOW));
        assert_eq!(state.statuses.len(), 1);
        assert_eq!(&*state.statuses[0].id, "fresh");
        assert!(!state.statuses[0].seen);
        assert!(state.active_status_id.is_none());
        assert_eq!(state.status_elapsed_ms, 0);
        assert!(state.status_reply.is_empty());
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn focus_and_opening_status_recheck_the_cached_rows_without_requesting_them() {
        let mut state = demo_state_with("status-expiry-focus", ThemeMode::Light, false);
        let now = wacore::time::now_secs();
        let stale = status("stale", now - STATUS_LIFETIME_SECS - 60);
        state.statuses = vec![status("fresh", now - 60), stale.clone()];
        let (backend, commands) =
            BackendHandle::with_command_receiver(&temp_dir("status-expiry-focus-backend"))
                .expect("backend");
        state.backend = Some(backend);
        state.demo_store = None;

        let _ = state.update(Message::WindowFocusChanged(false));
        assert_eq!(state.statuses.len(), 2);
        let _ = state.update(Message::WindowFocusChanged(true));
        assert_eq!(state.statuses.len(), 1);

        state.statuses.push(stale);
        let _ = state.update(Message::SelectNavTab(NavTab::Status));
        assert_eq!(state.statuses.len(), 1);
        assert_eq!(&*state.statuses[0].id, "fresh");
        let _ = state.update(Message::SelectStatus(Arc::from("stale")));
        assert!(state.active_status_id.is_none());
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn wall_clock_deadline_is_rechecked_after_clock_changes() {
        const DEADLINE: i64 = 1_800_000_000;
        assert_eq!(expiry_delay(DEADLINE, DEADLINE * 1_000), Duration::ZERO);
        assert_eq!(
            expiry_delay(DEADLINE, DEADLINE * 1_000 - 1),
            Duration::from_millis(1)
        );
        assert_eq!(expiry_delay(DEADLINE, DEADLINE * 1_000 + 1), Duration::ZERO);
        assert_eq!(expiry_delay(DEADLINE, 0), RESUME_RECHECK);
    }
}
