use super::BridgeContext;
use super::dispatch::{parse_jid, protocol_failed};
use crate::backend::api::{
    FeatureEvent, GroupCommand, GroupControls, GroupEvent, GroupSetting, MemberChange,
};
use crate::model::{AppError, BackendEvent, ChatId};
use std::sync::Arc;
use wacore_binary::Jid;
use whatsapp_rust::features::GroupError;
use whatsapp_rust::{
    ErrorChainExt, GroupCreateOptions, GroupDescription, GroupMetadata, GroupParticipantOptions,
    GroupSubject, MemberAddMode, MembershipApprovalMode, ParticipantChangeResponse,
    PreviousDescription,
};

/// The server answers a metadata query with 403 for a group the account is no longer in,
/// which whatsmeow also reads as `ErrNotInGroup`.
pub(super) fn refused_as_non_member(err: &GroupError) -> bool {
    err.server_rejection()
        .is_some_and(|rejection| rejection.code == NOT_A_MEMBER)
}

const NOT_A_MEMBER: u16 = 403;

/// `own` holds this account's phone and hidden addresses, either of which a participant entry may use.
pub(super) fn group_controls(meta: &GroupMetadata, own: &[Option<Jid>]) -> GroupControls {
    let is_me = |jid: &Jid| own.iter().flatten().any(|me| me.user == jid.user);
    let me = meta
        .participants
        .iter()
        .find(|p| is_me(&p.jid) || p.phone_number.as_ref().is_some_and(is_me));
    GroupControls {
        i_am_admin: me.is_some_and(|p| p.is_admin()),
        me: me.map(|p| Arc::from(p.jid.to_non_ad_string())),
        locked: meta.is_locked,
        announce: meta.is_announcement,
        approval: meta.membership_approval,
        members_can_add: meta.member_add_mode == Some(MemberAddMode::AllMemberAdd),
        community_announcements: meta.is_default_sub_group,
    }
}

impl BridgeContext {
    pub(super) async fn run_group(&self, command: GroupCommand) -> Result<(), AppError> {
        match command {
            GroupCommand::Create { subject, members } => {
                if let Err(err) = self.create_group(subject, members).await {
                    self.emit_group(GroupEvent::CreateFailed(err.to_string()));
                }
                Ok(())
            }
            GroupCommand::AddMembers { chat_id, members } => {
                self.add_members(chat_id, members).await
            }
            GroupCommand::ChangeMember {
                chat_id,
                member,
                change,
            } => self.change_member(chat_id, member, change).await,
            GroupCommand::SetSubject { chat_id, subject } => {
                self.set_subject(chat_id, subject).await
            }
            GroupCommand::SetDescription {
                chat_id,
                description,
            } => self.set_description(chat_id, description).await,
            GroupCommand::InviteLink { chat_id, reset } => self.invite_link(chat_id, reset).await,
            GroupCommand::SetSetting {
                chat_id,
                setting,
                on,
            } => self.set_setting(chat_id, setting, on).await,
            GroupCommand::SetIcon { chat_id, path } => {
                self.set_group_icon(chat_id, path).await;
                Ok(())
            }
            GroupCommand::SetMemberLabel {
                chat_id,
                member,
                label,
            } => {
                self.set_member_label(chat_id, member, label).await;
                Ok(())
            }
            GroupCommand::LoadJoinRequests { chat_id } => {
                let group = parse_jid(&chat_id)?;
                self.publish_join_requests(&chat_id, self.join_request_lookup(&group))
                    .await;
                Ok(())
            }
            GroupCommand::AnswerJoinRequest {
                chat_id,
                member,
                approve,
            } => {
                self.answer_join_request(chat_id, member, approve).await;
                Ok(())
            }
        }
    }

    async fn set_setting(
        &self,
        chat_id: ChatId,
        setting: GroupSetting,
        on: bool,
    ) -> Result<(), AppError> {
        let result = self.write_setting(&chat_id, setting, on).await;
        self.emit_group(GroupEvent::SettingAnswered {
            chat_id: chat_id.clone(),
            setting,
            on,
            applied: result.is_ok(),
        });
        if let Ok(group) = parse_jid(&chat_id) {
            self.refresh_group(&group, &chat_id).await;
        }
        result
    }

    async fn write_setting(
        &self,
        chat_id: &ChatId,
        setting: GroupSetting,
        on: bool,
    ) -> Result<(), AppError> {
        let client = self.connected()?;
        let group = parse_jid(chat_id)?;
        let groups = client.groups();
        let result = match setting {
            GroupSetting::EditInfo => groups.set_locked(&group, !on).await,
            GroupSetting::SendMessages => groups.set_announce(&group, !on).await,
            GroupSetting::AddMembers => {
                let mode = if on {
                    MemberAddMode::AllMemberAdd
                } else {
                    MemberAddMode::AdminAdd
                };
                groups.set_member_add_mode(&group, mode).await
            }
            GroupSetting::ApproveMembers => {
                let mode = if on {
                    MembershipApprovalMode::On
                } else {
                    MembershipApprovalMode::Off
                };
                groups.set_membership_approval(&group, mode).await
            }
        };
        result.map_err(protocol_failed)
    }

    pub(super) fn emit_group(&self, event: GroupEvent) {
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

    async fn add_members(&self, chat_id: ChatId, members: Vec<ChatId>) -> Result<(), AppError> {
        let client = self.connected()?;
        let group = parse_jid(&chat_id)?;
        let members = members
            .iter()
            .map(parse_jid)
            .collect::<Result<Vec<_>, _>>()?;
        let responses = client
            .groups()
            .add_participants(&group, &members)
            .await
            .map_err(protocol_failed);
        self.refresh_group(&group, &chat_id).await;
        all_applied(responses?, "Couldn't add some members")
    }

    async fn change_member(
        &self,
        chat_id: ChatId,
        member: ChatId,
        change: MemberChange,
    ) -> Result<(), AppError> {
        let client = self.connected()?;
        let group = parse_jid(&chat_id)?;
        let member = [parse_jid(&member)?];
        let groups = client.groups();
        let (responses, failure) = match change {
            MemberChange::Promote => (
                groups.promote_participants(&group, &member).await,
                "Couldn't make group admin",
            ),
            MemberChange::Demote => (
                groups.demote_participants(&group, &member).await,
                "Couldn't dismiss as admin",
            ),
            MemberChange::Remove => (
                groups.remove_participants(&group, &member).await,
                "Couldn't remove member",
            ),
        };
        self.refresh_group(&group, &chat_id).await;
        all_applied(responses.map_err(protocol_failed)?, failure)
    }

    async fn set_subject(&self, chat_id: ChatId, subject: String) -> Result<(), AppError> {
        let client = self.connected()?;
        let group = parse_jid(&chat_id)?;
        let subject =
            GroupSubject::new(subject).map_err(|err| AppError::Protocol(err.to_string()))?;
        let result = client.groups().set_subject(&group, subject).await;
        self.refresh_group(&group, &chat_id).await;
        result.map_err(protocol_failed)
    }

    async fn set_description(
        &self,
        chat_id: ChatId,
        description: Option<String>,
    ) -> Result<(), AppError> {
        let client = self.connected()?;
        let group = parse_jid(&chat_id)?;
        let description = description
            .map(GroupDescription::new)
            .transpose()
            .map_err(|err| AppError::Protocol(err.to_string()))?;
        let result = client
            .groups()
            .set_description(&group, description, PreviousDescription::Resolve)
            .await;
        self.refresh_group(&group, &chat_id).await;
        result.map_err(protocol_failed)
    }

    async fn invite_link(&self, chat_id: ChatId, reset: bool) -> Result<(), AppError> {
        let client = self.connected()?;
        let group = parse_jid(&chat_id)?;
        let link = client
            .groups()
            .get_invite_link(&group, reset)
            .await
            .map_err(protocol_failed)?;
        self.emit_group(GroupEvent::InviteLink {
            chat_id,
            link: Arc::from(link),
            reset,
        });
        Ok(())
    }

    /// Re-reads the group from the server and republishes its row and info drawer.
    pub(super) async fn refresh_group(&self, group: &Jid, chat_id: &ChatId) {
        self.refresh_group_metadata(group, chat_id).await;
        let cid = chat_id.clone();
        match self
            .with_store(move |store| store.load_chat_details(&cid))
            .await
        {
            Ok(Some(details)) => self.emit(BackendEvent::ChatDetailsLoaded(Box::new(details))),
            Ok(None) => {}
            Err(err) => log::warn!("reload group details: {err}"),
        }
        self.emit_chat_upserted(chat_id).await;
    }
}

fn all_applied(responses: Vec<ParticipantChangeResponse>, failure: &str) -> Result<(), AppError> {
    if responses.iter().any(|response| response.error.is_some()) {
        return Err(AppError::Protocol(failure.to_string()));
    }
    Ok(())
}
