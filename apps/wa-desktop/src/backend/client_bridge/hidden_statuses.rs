use super::BridgeContext;
use crate::backend::api::FeatureEvent;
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

    /// The app shows the change at once, so a refused one is turned back.
    pub(super) async fn set_status_hidden(
        &self,
        author: Arc<str>,
        hidden: bool,
    ) -> Result<(), AppError> {
        let sent = self.send_status_hidden(&author, hidden).await;
        if sent.is_err() {
            self.emit_feature(FeatureEvent::StatusHiddenChanged {
                author,
                hidden: !hidden,
            });
            return sent;
        }
        self.keep_status_hidden(author, hidden).await
    }

    async fn send_status_hidden(&self, author: &str, hidden: bool) -> Result<(), AppError> {
        let client = self
            .client
            .as_ref()
            .ok_or_else(|| AppError::Protocol("Not connected".to_string()))?;
        let jid: Jid = author
            .parse()
            .map_err(|_| AppError::Protocol(format!("not an address: {author}")))?;
        client
            .chat_actions()
            .set_user_status_mute(&jid, hidden)
            .await
            .map_err(|err| AppError::Protocol(format!("hide status: {err}")))
    }

    pub(super) async fn apply_status_mute(&self, update: &UserStatusMuteUpdate) {
        let author: Arc<str> = Arc::from(update.jid.to_non_ad_string());
        if let Err(err) = self.keep_status_hidden(author, update.muted).await {
            self.emit_error(err);
        }
    }

    /// An unhide reports every address the hide was kept under, so none stays hidden in the app.
    async fn keep_status_hidden(&self, author: Arc<str>, hidden: bool) -> Result<(), AppError> {
        let stored = Arc::clone(&author);
        let cleared = self
            .with_store(move |store| store.set_status_hidden(&stored, hidden))
            .await?;
        let others = cleared
            .into_iter()
            .filter(|jid| **jid != *author)
            .map(Arc::from)
            .collect::<Vec<Arc<str>>>();
        std::iter::once(author).chain(others).for_each(|author| {
            self.emit_feature(FeatureEvent::StatusHiddenChanged { author, hidden })
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::session_end::tests::{linked_account, run};
    use crate::backend::api::FeatureEvent;
    use crate::model::BackendEvent;
    use std::sync::Arc;
    use wacore::types::events::UserStatusMuteUpdate;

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
            .set_status_hidden(AUTHOR, true)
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
