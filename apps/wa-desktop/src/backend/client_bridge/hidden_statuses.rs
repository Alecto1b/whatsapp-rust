use super::BridgeContext;
use crate::backend::api::FeatureEvent;
use crate::backend::store::StatusChange;
use crate::model::AppError;
use std::sync::Arc;
use wacore::types::events::UserStatusMuteUpdate;
use wacore_binary::Jid;

impl BridgeContext {
    pub(super) async fn emit_hidden_statuses(&self) {
        match self.with_store(|store| store.hidden_status_authors()).await {
            Ok(authors) => self.emit_feature(FeatureEvent::HiddenStatusesLoaded(
                authors.into_iter().map(Arc::from).collect(),
            )),
            Err(err) => log::warn!("could not read hidden status authors: {err}"),
        }
    }

    /// Hiding is optimistic; showing a hidden status waits for every required route.
    pub(super) async fn set_status_hidden(
        &self,
        author: Arc<str>,
        hidden: bool,
    ) -> Result<(), AppError> {
        let changed_at = wacore::time::now_millis();
        let routes = match self.send_status_hidden(&author, hidden).await {
            Ok(routes) => routes,
            Err(err) => {
                if hidden {
                    self.emit_feature(FeatureEvent::StatusHiddenChanged {
                        author,
                        hidden: false,
                    });
                }
                return Err(err);
            }
        };
        if hidden {
            self.keep_status_hidden(author, true, StatusChange::Live(changed_at))
                .await
        } else {
            let addresses = self
                .with_store(move |store| store.finish_status_unhide(&author, &routes, changed_at))
                .await?;
            self.report_status_hidden(addresses, false);
            Ok(())
        }
    }

    async fn send_status_hidden(
        &self,
        author: &str,
        hidden: bool,
    ) -> Result<Vec<String>, AppError> {
        let client = self
            .client
            .as_ref()
            .ok_or_else(|| AppError::Protocol("Not connected".to_string()))?;
        let routes = self.addresses_to_send(author, hidden).await?;
        for address in &routes {
            let jid: Jid = address
                .parse()
                .map_err(|_| AppError::Protocol(format!("not an address: {address}")))?;
            client
                .chat_actions()
                .set_user_status_mute(&jid, hidden)
                .await
                .map_err(|err| AppError::Protocol(format!("hide status: {err}")))?;
        }
        Ok(routes)
    }

    /// An unhide goes to every address WhatsApp holds a setting under, so none still says hidden.
    async fn addresses_to_send(&self, author: &str, hidden: bool) -> Result<Vec<String>, AppError> {
        let asked = author.to_string();
        if hidden {
            return Ok(vec![asked]);
        }
        self.with_store(move |store| store.prepare_status_unhide(&asked))
            .await
    }

    pub(super) async fn apply_status_mute(&self, update: &UserStatusMuteUpdate) {
        let author: Arc<str> = Arc::from(update.jid.to_non_ad_string());
        // Without the link the change is still kept, and its time settles it once one is learned.
        if let Err(err) = self.learn_other_address(&author).await {
            log::warn!("could not link a status author's addresses: {err}");
        }
        let at = update.action_timestamp.map_or(0, |at| at.as_millis());
        let change = if update.from_full_sync {
            StatusChange::Replayed(at)
        } else {
            StatusChange::Live(at)
        };
        if let Err(err) = self.keep_status_hidden(author, update.muted, change).await {
            self.emit_error(err);
        }
    }

    /// Reports every address of the person, since their status may arrive under any of them.
    async fn keep_status_hidden(
        &self,
        author: Arc<str>,
        hidden: bool,
        change: StatusChange,
    ) -> Result<(), AppError> {
        let addresses = self
            .with_store(move |store| store.set_status_hidden(&author, hidden, change))
            .await?;
        self.report_status_hidden(addresses, hidden);
        Ok(())
    }

    fn report_status_hidden(&self, addresses: Vec<String>, hidden: bool) {
        addresses.into_iter().for_each(|author| {
            self.emit_feature(FeatureEvent::StatusHiddenChanged {
                author: Arc::from(author),
                hidden,
            })
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::session_end::tests::{linked_account, run};
    use crate::backend::api::FeatureEvent;
    use crate::backend::store::StatusChange;
    use crate::model::BackendEvent;
    use std::sync::Arc;
    use wacore::types::events::UserStatusMuteUpdate;
    use wacore::types::lid_pn::LearningSource;
    use whatsapp_rust::Client;
    use whatsapp_rust::bot::Bot;
    use whatsapp_rust::http::UreqHttpClient;
    use whatsapp_rust::store::SqliteStore;
    use whatsapp_rust::transport::TokioWebSocketTransportFactory;

    const AUTHOR: &str = "15550100021@s.whatsapp.net";

    fn reported(events: &[BackendEvent]) -> Vec<(Arc<str>, bool)> {
        events
            .iter()
            .filter_map(|event| match event {
                BackendEvent::Feature(feature) => match feature.as_ref() {
                    FeatureEvent::StatusHiddenChanged { author, hidden } => {
                        Some((Arc::clone(author), *hidden))
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    const HIDDEN_ID: &str = "80000000000021@lid";

    fn synced(jid: &str, muted: bool, at_secs: i64, from_full_sync: bool) -> UserStatusMuteUpdate {
        UserStatusMuteUpdate::builder()
            .jid(jid.parse().expect("jid"))
            .muted(muted)
            .timestamp(wacore::time::from_secs_or_now(at_secs))
            .maybe_action_timestamp(wacore::time::from_secs(at_secs))
            .action(Box::default())
            .from_full_sync(from_full_sync)
            .build()
    }

    /// A client that never connects, standing for the library's own records.
    async fn offline_client(label: &str) -> Arc<Client> {
        let path = crate::backend::test_support::temp_dir(label).join("whatsapp.db");
        let store = SqliteStore::open(path.to_string_lossy().as_ref())
            .await
            .expect("library store");
        Bot::builder()
            .with_backend(store)
            .with_transport_factory(TokioWebSocketTransportFactory::new())
            .with_http_client_arc(Arc::new(UreqHttpClient::new()))
            .build()
            .await
            .expect("bot")
            .client()
    }

    async fn link_in_library(client: &Client) {
        client
            .add_lid_pn_mapping("80000000000021", "15550100021", LearningSource::Usync)
            .await
            .expect("link");
    }

    #[test]
    fn an_unhide_stays_when_the_two_addresses_are_linked_only_later() {
        let mut account = linked_account("status_mute_late_link");
        run(async {
            account.ctx.client = Some(offline_client("status_mute_late_link_wa").await);
            account
                .ctx
                .apply_status_mute(&synced(AUTHOR, true, 1_700_000_000, false))
                .await;
            account
                .ctx
                .apply_status_mute(&synced(HIDDEN_ID, false, 1_700_000_100, false))
                .await;
            link_in_library(account.ctx.client.as_ref().expect("client")).await;
            account.ctx.learn_lid_numbers().await.expect("learn");
        });

        assert!(
            account
                .ctx
                .store
                .hidden_status_authors()
                .expect("authors")
                .is_empty()
        );
    }

    #[test]
    fn an_unhide_uses_a_link_only_the_library_knows() {
        let mut account = linked_account("status_mute_library_link");
        run(async {
            account.ctx.client = Some(offline_client("status_mute_library_link_wa").await);
            link_in_library(account.ctx.client.as_ref().expect("client")).await;
            account
                .ctx
                .apply_status_mute(&synced(AUTHOR, true, 1_700_000_000, false))
                .await;
            account.drain();
            account
                .ctx
                .apply_status_mute(&synced(HIDDEN_ID, false, 1_700_000_100, false))
                .await;
        });

        assert!(reported(&account.drain()).contains(&(Arc::from(AUTHOR), false)));
        assert!(
            account
                .ctx
                .store
                .hidden_status_authors()
                .expect("authors")
                .is_empty()
        );
    }

    #[test]
    fn a_snapshot_replaying_an_older_hide_after_a_newer_unhide_changes_nothing() {
        let account = linked_account("status_mute_replay");
        account
            .ctx
            .store
            .save_lid_numbers(&[(HIDDEN_ID.to_string(), AUTHOR.to_string())])
            .expect("link");

        run(async {
            account
                .ctx
                .apply_status_mute(&synced(HIDDEN_ID, false, 1_700_000_100, true))
                .await;
            account
                .ctx
                .apply_status_mute(&synced(AUTHOR, true, 1_700_000_000, true))
                .await;
        });

        assert!(
            account
                .ctx
                .store
                .hidden_status_authors()
                .expect("authors")
                .is_empty()
        );
    }

    #[test]
    fn a_hide_from_the_phone_covers_both_addresses_of_a_person_without_a_chat() {
        let mut account = linked_account("status_mute_chatless");
        run(async {
            account.ctx.client = Some(offline_client("status_mute_chatless_wa").await);
            link_in_library(account.ctx.client.as_ref().expect("client")).await;
            account
                .ctx
                .apply_status_mute(&synced(HIDDEN_ID, true, 1_700_000_000, false))
                .await;
        });

        let hidden = account.ctx.store.hidden_status_authors().expect("authors");
        assert!(hidden.contains(&AUTHOR.to_string()), "{hidden:?}");
        assert!(reported(&account.drain()).contains(&(Arc::from(AUTHOR), true)));
    }

    #[test]
    fn a_hide_synced_from_the_phone_is_kept_and_reported() {
        let account = linked_account("status_mute_sync");
        let update = UserStatusMuteUpdate::builder()
            .jid(AUTHOR.parse().expect("jid"))
            .muted(true)
            .timestamp(wacore::time::from_secs_or_now(1_700_000_000))
            .action(Box::default())
            .from_full_sync(false)
            .build();

        run(account.ctx.apply_status_mute(&update));

        assert_eq!(reported(&account.drain()), [(Arc::from(AUTHOR), true)]);
        assert_eq!(
            account.ctx.store.hidden_status_authors().expect("authors"),
            [AUTHOR.to_string()]
        );
    }

    #[test]
    fn an_unhide_synced_under_the_hidden_id_clears_a_hide_kept_under_the_phone_number() {
        const LID: &str = "80000000000021@lid";
        let account = linked_account("status_mute_linked");
        account
            .ctx
            .store
            .set_status_hidden(AUTHOR, true, StatusChange::Live(1))
            .expect("hide");
        account
            .ctx
            .store
            .save_lid_numbers(&[(LID.to_string(), AUTHOR.to_string())])
            .expect("link");
        let update = UserStatusMuteUpdate::builder()
            .jid(LID.parse().expect("jid"))
            .muted(false)
            .timestamp(wacore::time::from_secs_or_now(1_700_000_000))
            .action(Box::default())
            .from_full_sync(false)
            .build();

        run(account.ctx.apply_status_mute(&update));

        assert_eq!(
            reported(&account.drain()),
            [(Arc::from(LID), false), (Arc::from(AUTHOR), false)]
        );
        assert!(
            account
                .ctx
                .store
                .hidden_status_authors()
                .expect("authors")
                .is_empty()
        );
    }

    #[test]
    fn a_hide_that_cannot_be_sent_is_turned_back_and_not_kept() {
        let account = linked_account("status_mute_offline");

        let result = run(account.ctx.set_status_hidden(Arc::from(AUTHOR), true));

        assert!(result.is_err());
        assert_eq!(reported(&account.drain()), [(Arc::from(AUTHOR), false)]);
        assert!(
            account
                .ctx
                .store
                .hidden_status_authors()
                .expect("authors")
                .is_empty()
        );
    }
}
