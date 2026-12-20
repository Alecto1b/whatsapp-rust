mod contact_focus;

pub(super) use contact_focus::contact_tab_event;
pub(crate) use contact_focus::{CONTACT_FIRST_ID, CONTACT_LAST_ID, CONTACT_PHONE_ID};

use super::calls::{CallsMessage, can_call};
use super::{AppState, Message};
use crate::backend::api::{ChatList, ContactEntry, FeatureCommand};
use crate::backend::outbound::build_media_index;
use crate::backend::store::phone_display_from_jid;
use crate::model::{
    AttachKind, ChatFilter, ChatId, ChatSummary, MediaDownloadState, MessageContent, PeerIdentity,
    Popup, RightDrawerMode,
};
use crate::phone::is_phone_number;
use iced::Task;
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickPurpose {
    SendDocument,
    Call,
}

impl PickPurpose {
    fn accepts(self, chat: &ChatId) -> bool {
        match self {
            Self::SendDocument => !chat.is_newsletter(),
            Self::Call => can_call(chat),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryDialog {
    AssignLists(ChatId),
    NewList,
    EditList(Arc<str>),
    PickChat {
        purpose: PickPurpose,
        query: String,
    },
    Mute(super::mute::MuteDialog),
    FavoritePicker {
        ticket: u64,
        rows: Option<Vec<(ChatId, String)>>,
        failed: bool,
    },
    MessageAdmin,
    Theme(super::preferences::ThemeChoice),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MediaTab {
    #[default]
    Media,
    Docs,
    Links,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactForm {
    /// `None` when adding a number that has no chat yet.
    pub jid: Option<ChatId>,
    pub first_name: String,
    pub last_name: String,
    pub phone: String,
    pub sync_to_phone: bool,
}

impl ContactForm {
    fn target(&self) -> Option<ChatId> {
        if let Some(jid) = &self.jid {
            return Some(jid.clone());
        }
        let digits: String = self.phone.chars().filter(char::is_ascii_digit).collect();
        (7..=15)
            .contains(&digits.len())
            .then(|| ChatId::new(format!("{digits}@s.whatsapp.net")))
    }

    fn full_name(&self) -> String {
        format!("{} {}", self.first_name.trim(), self.last_name.trim())
            .trim()
            .to_string()
    }

    pub fn can_submit(&self) -> bool {
        !self.first_name.trim().is_empty() && self.target().is_some()
    }
}

#[derive(Debug, Clone)]
pub enum ChatsAction {
    LoadContacts,
    OpenContactForm(Option<ChatId>),
    ContactFirstNameChanged(String),
    ContactLastNameChanged(String),
    ContactPhoneChanged(String),
    FocusNewContactField {
        backwards: bool,
    },
    ToggleContactSync,
    SubmitContactForm,
    CancelContactForm,
    RemoveContact(ChatId),
    LoadLists,
    ListNameChanged(String),
    CreateList,
    OpenEditList(Arc<str>),
    SaveList,
    DeleteList(Arc<str>),
    SetListMembership {
        list_id: Arc<str>,
        chat_id: ChatId,
        member: bool,
    },
    SelectList(Option<Arc<str>>),
    LoadMediaIndex(ChatId),
    OpenListDialog(ChatId),
    OpenNewList,
    OpenChatPicker(PickPurpose),
    OpenFavoritePicker,
    AddPickedFavorite(u64, ChatId),
    FavoriteWriteTimeout(u64),
    PickerQueryChanged(String),
    PickChat(ChatId),
    CloseDialog,
    OpenDrawerMedia,
    SelectMediaTab(MediaTab),
}

fn demo_contacts(chats: &[ChatSummary]) -> Vec<ContactEntry> {
    let mut contacts: Vec<ContactEntry> = chats
        .iter()
        .filter(|chat| !chat.is_group)
        .filter_map(|chat| {
            Some(ContactEntry {
                jid: chat.id.clone(),
                name: Arc::clone(&chat.title),
                phone: phone_display_from_jid(chat.id.as_str())?,
                is_saved: true,
            })
        })
        .collect();
    contacts.sort_by_cached_key(|contact| contact.name.to_lowercase());
    contacts
}

impl AppState {
    pub fn selected_list(&self) -> Option<&ChatList> {
        let id = self.library.selected_list.as_ref()?;
        self.library.lists.iter().find(|list| &list.id == id)
    }

    /// Whether a chat passes the selected custom list filter.
    pub fn is_in_selected_list(&self, chat_id: &ChatId) -> bool {
        self.selected_list()
            .is_none_or(|list| list.chats.contains(chat_id))
    }

    pub(super) fn load_contacts(&mut self) {
        if !self.is_demo_mode() {
            self.send_feature(FeatureCommand::LoadContacts);
        } else if self.library.contacts.is_empty() {
            self.library.contacts = demo_contacts(&self.chats);
        }
    }

    pub(super) fn request_list_chats(&self) {
        if self.is_demo_mode() {
            return;
        }
        if let Some(list) = self.selected_list() {
            self.send_feature(FeatureCommand::LoadChatsById {
                chat_ids: list.chats.clone(),
            });
        }
    }

    /// `None` when neither the chat nor the contact list can tell yet.
    pub fn contact_saved(&self, chat_id: &ChatId) -> Option<bool> {
        match self.chat(chat_id).map(|chat| &chat.identity) {
            Some(PeerIdentity::Saved) => Some(true),
            Some(PeerIdentity::Business | PeerIdentity::Unsaved { .. }) => Some(false),
            Some(PeerIdentity::Unresolved) | None => {
                (!self.library.contacts.is_empty()).then(|| self.saved_contact(chat_id).is_some())
            }
        }
    }

    fn chat(&self, chat_id: &ChatId) -> Option<&ChatSummary> {
        self.chats.iter().find(|chat| &chat.id == chat_id)
    }

    /// The number of a contact whose chat may be filed under a hidden identifier.
    fn contact_phone(&self, jid: &ChatId) -> Option<String> {
        phone_display_from_jid(jid.as_str())
            .or_else(|| {
                self.active_details
                    .as_ref()
                    .filter(|details| &details.chat_id == jid)
                    .map(|details| details.subtitle.clone())
                    .filter(|phone| is_phone_number(phone))
            })
            .or_else(|| {
                self.chat(jid)
                    .filter(|chat| is_phone_number(&chat.title))
                    .map(|chat| chat.title.to_string())
            })
    }

    pub fn saved_contact(&self, chat_id: &ChatId) -> Option<&ContactEntry> {
        self.library
            .contacts
            .iter()
            .find(|contact| contact.is_saved && &contact.jid == chat_id)
    }

    /// Chats offered by the chat picker for the open dialog, matching its query.
    pub fn pickable_chats(&self) -> Vec<&ChatSummary> {
        let Some(LibraryDialog::PickChat { purpose, query }) = &self.library.dialog else {
            return Vec::new();
        };
        let needle = query.trim().to_lowercase();
        self.chats
            .iter()
            .filter(|chat| purpose.accepts(&chat.id))
            .filter(|chat| chat.title.to_lowercase().contains(&needle))
            .collect()
    }

    fn load_lists(&self) {
        if !self.is_demo_mode() {
            self.send_feature(FeatureCommand::LoadLists);
        }
    }

    pub(super) fn on_popup_opened(&mut self) {
        match self.popup {
            Popup::ChatMenu | Popup::ChatRowMenu(_) => self.load_contacts(),
            Popup::ListFilter => self.load_lists(),
            Popup::None
            | Popup::ListMenu
            | Popup::ListChipMenu(_)
            | Popup::ParticipantMenu(_)
            | Popup::AttachMenu
            | Popup::EmojiPanel
            | Popup::CaptionEmoji
            | Popup::MessageMenu(_)
            | Popup::ReactionPicker(_)
            | Popup::Reactions(_)
            | Popup::CallAudio
            | Popup::MediaHubSort
            | Popup::MediaHubItem(..) => {}
        }
    }

    pub(super) fn handle_chats(&mut self, action: ChatsAction) -> Task<Message> {
        match action {
            ChatsAction::OpenListDialog(chat_id) => {
                self.popup = Popup::None;
                self.library.new_list_name.clear();
                self.library.dialog = Some(LibraryDialog::AssignLists(chat_id));
                self.load_lists();
            }
            ChatsAction::OpenNewList => {
                self.popup = Popup::None;
                self.library.new_list_name.clear();
                self.library.dialog = Some(LibraryDialog::NewList);
                self.load_lists();
            }
            ChatsAction::OpenFavoritePicker => self.open_favorite_picker(),
            ChatsAction::AddPickedFavorite(ticket, id) => {
                self.add_picked_favorite(ticket, id);
                if self.favorite_pending(ticket) {
                    return Task::perform(
                        async {
                            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
                        },
                        move |()| Message::Chats(ChatsAction::FavoriteWriteTimeout(ticket)),
                    );
                }
            }
            ChatsAction::FavoriteWriteTimeout(ticket) => {
                self.finish_favorite_selection(ticket, false)
            }
            ChatsAction::OpenChatPicker(purpose) => {
                self.library.dialog = Some(LibraryDialog::PickChat {
                    purpose,
                    query: String::new(),
                });
            }
            ChatsAction::PickerQueryChanged(value) => {
                if let Some(LibraryDialog::PickChat { query, .. }) = &mut self.library.dialog {
                    *query = value;
                }
            }
            ChatsAction::PickChat(chat_id) => return self.pick_chat(chat_id),
            ChatsAction::CloseDialog => self.library.dialog = None,
            ChatsAction::OpenDrawerMedia => {
                if let Some(chat_id) = self.active_chat_id.clone() {
                    self.set_right_drawer(RightDrawerMode::Media);
                    self.load_media_index(chat_id);
                }
            }
            ChatsAction::SelectMediaTab(tab) => self.library.media_tab = tab,
            ChatsAction::LoadContacts => self.load_contacts(),
            ChatsAction::OpenContactForm(jid) => self.open_contact_form(jid),
            ChatsAction::ContactFirstNameChanged(value) => {
                self.edit_contact_form(|form| form.first_name = value);
            }
            ChatsAction::ContactLastNameChanged(value) => {
                self.edit_contact_form(|form| form.last_name = value);
            }
            ChatsAction::ContactPhoneChanged(value) => {
                self.edit_contact_form(|form| form.phone = value);
            }
            ChatsAction::FocusNewContactField { backwards } => {
                return self.focus_new_contact_field(backwards);
            }
            ChatsAction::ToggleContactSync => {
                self.edit_contact_form(|form| form.sync_to_phone = !form.sync_to_phone);
            }
            ChatsAction::SubmitContactForm => self.submit_contact_form(),
            ChatsAction::CancelContactForm => self.drafts.contact_form = None,
            ChatsAction::RemoveContact(jid) => self.remove_contact(jid),
            ChatsAction::LoadLists => self.load_lists(),
            ChatsAction::ListNameChanged(name) => self.library.new_list_name = name,
            ChatsAction::CreateList => self.create_list(),
            ChatsAction::OpenEditList(list_id) => self.open_edit_list(list_id),
            ChatsAction::SaveList => self.save_list(),
            ChatsAction::DeleteList(list_id) => self.delete_list(list_id),
            ChatsAction::SetListMembership {
                list_id,
                chat_id,
                member,
            } => self.set_list_membership(list_id, chat_id, member),
            ChatsAction::SelectList(list_id) => {
                if list_id.is_some() {
                    self.chat_filter = ChatFilter::All;
                }
                self.library.selected_list = list_id;
                self.request_list_chats();
            }
            ChatsAction::LoadMediaIndex(chat_id) => self.load_media_index(chat_id),
        }
        Task::none()
    }

    fn pick_chat(&mut self, chat_id: ChatId) -> Task<Message> {
        let Some(LibraryDialog::PickChat { purpose, .. }) = self.library.dialog.take() else {
            return Task::none();
        };
        self.handle_select_chat(chat_id.clone());
        self.update(match purpose {
            PickPurpose::SendDocument => Message::PickAttachment(AttachKind::Document),
            PickPurpose::Call => Message::Calls(CallsMessage::Place(chat_id)),
        })
    }

    /// Mirrors a finished download into the open media panel.
    pub(super) fn patch_media_index(
        &mut self,
        chat_id: &ChatId,
        message_id: &str,
        local_path: &Path,
        thumb_path: Option<&Path>,
    ) {
        let Some(index) = self
            .library
            .media_index
            .as_mut()
            .filter(|index| &index.chat_id == chat_id)
        else {
            return;
        };
        let downloaded = index
            .media
            .iter_mut()
            .chain(&mut index.docs)
            .filter(|message| message.id.as_ref() == message_id);
        for message in downloaded {
            if let MessageContent::Media { attachment, .. } = &mut message.content {
                attachment.local_path = Some(local_path.to_path_buf());
                if let Some(thumb) = thumb_path {
                    attachment.thumb_path = Some(thumb.to_path_buf());
                }
                attachment.download_state = MediaDownloadState::Ready;
            }
        }
    }

    fn edit_contact_form(&mut self, edit: impl FnOnce(&mut ContactForm)) {
        if let Some(form) = &mut self.drafts.contact_form {
            edit(form);
        }
    }

    fn open_contact_form(&mut self, jid: Option<ChatId>) {
        let phone = jid
            .as_ref()
            .and_then(|jid| self.contact_phone(jid))
            .unwrap_or_default();
        self.popup = Popup::None;
        let saved_name = jid
            .as_ref()
            .and_then(|jid| {
                self.saved_contact(jid)
                    .map(|contact| contact.name.as_ref())
                    .or_else(|| {
                        self.chat(jid)
                            .filter(|chat| chat.identity == PeerIdentity::Saved)
                            .map(|chat| chat.title.as_ref())
                    })
            })
            .map(|name| name.trim().to_string())
            .unwrap_or_default();
        let (first_name, last_name) = saved_name
            .split_once(' ')
            .unwrap_or((saved_name.as_str(), ""));
        self.drafts.contact_form = Some(ContactForm {
            first_name: first_name.to_string(),
            last_name: last_name.trim().to_string(),
            jid,
            phone,
            sync_to_phone: true,
        });
    }

    fn submit_contact_form(&mut self) {
        let Some(form) = self.drafts.contact_form.take_if(|form| form.can_submit()) else {
            return;
        };
        let Some(jid) = form.target() else {
            return;
        };
        let full_name = form.full_name();
        if !self.is_demo_mode() {
            self.send_feature(FeatureCommand::SaveContact {
                jid,
                first_name: form.first_name.trim().to_string(),
                full_name,
                sync_to_phone: form.sync_to_phone,
            });
            return;
        }
        self.load_contacts();
        let name: Arc<str> = Arc::from(full_name);
        self.library.contacts.retain(|contact| contact.jid != jid);
        self.library.contacts.push(ContactEntry {
            phone: phone_display_from_jid(jid.as_str()).unwrap_or_default(),
            jid: jid.clone(),
            name: Arc::clone(&name),
            is_saved: true,
        });
        self.library
            .contacts
            .sort_by_cached_key(|contact| contact.name.to_lowercase());
        if let Some(chat) = self.chats.iter_mut().find(|chat| chat.id == jid) {
            chat.title = name;
        }
    }

    fn remove_contact(&mut self, jid: ChatId) {
        self.drafts.contact_form = None;
        if !self.is_demo_mode() {
            self.send_feature(FeatureCommand::RemoveContact { jid });
            return;
        }
        self.load_contacts();
        self.library.contacts.retain(|contact| contact.jid != jid);
        if let Some(chat) = self.chats.iter_mut().find(|chat| chat.id == jid)
            && let Some(phone) = phone_display_from_jid(jid.as_str())
        {
            chat.title = Arc::from(phone);
        }
    }

    fn create_list(&mut self) {
        let name = self.library.new_list_name.trim().to_string();
        if name.is_empty() {
            return;
        }
        self.library.new_list_name.clear();
        if self.library.dialog == Some(LibraryDialog::NewList) {
            self.library.dialog = None;
        }
        if !self.is_demo_mode() {
            self.send_feature(FeatureCommand::CreateList { name });
            return;
        }
        let id = format!("demo-list-{}", self.library.lists.len() + 1);
        self.library.lists.push(ChatList {
            id: Arc::from(id),
            name,
            color: None,
            chats: Vec::new(),
        });
    }

    fn open_edit_list(&mut self, list_id: Arc<str>) {
        self.popup = Popup::None;
        let Some(list) = self.library.lists.iter().find(|list| list.id == list_id) else {
            return;
        };
        self.library.new_list_name = list.name.clone();
        self.library.dialog = Some(LibraryDialog::EditList(list_id));
    }

    fn save_list(&mut self) {
        let name = self.library.new_list_name.trim().to_string();
        let Some(LibraryDialog::EditList(list_id)) = &self.library.dialog else {
            return;
        };
        if name.is_empty() {
            return;
        }
        let list_id = Arc::clone(list_id);
        self.library.dialog = None;
        self.library.new_list_name.clear();
        if !self.is_demo_mode() {
            self.send_feature(FeatureCommand::RenameList { list_id, name });
            return;
        }
        if let Some(list) = self.library.lists.iter_mut().find(|l| l.id == list_id) {
            list.name = name;
        }
    }

    fn delete_list(&mut self, list_id: Arc<str>) {
        if matches!(&self.library.dialog, Some(LibraryDialog::EditList(id)) if *id == list_id) {
            self.library.dialog = None;
        }
        if !self.is_demo_mode() {
            self.send_feature(FeatureCommand::DeleteList { list_id });
            return;
        }
        self.library.lists.retain(|list| list.id != list_id);
        if self.library.selected_list.as_ref() == Some(&list_id) {
            self.library.selected_list = None;
        }
    }

    fn set_list_membership(&mut self, list_id: Arc<str>, chat_id: ChatId, member: bool) {
        if !self.is_demo_mode() {
            self.send_feature(FeatureCommand::SetListMembership {
                list_id,
                chat_id,
                member,
            });
            return;
        }
        if let Some(list) = self.library.lists.iter_mut().find(|l| l.id == list_id) {
            list.chats.retain(|chat| *chat != chat_id);
            if member {
                list.chats.push(chat_id);
            }
        }
    }

    pub(super) fn load_media_index(&mut self, chat_id: ChatId) {
        if self
            .library
            .media_index
            .as_ref()
            .is_some_and(|index| index.chat_id != chat_id)
        {
            self.library.media_index = None;
        }
        let Some(store) = &self.demo_store else {
            self.send_feature(FeatureCommand::LoadMediaIndex { chat_id });
            return;
        };
        let messages: Vec<_> = store
            .messages_by_chat
            .get(&chat_id)
            .map(|list| {
                list.iter()
                    .filter(|m| {
                        matches!(
                            m.content,
                            MessageContent::Text(_)
                                | MessageContent::Link { .. }
                                | MessageContent::Media { .. }
                        )
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        self.library.media_index = Some(build_media_index(chat_id, &messages));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::BackendHandle;
    use crate::model::{BackendCommand, Confirmation, DemoMode};

    #[test]
    fn a_live_list_is_renamed_and_deleted_through_the_backend() {
        let (mut state, dir) = crate::views::test_state("live_list_edit");
        let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
        state.backend = Some(backend);
        state.demo_store = None;
        state.config.demo_mode = DemoMode::Live;
        let list_id: Arc<str> = Arc::from("7");
        state.library.lists = vec![ChatList {
            id: list_id.clone(),
            name: "Crew".into(),
            color: Some(3),
            chats: Vec::new(),
        }];
        let sent = || match commands.try_recv() {
            Ok(BackendCommand::Feature(command)) => *command,
            other => panic!("expected a feature command, got {other:?}"),
        };

        let _ = state.update(Message::Chats(ChatsAction::OpenEditList(list_id.clone())));
        let _ = state.update(Message::Chats(ChatsAction::ListNameChanged(
            " Team ".into(),
        )));
        let _ = state.update(Message::Chats(ChatsAction::SaveList));
        assert!(matches!(
            sent(),
            FeatureCommand::RenameList { list_id: id, name } if id == list_id && name == "Team"
        ));
        assert!(state.library.dialog.is_none());

        let _ = state.update(Message::RequestConfirm(Confirmation::DeleteList(
            list_id.clone(),
        )));
        let _ = state.update(Message::Confirm);
        assert!(matches!(
            sent(),
            FeatureCommand::DeleteList { list_id: id } if id == list_id
        ));
    }
}
