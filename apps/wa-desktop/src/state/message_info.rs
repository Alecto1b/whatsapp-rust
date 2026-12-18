//! Message info for one of our messages, after `WAWebContactMsgInfoDrawer`
//! and `WAWebGroupMsgInfoDrawer`.

use super::AppState;
use crate::backend::api::{FeatureCommand, MessageInfo};
use crate::model::{
    ChatId, MediaKind, MessageContent, ReceiptStatus, RecipientReceipt, RightDrawerMode, UiMessage,
};
use std::sync::Arc;

pub const LOAD_FAILED: &str = "Couldn't display message info. Try again later.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InfoState {
    Loading,
    Ready(MessageInfo),
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenMessageInfo {
    pub chat_id: ChatId,
    pub message_id: Arc<str>,
    pub info: InfoState,
}

/// One section of a group's message info: who reached a step and how many have not yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoSection<'a> {
    pub step: ReceiptStatus,
    pub people: Vec<(&'a ChatId, Option<i64>)>,
    pub remaining: u32,
}

/// Each person sits in the furthest step they reached, as in WA Web.
pub fn group_sections(info: &MessageInfo, playable: bool) -> Vec<InfoSection<'_>> {
    let steps: &[ReceiptStatus] = if playable {
        &[
            ReceiptStatus::Played,
            ReceiptStatus::Read,
            ReceiptStatus::Delivered,
        ]
    } else {
        &[ReceiptStatus::Read, ReceiptStatus::Delivered]
    };
    let furthest =
        |receipt: &RecipientReceipt| steps.iter().copied().find(|step| receipt.reached(*step));
    let members = info.members.unwrap_or(0);
    steps
        .iter()
        .map(|step| {
            let people: Vec<(&ChatId, Option<i64>)> = info
                .receipts
                .iter()
                .filter(|receipt| furthest(receipt) == Some(*step))
                .map(|receipt| (&receipt.recipient, time_of(receipt, *step)))
                .collect();
            let reached = info
                .receipts
                .iter()
                .filter(|receipt| receipt.reached(*step))
                .count();
            InfoSection {
                step: *step,
                people,
                remaining: members.saturating_sub(u32::try_from(reached).unwrap_or(u32::MAX)),
            }
        })
        .filter(|section| !section.people.is_empty() || section.remaining > 0)
        .collect()
}

pub fn time_of(receipt: &RecipientReceipt, step: ReceiptStatus) -> Option<i64> {
    match step {
        ReceiptStatus::Played => receipt.played_at,
        ReceiptStatus::Read => receipt.read_at,
        ReceiptStatus::Delivered => receipt.delivered_at,
        ReceiptStatus::Pending | ReceiptStatus::Sent | ReceiptStatus::Failed => None,
    }
}

/// Voice messages report when they were played, so "Read" becomes "Seen".
pub fn is_playable(message: &UiMessage) -> bool {
    matches!(
        &message.content,
        MessageContent::Media { attachment, .. } if attachment.kind == MediaKind::VoiceNote
    )
}

pub fn can_open_info(message: &UiMessage) -> bool {
    message.from_me
        && !matches!(message.content, MessageContent::Revoked)
        && !matches!(
            message.receipt,
            ReceiptStatus::Pending | ReceiptStatus::Failed
        )
}

impl AppState {
    pub fn open_message_info(&self) -> Option<(&OpenMessageInfo, Option<&UiMessage>)> {
        let open = self.message_info.as_ref()?;
        let shown = self.right_drawer == RightDrawerMode::MessageInfo
            && self.active_chat_id.as_ref() == Some(&open.chat_id);
        shown.then(|| {
            let message = self
                .messages
                .iter()
                .find(|message| message.id == open.message_id);
            (open, message)
        })
    }

    pub(super) fn show_message_info(&mut self, message_id: Arc<str>) {
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        let Some(message) = self.messages.iter().find(|m| m.id == message_id) else {
            return;
        };
        if !can_open_info(message) {
            return;
        }
        let demo = self.demo_store.is_some().then(|| self.demo_info(message));
        self.message_info = Some(OpenMessageInfo {
            chat_id: chat_id.clone(),
            message_id: Arc::clone(&message_id),
            info: InfoState::Loading,
        });
        self.right_drawer = RightDrawerMode::MessageInfo;
        match demo {
            Some(info) => self.message_info_loaded(&chat_id, &message_id, Ok(info)),
            None => self.send_feature(FeatureCommand::LoadMessageInfo {
                chat_id,
                message_id,
            }),
        }
    }

    pub(super) fn message_info_loaded(
        &mut self,
        chat_id: &ChatId,
        message_id: &str,
        info: Result<MessageInfo, String>,
    ) {
        let Some(open) = self.message_info.as_mut() else {
            return;
        };
        if self.right_drawer != RightDrawerMode::MessageInfo
            || self.active_chat_id.as_ref() != Some(chat_id)
            || &open.chat_id != chat_id
            || open.message_id.as_ref() != message_id
        {
            return;
        }
        open.info = match info {
            Ok(info) => InfoState::Ready(info),
            Err(error) => {
                log::warn!("message info: {error}");
                self.toast_error = Some(LOAD_FAILED.to_string());
                InfoState::Failed
            }
        };
    }

    /// A new receipt for the message on screen reloads its info.
    pub(super) fn receipt_recorded(&mut self, chat_id: ChatId, message_id: Arc<str>) {
        let showing = self
            .open_message_info()
            .is_some_and(|(open, _)| open.chat_id == chat_id && open.message_id == message_id);
        if showing {
            self.send_feature(FeatureCommand::LoadMessageInfo {
                chat_id,
                message_id,
            });
        }
    }

    /// Demo chats keep no receipts, so their info follows the message's ticks.
    fn demo_info(&self, message: &UiMessage) -> MessageInfo {
        let at = message.timestamp;
        let receipt = |recipient: ChatId, step: ReceiptStatus| RecipientReceipt {
            recipient,
            delivered_at: Some(at + 4),
            read_at: matches!(step, ReceiptStatus::Read | ReceiptStatus::Played).then_some(at + 95),
            played_at: (step == ReceiptStatus::Played).then_some(at + 130),
        };
        if !message.chat_id.is_group() {
            let receipts = match message.receipt {
                ReceiptStatus::Delivered | ReceiptStatus::Read | ReceiptStatus::Played => {
                    vec![receipt(message.chat_id.clone(), message.receipt)]
                }
                _ => Vec::new(),
            };
            return MessageInfo {
                receipts,
                members: None,
            };
        }
        let (own, _) = self.self_sender();
        let details = self.active_details.as_ref().or_else(|| {
            self.demo_store
                .as_ref()
                .and_then(|store| store.details_by_chat.get(&message.chat_id))
        });
        let members: Vec<ChatId> = details
            .iter()
            .flat_map(|details| details.participants.iter())
            .filter(|member| member.jid != own)
            .map(|member| ChatId::from(member.jid.as_ref()))
            .collect();
        let receipts = members
            .iter()
            .enumerate()
            .map(|(index, member)| {
                let reached = if message.receipt == ReceiptStatus::Read || index % 2 == 0 {
                    ReceiptStatus::Read
                } else {
                    ReceiptStatus::Delivered
                };
                receipt(member.clone(), reached)
            })
            .collect();
        MessageInfo {
            receipts,
            members: u32::try_from(members.len()).ok(),
        }
    }
}

#[cfg(test)]
#[path = "message_info_tests.rs"]
mod tests;
