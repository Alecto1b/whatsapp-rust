//! WhatsApp Web's Pending requests drawer: who asked to join a group and what an admin answered.

use super::AppState;
use crate::backend::api::{
    FeatureCommand, GroupCommand, GroupControls, JoinRequest, JoinRequestError,
};
use crate::model::{BackendCommand, ChatDetails, ChatId, RightDrawerMode};
use std::cmp::Reverse;

const FAILED: &str = "Something went wrong. Please try again later.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestState {
    Pending,
    Answering,
    Approved,
    Rejected,
    Failed,
}

impl RequestState {
    /// Whether the person still waits to join, as far as this app knows.
    const fn is_waiting(self) -> bool {
        matches!(self, Self::Pending | Self::Answering)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestRow {
    pub request: JoinRequest,
    pub state: RequestState,
}

/// What a refusal leaves on the row, what it says, and whether the drawer can stay.
fn refusal(error: JoinRequestError, name: &str) -> (RequestState, String, bool) {
    use JoinRequestError::{Group, Person, Unknown};
    use RequestState::{Approved, Failed, Pending};
    let (state, notice, closes) = match error {
        Person(400) => {
            return (Failed, format!("{name} is no longer on WhatsApp."), false);
        }
        Person(409) => {
            return (
                Approved,
                format!("{name} has already been added to the group."),
                false,
            );
        }
        Person(404) | Group(400) => (Failed, "Request no longer exists.", false),
        Person(500) => (
            Pending,
            "This group is full. To create space for new members, you can reject pending requests to join this group or remove existing members.",
            false,
        ),
        Person(_) => (Failed, FAILED, false),
        Group(401) => (
            Pending,
            "You're no longer a group admin. Only group admins can review requests to join.",
            true,
        ),
        Group(404) => (Failed, "Group has been deleted.", true),
        Group(412) => (
            Pending,
            "This member can't be added because the community is full.",
            false,
        ),
        Group(423) => (Pending, "Group has been suspended.", true),
        Group(429) => (Pending, "Please try again later.", false),
        Group(_) | Unknown => (Pending, FAILED, false),
    };
    (state, notice.to_string(), closes)
}

impl AppState {
    pub fn join_requests(&self, chat_id: &ChatId) -> &[RequestRow] {
        self.groups.requests.get(chat_id).map_or(&[], Vec::as_slice)
    }

    /// The count on the Pending requests row. Only admins see it, while approval is on.
    pub fn pending_request_count(&self, details: &ChatDetails) -> usize {
        let controls = self.group_controls(details);
        if !controls.reviews_joiners() {
            return 0;
        }
        self.join_requests(&details.chat_id)
            .iter()
            .filter(|row| row.state.is_waiting())
            .count()
    }

    pub(super) fn join_answer_pending(&self) -> bool {
        self.groups
            .requests
            .values()
            .flatten()
            .any(|row| row.state == RequestState::Answering)
    }

    fn reviewing(&self, chat_id: &ChatId) -> bool {
        self.right_drawer == RightDrawerMode::GroupRequests
            && self.active_chat_id.as_ref() == Some(chat_id)
    }

    pub(super) fn open_join_requests(&mut self) {
        let Some(details) = self.active_group_details() else {
            return;
        };
        if !self.group_controls(details).reviews_joiners() {
            return;
        }
        let chat_id = details.chat_id.clone();
        if let Some(rows) = self.groups.requests.get_mut(&chat_id) {
            rows.retain(|row| matches!(row.state, RequestState::Pending | RequestState::Answering));
        }
        self.right_drawer = RightDrawerMode::GroupRequests;
        if self.demo_store.is_none() {
            self.send_feature(FeatureCommand::Group(GroupCommand::LoadJoinRequests {
                chat_id,
            }));
        }
    }

    /// A fresh list. Rows still being answered stay, and so do the answered ones on screen.
    pub(super) fn join_requests_loaded(
        &mut self,
        chat_id: ChatId,
        result: Result<Vec<JoinRequest>, String>,
    ) {
        if !self
            .groups
            .controls
            .get(&chat_id)
            .is_some_and(GroupControls::reviews_joiners)
        {
            return;
        }
        let requests = match result {
            Ok(requests) => requests,
            Err(error) => {
                log::warn!("join requests not loaded: {error}");
                if self.reviewing(&chat_id) {
                    self.toast_error = Some(FAILED.to_string());
                }
                return;
            }
        };
        let reviewing = self.reviewing(&chat_id);
        let known = self.join_requests(&chat_id);
        let kept = known.iter().filter(|row| {
            let listed = requests
                .iter()
                .any(|request| request.member == row.request.member);
            let stays = match row.state {
                RequestState::Answering => true,
                RequestState::Pending => false,
                RequestState::Approved | RequestState::Rejected | RequestState::Failed => reviewing,
            };
            !listed && stays
        });
        let listed = requests.iter().map(|request| {
            let answering = known.iter().any(|row| {
                row.request.member == request.member && row.state == RequestState::Answering
            });
            RequestRow {
                request: request.clone(),
                state: if answering {
                    RequestState::Answering
                } else {
                    RequestState::Pending
                },
            }
        });
        let mut rows: Vec<RequestRow> = listed.chain(kept.cloned()).collect();
        rows.sort_by_key(|row| Reverse(row.request.requested_at));
        self.ask_photos(rows.iter().map(|row| row.request.member.as_str()));
        self.groups.requests.insert(chat_id, rows);
    }

    fn request_row(&mut self, chat_id: &ChatId, member: &ChatId) -> Option<&mut RequestRow> {
        self.groups
            .requests
            .get_mut(chat_id)?
            .iter_mut()
            .find(|row| &row.request.member == member)
    }

    pub(super) fn answer_join_request(&mut self, member: ChatId, approve: bool) {
        let Some(details) = self.active_group_details() else {
            return;
        };
        if !self.group_controls(details).reviews_joiners() {
            return;
        }
        let chat_id = details.chat_id.clone();
        if self
            .request_row(&chat_id, &member)
            .is_none_or(|row| row.state != RequestState::Pending)
        {
            return;
        }
        let command = BackendCommand::Feature(Box::new(FeatureCommand::Group(
            GroupCommand::AnswerJoinRequest {
                chat_id: chat_id.clone(),
                member: member.clone(),
                approve,
            },
        )));
        if !self
            .backend
            .as_ref()
            .is_some_and(|backend| backend.try_send(command))
        {
            self.toast_error = Some(FAILED.to_string());
            return;
        }
        if let Some(row) = self.request_row(&chat_id, &member) {
            row.state = RequestState::Answering;
        }
    }

    /// An answer for a row that is gone, such as after losing admin rights, is dropped.
    pub(super) fn join_request_answered(
        &mut self,
        chat_id: ChatId,
        member: ChatId,
        approve: bool,
        result: Result<(), JoinRequestError>,
    ) {
        let reviewing = self.reviewing(&chat_id);
        let Some(row) = self
            .request_row(&chat_id, &member)
            .filter(|row| row.state == RequestState::Answering)
        else {
            return;
        };
        let (state, notice, closes) = match result {
            Ok(()) if approve => (RequestState::Approved, None, false),
            Ok(()) => (RequestState::Rejected, None, false),
            Err(error) => {
                let (state, notice, closes) = refusal(error, &row.request.name);
                (state, Some(notice), closes)
            }
        };
        row.state = state;
        if let Some(notice) = notice {
            self.toast_error = Some(notice);
        }
        if closes && reviewing {
            self.right_drawer = RightDrawerMode::ChatInfo;
        }
    }

    /// Losing the right to review drops the list and closes the drawer showing it.
    pub(super) fn forget_join_requests(&mut self, chat_id: &ChatId) {
        self.groups.requests.remove(chat_id);
        if self.reviewing(chat_id) {
            self.right_drawer = RightDrawerMode::ChatInfo;
        }
    }
}

#[cfg(test)]
#[path = "group_requests_tests.rs"]
mod tests;
