use super::BridgeContext;
use super::dispatch::{off_thread, parse_jid, protocol_failed};
use super::own_photo::save_photo;
use crate::backend::api::{
    BlockObservation, BlockedContact, CodeSet, DisappearingTimer, FeatureEvent, PrivacyCategory,
    PrivacyValue,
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

    pub(super) async fn apply_block_in_session(
        &self,
        chat_id: ChatId,
        blocked: bool,
        session: &crate::backend::account_session::AccountSession,
        epoch: u64,
    ) -> Result<(), AppError> {
        let client = self.connected()?;
        let scope = session
            .live()
            .ok_or_else(|| AppError::Backend("No authenticated account".into()))?;
        let jid = parse_jid(&chat_id)?;
        client
            .blocking()
            .set_in_session(scope, &jid, blocked)
            .await
            .map_err(protocol_failed)?;
        // The SQLite rows have no account-generation column. A receipt
        // cannot be atomically checked with a write to those rows; do not
        // publish a generic ChatDetailsLoaded or persist an unscoped claim.
        if client.blocking().session().as_ref() == Some(scope) {
            self.emit_feature(FeatureEvent::BlockStateChecked {
                source: BlockObservation::Mutation(epoch),
                session: session.clone(),
                chat_id,
                blocked: Some(blocked),
            });
        }
        Ok(())
    }

    pub(super) async fn check_block_in_session(
        &self,
        chat_id: ChatId,
        session: crate::backend::account_session::AccountSession,
        epoch: u64,
    ) -> Result<(), AppError> {
        let result = async {
            let client = self.connected()?;
            let jid = parse_jid(&chat_id)?;
            let scope = session
                .live()
                .ok_or_else(|| AppError::Backend("No authenticated account".into()))?;
            client
                .blocking()
                .is_blocked_in_session(scope, &jid)
                .await
                .map_err(protocol_failed)
        }
        .await;
        self.emit_feature(FeatureEvent::BlockStateChecked {
            source: BlockObservation::Read(epoch),
            session,
            chat_id,
            blocked: result.as_ref().ok().copied(),
        });
        result.map(|_| ())
    }

    pub(super) async fn emit_blocked(
        &self,
        ticket: u64,
        session: &crate::backend::account_session::AccountSession,
    ) -> Result<(), AppError> {
        match self.read_blocked(session).await {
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

    async fn read_blocked(
        &self,
        session: &crate::backend::account_session::AccountSession,
    ) -> Result<Vec<BlockedContact>, AppError> {
        let client = self.connected()?;
        let jids: Vec<String> = client
            .blocking()
            .get_blocklist_in_session(
                session
                    .live()
                    .ok_or_else(|| AppError::Backend("No authenticated account".into()))?,
            )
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
            FeatureCommand::LoadBlocked {
                ticket: 7,
                session: crate::backend::account_session::AccountSession::Fixture {
                    owner: "offline-fixture".into(),
                    generation: 1,
                },
            },
        ))));

        let events = account.drain();
        assert!(matches!(
            events.as_slice(),
            [BackendEvent::Feature(event), BackendEvent::ToastError(_)]
            if matches!(event.as_ref(), FeatureEvent::BlockedLoaded { ticket: 7, contacts: None })
        ));
    }
}

#[cfg(test)]
mod session_guard_tests {
    use super::super::session_end::tests::{linked_account, run};
    use crate::backend::account_session::AccountSession;
    use crate::model::{BackendCommand, BackendEvent, ChatId};
    use std::sync::Arc;

    #[test]
    fn absent_client_cannot_cache_or_publish_a_successful_block() {
        let mut account = linked_account("unconfirmed-block-write");
        let jid = ChatId::from("15550100001@s.whatsapp.net");
        account.drain();
        account
            .ctx
            .store
            .update_chat_blocked(&jid, false)
            .expect("legacy cache seed");
        assert!(
            !account
                .ctx
                .store
                .load_chat_details(&jid)
                .unwrap()
                .unwrap()
                .is_blocked
        );
        let scope = AccountSession::Fixture {
            owner: Arc::from("test-owner"),
            generation: 1,
        };
        run(account.ctx.handle_command(BackendCommand::ToggleBlock {
            epoch: 1,
            session: scope,
            chat_id: jid.clone(),
            blocked: true,
        }));
        assert!(
            !account
                .ctx
                .store
                .load_chat_details(&jid)
                .unwrap()
                .unwrap()
                .is_blocked
        );
        let events = account.drain();
        assert!(
            events
                .iter()
                .any(|e| matches!(e, BackendEvent::ToastError(_)))
        );
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, BackendEvent::ChatDetailsLoaded(_)))
        );
    }
}
