//! The way from the library to the bridge, and what a run of events leaves to redraw.

use super::{BridgeContext, bridge_event_interest};
use std::sync::Arc;
use wacore::types::events::{Event, EventHandler, EventInterest};

/// How much is applied before the lists are redrawn, so a flood cannot keep them stale.
const BATCH: usize = 256;

/// What the bridge applies, in order.
pub(super) enum SdkInput {
    Event(Arc<Event>),
    /// Follows the events a replay of the chat locks dispatched. `verdict` tells the read
    /// whether all of them were kept.
    ChatLocksReplayed {
        generation: u64,
        verdict: tokio::sync::oneshot::Sender<bool>,
    },
    ChatLocksReadFailed {
        generation: u64,
    },
}

/// Unbounded: the handler runs on the dispatch path, where a full queue could only drop, and
/// a full sync reports more app state at once than any small bound holds.
pub(super) fn sdk_event_queue() -> (
    async_channel::Sender<SdkInput>,
    async_channel::Receiver<SdkInput>,
) {
    async_channel::unbounded()
}

pub(super) struct BridgeEventHandler {
    pub(super) tx: async_channel::Sender<SdkInput>,
}

impl EventHandler for BridgeEventHandler {
    fn handle_event(&self, event: Arc<Event>) {
        if let Err(err) = self.tx.try_send(SdkInput::Event(event)) {
            log::warn!("bridge sdk event queue closed: {err}");
        }
    }

    fn interest(&self) -> EventInterest {
        bridge_event_interest()
    }
}

/// Lists that changed and have not been sent to the UI again.
#[derive(Default)]
pub(super) struct StaleLists {
    pub(super) chats: bool,
    /// Everything a chat lock hides, the chat lists included.
    pub(super) locked_content: bool,
}

/// App state arrives by the thousand and only changes lists, so those are redrawn once for a
/// run of it. Anything else can alert the user and has to find the lists current.
fn can_wait_for_redraw(event: &Event) -> bool {
    matches!(
        event,
        Event::ArchiveUpdate(_)
            | Event::PinUpdate(_)
            | Event::MuteUpdate(_)
            | Event::LockChatUpdate(_)
            | Event::ChatLockSettingsUpdate(_)
            | Event::StarUpdate(_)
            | Event::MarkChatAsReadUpdate(_)
            | Event::DeleteChatUpdate(_)
            | Event::ClearChatUpdate(_)
            | Event::DeleteMessageForMeUpdate(_)
            | Event::FavoritesUpdate(_)
    )
}

impl BridgeContext {
    /// Applies `first` and whatever is already queued behind it.
    pub(super) async fn drain_sdk_queue(
        &mut self,
        first: SdkInput,
        queued: &async_channel::Receiver<SdkInput>,
    ) {
        let batch = std::iter::once(first)
            .chain(std::iter::from_fn(|| queued.try_recv().ok()))
            .take(BATCH);
        for input in batch {
            match input {
                SdkInput::Event(event) => {
                    if !can_wait_for_redraw(&event) {
                        self.redraw_stale_lists().await;
                    }
                    self.apply_sdk_event(event).await;
                }
                SdkInput::ChatLocksReplayed {
                    generation,
                    verdict,
                } => self.finish_chat_lock_backfill(generation, verdict).await,
                SdkInput::ChatLocksReadFailed { generation } => {
                    self.note_chat_lock_read_failed(generation).await;
                }
            }
        }
        self.redraw_stale_lists().await;
    }

    pub(super) async fn redraw_stale_lists(&mut self) {
        let stale = std::mem::take(&mut self.stale);
        if stale.chats || stale.locked_content {
            self.emit_current_chats_page().await;
        }
        if stale.locked_content {
            self.emit_lock_filtered_lists().await;
        }
    }

    #[cfg(test)]
    pub(super) async fn handle_sdk_event(&mut self, event: Arc<Event>) {
        self.apply_sdk_event(event).await;
        self.redraw_stale_lists().await;
    }
}

#[cfg(test)]
mod tests {
    use super::super::session_end::tests::{linked_account, run};
    use super::*;
    use crate::model::BackendEvent;
    use wacore::types::events::{ArchiveUpdate, PinUpdate};
    use waproto::whatsapp as wa;

    const MAYA: &str = "15550100001@s.whatsapp.net";

    fn archive() -> Arc<Event> {
        Arc::new(Event::ArchiveUpdate(
            ArchiveUpdate::builder()
                .jid(MAYA.parse().expect("jid"))
                .timestamp(wacore::time::Timestamp::from_secs(1_800_000_000).expect("time"))
                .action(Box::new(wa::sync_action_value::ArchiveChatAction::default()))
                .from_full_sync(true)
                .build(),
        ))
    }

    fn pin() -> Arc<Event> {
        Arc::new(Event::PinUpdate(
            PinUpdate::builder()
                .jid(MAYA.parse().expect("jid"))
                .timestamp(wacore::time::Timestamp::from_secs(1_800_000_000).expect("time"))
                .action(Box::new(wa::sync_action_value::PinAction::default()))
                .from_full_sync(true)
                .build(),
        ))
    }

    #[test]
    fn no_event_is_dropped_while_the_bridge_is_busy() {
        let (tx, queued) = sdk_event_queue();
        let handler = BridgeEventHandler { tx };

        for _ in 0..1_000 {
            handler.handle_event(archive());
        }

        assert_eq!(queued.len(), 1_000);
    }

    #[test]
    fn a_run_of_app_state_redraws_the_chat_list_once() {
        run(async {
            let mut account = linked_account("sdk_queue_redraw");
            let (tx, queued) = sdk_event_queue();
            let handler = BridgeEventHandler { tx };
            handler.handle_event(pin());
            handler.handle_event(archive());
            handler.handle_event(pin());

            let first = queued.recv().await.expect("queued");
            account.ctx.drain_sdk_queue(first, &queued).await;

            let redraws = account
                .drain()
                .into_iter()
                .filter(|event| matches!(event, BackendEvent::ChatsLoaded { .. }))
                .count();
            assert_eq!(redraws, 1);
        });
    }
}
