use super::BridgeContext;
use super::dispatch::off_thread;
use crate::backend::store::MessageSender;
use crate::model::ChatId;
use std::collections::BTreeSet;
use std::sync::Arc;
use wacore_binary::{Jid, JidExt};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct ReceiptBatch {
    pub author: Option<Arc<str>>,
    pub ids: Vec<Arc<str>>,
}

/// A group read receipt names the author of the messages it covers, so ids
/// are batched per sender there. Ids whose sender is unknown are skipped.
pub(super) fn receipt_batches(
    is_group: bool,
    message_ids: &[Arc<str>],
    senders: &[MessageSender],
) -> Vec<ReceiptBatch> {
    if !is_group {
        return vec![ReceiptBatch {
            author: None,
            ids: message_ids.to_vec(),
        }];
    }
    let authors: BTreeSet<&Arc<str>> = senders.iter().map(|known| &known.sender).collect();
    authors
        .into_iter()
        .map(|author| ReceiptBatch {
            author: Some(Arc::clone(author)),
            ids: senders
                .iter()
                .filter(|known| &known.sender == author)
                .map(|known| Arc::clone(&known.id))
                .collect(),
        })
        .collect()
}

impl BridgeContext {
    pub(super) async fn mark_chat_read(&mut self, chat_id: ChatId, message_ids: Vec<Arc<str>>) {
        if !message_ids.is_empty()
            && let Some(client) = self.client.clone()
            && let Ok(jid) = chat_id.as_str().parse::<Jid>()
        {
            self.send_read_receipts(&client, &jid, &chat_id, &message_ids)
                .await;
        }
        if let Err(err) = self.sync_chat_read(&chat_id).await {
            log::warn!("mark chat read: {err}");
        }
        self.emit_chat_upserted(&chat_id).await;
        self.emit_current_chats_page().await;
    }

    /// The chat is read here even when telling the other devices fails.
    pub(super) async fn sync_chat_read(&self, chat_id: &ChatId) -> Result<(), String> {
        let synced = match (&self.client, chat_id.as_str().parse::<Jid>()) {
            (Some(client), Ok(jid)) => client
                .chat_actions()
                .mark_chat_as_read(&jid, true, None)
                .await
                .map_err(|err| err.to_string()),
            _ => Ok(()),
        };
        let store = self.store.clone();
        let cid = chat_id.clone();
        let stored = off_thread(move || store.update_chat_read(&cid, true))
            .await
            .map_err(|err| {
                log::warn!("store chat read: {err}");
                err.to_string()
            });
        synced.and(stored)
    }

    async fn send_read_receipts(
        &self,
        client: &whatsapp_rust::Client,
        jid: &Jid,
        chat_id: &ChatId,
        message_ids: &[Arc<str>],
    ) {
        let senders = if jid.is_group() {
            let (store, cid, ids) = (self.store.clone(), chat_id.clone(), message_ids.to_vec());
            off_thread(move || store.message_senders(&cid, &ids))
                .await
                .unwrap_or_else(|err| {
                    log::warn!("read receipt senders: {err}");
                    Vec::new()
                })
        } else {
            Vec::new()
        };
        for batch in receipt_batches(jid.is_group(), message_ids, &senders) {
            let author = batch.author.and_then(|author| author.parse::<Jid>().ok());
            let id_refs: Vec<&str> = batch.ids.iter().map(Arc::as_ref).collect();
            if let Err(err) = client.mark_as_read(jid, author.as_ref(), &id_refs).await {
                log::warn!("read receipt: {err}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MessageSender, ReceiptBatch, receipt_batches};
    use std::sync::Arc;

    fn ids(list: &[&str]) -> Vec<Arc<str>> {
        list.iter().map(|id| Arc::from(*id)).collect()
    }

    fn known(id: &str, sender: &Arc<str>) -> MessageSender {
        MessageSender {
            id: Arc::from(id),
            sender: Arc::clone(sender),
        }
    }

    #[test]
    fn a_group_receipt_names_the_author_of_each_message() {
        let alice: Arc<str> = Arc::from("15550100001@s.whatsapp.net");
        let bob: Arc<str> = Arc::from("15550100002@s.whatsapp.net");
        let senders = [known("m1", &alice), known("m2", &bob), known("m3", &alice)];

        let batches = receipt_batches(true, &ids(&["m1", "m2", "m3", "gone"]), &senders);

        assert_eq!(batches.len(), 2, "{batches:?}");
        assert!(batches.contains(&ReceiptBatch {
            author: Some(alice),
            ids: ids(&["m1", "m3"]),
        }));
        assert!(batches.contains(&ReceiptBatch {
            author: Some(bob),
            ids: ids(&["m2"]),
        }));
    }

    #[test]
    fn a_direct_chat_receipt_names_no_author() {
        let batches = receipt_batches(false, &ids(&["m1", "m2"]), &[]);

        assert_eq!(
            batches,
            vec![ReceiptBatch {
                author: None,
                ids: ids(&["m1", "m2"]),
            }]
        );
    }
}
