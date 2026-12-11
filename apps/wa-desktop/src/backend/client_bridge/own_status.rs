use super::BridgeContext;
use super::dispatch::send_failed;
use crate::backend::outbound::status_recipients;
use crate::model::{AppError, BackendEvent};
use std::sync::Arc;
use wacore::types::events::ServerAck;
use wacore_binary::Jid;
use waproto::whatsapp as wa;
use whatsapp_rust::{Client, MessageId, StatusPrivacySetting, StatusSendOptions};

const UNKNOWN_AUDIENCE: &str = "This status update was posted from another device. Delete it there, because this computer doesn't know who received it.";
const REVOKE_REFUSED: &str = "WhatsApp didn't delete the status update. Try again.";

fn send_options(
    audience: Option<&wa::sync_action_value::StatusPrivacyAction>,
) -> StatusSendOptions {
    use wa::sync_action_value::status_privacy_action::StatusDistributionMode as Mode;
    let privacy = match audience
        .and_then(|a| a.mode)
        .and_then(|mode| mode.as_known())
    {
        Some(Mode::ALLOW_LIST) => StatusPrivacySetting::AllowList,
        Some(Mode::DENY_LIST) => StatusPrivacySetting::DenyList,
        _ => StatusPrivacySetting::Contacts,
    };
    StatusSendOptions::default().with_privacy(privacy)
}

impl BridgeContext {
    /// The people a status posted now would go to, from the synced status privacy setting.
    pub(super) async fn status_audience_now(
        &self,
        client: &Client,
    ) -> Result<(Vec<Jid>, StatusSendOptions), AppError> {
        let saved: Vec<String> = self
            .with_store(|store| store.contacts())
            .await?
            .into_iter()
            .filter(|contact| contact.is_saved)
            .map(|contact| contact.jid.as_str().to_string())
            .collect();
        let audience = client.status().audience();
        let recipients = status_recipients(&saved, audience.as_deref())?;
        Ok((recipients, send_options(audience.as_deref())))
    }

    /// The revoke must reach the people the status went to, which only this device knows for
    /// a status it posted. One posted from another device stays, rather than vanishing here
    /// while a viewer the privacy setting has since excluded keeps it.
    pub(super) async fn delete_own_status(&self, status_id: Arc<str>) -> Result<(), AppError> {
        let id = Arc::clone(&status_id);
        let Some(audience) = self
            .with_store(move |store| store.status_audience(&id))
            .await?
        else {
            let known = self
                .with_store(move |store| store.has_status(&status_id))
                .await?;
            return if known {
                Err(AppError::Backend(UNKNOWN_AUDIENCE.to_string()))
            } else {
                Ok(())
            };
        };
        let recipients: Vec<Jid> = audience
            .iter()
            .filter_map(|jid| jid.parse::<Jid>().ok())
            .collect();
        let client = self.connected()?;
        let options = send_options(client.status().audience().as_deref());
        let message_id = MessageId::new(status_id.as_ref()).map_err(send_failed)?;
        let sent = client
            .status()
            .revoke(message_id, &recipients, options)
            .await
            .map_err(send_failed)?;
        self.with_store(move |store| {
            store.keep_status_revoke(sent.stanza_id().as_str(), &status_id)
        })
        .await
    }

    /// The status stays until the server takes its revoke, so a refused delete can be retried.
    pub(super) async fn finish_status_revoke(&self, ack: &ServerAck) -> Result<(), AppError> {
        let stanza_id = ack.id.clone();
        let Some(status_id) = self
            .with_store(move |store| store.status_revoked_by(&stanza_id))
            .await?
        else {
            return Ok(());
        };
        if ack.error.is_some() {
            return Err(AppError::Backend(REVOKE_REFUSED.to_string()));
        }
        let removed: Arc<str> = Arc::from(status_id.as_str());
        if self
            .with_store(move |store| store.delete_revoked_status(&status_id))
            .await?
        {
            self.emit(BackendEvent::StatusRemoved(removed));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::session_end::tests::{linked_account, run};
    use super::UNKNOWN_AUDIENCE;
    use crate::model::BackendEvent;
    use std::sync::Arc;
    use wacore::types::events::{Event, ServerAck};

    fn server_ack(id: &str, error: Option<&str>) -> Arc<Event> {
        Arc::new(Event::ServerAck(
            ServerAck::builder()
                .id(id.to_string())
                .class("message".to_string())
                .maybe_error(error.map(str::to_string))
                .build(),
        ))
    }

    #[test]
    fn a_deleted_status_leaves_only_once_whatsapp_accepts_the_revoke() {
        let mut account = linked_account("status_revoke_ack");
        let store = account.ctx.store.clone();
        store
            .keep_status_audience("s-1", &["15550100021@s.whatsapp.net".to_string()])
            .expect("audience");
        store.keep_status_revoke("revoke-1", "s-1").expect("revoke");

        run(account
            .ctx
            .handle_sdk_event(server_ack("revoke-1", Some("479"))));

        assert_eq!(store.load_statuses(0).expect("statuses").len(), 1);
        assert!(store.status_audience("s-1").expect("audience").is_some());
        let events = account.drain();
        assert!(
            events
                .iter()
                .any(|event| matches!(event, BackendEvent::ToastError(_))),
            "{events:?}"
        );

        run(account.ctx.handle_sdk_event(server_ack("revoke-1", None)));

        assert!(store.load_statuses(0).expect("statuses").is_empty());
        assert!(
            account
                .drain()
                .iter()
                .any(|event| matches!(event, BackendEvent::StatusRemoved(id) if &**id == "s-1"))
        );
    }

    #[test]
    fn deleting_a_status_that_is_already_gone_is_not_an_error() {
        let account = linked_account("status_delete_twice");

        let result = run(account.ctx.delete_own_status(Arc::from("s-gone")));

        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn a_status_posted_elsewhere_is_kept_because_its_audience_is_unknown_here() {
        let account = linked_account("status_unknown_audience");

        let result = run(account.ctx.delete_own_status(Arc::from("s-1")));

        assert!(
            matches!(&result, Err(error) if error.to_string().contains(UNKNOWN_AUDIENCE)),
            "{result:?}"
        );
        assert_eq!(
            account.ctx.store.load_statuses(0).expect("statuses").len(),
            1
        );
        assert!(
            !account
                .drain()
                .iter()
                .any(|event| matches!(event, BackendEvent::StatusRemoved(_)))
        );
    }
}
