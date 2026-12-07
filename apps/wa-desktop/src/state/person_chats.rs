use super::AppState;
use crate::model::ChatId;
use std::collections::HashMap;
use std::sync::Arc;

/// A person's other address, phone number or hidden id, mapped to the chat they already have.
#[derive(Debug, Default)]
pub(crate) struct PersonChats(HashMap<Arc<str>, ChatId>);

impl PersonChats {
    pub(crate) fn new(pairs: Vec<(Arc<str>, ChatId)>) -> Self {
        Self(pairs.into_iter().collect())
    }
}

impl AppState {
    /// The chat a person already has, whether WhatsApp named them by number or hidden id.
    pub(super) fn chat_of_person(&self, person: ChatId) -> ChatId {
        if self.chats.iter().any(|chat| chat.id == person) {
            return person;
        }
        self.person_chats
            .0
            .get(person.as_str())
            .cloned()
            .unwrap_or(person)
    }
}

#[cfg(test)]
#[path = "person_chats_tests.rs"]
mod tests;
