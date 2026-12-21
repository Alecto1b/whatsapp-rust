use super::chats::ContactForm;
use super::{AppState, COMPOSER_ID, Message};
use crate::backend::api::{
    ContactCard, EventRequest, FeatureCommand, MAX_POLL_OPTIONS, PollRequest, StickerItem,
};
use crate::backend::media_prep::{STICKER_DIM, prepare_sticker};
use crate::backend::outbound::{
    apply_own_vote, contacts_label, event_label, new_poll_content, poll_content, toggle_selection,
    validate_poll,
};
use crate::backend::store::{received_sticker_item, sticker_id};
use crate::model::{
    AppError, ChatId, MediaAttachment, MediaDownloadState, MediaKind, MessageContent, Popup, SendAs,
};
use chrono::{Local, NaiveDate, NaiveTime, TimeZone};
use iced::Task;
use iced::widget::Id;
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod poll_focus;
mod poll_order;
pub(crate) use poll_focus::PollFieldFocus;
pub use poll_order::PollMove;
pub(crate) use poll_order::poll_option_id;

pub const POLL_QUESTION_ID: &str = "poll-question";
pub const EVENT_NAME_ID: &str = "event-name";
pub const CONTACT_SEARCH_ID: &str = "contact-picker-search";
const MAX_EVENT_DESCRIPTION_CHARS: usize = 2_048;
const EVENT_DESCRIPTION_LIMIT_ERROR: &str = "Event descriptions can have up to 2,048 characters";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExpressionTab {
    #[default]
    Emoji,
    Sticker,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollDraft {
    pub(crate) focus_viewport: Id,
    pub chat_id: ChatId,
    pub question: String,
    pub options: Vec<String>,
    pub allow_multiple: bool,
}

impl PollDraft {
    pub fn request(&self) -> PollRequest {
        PollRequest {
            question: self.question.clone(),
            options: self.options.clone(),
            allow_multiple: self.allow_multiple,
        }
    }

    pub fn can_submit(&self) -> bool {
        validate_poll(&self.request()).is_ok()
    }
}

/// `date` is `YYYY-MM-DD` and `time` is `HH:MM`, both in local time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventDraft {
    pub chat_id: ChatId,
    pub name: String,
    pub description: String,
    pub location: String,
    pub date: String,
    pub time: String,
    pub end_date: String,
    pub end_time: String,
}

impl EventDraft {
    pub fn request(&self, now_secs: i64) -> Result<EventRequest, AppError> {
        let invalid = |reason: &str| AppError::Send(reason.to_string());
        let name = self.name.trim();
        if name.is_empty() {
            return Err(invalid("Give the event a name"));
        }
        let date = NaiveDate::parse_from_str(self.date.trim(), "%Y-%m-%d")
            .map_err(|_| invalid("Enter the date as YYYY-MM-DD"))?;
        let time = NaiveTime::parse_from_str(self.time.trim(), "%H:%M")
            .map_err(|_| invalid("Enter the time as HH:MM"))?;
        let start_ts = Local
            .from_local_datetime(&date.and_time(time))
            .earliest()
            .ok_or_else(|| invalid("That time does not exist on this date"))?
            .timestamp();
        if start_ts <= now_secs {
            return Err(invalid("The event has to start in the future"));
        }
        let end_ts = match (self.end_date.trim(), self.end_time.trim()) {
            ("", "") => None,
            ("", _) | (_, "") => {
                return Err(invalid("Enter both the end date and time, or clear both"));
            }
            (date, time) => {
                let date = NaiveDate::parse_from_str(date, "%Y-%m-%d")
                    .map_err(|_| invalid("Enter the end date as YYYY-MM-DD"))?;
                let time = NaiveTime::parse_from_str(time, "%H:%M")
                    .map_err(|_| invalid("Enter the end time as HH:MM"))?;
                let end = Local
                    .from_local_datetime(&date.and_time(time))
                    .earliest()
                    .ok_or_else(|| invalid("That end time does not exist on this date"))?
                    .timestamp();
                if end <= start_ts {
                    return Err(invalid("The event must end after it starts"));
                }
                Some(end)
            }
        };
        let description = self.description.trim();
        // Like other local composer limits, count Unicode scalar values.
        if description
            .chars()
            .nth(MAX_EVENT_DESCRIPTION_CHARS)
            .is_some()
        {
            return Err(invalid(EVENT_DESCRIPTION_LIMIT_ERROR));
        }
        let present = |value: &str| (!value.is_empty()).then(|| value.to_string());
        Ok(EventRequest {
            name: name.to_string(),
            description: present(description),
            location: present(self.location.trim()),
            start_ts,
            end_ts,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactPicker {
    pub demo_stage: Option<DemoContactStage>,
    pub chat_id: ChatId,
    pub selected: Vec<ChatId>,
    pub query: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DemoContactStage {
    Pick(Id),
    Review {
        ticket: Id,
        destination: Arc<str>,
        cards: Vec<(ChatId, ContactCard)>,
    },
}

#[derive(Debug, Default)]
pub struct Drafts {
    pub poll: Option<PollDraft>,
    pub event: Option<EventDraft>,
    pub contacts: Option<ContactPicker>,
    pub contact_form: Option<ContactForm>,
}

#[derive(Debug, Clone)]
pub enum ComposeAction {
    OpenPoll,
    PollQuestionChanged(String),
    PollOptionChanged(usize, String),
    AddPollOption,
    RemovePollOption(usize),
    MovePollOption {
        viewport: Id,
        index: usize,
        direction: PollMove,
    },
    TogglePollMultiple,
    SubmitPoll,
    VotePoll {
        message_id: Arc<str>,
        option_index: usize,
    },
    OpenEvent,
    EventNameChanged(String),
    EventDescriptionChanged(String),
    EventLocationChanged(String),
    EventDateChanged(String),
    EventTimeChanged(String),
    EventEndDateChanged(String),
    EventEndTimeChanged(String),
    SubmitEvent,
    OpenContactPicker,
    ContactQueryChanged(String),
    ToggleContact(ChatId),
    SendContacts,
    ReviewDemoContacts(Id),
    BackFromDemoContactReview(Id),
    ConfirmDemoContacts(Id),
    PickAudio,
    RetryMediaSend(Arc<str>),
    PickSticker,
    StickerPicked(ChatId, Option<PathBuf>),
    ShowExpressions(ExpressionTab),
    LoadStickers,
    SendSticker(Arc<str>),
    ResendSticker(Arc<str>),
    Cancel,
}

async fn pick_file(title: &'static str, extensions: &'static [&'static str]) -> Option<PathBuf> {
    rfd::AsyncFileDialog::new()
        .set_title(title)
        .add_filter(title, extensions)
        .pick_file()
        .await
        .map(|file| file.path().to_path_buf())
}

fn local_sticker(cache_dir: &Path, source: &Path) -> Result<StickerItem, AppError> {
    let prepared = prepare_sticker(source)?;
    let stem = format!("local-{}", wacore::time::now_millis());
    let dir = cache_dir.join("stickers");
    let path = dir.join(format!("{stem}.webp"));
    std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(&path, &prepared.webp))
        .map_err(|e| AppError::Io(format!("save sticker: {e}")))?;
    Ok(StickerItem {
        id: sticker_id(stem.as_bytes()),
        attachment: MediaAttachment {
            kind: MediaKind::Sticker,
            mime_type: "image/webp".to_string(),
            file_name: None,
            file_size_bytes: Some(prepared.webp.len() as u64),
            duration_secs: None,
            width: Some(STICKER_DIM),
            height: Some(STICKER_DIM),
            waveform: Vec::new(),
            local_path: Some(path),
            thumb_path: None,
            thumbnail: None,
            download_state: MediaDownloadState::Ready,
            direct_path: None,
            media_key: None,
            file_sha256: None,
            file_enc_sha256: None,
        },
        is_animated: prepared.is_animated,
        is_favorite: false,
        last_used_ts: wacore::time::now_secs(),
    })
}

fn sticker_content(attachment: &MediaAttachment) -> MessageContent {
    MessageContent::Media {
        attachment: Box::new(attachment.clone()),
        caption: None,
    }
}

impl AppState {
    /// Contacts offered by the share-contact picker.
    pub fn contact_candidates(&self) -> Vec<&crate::backend::api::ContactEntry> {
        let query = self
            .drafts
            .contacts
            .as_ref()
            .map(|picker| picker.query.trim().to_lowercase())
            .unwrap_or_default();
        self.library
            .contacts
            .iter()
            .filter(|c| c.name.to_lowercase().contains(&query) || c.phone.contains(&query))
            .collect()
    }

    pub(super) fn handle_compose(&mut self, action: ComposeAction) -> Task<Message> {
        match action {
            ComposeAction::OpenPoll => {
                self.popup = Popup::None;
                self.drafts.poll = self.active_chat_id.clone().map(|chat_id| PollDraft {
                    focus_viewport: Id::unique(),
                    chat_id,
                    question: String::new(),
                    options: vec![String::new(), String::new()],
                    allow_multiple: true,
                });
                return iced::widget::operation::focus(POLL_QUESTION_ID);
            }
            ComposeAction::PollQuestionChanged(question) => {
                if let Some(poll) = &mut self.drafts.poll {
                    poll.question = question;
                }
            }
            ComposeAction::PollOptionChanged(index, value) => {
                if let Some(option) = self
                    .drafts
                    .poll
                    .as_mut()
                    .and_then(|poll| poll.options.get_mut(index))
                {
                    *option = value;
                }
            }
            ComposeAction::AddPollOption => {
                if let Some(poll) = &mut self.drafts.poll
                    && poll.options.len() < MAX_POLL_OPTIONS
                {
                    poll.options.push(String::new());
                }
            }
            ComposeAction::RemovePollOption(index) => {
                if let Some(poll) = &mut self.drafts.poll
                    && poll.options.len() > 2
                    && index < poll.options.len()
                {
                    poll.options.remove(index);
                }
            }
            ComposeAction::MovePollOption {
                viewport,
                index,
                direction,
            } => {
                if let Some(dest) = self
                    .drafts
                    .poll
                    .as_mut()
                    .filter(|poll| poll.focus_viewport == viewport)
                    .and_then(|poll| poll.move_option(index, direction))
                {
                    return iced::advanced::widget::operate(PollFieldFocus::new(
                        viewport,
                        poll_option_id(dest),
                    ));
                }
            }
            ComposeAction::TogglePollMultiple => {
                if let Some(poll) = &mut self.drafts.poll {
                    poll.allow_multiple = !poll.allow_multiple;
                }
            }
            ComposeAction::SubmitPoll => {
                self.submit_poll();
                if self.drafts.poll.is_none() {
                    return iced::widget::operation::focus(COMPOSER_ID);
                }
            }
            ComposeAction::VotePoll {
                message_id,
                option_index,
            } => self.vote_poll(message_id, option_index),
            ComposeAction::OpenEvent => {
                self.popup = Popup::None;
                self.drafts.event = self.active_chat_id.clone().map(|chat_id| EventDraft {
                    chat_id,
                    name: String::new(),
                    description: String::new(),
                    location: String::new(),
                    date: String::new(),
                    time: String::new(),
                    end_date: String::new(),
                    end_time: String::new(),
                });
                return iced::widget::operation::focus(EVENT_NAME_ID);
            }
            ComposeAction::EventNameChanged(value) => self.edit_event(|e| e.name = value),
            ComposeAction::EventDescriptionChanged(value) => {
                self.edit_event(|e| e.description = value);
            }
            ComposeAction::EventLocationChanged(value) => self.edit_event(|e| e.location = value),
            ComposeAction::EventDateChanged(value) => self.edit_event(|e| e.date = value),
            ComposeAction::EventTimeChanged(value) => self.edit_event(|e| e.time = value),
            ComposeAction::EventEndDateChanged(value) => self.edit_event(|e| e.end_date = value),
            ComposeAction::EventEndTimeChanged(value) => self.edit_event(|e| e.end_time = value),
            ComposeAction::SubmitEvent => {
                self.submit_event();
                if self.drafts.event.is_none() {
                    return iced::widget::operation::focus(COMPOSER_ID);
                }
            }
            ComposeAction::OpenContactPicker => {
                self.popup = Popup::None;
                let demo_stage = self
                    .is_demo_mode()
                    .then(|| DemoContactStage::Pick(Id::unique()));
                self.drafts.contacts = self.active_chat_id.clone().map(|chat_id| ContactPicker {
                    demo_stage,
                    chat_id,
                    selected: Vec::new(),
                    query: String::new(),
                });
                self.load_contacts();
                return iced::widget::operation::focus(CONTACT_SEARCH_ID);
            }
            ComposeAction::ContactQueryChanged(query) => {
                if let Some(picker) = &mut self.drafts.contacts
                    && !matches!(&picker.demo_stage, Some(DemoContactStage::Review { .. }))
                {
                    picker.query = query;
                }
            }
            ComposeAction::ToggleContact(jid) => {
                if let Some(picker) = &mut self.drafts.contacts
                    && !matches!(&picker.demo_stage, Some(DemoContactStage::Review { .. }))
                {
                    if picker.selected.contains(&jid) {
                        picker.selected.retain(|selected| *selected != jid);
                    } else {
                        picker.selected.push(jid);
                    }
                }
            }
            ComposeAction::ReviewDemoContacts(ticket) => self.review_demo_contacts(&ticket),
            ComposeAction::BackFromDemoContactReview(ticket) => {
                if self.is_demo_mode()
                    && let Some(picker) = &mut self.drafts.contacts
                    && let Some(DemoContactStage::Review { ticket: id, .. }) = &picker.demo_stage
                    && id == &ticket
                {
                    picker.demo_stage = Some(DemoContactStage::Pick(Id::unique()));
                    return iced::widget::operation::focus(CONTACT_SEARCH_ID);
                }
            }
            ComposeAction::ConfirmDemoContacts(ticket) => {
                if self.confirm_demo_contacts(&ticket) {
                    return iced::widget::operation::focus(COMPOSER_ID);
                }
            }
            ComposeAction::SendContacts => {
                if self.is_demo_mode() {
                    return Task::none();
                }
                self.send_live_contacts();
                if self.drafts.contacts.is_none() {
                    return iced::widget::operation::focus(COMPOSER_ID);
                }
            }
            ComposeAction::RetryMediaSend(message_id) => self.retry_media_send(&message_id),
            ComposeAction::PickAudio => {
                self.popup = Popup::None;
                if let Some(chat_id) = self.active_chat_id.clone() {
                    return Task::perform(
                        pick_file("Audio", &["mp3", "ogg", "opus", "m4a"]),
                        move |path| {
                            Message::AttachmentPicked(
                                chat_id.clone(),
                                SendAs::Detect,
                                path.into_iter().collect(),
                            )
                        },
                    );
                }
            }
            ComposeAction::PickSticker => {
                self.popup = Popup::None;
                if let Some(chat_id) = self.active_chat_id.clone() {
                    return Task::perform(
                        pick_file("Sticker image", &["png", "jpg", "jpeg", "webp", "gif"]),
                        move |path| {
                            Message::Compose(ComposeAction::StickerPicked(chat_id.clone(), path))
                        },
                    );
                }
            }
            ComposeAction::StickerPicked(chat_id, path) => {
                if let Some(path) = path {
                    self.send_sticker_file(chat_id, path);
                }
            }
            ComposeAction::ShowExpressions(tab) => {
                self.expression_tab = tab;
                if tab == ExpressionTab::Sticker {
                    return self.handle_compose(ComposeAction::LoadStickers);
                }
            }
            ComposeAction::LoadStickers => {
                if !self.is_demo_mode() {
                    self.send_feature(FeatureCommand::LoadStickers);
                }
            }
            ComposeAction::SendSticker(id) => {
                let item = self.library.stickers.iter().find(|s| s.id == id).cloned();
                if let Some(item) = item {
                    self.send_sticker(item);
                }
            }
            ComposeAction::ResendSticker(message_id) => self.resend_sticker(&message_id),
            ComposeAction::Cancel => {
                self.drafts.poll = None;
                self.drafts.event = None;
                self.drafts.contacts = None;
                return iced::widget::operation::focus(COMPOSER_ID);
            }
        }
        Task::none()
    }

    fn edit_event(&mut self, edit: impl FnOnce(&mut EventDraft)) {
        if let Some(event) = &mut self.drafts.event {
            edit(event);
        }
    }

    fn submit_poll(&mut self) {
        let Some(draft) = &self.drafts.poll else {
            return;
        };
        let poll = match validate_poll(&draft.request()) {
            Ok(poll) => poll,
            Err(err) => {
                self.toast_error = Some(err.to_string());
                return;
            }
        };
        let chat_id = draft.chat_id.clone();
        self.drafts.poll = None;
        if !self.is_demo_mode() {
            self.send_feature(FeatureCommand::SendPoll { chat_id, poll });
            return;
        }
        let content = new_poll_content(&poll);
        if let Some(id) = self.deliver_demo(chat_id, content, false)
            && poll.allow_multiple
            && let Some(store) = &mut self.demo_store
        {
            store.multi_select_polls.insert(id);
        }
    }

    fn vote_poll(&mut self, message_id: Arc<str>, option_index: usize) {
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        let Some(store) = &self.demo_store else {
            self.send_feature(FeatureCommand::VotePoll {
                chat_id,
                message_id,
                option_index,
            });
            return;
        };
        let allow_multiple = store.multi_select_polls.contains(&message_id);
        let Some(MessageContent::Poll {
            question, options, ..
        }) = self
            .messages
            .iter()
            .find(|m| m.id == message_id)
            .map(|m| &m.content)
        else {
            return;
        };
        let selected: Vec<usize> = options
            .iter()
            .enumerate()
            .filter(|(_, option)| option.selected_by_me)
            .map(|(index, _)| index)
            .collect();
        let next = toggle_selection(&selected, option_index, allow_multiple);
        let content = poll_content(question.clone(), apply_own_vote(options, &next));
        self.patch_content(&chat_id, &message_id, &content);
    }

    fn submit_event(&mut self) {
        let Some(draft) = &self.drafts.event else {
            return;
        };
        let event = match draft.request(wacore::time::now_secs()) {
            Ok(event) => event,
            Err(err) => {
                self.toast_error = Some(err.to_string());
                return;
            }
        };
        let chat_id = draft.chat_id.clone();
        if !self.is_demo_mode() {
            let queued = self.backend.as_ref().is_some_and(|backend| {
                let command = FeatureCommand::SendEvent { chat_id, event };
                backend.try_send(crate::model::BackendCommand::Feature(Box::new(command)))
            });
            if queued {
                self.drafts.event = None;
                self.clear_event_description_limit_toast();
            } else {
                let hint = "Couldn't queue the event. Your draft is still here.";
                self.toast_error = Some(hint.into());
            }
            return;
        }
        self.drafts.event = None;
        let content = MessageContent::Unsupported(event_label(&event.name));
        if self.deliver_demo(chat_id, content, false).is_some() {
            self.clear_event_description_limit_toast();
        }
    }

    fn clear_event_description_limit_toast(&mut self) {
        let _ = self.toast_error.take_if(|toast| {
            *toast == AppError::Send(EVENT_DESCRIPTION_LIMIT_ERROR.to_owned()).to_string()
        });
    }

    fn demo_contact_cards(&self, picker: &ContactPicker) -> Option<Vec<(ChatId, ContactCard)>> {
        if !self.is_demo_mode()
            || self.active_chat_id.as_ref() != Some(&picker.chat_id)
            || picker.selected.is_empty()
        {
            return None;
        }
        picker
            .selected
            .iter()
            .map(|jid| {
                let mut matches = self.library.contacts.iter().filter(|c| &c.jid == jid);
                let row = matches.next()?;
                matches.next().is_none().then(|| {
                    (
                        jid.clone(),
                        ContactCard {
                            name: row.name.to_string(),
                            phone: row.phone.clone(),
                        },
                    )
                })
            })
            .collect()
    }

    fn review_demo_contacts(&mut self, opening: &Id) {
        let Some(picker) = &self.drafts.contacts else {
            return;
        };
        if !matches!(&picker.demo_stage, Some(DemoContactStage::Pick(id)) if id == opening) {
            return;
        }
        let Some(cards) = self.demo_contact_cards(picker) else {
            return;
        };
        let Some(chat) = self.active_chat() else {
            return;
        };
        let destination = chat.title.clone();
        let Some(picker) = self.drafts.contacts.as_mut() else {
            return;
        };
        picker.demo_stage = Some(DemoContactStage::Review {
            ticket: Id::unique(),
            destination,
            cards,
        });
    }

    fn confirm_demo_contacts(&mut self, ticket: &Id) -> bool {
        let Some(picker) = &self.drafts.contacts else {
            return false;
        };
        let Some(DemoContactStage::Review {
            ticket: id,
            destination,
            cards,
        }) = &picker.demo_stage
        else {
            return false;
        };
        if id != ticket || !self.is_demo_mode() {
            return false;
        }
        if self.demo_contact_cards(picker).as_ref() != Some(cards)
            || self
                .active_chat()
                .is_none_or(|chat| chat.title.as_ref() != destination.as_ref())
        {
            self.drafts.contacts = None;
            return false;
        }
        let chat_id = picker.chat_id.clone();
        let names: Vec<_> = cards.iter().map(|(_, card)| card.name.as_str()).collect();
        let content = MessageContent::Unsupported(contacts_label(&names));
        self.drafts.contacts = None;
        self.deliver_demo(chat_id, content, false).is_some()
    }

    fn send_live_contacts(&mut self) {
        let Some(picker) = self
            .drafts
            .contacts
            .take_if(|picker| picker.demo_stage.is_none() && !picker.selected.is_empty())
        else {
            return;
        };
        let cards: Vec<ContactCard> = picker
            .selected
            .iter()
            .filter_map(|jid| self.library.contacts.iter().find(|c| &c.jid == jid))
            .map(|contact| ContactCard {
                name: contact.name.to_string(),
                phone: contact.phone.clone(),
            })
            .collect();
        self.send_feature(FeatureCommand::SendContacts {
            chat_id: picker.chat_id,
            contacts: cards,
        });
    }

    fn send_sticker_file(&mut self, chat_id: ChatId, path: PathBuf) {
        if !self.is_demo_mode() {
            self.send_feature(FeatureCommand::SendStickerFile { chat_id, path });
            return;
        }
        match local_sticker(&self.config.cache_dir, &path) {
            Ok(item) => {
                self.deliver_demo(chat_id, sticker_content(&item.attachment), false);
                self.library.stickers.insert(0, item);
            }
            Err(err) => self.toast_error = Some(err.to_string()),
        }
    }

    fn send_sticker(&mut self, item: StickerItem) {
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        self.popup = Popup::None;
        if !self.is_demo_mode() {
            self.send_feature(FeatureCommand::SendSticker {
                chat_id,
                sticker: Box::new(item),
            });
            return;
        }
        self.deliver_demo(chat_id, sticker_content(&item.attachment), false);
    }

    fn resend_sticker(&mut self, message_id: &str) {
        let Some(MessageContent::Media { attachment, .. }) = self
            .messages
            .iter()
            .find(|m| m.id.as_ref() == message_id)
            .map(|m| &m.content)
        else {
            return;
        };
        if attachment.kind != MediaKind::Sticker {
            return;
        }
        if self.is_demo_mode() {
            let content = sticker_content(attachment);
            if let Some(chat_id) = self.active_chat_id.clone() {
                self.deliver_demo(chat_id, content, false);
            }
            return;
        }
        match received_sticker_item(attachment) {
            Some(item) => self.send_sticker(item),
            None => self.toast_error = Some("This sticker can't be sent again".to_string()),
        }
    }
}
