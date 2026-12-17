use super::BridgeContext;
use super::dispatch::off_thread;
use crate::backend::api::FeatureEvent;
use crate::backend::store::UiCacheStore;
use crate::model::{AccountKind, AppError, BackendEvent, ChatId, UiMessage};
use futures::StreamExt;
use std::sync::Arc;
use whatsapp_rust::{Client, Jid};

/// The `(lid_jid, pn_jid)` pair of a person, asked for by either address.
async fn mapping_for(client: Arc<Client>, address: String) -> Option<(String, String)> {
    let jid: Jid = address.parse().ok()?;
    match client.get_lid_pn_entry(&jid).await {
        Ok(entry) => entry.map(|entry| {
            (
                Jid::lid(entry.lid.as_ref()).to_string(),
                Jid::pn(entry.phone_number.as_ref()).to_string(),
            )
        }),
        Err(err) => {
            log::warn!("phone number lookup failed: {err}");
            None
        }
    }
}

/// `None` when WhatsApp did not give a usable answer about our own number.
async fn own_business_answer(client: &Client) -> Option<bool> {
    let own = client.pn().or_else(|| client.lid())?.to_non_ad();
    let found = match client.contacts().get_user_info(&[own]).await {
        Ok(found) => found,
        Err(err) => {
            log::warn!("could not ask whether this is a Business account: {err}");
            return None;
        }
    };
    let info = found.values().next()?;
    info.business_error.is_none().then_some(info.is_business)
}

/// Usync reports a missing or failed business entry as "not a business" without failing the
/// request, so only a positive answer is trusted. A consumer is what the app assumes anyway.
async fn record_account_kind(
    store: UiCacheStore,
    events: async_channel::Sender<BackendEvent>,
    is_business: Option<bool>,
) {
    if is_business != Some(true) {
        return;
    }
    let kind = AccountKind::Business;
    match off_thread(move || store.save_account_kind(kind)).await {
        Ok(()) => {
            if let Err(err) = events.try_send(BackendEvent::AccountKindLoaded(kind)) {
                log::debug!("account kind event dropped: {err}");
            }
        }
        Err(err) => log::warn!("could not cache the account kind: {err}"),
    }
}

impl BridgeContext {
    /// Tells the UI which chat each person already has, under whichever address it is filed.
    pub(super) async fn emit_person_chats(&self) {
        match self.with_store(|store| store.person_chats()).await {
            Ok(pairs) => self.emit_feature(FeatureEvent::PersonChatsLoaded(
                pairs
                    .into_iter()
                    .map(|(alias, chat)| (Arc::from(alias), chat))
                    .collect(),
            )),
            Err(err) => log::warn!("could not pair people with their chats: {err}"),
        }
    }

    /// Re-sends every chat a phone contact is filed under after it was renamed.
    pub(super) async fn emit_contact_chats(&self, pn: &str) -> Result<(), AppError> {
        let pn = pn.to_string();
        let chats = self
            .with_store(move |store| store.chats_of_contact(&pn))
            .await?;
        for chat in chats {
            self.emit_chat_upserted(&ChatId::new(chat)).await;
        }
        Ok(())
    }

    /// WhatsApp keys the address book by phone number, while a chat may be
    /// filed under a hidden identifier.
    pub(super) async fn contact_phone_jid(&self, chat: &ChatId) -> Result<String, AppError> {
        let key = chat.clone();
        let stored = self
            .with_store(move |store| store.phone_jid_of(key.as_str()))
            .await?;
        if let Some(pn) = stored {
            return Ok(pn);
        }
        let client = self.connected()?;
        mapping_for(client, chat.as_str().to_string())
            .await
            .map(|(_, pn)| pn)
            .ok_or_else(|| {
                AppError::Backend("the phone number of this contact is not known yet".to_string())
            })
    }

    /// Refuses numbers WhatsApp does not know.
    pub(super) async fn require_on_whatsapp(&self, pn: &Jid) -> Result<(), AppError> {
        match self.whatsapp_chat_of(pn).await? {
            Some(_) => Ok(()),
            None => Err(AppError::Backend(
                "this number is not on WhatsApp".to_string(),
            )),
        }
    }

    pub(super) async fn look_up_number(&self, digits: String) {
        let pn = Jid::pn(&digits);
        let chat_id = self
            .whatsapp_chat_of(&pn)
            .await
            .map_err(|err| err.to_string());
        self.emit_feature(FeatureEvent::NumberLookedUp { digits, chat_id });
    }

    /// The chat of a registered number: the phone-number chat that already
    /// holds its history, else its hidden identifier when WhatsApp reports one,
    /// which is recorded so its messages land in one chat.
    async fn whatsapp_chat_of(&self, pn: &Jid) -> Result<Option<ChatId>, AppError> {
        let found = self
            .connected()?
            .contacts()
            .is_on_whatsapp(std::slice::from_ref(pn))
            .await
            .map_err(|err| AppError::Protocol(format!("number lookup: {err}")))?;
        let Some(account) = found.into_iter().find(|account| account.is_registered) else {
            return Ok(None);
        };
        let Some(lid) = account.lid else {
            return Ok(Some(ChatId::new(pn.to_non_ad_string())));
        };
        let lid = lid.to_non_ad_string();
        let pn = pn.to_non_ad_string();
        let pair = (lid, pn.clone());
        let chat = self
            .with_store(move |store| {
                store.save_lid_numbers(&[pair])?;
                store.chat_for_number(&pn)
            })
            .await?;
        Ok(Some(chat))
    }

    /// Names the sender of a live message the way stored history names them.
    pub(super) async fn labelled(&self, message: Box<UiMessage>) -> Box<UiMessage> {
        let candidate = (*message).clone();
        match self
            .with_store(move |store| store.label_group_sender(candidate))
            .await
        {
            Ok(labelled) => Box::new(labelled),
            Err(err) => {
                log::warn!("could not name a group sender: {err}");
                message
            }
        }
    }

    /// Copies the library's LID mappings into the UI cache so chats get names.
    pub(super) async fn learn_lid_numbers(&self) -> Result<(), AppError> {
        let Some(client) = self.client.clone() else {
            return Ok(());
        };
        let unmapped = self
            .with_store(|store| {
                Ok([
                    store.unmapped_lid_jids()?,
                    store.unlinked_status_addresses()?,
                ]
                .concat())
            })
            .await?;
        self.save_mappings(client, unmapped).await
    }

    /// Links a person's two addresses now, if the library already knows both.
    pub(super) async fn learn_other_address(&self, address: &str) -> Result<(), AppError> {
        let Some(client) = self.client.clone() else {
            return Ok(());
        };
        let key = address.to_string();
        // Saving a link retitles every chat, so a known one is left alone.
        if self
            .with_store(move |store| store.has_other_address(&key))
            .await?
        {
            return Ok(());
        }
        self.save_mappings(client, vec![address.to_string()]).await
    }

    async fn save_mappings(
        &self,
        client: Arc<Client>,
        addresses: Vec<String>,
    ) -> Result<(), AppError> {
        let pairs: Vec<(String, String)> = futures::stream::iter(addresses)
            .filter_map(|address| mapping_for(Arc::clone(&client), address))
            .collect()
            .await;
        if pairs.is_empty() {
            return Ok(());
        }
        self.with_store(move |store| store.save_lid_numbers(&pairs))
            .await
    }

    /// WhatsApp Web themes a Business account differently. It learns that from the platform the
    /// phone reported when pairing, which this client never kept, so the account's own usync
    /// business entry stands in and is cached so a restart or a lost connection still knows.
    pub(super) async fn emit_cached_account_kind(&self) {
        match self.with_store(|store| store.account_kind()).await {
            Ok(Some(kind)) => self.emit(BackendEvent::AccountKindLoaded(kind)),
            Ok(None) => {}
            Err(err) => log::warn!("could not read the cached account kind: {err}"),
        }
    }

    /// Runs beside the bridge loop, because the lookup is a network round trip.
    pub(super) fn refresh_account_kind(&mut self) {
        let Some(client) = self.client.clone().filter(|client| client.is_logged_in()) else {
            return;
        };
        self.account_kind_lookup
            .spawn(async move { own_business_answer(&client).await });
    }

    /// Run on the bridge loop, so the write finishes before a subsequent logout can wipe
    /// the store. A logout that wins the race instead discards all outstanding answers.
    pub(super) async fn apply_account_kind(&self, answer: Option<bool>) {
        record_account_kind(self.store.clone(), self.evt_tx.clone(), answer).await;
    }

    /// Asks WhatsApp for the verified business name of chats that have no name.
    pub(super) async fn learn_business_names(&self) -> Result<(), AppError> {
        let Some(client) = self.client.clone() else {
            return Ok(());
        };
        if !client.is_logged_in() {
            return Ok(());
        }
        let pending = self.with_store(|store| store.chats_to_look_up()).await?;
        let jids: Vec<Jid> = pending.iter().filter_map(|jid| jid.parse().ok()).collect();
        if jids.is_empty() {
            return Ok(());
        }
        let found = client
            .contacts()
            .get_user_info(&jids)
            .await
            .map_err(|err| AppError::Protocol(format!("user info: {err}")))?;
        let names: Vec<(String, String)> = found
            .values()
            .filter_map(|info| {
                let name = info.verified_name.as_ref()?.name.as_deref()?;
                Some(
                    std::iter::once(&info.jid)
                        .chain(info.lid.as_ref())
                        .map(move |jid| (jid.to_non_ad_string(), name.to_string())),
                )
            })
            .flatten()
            .collect();
        self.with_store(move |store| {
            store.save_business_names(&names)?;
            store.mark_looked_up(&pending)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::super::session_end::tests::{linked_account, run};
    use super::record_account_kind;
    use crate::model::{AccountKind, BackendEvent};
    use std::sync::Arc;
    use wacore::types::events::{Connected, Event};

    fn announced_kinds(events: Vec<BackendEvent>) -> Vec<AccountKind> {
        events
            .into_iter()
            .filter_map(|event| match event {
                BackendEvent::AccountKindLoaded(kind) => Some(kind),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_failed_or_partial_lookup_keeps_a_cached_business_account() {
        let account = linked_account("account_kind_partial");
        account
            .ctx
            .store
            .save_account_kind(AccountKind::Business)
            .expect("cached kind");

        for answer in [None, Some(false)] {
            run(record_account_kind(
                account.ctx.store.clone(),
                account.ctx.evt_tx.clone(),
                answer,
            ));
        }

        assert_eq!(
            account.ctx.store.account_kind().expect("read"),
            Some(AccountKind::Business)
        );
        assert!(announced_kinds(account.drain()).is_empty());
    }

    #[test]
    fn a_positive_answer_is_cached_and_announced() {
        let account = linked_account("account_kind_positive");

        run(account.ctx.apply_account_kind(Some(true)));

        assert_eq!(
            account.ctx.store.account_kind().expect("read"),
            Some(AccountKind::Business)
        );
        assert_eq!(
            announced_kinds(account.drain()),
            vec![AccountKind::Business]
        );
    }

    #[test]
    fn logout_discards_an_account_kind_lookup_that_is_still_running() {
        let mut account = linked_account("account_kind_late");

        run(async {
            let (started, received) = tokio::sync::oneshot::channel();
            account.ctx.account_kind_lookup.spawn(async move {
                started.send(()).expect("started");
                std::future::pending::<Option<bool>>().await
            });
            received.await.expect("lookup started");
            account.ctx.end_session("removed".to_string()).await;
            assert!(account.ctx.account_kind_lookup.is_empty());
        });

        assert_eq!(account.ctx.store.account_kind().expect("read"), None);
        assert!(announced_kinds(account.drain()).is_empty());
    }

    #[test]
    fn logout_discards_a_ready_account_kind_answer_not_yet_applied() {
        let mut account = linked_account("account_kind_ready");

        run(async {
            let lookup = account.ctx.account_kind_lookup.spawn(async { Some(true) });
            tokio::time::timeout(std::time::Duration::from_secs(1), async {
                while !lookup.is_finished() {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("lookup completed before logout");

            account.ctx.end_session("removed".to_string()).await;
            assert!(account.ctx.account_kind_lookup.is_empty());
        });

        assert_eq!(account.ctx.store.account_kind().expect("read"), None);
        assert!(announced_kinds(account.drain()).is_empty());
    }

    fn connected() -> Arc<Event> {
        Arc::new(Event::Connected(Connected::builder().build()))
    }

    #[test]
    fn connecting_announces_the_account_kind_remembered_from_an_earlier_run() {
        let mut account = linked_account("account_kind_remembered");
        account
            .ctx
            .store
            .save_account_kind(AccountKind::Business)
            .expect("cached kind");

        run(account.ctx.handle_sdk_event(connected()));

        assert!(account.drain().iter().any(|event| matches!(
            event,
            BackendEvent::AccountKindLoaded(AccountKind::Business)
        )));
    }

    #[test]
    fn connecting_says_nothing_about_the_kind_while_it_is_unknown() {
        let mut account = linked_account("account_kind_unknown");

        run(account.ctx.handle_sdk_event(connected()));

        assert!(
            !account
                .drain()
                .iter()
                .any(|event| matches!(event, BackendEvent::AccountKindLoaded(_)))
        );
    }
}
