use super::BridgeContext;
use super::dispatch::send_failed;
use crate::backend::outbound::status_recipients;
use crate::model::{AppError, BackendEvent};
use std::sync::Arc;
use wacore_binary::Jid;
use waproto::whatsapp as wa;
use whatsapp_rust::{Client, MessageId, StatusPrivacySetting, StatusSendOptions};

const UNKNOWN_AUDIENCE: &str = "This status update was posted from another device. Delete it there, because this computer doesn't know who received it.";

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
        let recipients: Vec<Jid> = self
            .with_store(move |store| store.status_audience(&id))
            .await?
            .ok_or_else(|| AppError::Backend(UNKNOWN_AUDIENCE.to_string()))?
            .iter()
            .filter_map(|jid| jid.parse::<Jid>().ok())
            .collect();
        let client = self.connected()?;
        let own = self
            .own_jid_string()
            .ok_or_else(|| AppError::Backend("Not connected".to_string()))?;
        let options = send_options(client.status().audience().as_deref());
        let message_id = MessageId::new(status_id.as_ref()).map_err(send_failed)?;
        client
            .status()
            .revoke(message_id, &recipients, options)
            .await
            .map_err(send_failed)?;
        let id = Arc::clone(&status_id);
        if self
            .with_store(move |store| store.delete_status(&id, &own))
            .await?
        {
            self.emit(BackendEvent::StatusRemoved(status_id));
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
