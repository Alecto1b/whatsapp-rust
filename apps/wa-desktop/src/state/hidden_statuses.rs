use super::AppState;
use crate::backend::api::FeatureCommand;
use crate::model::{ChatId, Confirmation, Popup, StatusItem};
use std::collections::HashSet;
use std::sync::Arc;

/// Authors whose status updates the account hid, and whether the Hidden section is open.
#[derive(Debug, Default)]
pub struct HiddenStatuses {
    authors: HashSet<Arc<str>>,
    pub section_open: bool,
}

#[derive(Debug, Clone)]
pub enum StatusHideAction {
    /// Asks before hiding, like WA Web.
    Ask(Arc<str>),
    Hide(Arc<str>),
    Unhide(Arc<str>),
    ToggleSection,
}

impl AppState {
    /// WhatsApp may name the author by phone number or hidden id, so both are checked.
    pub fn is_status_hidden(&self, author: &str) -> bool {
        self.hidden_entry(author).is_some()
    }

    /// The address the author's hide is kept under, which may be their other one.
    fn hidden_entry(&self, author: &str) -> Option<&Arc<str>> {
        let authors = &self.hidden_statuses.authors;
        if let Some(entry) = authors.get(author) {
            return Some(entry);
        }
        let person = self.chat_of_person(ChatId::from(author));
        authors
            .iter()
            .find(|entry| self.chat_of_person(ChatId::new(Arc::clone(entry))) == person)
    }

    pub fn can_hide_status(&self, status: &StatusItem) -> bool {
        status.author_jid != self.self_sender().0
    }

    /// The statuses of the Recent, Viewed and Hidden sections, in that order.
    pub fn status_sections(&self) -> [Vec<&StatusItem>; 3] {
        let (hidden, shown): (Vec<&StatusItem>, Vec<&StatusItem>) = self
            .statuses
            .iter()
            .partition(|status| self.is_status_hidden(&status.author_jid));
        let (viewed, recent) = shown.into_iter().partition(|status| status.seen);
        [recent, viewed, hidden]
    }

    pub(super) fn handle_status_hide(&mut self, action: StatusHideAction) {
        match action {
            StatusHideAction::Ask(author) => {
                self.popup = Popup::None;
                if self.is_own_author(&author) {
                    return;
                }
                self.confirm = Some(Confirmation::HideStatus(author));
            }
            StatusHideAction::Hide(author) => self.set_status_hidden(author, true),
            StatusHideAction::Unhide(author) => {
                self.popup = Popup::None;
                self.set_status_hidden(author, false);
            }
            StatusHideAction::ToggleSection => {
                self.hidden_statuses.section_open = !self.hidden_statuses.section_open;
            }
        }
    }

    pub(super) fn hidden_statuses_loaded(&mut self, authors: Vec<Arc<str>>) {
        self.hidden_statuses.authors = authors.into_iter().collect();
    }

    pub(super) fn forget_hidden_statuses(&mut self) {
        self.hidden_statuses = HiddenStatuses::default();
    }

    fn is_own_author(&self, author: &str) -> bool {
        *author == *self.self_sender().0
    }

    fn set_status_hidden(&mut self, author: Arc<str>, hidden: bool) {
        if self.is_own_author(&author) || self.is_status_hidden(&author) == hidden {
            return;
        }
        let stored = self.hidden_entry(&author).cloned().unwrap_or(author);
        if hidden || self.demo_store.is_some() {
            self.note_status_hidden(Arc::clone(&stored), hidden);
        }
        if self.demo_store.is_none() {
            self.send_feature(FeatureCommand::SetStatusHidden {
                author: stored,
                hidden,
            });
        }
    }

    /// An unhide clears the author under either address, since the hide may be kept under the other.
    pub(super) fn note_status_hidden(&mut self, author: Arc<str>, hidden: bool) {
        if hidden {
            self.hidden_statuses.authors.insert(author);
            return;
        }
        let person = self.chat_of_person(ChatId::new(Arc::clone(&author)));
        let kept: HashSet<Arc<str>> = self
            .hidden_statuses
            .authors
            .iter()
            .filter(|entry| {
                **entry != author && self.chat_of_person(ChatId::new(Arc::clone(entry))) != person
            })
            .cloned()
            .collect();
        self.hidden_statuses.authors = kept;
    }
}

#[cfg(test)]
#[path = "hidden_statuses_tests.rs"]
mod tests;
