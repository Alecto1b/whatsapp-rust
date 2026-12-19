use super::BridgeContext;
use crate::model::{BackendEvent, ChatId, MessagePageCursor, UiMessage};
use std::collections::HashMap;
use std::time::Duration;
use wacore::time::Instant;
use waproto::whatsapp::history_sync::HistorySyncType;

const PENDING_TTL: Duration = Duration::from_secs(300);

const ON_DEMAND: i32 = HistorySyncType::ON_DEMAND as i32;
const RECENT_CONVERSATIONS_ON_DEMAND: i32 = HistorySyncType::RECENT_CONVERSATIONS_ON_DEMAND as i32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HistorySyncKind {
    Bootstrap,
    OnDemand,
}

pub(super) const fn history_sync_kind(sync_type: i32) -> HistorySyncKind {
    match sync_type {
        ON_DEMAND | RECENT_CONVERSATIONS_ON_DEMAND => HistorySyncKind::OnDemand,
        _ => HistorySyncKind::Bootstrap,
    }
}

#[derive(Debug, Clone)]
pub(super) struct PendingOlderHistory {
    pub chat_id: ChatId,
    pub before: MessagePageCursor,
    pub limit: usize,
    pub requested_at: Instant,
}

#[derive(Debug, Default)]
pub(super) struct PendingOlderHistories(HashMap<String, PendingOlderHistory>);

impl PendingOlderHistories {
    pub fn insert(&mut self, session_id: String, request: PendingOlderHistory) {
        let now = request.requested_at;
        self.0
            .retain(|_, pending| now.saturating_duration_since(pending.requested_at) < PENDING_TTL);
        self.0.insert(session_id, request);
    }

    pub fn remove(&mut self, session_id: &str) {
        self.0.remove(session_id);
    }

    pub fn resolve(
        &mut self,
        session_id: Option<&str>,
        touched: &[ChatId],
    ) -> Vec<PendingOlderHistory> {
        let answered: Vec<String> = match session_id {
            Some(id) => self
                .0
                .contains_key(id)
                .then(|| id.to_owned())
                .into_iter()
                .collect(),
            None => self
                .0
                .iter()
                .filter(|(_, pending)| touched.contains(&pending.chat_id))
                .map(|(id, _)| id.clone())
                .collect(),
        };
        answered
            .into_iter()
            .filter_map(|id| self.0.remove(&id))
            .collect()
    }
}

impl BridgeContext {
    pub(super) async fn release_older_history(
        &mut self,
        session_id: Option<&str>,
        touched: &[ChatId],
    ) {
        for pending in self.pending_older_history.resolve(session_id, touched) {
            let PendingOlderHistory {
                chat_id,
                before,
                limit,
                ..
            } = pending;
            let query_chat = chat_id.clone();
            let page = self
                .with_store(move |store| store.query_messages_before(&query_chat, &before, limit))
                .await;
            let (messages, has_more_local) = page.unwrap_or_else(|err| {
                self.emit_error(err);
                (Vec::<UiMessage>::new(), false)
            });
            self.emit(BackendEvent::MessagesLoaded {
                chat_id,
                messages,
                has_more_local,
                prepend: true,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(chat: &str, requested_at: Instant) -> PendingOlderHistory {
        PendingOlderHistory {
            chat_id: ChatId::from(chat),
            before: MessagePageCursor {
                timestamp: 1_700_000_000,
                message_id: "fixture-anchor".into(),
            },
            limit: 40,
            requested_at,
        }
    }

    #[test]
    fn on_demand_sync_types_are_told_apart_from_bootstrap_ones() {
        for sync_type in [
            HistorySyncType::ON_DEMAND,
            HistorySyncType::RECENT_CONVERSATIONS_ON_DEMAND,
        ] {
            assert_eq!(
                history_sync_kind(sync_type as i32),
                HistorySyncKind::OnDemand
            );
        }
        for sync_type in [
            HistorySyncType::INITIAL_BOOTSTRAP,
            HistorySyncType::FULL,
            HistorySyncType::RECENT,
            HistorySyncType::PUSH_NAME,
            HistorySyncType::NON_BLOCKING_DATA,
        ] {
            assert_eq!(
                history_sync_kind(sync_type as i32),
                HistorySyncKind::Bootstrap
            );
        }
    }

    #[test]
    fn a_response_with_the_session_id_releases_its_request_even_without_new_messages() {
        let now = Instant::now();
        let mut pending = PendingOlderHistories::default();
        pending.insert("A1".into(), request("15550100001@s.whatsapp.net", now));
        pending.insert("B1".into(), request("15550100002@s.whatsapp.net", now));

        let released = pending.resolve(Some("A1"), &[]);

        assert_eq!(released.len(), 1);
        assert_eq!(released[0].chat_id.as_str(), "15550100001@s.whatsapp.net");
        let still_pending = pending.resolve(Some("B1"), &[]);
        assert_eq!(still_pending.len(), 1);
    }

    #[test]
    fn a_response_without_a_session_id_releases_only_the_chats_it_touched() {
        let now = Instant::now();
        let mut pending = PendingOlderHistories::default();
        pending.insert("A1".into(), request("15550100001@s.whatsapp.net", now));
        pending.insert("B1".into(), request("15550100002@s.whatsapp.net", now));

        let released = pending.resolve(None, &[ChatId::from("15550100002@s.whatsapp.net")]);

        assert_eq!(released.len(), 1);
        assert_eq!(released[0].chat_id.as_str(), "15550100002@s.whatsapp.net");
        assert!(pending.resolve(None, &[]).is_empty());
    }

    #[test]
    fn a_response_for_an_unknown_session_releases_nothing() {
        let now = Instant::now();
        let mut pending = PendingOlderHistories::default();
        pending.insert("A1".into(), request("15550100001@s.whatsapp.net", now));

        let released =
            pending.resolve(Some("other"), &[ChatId::from("15550100001@s.whatsapp.net")]);

        assert!(released.is_empty());
        assert_eq!(pending.resolve(Some("A1"), &[]).len(), 1);
    }

    #[test]
    fn requests_the_phone_never_answered_are_dropped_on_the_next_request() {
        let start = Instant::now();
        let mut pending = PendingOlderHistories::default();
        pending.insert("old".into(), request("15550100001@s.whatsapp.net", start));
        pending.insert(
            "new".into(),
            request(
                "15550100002@s.whatsapp.net",
                start + PENDING_TTL + Duration::from_secs(1),
            ),
        );

        assert!(pending.resolve(Some("old"), &[]).is_empty());
        assert_eq!(pending.resolve(Some("new"), &[]).len(), 1);
    }
}
