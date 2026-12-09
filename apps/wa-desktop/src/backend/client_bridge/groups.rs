use super::BridgeContext;
use super::dispatch::{parse_jid, protocol_failed};
use crate::backend::api::{FeatureEvent, GroupCommand, GroupEvent};
use crate::model::{AppError, ChatId};
use std::sync::Arc;
use whatsapp_rust::{GroupCreateOptions, GroupParticipantOptions};

impl BridgeContext {
    pub(super) async fn run_group(&self, command: GroupCommand) -> Result<(), AppError> {
        match command {
            GroupCommand::Create { subject, members } => {
                if let Err(err) = self.create_group(subject, members).await {
                    self.emit_group(GroupEvent::CreateFailed(err.to_string()));
                }
                Ok(())
            }
        }
    }

    fn emit_group(&self, event: GroupEvent) {
        self.emit_feature(FeatureEvent::Group(event));
    }

    async fn create_group(&self, subject: String, members: Vec<ChatId>) -> Result<(), AppError> {
        let client = self.connected()?;
        let participants = members
            .iter()
            .map(|member| parse_jid(member).map(GroupParticipantOptions::new))
            .collect::<Result<Vec<_>, _>>()?;
        let options = GroupCreateOptions::builder()
            .subject(subject.as_str())
            .participants(participants)
            .finish();
        let created = client
            .groups()
            .create_group(options)
            .await
            .map_err(protocol_failed)?;
        let group_jid = created.metadata.id;
        let chat_id = ChatId::new(group_jid.to_non_ad_string());
        self.refresh_group_metadata(&group_jid, &chat_id).await;
        self.emit_chat_upserted(&chat_id).await;
        self.emit_group(GroupEvent::Created {
            chat_id,
            subject: Arc::from(subject),
        });
        Ok(())
    }
}
