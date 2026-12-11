use super::BridgeContext;
use super::dispatch::off_thread;
use crate::backend::api::{FeatureEvent, MessageInfo};
use crate::backend::store::ReceiptFrom;
use crate::model::{BackendEvent, ChatId, ReceiptStatus};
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
        let info = off_thread(move || {
            Ok(MessageInfo {
                receipts: store.message_receipts(&chat, &id)?,
                members: store.message_audience(&chat, &id)?,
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
        // The SDK leaves `source.is_group` unset on receipts.
        let is_group = source.chat.is_group();
        let is_from_me = source.is_from_me;
        let recipient: Arc<str> = if is_group {
            Arc::from(source.sender.to_non_ad_string())
        } else {
            Arc::from(chat_id.as_str())
        };
        let alternate: Option<Arc<str>> = source
            .sender_alt
            .as_ref()
            .filter(|_| is_group)
            .map(|jid| Arc::from(jid.to_non_ad_string()));
        let at = receipt.timestamp.as_secs();
        for message_id in &receipt.message_ids {
            let message_id: Arc<str> = Arc::from(message_id.as_str());
            let (store, chat, id) = (self.store.clone(), chat_id.clone(), Arc::clone(&message_id));
            let (recipient, alternate) = (Arc::clone(&recipient), alternate.clone());
            let applied = off_thread(move || {
                let recipient = match &alternate {
                    Some(alternate) => store.audience_address(&chat, &id, &recipient, alternate)?,
                    None => &recipient,
                };
                let recorded = from_recipient
                    && store.record_receipt(ReceiptFrom {
                        chat_id: &chat,
                        message_id: &id,
                        recipient,
                        status,
                        at,
                    })?;
                // Not even our own phone's `sender` receipt speaks for a group.
                let status = if is_group && !is_from_me {
                    store.group_ticks(&chat, &id)?
                } else {
                    Some(status)
                };
                let upgraded = match status {
                    Some(status) => store.update_receipt(&chat, &id, status)?,
                    None => false,
                };
                Ok(Applied {
                    recorded,
                    status: status.unwrap_or(ReceiptStatus::Sent),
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

#[cfg(test)]
mod tests {
    use super::super::send::Outbound;
    use super::super::session_end::tests::{Account, linked_account, run};
    use crate::backend::api::{FeatureEvent, MessageInfo};
    use crate::backend::store::AudienceMember;
    use crate::model::{BackendEvent, ChatId, MessageContent, ReceiptStatus};
    use std::sync::Arc;
    use wacore::types::events::Receipt;
    use wacore::types::message::MessageSource;
    use wacore::types::presence::ReceiptType;
    use waproto::whatsapp as wa;

    const GROUP: &str = "120363000000000077@g.us";
    const ALICE: &str = "15550100011@s.whatsapp.net";
    const BOB: &str = "15550100012@s.whatsapp.net";
    const CAROL: &str = "15550100013@s.whatsapp.net";
    const OWN: &str = "15550100099@s.whatsapp.net";

    async fn publish(account: &Account, audience: &[&str]) {
        let outbound = Outbound {
            chat_id: ChatId::from(GROUP),
            message_id: Arc::from("g-1"),
            content: MessageContent::Text("hello".to_string()),
            is_forwarded: false,
            sender: None,
            audience: audience
                .iter()
                .map(|member| AudienceMember {
                    member: (*member).to_string(),
                    alternate: None,
                })
                .collect(),
        };
        account
            .ctx
            .publish_outbound(outbound, &wa::Message::default())
            .await
            .expect("publish");
    }

    /// Shaped like the SDK's own receipts, which leave `source.is_group` unset.
    async fn receive(account: &mut Account, sender: &str, kind: ReceiptType) -> ReceiptStatus {
        receive_as(account, sender, None, kind).await
    }

    async fn receive_as(
        account: &mut Account,
        sender: &str,
        sender_alt: Option<&str>,
        kind: ReceiptType,
    ) -> ReceiptStatus {
        let receipt = Receipt::builder()
            .message_ids(vec!["g-1".into()])
            .source(MessageSource {
                chat: GROUP.parse().expect("group"),
                sender: sender.parse().expect("sender"),
                sender_alt: sender_alt.map(|jid| jid.parse().expect("sender alt")),
                ..MessageSource::default()
            })
            .timestamp(wacore::time::from_secs(1_800_000_100).expect("time"))
            .r#type(kind)
            .offline(false)
            .build();
        account.ctx.apply_receipt(&receipt).await;
        account
            .ctx
            .store
            .get_message(&ChatId::from(GROUP), "g-1")
            .expect("query")
            .expect("message")
            .receipt
    }

    async fn message_info(account: &Account) -> MessageInfo {
        account.drain();
        account
            .ctx
            .load_message_info(ChatId::from(GROUP), Arc::from("g-1"))
            .await;
        account
            .drain()
            .into_iter()
            .find_map(|event| match event {
                BackendEvent::Feature(feature) => match *feature {
                    FeatureEvent::MessageInfoLoaded { info, .. } => info.ok(),
                    _ => None,
                },
                _ => None,
            })
            .expect("message info")
    }

    fn listed(info: &MessageInfo) -> Vec<&str> {
        info.receipts
            .iter()
            .map(|receipt| receipt.recipient.as_str())
            .collect()
    }

    #[test]
    fn a_group_message_turns_blue_only_once_everyone_it_was_sent_to_read_it() {
        let mut account = linked_account("receipts-audience");
        run(async {
            publish(&account, &[ALICE, BOB]).await;
            for (sender, kind) in [
                (OWN, ReceiptType::Sender),
                (ALICE, ReceiptType::Read),
                (CAROL, ReceiptType::Read),
            ] {
                assert_eq!(
                    receive(&mut account, sender, kind).await,
                    ReceiptStatus::Sent
                );
            }
            assert_eq!(
                receive(&mut account, BOB, ReceiptType::Read).await,
                ReceiptStatus::Read
            );
            let info = message_info(&account).await;
            assert_eq!(info.members, Some(2));
            assert_eq!(listed(&info), [ALICE, BOB]);
        });
    }

    #[test]
    fn a_member_known_by_number_is_recognised_when_the_receipt_names_a_hidden_identifier() {
        let mut account = linked_account("receipts-sender-alt");
        run(async {
            publish(&account, &[ALICE, BOB]).await;
            receive_as(
                &mut account,
                "200000000000013@lid",
                Some(CAROL),
                ReceiptType::Read,
            )
            .await;
            receive(&mut account, ALICE, ReceiptType::Delivered).await;
            receive_as(
                &mut account,
                "200000000000011@lid",
                Some(ALICE),
                ReceiptType::Read,
            )
            .await;
            assert_eq!(
                receive_as(
                    &mut account,
                    "200000000000012@lid",
                    Some(BOB),
                    ReceiptType::Read
                )
                .await,
                ReceiptStatus::Read
            );
            let info = message_info(&account).await;
            assert_eq!(listed(&info), [ALICE, BOB]);
        });
    }

    #[test]
    fn without_a_stored_audience_a_read_is_listed_without_a_total() {
        let mut account = linked_account("receipts-no-audience");
        run(async {
            publish(&account, &[]).await;
            assert_eq!(
                receive(&mut account, ALICE, ReceiptType::Read).await,
                ReceiptStatus::Sent
            );
            let info = message_info(&account).await;
            assert_eq!(info.members, None);
            assert_eq!(listed(&info), [ALICE]);
        });
    }
}
