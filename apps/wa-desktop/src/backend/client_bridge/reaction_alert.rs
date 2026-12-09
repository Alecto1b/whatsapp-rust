use super::BridgeContext;
use crate::model::{BackendEvent, ChatId, ReactionAlert};
use std::sync::Arc;

impl BridgeContext {
    /// Only a reaction to one of my own stored messages is worth a notification.
    pub(super) async fn alert_reaction(
        &self,
        chat_id: ChatId,
        target_id: Arc<str>,
        reactor: Arc<str>,
        emoji: String,
    ) {
        let target = self
            .with_store(move |store| store.get_message(&chat_id, &target_id))
            .await;
        match target {
            Ok(Some(target)) if target.from_me => {
                self.emit(BackendEvent::LiveReactionReceived(ReactionAlert {
                    target: Box::new(target),
                    reactor,
                    emoji,
                }));
            }
            Ok(_) => {}
            Err(err) => log::warn!("reaction alert: {err}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::session_end::tests::{linked_account, run};
    use crate::model::{BackendEvent, ChatId};
    use std::sync::Arc;

    fn alerts(events: &[BackendEvent]) -> Vec<(Arc<str>, String)> {
        events
            .iter()
            .filter_map(|event| match event {
                BackendEvent::LiveReactionReceived(alert) => {
                    Some((Arc::clone(&alert.target.id), alert.emoji.clone()))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_reaction_alerts_only_when_it_lands_on_my_own_message() {
        let account = linked_account("reaction_alert");
        let chat = ChatId::from("15550100001@s.whatsapp.net");
        let mut mine = account
            .ctx
            .store
            .get_message(&chat, "m-1")
            .expect("read")
            .expect("message");
        mine.id = Arc::from("m-mine");
        mine.from_me = true;
        account
            .ctx
            .store
            .upsert_message(&mine, false)
            .expect("store");

        for target in ["m-1", "m-mine", "m-missing"] {
            run(account.ctx.alert_reaction(
                chat.clone(),
                Arc::from(target),
                Arc::from("Maya"),
                "👍".to_string(),
            ));
        }

        assert_eq!(
            alerts(&account.drain()),
            [(Arc::from("m-mine"), "👍".to_string())]
        );
    }
}
