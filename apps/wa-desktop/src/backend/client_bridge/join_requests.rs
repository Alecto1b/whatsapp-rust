use super::BridgeContext;
use super::dispatch::{parse_jid, protocol_failed};
use crate::backend::api::{GroupEvent, JoinRequest, JoinRequestError};
use crate::model::{AppError, ChatId};
use std::sync::Arc;
use wacore_binary::Jid;
use whatsapp_rust::{GroupError, IqError, MembershipRequest, ParticipantChangeResponse};

fn refusal(error: GroupError) -> JoinRequestError {
    log::warn!("join request not answered: {error}");
    match error {
        GroupError::Iq(IqError::ServerError { code, .. }) => JoinRequestError::Group(code),
        _ => JoinRequestError::Unknown,
    }
}

fn person_outcome(responses: &[ParticipantChangeResponse]) -> Result<(), JoinRequestError> {
    let Some(response) = responses.first() else {
        return Err(JoinRequestError::Unknown);
    };
    match &response.error {
        None => Ok(()),
        Some(code) => Err(code
            .parse()
            .map_or(JoinRequestError::Unknown, JoinRequestError::Person)),
    }
}

impl BridgeContext {
    pub(super) async fn publish_join_requests(&self, group: &Jid, chat_id: &ChatId) {
        let requests = self
            .join_requests(group)
            .await
            .map_err(|err| err.to_string());
        self.emit_group(GroupEvent::JoinRequestsLoaded {
            chat_id: chat_id.clone(),
            requests,
        });
    }

    async fn join_requests(&self, group: &Jid) -> Result<Vec<JoinRequest>, AppError> {
        let pending: Vec<MembershipRequest> = self
            .connected()?
            .groups()
            .get_membership_requests(group.clone())
            .await
            .map_err(protocol_failed)?;
        let hidden = pending
            .iter()
            .filter(|request| request.jid.is_lid())
            .map(|request| request.jid.to_non_ad_string())
            .collect();
        self.learn_numbers_of(hidden).await?;
        let jids: Vec<String> = pending
            .iter()
            .map(|request| request.jid.to_non_ad_string())
            .collect();
        let asked = jids.clone();
        let names = self
            .with_store(move |store| store.name_people(&asked))
            .await?;
        Ok(pending
            .iter()
            .zip(jids)
            .zip(names)
            .map(|((request, jid), (name, push_name))| JoinRequest {
                member: ChatId::new(jid),
                name: Arc::from(name),
                push_name: push_name.map(Arc::from),
                requested_at: request.request_time.and_then(|at| i64::try_from(at).ok()),
            })
            .collect())
    }

    pub(super) async fn answer_join_request(&self, chat_id: ChatId, member: ChatId, approve: bool) {
        let result = self.write_join_answer(&chat_id, &member, approve).await;
        self.emit_group(GroupEvent::JoinRequestAnswered {
            chat_id: chat_id.clone(),
            member,
            approve,
            result,
        });
        if let Ok(group) = parse_jid(&chat_id) {
            self.refresh_group(&group, &chat_id).await;
        }
    }

    async fn write_join_answer(
        &self,
        chat_id: &ChatId,
        member: &ChatId,
        approve: bool,
    ) -> Result<(), JoinRequestError> {
        let (Ok(client), Ok(group), Ok(member)) =
            (self.connected(), parse_jid(chat_id), parse_jid(member))
        else {
            return Err(JoinRequestError::Unknown);
        };
        let groups = client.groups();
        let who = [member];
        let responses = if approve {
            groups.approve_membership_requests(group, &who).await
        } else {
            groups.reject_membership_requests(group, &who).await
        };
        person_outcome(&responses.map_err(refusal)?)
    }
}
