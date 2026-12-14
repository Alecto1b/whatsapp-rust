use super::BridgeContext;
use super::dispatch::off_thread;
use crate::backend::api::FeatureEvent;
use crate::model::{BackendEvent, HubQuery, HubTicket};

impl BridgeContext {
    /// A page scans a large history, so the command loop does not wait for it.
    pub(super) fn load_media_hub(&self, ticket: HubTicket, query: HubQuery) {
        let store = self.store.clone();
        let events = self.evt_tx.clone();
        tokio::spawn(async move {
            let now = wacore::time::now_secs();
            let page = off_thread(move || store.query_media_hub(&query, now))
                .await
                .map_err(|err| err.to_string());
            let loaded = FeatureEvent::MediaHubLoaded { ticket, page };
            if let Err(err) = events.send(BackendEvent::Feature(Box::new(loaded))).await {
                log::warn!("send media hub page: {err}");
            }
        });
    }
}

#[cfg(test)]
#[path = "media_hub_tests.rs"]
mod tests;
