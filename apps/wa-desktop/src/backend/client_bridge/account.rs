use super::BridgeContext;
use super::dispatch::{off_thread, parse_jid, protocol_failed};
use super::own_photo::save_photo;
use crate::backend::api::{
    BlockedContact, CodeSet, DisappearingTimer, FeatureEvent, PrivacyCategory, PrivacyValue,
};
use crate::backend::media_prep::prepare_profile_photo;
use crate::model::{AppError, ChatId};
use futures::StreamExt;
use std::path::PathBuf;
use std::sync::Arc;
use whatsapp_rust::SecurityCodeVersion;

impl BridgeContext {
    pub(super) async fn emit_privacy(&self) -> Result<(), AppError> {
        let client = self.connected()?;
        let settings = client
            .fetch_privacy_settings()
            .await
            .map_err(protocol_failed)?
            .settings
            .into_iter()
            .map(|setting| (setting.category, setting.value))
            .collect();
        self.emit_feature(FeatureEvent::PrivacyLoaded(settings));
        Ok(())
    }

    pub(super) async fn set_privacy(
        &self,
        category: PrivacyCategory,
        value: PrivacyValue,
    ) -> Result<(), AppError> {
        let client = self.connected()?;
        client
            .set_privacy_setting(category, value)
            .await
            .map_err(protocol_failed)?;
        self.emit_privacy().await
    }

    pub(super) async fn emit_blocked(&self, ticket: u64) -> Result<(), AppError> {
        match self.read_blocked().await {
            Ok(contacts) => {
                self.emit_feature(FeatureEvent::BlockedLoaded {
                    ticket,
                    contacts: Some(contacts),
                });
                Ok(())
            }
            Err(err) => {
                self.emit_feature(FeatureEvent::BlockedLoaded {
                    ticket,
                    contacts: None,
                });
                Err(err)
            }
        }
    }

    async fn read_blocked(&self) -> Result<Vec<BlockedContact>, AppError> {
        let client = self.connected()?;
        let jids: Vec<String> = client
            .blocking()
            .get_blocklist()
            .await
            .map_err(protocol_failed)?
            .into_iter()
            .map(|entry| entry.jid.to_non_ad_string())
            .collect();
        self.with_store(move |store| {
            jids.into_iter()
                .map(|jid| {
                    Ok(BlockedContact {
                        name: Arc::from(store.display_name(&jid)?),
                        jid: ChatId::new(jid),
                    })
                })
                .collect::<Result<Vec<_>, AppError>>()
        })
        .await
    }

    pub(super) async fn set_default_timer(&self, timer: DisappearingTimer) -> Result<(), AppError> {
        let client = self.connected()?;
        client
            .set_default_disappearing_mode(timer.secs())
            .await
            .map_err(protocol_failed)?;
        self.emit_feature(FeatureEvent::DefaultTimerChanged(timer));
        Ok(())
    }

    pub(super) async fn set_chat_timer(
        &self,
        chat_id: ChatId,
        timer: DisappearingTimer,
    ) -> Result<(), AppError> {
        let client = self.connected()?;
        let jid = parse_jid(&chat_id)?;
        if chat_id.is_group() {
            client
                .groups()
                .set_ephemeral(jid, timer.secs())
                .await
                .map_err(protocol_failed)?;
        } else {
            client
                .set_chat_disappearing_timer(jid, timer.secs())
                .await
                .map_err(protocol_failed)?;
        }
        let store = self.store.clone();
        let stored = chat_id.clone();
        off_thread(move || store.set_chat_timer(&stored, timer.secs())).await?;
        self.emit_feature(FeatureEvent::ChatTimerChanged { chat_id, timer });
        Ok(())
    }

    pub(super) async fn load_security_code(&self, chat_id: ChatId) {
        let codes = self
            .security_codes(&chat_id)
            .await
            .map_err(|error| error.to_string());
        self.emit_feature(FeatureEvent::SecurityCodeLoaded { chat_id, codes });
    }

    async fn security_codes(&self, chat_id: &ChatId) -> Result<Vec<(CodeSet, Arc<str>)>, AppError> {
        let client = self.connected()?;
        let peer = parse_jid(chat_id)?;
        let signal = client.signal();
        let offered = signal.offered_security_code_versions().await;
        let attempts: Vec<_> = futures::stream::iter(offered)
            .then(|version| {
                let signal = &signal;
                let peer = &peer;
                async move {
                    let set = match version {
                        SecurityCodeVersion::V3 => CodeSet::Older,
                        SecurityCodeVersion::V4 => CodeSet::Newer,
                    };
                    signal
                        .security_code(peer, version)
                        .await
                        .map(|code| (set, Arc::from(code)))
                }
            })
            .collect()
            .await;
        let (codes, errors): (Vec<_>, Vec<_>) = attempts.into_iter().partition(Result::is_ok);
        let codes: Vec<_> = codes.into_iter().filter_map(Result::ok).collect();
        if !codes.is_empty() {
            return Ok(codes);
        }
        Err(errors.into_iter().find_map(Result::err).map_or_else(
            || AppError::Protocol("this account has no security code to compare".to_string()),
            protocol_failed,
        ))
    }

    pub(super) async fn set_profile_photo(&self, path: PathBuf) -> Result<(), AppError> {
        let client = self.connected()?;
        let jpeg = off_thread(move || prepare_profile_photo(&path)).await?;
        let response = client
            .profile()
            .set_profile_picture(jpeg.clone())
            .await
            .map_err(protocol_failed)?;
        let dir = self.own_photo_dir();
        let saved = off_thread(move || save_photo(&dir, &response.id, &jpeg)).await?;
        self.emit_feature(FeatureEvent::ProfilePhotoChanged(Some(saved)));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::session_end::tests::{linked_account, run};
    use crate::backend::api::{FeatureCommand, FeatureEvent};
    use crate::model::{BackendCommand, BackendEvent};

    #[test]
    fn blocked_request_without_connection_emits_failure_and_the_existing_error() {
        let mut account = linked_account("blocked-list-offline");
        run(account.ctx.handle_command(BackendCommand::Feature(Box::new(
            FeatureCommand::LoadBlocked { ticket: 7 },
        ))));

        let events = account.drain();
        assert!(matches!(
            events.as_slice(),
            [BackendEvent::Feature(event), BackendEvent::ToastError(_)]
            if matches!(event.as_ref(), FeatureEvent::BlockedLoaded { ticket: 7, contacts: None })
        ));
    }
}
