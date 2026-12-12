use super::BridgeContext;
use crate::backend::api::FeatureEvent;
use crate::model::{AccountKind, AppError, BackendEvent, ChatId, UiMessage};
use futures::StreamExt;
use std::sync::Arc;
use whatsapp_rust::{Client, Jid};

async fn mapping_for(client: Arc<Client>, lid: String) -> Option<(String, String)> {
    let jid: Jid = lid.parse().ok()?;
    match client.get_lid_pn_entry(&jid).await {
        Ok(entry) => entry.map(|entry| (lid, Jid::pn(entry.phone_number.as_ref()).to_string())),
        Err(err) => {
            log::warn!("phone number lookup failed: {err}");
            None
        }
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
        let unmapped = self.with_store(|store| store.unmapped_lid_jids()).await?;
        let pairs: Vec<(String, String)> = futures::stream::iter(unmapped)
            .filter_map(|lid| mapping_for(Arc::clone(&client), lid))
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

    pub(super) async fn refresh_account_kind(&self) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(own) = client.pn().or_else(|| client.lid()) else {
            return;
        };
        let found = match client.contacts().get_user_info(&[own.to_non_ad()]).await {
            Ok(found) => found,
            Err(err) => {
                log::warn!("could not ask whether this is a Business account: {err}");
                return;
            }
        };
        let Some(info) = found.values().next() else {
            return;
        };
        let kind = AccountKind::from_is_business(info.is_business);
        match self
            .with_store(move |store| store.save_account_kind(kind))
            .await
        {
            Ok(()) => self.emit(BackendEvent::AccountKindLoaded(kind)),
            Err(err) => log::warn!("could not cache the account kind: {err}"),
        }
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
    use crate::model::{AccountKind, BackendEvent};
    use std::sync::Arc;
    use wacore::types::events::{Connected, Event};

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
