use super::BridgeContext;
use super::dispatch::off_thread;
use crate::backend::api::{FeatureEvent, MessageInfo};
use crate::backend::store::{ReceiptFrom, group_receipt};
use crate::model::{AppError, BackendEvent, ChatId, ReceiptStatus};
use std::sync::Arc;
use wacore::types::events::Receipt;
use wacore::types::presence::ReceiptType;
use wacore_binary::JidExt;

struct Applied {
    recorded: bool,
    status: ReceiptStatus,
    upgraded: bool,
}

impl BridgeContext {
    pub(super) async fn load_message_info(&self, chat_id: ChatId, message_id: Arc<str>) {
        let (store, chat, id) = (self.store.clone(), chat_id.clone(), Arc::clone(&message_id));
        let own_users = self.own_users();
        let info = off_thread(move || {
            Ok(MessageInfo {
                receipts: store.message_receipts(&chat, &id)?,
                members: store.other_member_count(&chat, &own_users)?,
            })
        })
        .await
        .map_err(|err| err.to_string());
        self.emit_feature(FeatureEvent::MessageInfoLoaded {
            chat_id,
            message_id,
            info,
        });
    }

    fn own_users(&self) -> Arc<[String]> {
        self.client
            .iter()
            .flat_map(|client| [client.pn(), client.lid()])
            .flatten()
            .map(|jid| jid.user().to_string())
            .collect()
    }
    pub(super) async fn apply_receipt(&mut self, receipt: &Receipt) {
        let status = match receipt.r#type {
            ReceiptType::Sent => ReceiptStatus::Sent,
            ReceiptType::Delivered | ReceiptType::Sender => ReceiptStatus::Delivered,
            ReceiptType::Read | ReceiptType::ReadSelf => ReceiptStatus::Read,
            ReceiptType::Played | ReceiptType::PlayedSelf => ReceiptStatus::Played,
            _ => return,
        };
        let source = &receipt.source;
        let chat_id = ChatId::new(source.chat.to_non_ad_string());
        let from_recipient = !source.is_from_me
            && matches!(
                receipt.r#type,
                ReceiptType::Delivered | ReceiptType::Read | ReceiptType::Played
            );
        let recipient: Arc<str> = if source.is_group {
            Arc::from(source.sender.to_non_ad_string())
        } else {
            Arc::from(chat_id.as_str())
        };
        let own_users = self.own_users();
        let at = receipt.timestamp.as_secs();
        for message_id in &receipt.message_ids {
            let message_id: Arc<str> = Arc::from(message_id.as_str());
            let (store, chat, id) = (self.store.clone(), chat_id.clone(), Arc::clone(&message_id));
            let (recipient, own_users) = (Arc::clone(&recipient), Arc::clone(&own_users));
            let is_group = source.is_group;
            let applied = off_thread(move || {
                let recorded = from_recipient
                    && store.record_receipt(ReceiptFrom {
                        chat_id: &chat,
                        message_id: &id,
                        recipient: &recipient,
                        status,
                        at,
                    })?;
                let status = if is_group && from_recipient {
                    group_status(&store, &chat, &id, &own_users, status)?
                } else {
                    status
                };
                let upgraded = store.update_receipt(&chat, &id, status)?;
                Ok(Applied {
                    recorded,
                    status,
                    upgraded,
                })
            })
            .await;
            let applied = match applied {
                Ok(applied) => applied,
                Err(err) => {
                    log::warn!("receipt for {message_id} not applied: {err}");
                    continue;
                }
            };
            if applied.upgraded {
                self.emit(BackendEvent::MessageReceiptUpdated {
                    chat_id: chat_id.clone(),
                    message_id: Arc::clone(&message_id),
                    receipt: applied.status,
                });
            }
            if applied.recorded {
                self.emit_feature(FeatureEvent::ReceiptRecorded {
                    chat_id: chat_id.clone(),
                    message_id,
                });
            }
        }
    }
}

/// Falls back to the receipt itself while the member list is unknown.
fn group_status(
    store: &crate::backend::store::UiCacheStore,
    chat_id: &ChatId,
    message_id: &str,
    own_users: &[String],
    status: ReceiptStatus,
) -> Result<ReceiptStatus, AppError> {
    match store.other_member_count(chat_id, own_users)? {
        Some(members) if members > 0 => Ok(group_receipt(
            &store.message_receipts(chat_id, message_id)?,
            members,
        )),
        _ => Ok(status),
    }
}
