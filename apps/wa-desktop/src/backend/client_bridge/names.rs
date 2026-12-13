use super::BridgeContext;
use crate::backend::api::FeatureEvent;
use crate::model::{AppError, ChatId, UiMessage};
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
