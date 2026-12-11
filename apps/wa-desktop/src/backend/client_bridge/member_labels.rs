use super::BridgeContext;
use super::dispatch::parse_jid;
use crate::backend::api::{GroupEvent, is_valid_member_label};
use crate::model::{AppError, ChatId};
use wacore::proto_helpers::MessageExt;
use waproto::whatsapp as wa;

/// A member tag change, which arrives as a protocol message from the member it is about.
pub(super) struct LabelChange {
    label: String,
    labelled_at: i64,
}

/// `None` for any other message, and for a tag WhatsApp Web would drop.
pub(super) fn member_label_change(message: &wa::Message) -> Option<LabelChange> {
    let protocol = message.get_base_message().protocol_message.as_option()?;
    if protocol.r#type != Some(wa::message::protocol_message::Type::GroupMemberLabelChange) {
        return None;
    }
    let member_label = protocol.member_label.as_option()?;
    let label = member_label.label.clone().unwrap_or_default();
    let labelled_at = member_label.label_timestamp?;
    (label.is_empty() || is_valid_member_label(&label))
        .then_some(LabelChange { label, labelled_at })
}

impl BridgeContext {
    pub(super) async fn apply_member_label(
        &self,
        chat_id: &ChatId,
        member: String,
        change: LabelChange,
    ) {
        match self
            .keep_member_label(chat_id, member, change.label, change.labelled_at)
            .await
        {
            Ok(()) => self.publish_member_labels(chat_id).await,
            Err(err) => log::warn!("member tag not kept: {err}"),
        }
    }

    async fn keep_member_label(
        &self,
        chat_id: &ChatId,
        member: String,
        label: String,
        labelled_at: i64,
    ) -> Result<(), AppError> {
        let group = chat_id.clone();
        self.with_store(move |store| store.save_member_label(&group, &member, &label, labelled_at))
            .await
    }

    pub(super) async fn publish_member_labels(&self, chat_id: &ChatId) {
        let group = chat_id.clone();
        match self
            .with_store(move |store| store.member_labels(&group))
            .await
        {
            Ok(labels) => self.emit_group(GroupEvent::MemberLabels {
                chat_id: chat_id.clone(),
                labels,
            }),
            Err(err) => log::warn!("member tags not loaded: {err}"),
        }
    }

    pub(super) async fn set_member_label(&self, chat_id: ChatId, member: ChatId, label: String) {
        let deleted = label.is_empty();
        let applied = self.send_member_label(&chat_id, &label).await;
        if applied {
            let (group, sent_at) = (chat_id.clone(), wacore::time::now_secs());
            if let Err(err) = self
                .with_store(move |store| {
                    store.save_own_member_label(&group, member.as_str(), &label, sent_at)
                })
                .await
            {
                log::warn!("own member tag not kept: {err}");
            }
            self.publish_member_labels(&chat_id).await;
        }
        self.emit_group(GroupEvent::MemberLabelAnswered { deleted, applied });
    }

    async fn send_member_label(&self, chat_id: &ChatId, label: &str) -> bool {
        let (Ok(client), Ok(group)) = (self.connected(), parse_jid(chat_id)) else {
            return false;
        };
        match client.groups().update_member_label(group, label).await {
            Ok(()) => true,
            Err(err) => {
                log::warn!("member tag not sent: {err}");
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wacore::send::build_member_label_message;

    #[test]
    fn tag_changes_are_read_from_their_protocol_message() {
        let read = |label: &str| {
            member_label_change(&build_member_label_message(label.to_string(), 7))
                .map(|change| (change.label, change.labelled_at))
        };

        assert_eq!(read("Treasurer"), Some(("Treasurer".to_string(), 7)));
        assert_eq!(read(""), Some((String::new(), 7)));
        assert_eq!(read("see@me"), None);
        assert!(member_label_change(&wa::Message::default()).is_none());
    }
}
