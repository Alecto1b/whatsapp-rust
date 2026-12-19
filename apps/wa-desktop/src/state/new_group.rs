use super::demo_seed::DEMO_SELF_JID;
use super::group_info::checked_group_subject;
use super::groups::{MemberPicker, NewGroup, NewGroupStep, PickedMember};
use super::open_chat::unlisted_chat;
use super::{AppState, Message, sort_chats};
use crate::backend::api::{FeatureCommand, GroupCommand};
use crate::model::{ChatDetails, ChatId, GroupParticipantInfo, avatar_color_index_for};
use iced::Task;
use std::sync::Arc;

impl AppState {
    pub(super) fn start_new_group(&mut self) {
        self.groups.new_group = Some(NewGroup {
            step: NewGroupStep::Members,
            picker: MemberPicker::default(),
            subject: String::new(),
            creating: false,
        });
    }

    pub(super) fn new_group_next(&mut self) {
        if let Some(draft) = &mut self.groups.new_group
            && !draft.picker.picked.is_empty()
        {
            draft.step = NewGroupStep::Subject;
        }
    }

    pub(super) fn new_group_back(&mut self) {
        match self.groups.new_group.as_ref().map(|draft| draft.step) {
            Some(NewGroupStep::Subject) => {
                if let Some(draft) = &mut self.groups.new_group {
                    draft.step = NewGroupStep::Members;
                }
            }
            Some(NewGroupStep::Members) | None => self.groups.new_group = None,
        }
    }

    pub(super) fn create_group(&mut self) -> Task<Message> {
        let Some(draft) = &mut self.groups.new_group else {
            return Task::none();
        };
        if draft.creating || draft.picker.picked.is_empty() {
            return Task::none();
        }
        let Ok(subject) = checked_group_subject(&draft.subject) else {
            return Task::none();
        };
        let subject = subject.into_string();
        let members = draft.picker.picked.clone();
        if self.demo_store.is_some() {
            return self.create_demo_group(Arc::from(subject), members);
        }
        draft.creating = true;
        self.send_feature(FeatureCommand::Group(GroupCommand::Create {
            subject,
            members: members.into_iter().map(|member| member.id).collect(),
        }));
        Task::none()
    }

    pub(super) fn group_created(&mut self, chat_id: ChatId, subject: Arc<str>) -> Task<Message> {
        if self.groups.new_group.take().is_none() {
            return Task::none();
        }
        if !self.chats.iter().any(|chat| chat.id == chat_id) {
            self.chats.insert(
                0,
                crate::model::ChatSummary {
                    is_group: true,
                    last_message_ts: wacore::time::now_secs(),
                    ..unlisted_chat(chat_id.clone(), subject)
                },
            );
        }
        self.update(Message::SelectChat(chat_id))
    }

    fn create_demo_group(
        &mut self,
        subject: Arc<str>,
        members: Vec<PickedMember>,
    ) -> Task<Message> {
        let Some(store) = self.demo_store.as_mut() else {
            return Task::none();
        };
        store.next_msg_seq = store.next_msg_seq.saturating_add(1);
        let chat_id = ChatId::new(format!("120363{:012}@g.us", store.next_msg_seq));
        let me = GroupParticipantInfo {
            jid: Arc::from(DEMO_SELF_JID),
            display_name: Arc::from("You"),
            phone_display: None,
            is_admin: true,
            is_super_admin: true,
            avatar_color_idx: avatar_color_index_for(DEMO_SELF_JID),
        };
        let participants: Vec<GroupParticipantInfo> = std::iter::once(me)
            .chain(members.into_iter().map(|member| GroupParticipantInfo {
                avatar_color_idx: avatar_color_index_for(member.id.as_str()),
                jid: Arc::from(member.id.as_str()),
                display_name: member.name,
                phone_display: None,
                is_admin: false,
                is_super_admin: false,
            }))
            .collect();
        store.details_by_chat.insert(
            chat_id.clone(),
            ChatDetails {
                chat_id: chat_id.clone(),
                title: Arc::clone(&subject),
                subtitle: format!("Group · {} participants", participants.len()),
                about_or_description: None,
                is_group: true,
                is_blocked: false,
                is_muted: false,
                is_archived: false,
                is_pinned: false,
                ephemeral_secs: None,
                starred_count: 0,
                participants,
                shared_media_thumbs: Vec::new(),
                shared_media_count: 0,
                can_change_settings: true,
            },
        );
        self.chats.push(crate::model::ChatSummary {
            is_group: true,
            last_message_ts: wacore::time::now_secs(),
            ..unlisted_chat(chat_id.clone(), Arc::clone(&subject))
        });
        self.push_demo_notice(&chat_id, format!("You created group \"{subject}\""));
        sort_chats(&mut self.chats);
        self.group_created(chat_id, subject)
    }
}
