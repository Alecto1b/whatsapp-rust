use super::names::mapping_for;
use super::{BridgeContext, STATUS_LIFETIME_SECS};
use crate::backend::api::{FeatureEvent, PrivacyCategory, PrivacyValue, StatusViewers};
use crate::model::AppError;
use futures::StreamExt;
use std::sync::Arc;
use wacore::store::commands::DeviceCommand;
use wacore::types::events::Receipt;
use wacore::types::presence::ReceiptType;
use wacore_binary::JidExt;
use whatsapp_rust::Client;

struct StatusView {
    viewer: String,
    /// The viewer's hidden identifier and phone number, when the receipt names both.
    number: Option<(String, String)>,
    viewed_at: i64,
}

/// WA Web counts only another person's `read` receipt as a view.
fn status_view(receipt: &Receipt) -> Option<StatusView> {
    let source = &receipt.source;
    let is_view = source.chat.is_status_broadcast()
        && !source.sender.is_status_broadcast()
        && !source.is_from_me
        && receipt.r#type == ReceiptType::Read;
    is_view.then(|| {
        let viewer = source.sender.to_non_ad_string();
        StatusView {
            number: source
                .sender_alt
                .as_ref()
                .map(|pn| (viewer.clone(), pn.to_non_ad_string())),
            viewed_at: receipt.timestamp.as_secs(),
            viewer,
        }
    })
}

/// WA Web files the receipt for one part of a batched status under the status itself.
fn status_id(receipt_id: &str) -> &str {
    receipt_id
        .split_once("__part__")
        .map_or(receipt_id, |(status_id, _)| status_id)
}

/// The library reads this flag when it joins a session and does not refresh it after a change.
pub(super) async fn keep_read_receipts_setting(
    client: &Client,
    settings: &[(PrivacyCategory, PrivacyValue)],
) {
    let Some(disabled) = settings
        .iter()
        .find(|(category, _)| *category == PrivacyCategory::ReadReceipts)
        .map(|(_, value)| *value == PrivacyValue::None)
    else {
        return;
    };
    client
        .persistence_manager()
        .process_command(DeviceCommand::SetReadReceiptsDisabled(disabled))
        .await;
}

impl BridgeContext {
    fn read_receipts_off(&self) -> bool {
        self.client.as_ref().is_some_and(|client| {
            client
                .persistence_manager()
                .get_device_snapshot()
                .read_receipts_disabled
        })
    }

    /// Like WA Web, nothing is recorded while this account has read receipts off.
    pub(super) async fn record_status_view(&self, receipt: &Receipt) {
        let Some(view) = status_view(receipt).filter(|_| !self.read_receipts_off()) else {
            return;
        };
        let ids: Vec<Arc<str>> = receipt
            .message_ids
            .iter()
            .map(|id| Arc::from(status_id(id.as_str())))
            .collect();
        let stored = ids.clone();
        let forget_before = wacore::time::now_secs() - STATUS_LIFETIME_SECS;
        let result = self
            .with_store(move |store| {
                if let Some(number) = view.number {
                    store.save_lid_numbers(&[number])?;
                }
                stored.iter().try_for_each(|id| {
                    store.record_status_view(id, &view.viewer, view.viewed_at, forget_before)
                })
            })
            .await;
        if let Err(err) = result {
            log::warn!("could not keep a status view: {err}");
            return;
        }
        for id in ids {
            if let Err(err) = self.emit_status_viewers(id).await {
                log::warn!("could not read status viewers: {err}");
            }
        }
    }

    pub(super) async fn emit_status_viewers(&self, status_id: Arc<str>) -> Result<(), AppError> {
        let viewers = if self.read_receipts_off() {
            StatusViewers::ReadReceiptsOff
        } else {
            self.number_status_viewers(&status_id).await?;
            let id = Arc::clone(&status_id);
            StatusViewers::Seen(
                self.with_store(move |store| store.status_views(&id))
                    .await?,
            )
        };
        self.emit_feature(FeatureEvent::StatusViewersLoaded { status_id, viewers });
        Ok(())
    }

    async fn number_status_viewers(&self, status_id: &Arc<str>) -> Result<(), AppError> {
        let Some(client) = self.client.clone() else {
            return Ok(());
        };
        let id = Arc::clone(status_id);
        let unmapped = self
            .with_store(move |store| store.unnumbered_status_viewers(&id))
            .await?;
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
}

#[cfg(test)]
mod tests {
    use super::super::BridgeContext;
    use super::super::session_end::tests::{Account, linked_account, run};
    use crate::backend::api::{FeatureCommand, FeatureEvent, StatusViewers, StatusViews};
    use crate::model::{BackendCommand, BackendEvent};
    use std::sync::Arc;
    use wacore::store::commands::DeviceCommand;
    use wacore::types::events::{Event, Receipt};
    use wacore::types::message::MessageSource;
    use wacore::types::presence::ReceiptType;
    use wacore_binary::Jid;
    use whatsapp_rust::bot::Bot;
    use whatsapp_rust::store::SqliteStore;
    use whatsapp_rust::transport::TokioWebSocketTransportFactory;

    const VIEWER: &str = "100000000000021@lid";
    const VIEWER_PN: &str = "15550100021@s.whatsapp.net";

    fn jid(address: &str) -> Jid {
        address.parse().expect("jid")
    }

    fn receipt(sender: &str, receipt_type: ReceiptType, is_from_me: bool) -> Arc<Event> {
        receipt_for("s-1", sender, receipt_type, is_from_me)
    }

    fn receipt_for(
        message_id: &str,
        sender: &str,
        receipt_type: ReceiptType,
        is_from_me: bool,
    ) -> Arc<Event> {
        let source = MessageSource {
            chat: jid("status@broadcast"),
            sender: jid(sender),
            sender_alt: (sender == VIEWER).then(|| jid(VIEWER_PN)),
            is_from_me,
            ..Default::default()
        };
        Arc::new(Event::Receipt(
            Receipt::builder()
                .source(source)
                .message_ids(vec![message_id.into()])
                .timestamp(wacore::time::from_secs(1_800_000_100).expect("time"))
                .r#type(receipt_type)
                .offline(false)
                .build(),
        ))
    }

    fn reported(events: Vec<BackendEvent>) -> Vec<(Arc<str>, StatusViewers)> {
        events
            .into_iter()
            .filter_map(|event| match event {
                BackendEvent::Feature(feature) => match *feature {
                    FeatureEvent::StatusViewersLoaded { status_id, viewers } => {
                        Some((status_id, viewers))
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    fn asked_for_viewers(ctx: &mut BridgeContext) {
        run(ctx.handle_command(BackendCommand::Feature(Box::new(
            FeatureCommand::LoadStatusViewers {
                status_id: Arc::from("s-1"),
            },
        ))));
    }

    fn views(account: &Account) -> StatusViews {
        account.ctx.store.status_views("s-1").expect("views")
    }

    #[test]
    fn another_persons_read_receipt_is_a_view_and_is_reported_at_once() {
        let mut account = linked_account("status_view_recorded");

        run(account
            .ctx
            .handle_sdk_event(receipt(VIEWER, ReceiptType::Read, false)));

        let reported = reported(account.drain());
        let [(status_id, StatusViewers::Seen(seen))] = reported.as_slice() else {
            panic!("{reported:?}");
        };
        assert_eq!(&**status_id, "s-1");
        assert_eq!(seen.total, 1);
        assert_eq!(&*seen.listed[0].jid, VIEWER_PN);
        assert_eq!(seen.listed[0].viewed_at, 1_800_000_100);
    }

    #[test]
    fn a_view_of_one_part_of_a_batched_status_counts_for_the_status() {
        let mut account = linked_account("status_view_part");

        run(account.ctx.handle_sdk_event(receipt_for(
            "s-1__part__2",
            VIEWER,
            ReceiptType::Read,
            false,
        )));

        assert_eq!(views(&account).total, 1);
    }

    #[test]
    fn deliveries_plays_and_your_own_reads_are_not_views() {
        let mut account = linked_account("status_view_ignored");

        for event in [
            receipt(VIEWER, ReceiptType::Delivered, false),
            receipt(VIEWER, ReceiptType::Played, false),
            receipt("15550100001@s.whatsapp.net", ReceiptType::ReadSelf, true),
            receipt("status@broadcast", ReceiptType::Read, false),
        ] {
            run(account.ctx.handle_sdk_event(event));
        }

        assert_eq!(views(&account).total, 0);
        assert!(reported(account.drain()).is_empty());
    }

    #[test]
    fn with_read_receipts_off_no_view_is_kept_and_none_are_shown() {
        let mut account = linked_account("status_view_receipts_off");
        let dir = crate::backend::test_support::temp_dir("status_view_receipts_off_device");
        run(async {
            let store = SqliteStore::open(dir.join("whatsapp.db").to_string_lossy().as_ref())
                .await
                .expect("device store");
            let bot = Bot::builder()
                .with_backend(store)
                .with_transport_factory(TokioWebSocketTransportFactory::new())
                .with_http_client_arc(account.ctx.http_client.clone())
                .build()
                .await
                .expect("offline bot");
            let client = bot.client();
            client
                .persistence_manager()
                .process_command(DeviceCommand::SetReadReceiptsDisabled(true))
                .await;
            account.ctx.client = Some(client);
        });

        run(account
            .ctx
            .handle_sdk_event(receipt(VIEWER, ReceiptType::Read, false)));
        asked_for_viewers(&mut account.ctx);

        assert_eq!(views(&account).total, 0);
        assert_eq!(
            reported(account.drain()),
            [(Arc::from("s-1"), StatusViewers::ReadReceiptsOff)]
        );
    }
}
