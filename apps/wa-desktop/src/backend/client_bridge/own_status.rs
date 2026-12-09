use super::BridgeContext;
use super::dispatch::send_failed;
use crate::backend::outbound::status_recipients;
use crate::model::{AppError, BackendEvent};
use std::sync::Arc;
use wacore_binary::Jid;
use waproto::whatsapp as wa;
use whatsapp_rust::{Client, MessageId, StatusPrivacySetting, StatusSendOptions};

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

    /// A status posted from this device is revoked for the people it went to. One posted
    /// from the phone goes to today's audience, the only one known here.
    pub(super) async fn delete_own_status(&self, status_id: Arc<str>) -> Result<(), AppError> {
        let client = self.connected()?;
        let own = self
            .own_jid_string()
            .ok_or_else(|| AppError::Backend("Not connected".to_string()))?;
        let id = Arc::clone(&status_id);
        let stored = self
            .with_store(move |store| store.status_audience(&id))
            .await?;
        let (recipients, options) = match stored {
            Some(recipients) => (
                recipients
                    .iter()
                    .filter_map(|jid| jid.parse::<Jid>().ok())
                    .collect(),
                send_options(client.status().audience().as_deref()),
            ),
            None => self.status_audience_now(&client).await?,
        };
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
