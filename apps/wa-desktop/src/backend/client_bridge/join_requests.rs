use super::BridgeContext;
use super::dispatch::{off_thread, parse_jid, protocol_failed};
use super::names::learn_numbers;
use crate::backend::api::{FeatureEvent, GroupEvent, JoinRequest, JoinRequestError};
use crate::backend::store::{Requester, UiCacheStore};
use crate::model::{AppError, BackendEvent, ChatId};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::task::JoinHandle;
use wacore_binary::Jid;
use whatsapp_rust::{
    Client, GroupError, IdentifiedMembershipRequest, IqError, ParticipantChangeResponse,
};

/// Request lists loading in the background, at most one per group.
#[derive(Default)]
pub(super) struct RequestLookups(Mutex<HashMap<ChatId, JoinHandle<()>>>);

impl RequestLookups {
    fn locked(&self) -> MutexGuard<'_, HashMap<ChatId, JoinHandle<()>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn replace(&self, chat_id: ChatId, lookup: impl Future<Output = ()> + Send + 'static) {
        self.cancel(&chat_id).await;
        self.locked().insert(chat_id, tokio::spawn(lookup));
    }

    /// Once this returns, the group's older lookup can no longer publish its list.
    pub(super) async fn cancel(&self, chat_id: &ChatId) {
        let running = self.locked().remove(chat_id);
        if let Some(lookup) = running {
            stop(lookup).await;
        }
    }

    pub(super) async fn stop_all(&self) {
        let running = std::mem::take(&mut *self.locked());
        futures::future::join_all(running.into_values().map(stop)).await;
    }
}

async fn stop(lookup: JoinHandle<()>) {
    lookup.abort();
    // Cancellation is the expected outcome, so the join error says nothing.
    let _ = lookup.await;
}

fn requester(pending: &IdentifiedMembershipRequest) -> Requester {
    let jid = &pending.request.jid;
    Requester {
        jid: jid.to_non_ad_string(),
        number: pending
            .phone_number
            .as_ref()
            .filter(|number| jid.is_lid() && number.is_pn())
            .map(Jid::to_non_ad_string),
        username: pending.username.clone(),
    }
}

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

async fn pending_requests(
    client: Arc<Client>,
    store: UiCacheStore,
    group: Jid,
) -> Result<Vec<JoinRequest>, AppError> {
    let pending: Vec<IdentifiedMembershipRequest> = client
        .groups()
        .get_identified_membership_requests(group)
        .await
        .map_err(protocol_failed)?;
    let asked: Vec<Requester> = pending.iter().map(requester).collect();
    let hidden = pending
        .iter()
        .filter(|pending| pending.request.jid.is_lid() && pending.phone_number.is_none())
        .map(|pending| pending.request.jid.to_non_ad_string())
        .collect();
    learn_numbers(Arc::clone(&client), store.clone(), hidden).await?;
    let names = off_thread(move || store.name_requesters(&asked)).await?;
    Ok(pending
        .iter()
        .zip(names)
        .map(|(pending, (name, push_name))| JoinRequest {
            member: ChatId::new(pending.request.jid.to_non_ad_string()),
            name: Arc::from(name),
            push_name: push_name.map(Arc::from),
            requested_at: pending
                .request
                .request_time
                .and_then(|at| i64::try_from(at).ok()),
        })
        .collect())
}

impl BridgeContext {
    pub(super) fn join_request_lookup(
        &self,
        group: &Jid,
    ) -> impl Future<Output = Result<Vec<JoinRequest>, AppError>> + Send + use<> {
        let (client, store, group) = (self.connected(), self.store.clone(), group.clone());
        async move { pending_requests(client?, store, group).await }
    }

    /// Publishes the list when it arrives, without waiting for it here.
    pub(super) async fn publish_join_requests(
        &self,
        chat_id: &ChatId,
        lookup: impl Future<Output = Result<Vec<JoinRequest>, AppError>> + Send + 'static,
    ) {
        let (events, key) = (self.evt_tx.clone(), chat_id.clone());
        let publish = async move {
            let event = GroupEvent::JoinRequestsLoaded {
                chat_id: key,
                requests: lookup.await.map_err(|err| err.to_string()),
            };
            let event = BackendEvent::Feature(Box::new(FeatureEvent::Group(event)));
            if let Err(err) = events.try_send(event) {
                log::warn!("backend event queue full/closed: {err}");
            }
        };
        self.request_lookups.replace(chat_id.clone(), publish).await;
    }

    pub(super) async fn answer_join_request(&self, chat_id: ChatId, member: ChatId, approve: bool) {
        let result = self.write_join_answer(&chat_id, &member, approve).await;
        // A list read before this answer would show the person as pending again.
        self.request_lookups.cancel(&chat_id).await;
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

#[cfg(test)]
#[path = "join_requests_tests.rs"]
mod tests;
