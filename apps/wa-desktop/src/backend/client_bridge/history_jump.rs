use super::BridgeContext;
use crate::backend::api::{HistoryReply, HistoryRequest};
use crate::model::{ACTIVE_MESSAGE_WINDOW_LIMIT, BackendEvent};

impl BridgeContext {
    pub(super) async fn handle_history(&self, request: HistoryRequest) {
        let answer = self
            .with_store(move |store| match request {
                HistoryRequest::Earliest => store.earliest_message_ts().map(HistoryReply::Earliest),
                HistoryRequest::Around {
                    chat_id,
                    anchor,
                    arrival,
                } => store
                    .messages_around(&chat_id, &anchor, ACTIVE_MESSAGE_WINDOW_LIMIT)
                    .map(|page| HistoryReply::Around {
                        chat_id,
                        anchor,
                        arrival,
                        page,
                    }),
            })
            .await;
        match answer {
            Ok(reply) => self.emit(BackendEvent::History(Box::new(reply))),
            Err(err) => self.emit_error(err),
        }
    }
}
