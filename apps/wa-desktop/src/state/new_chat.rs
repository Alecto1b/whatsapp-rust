use super::open_chat::unlisted_chat;
use super::{AppState, Message};
use crate::backend::api::FeatureCommand;
use crate::model::{ChatId, ChatSummary};
use iced::Task;
use std::borrow::Cow;
use std::time::Duration;

pub const NEW_CHAT_SEARCH_ID: &str = "new-chat-search";

const MIN_NUMBER_DIGITS: usize = 7;
const MAX_NUMBER_DIGITS: usize = 15;
/// Each lookup asks WhatsApp about a number, so only the one the user stops at is checked.
const NUMBER_LOOKUP_DELAY: Duration = Duration::from_millis(600);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NumberLookup {
    Waiting,
    Checking,
    OnWhatsApp(ChatId),
    NotOnWhatsApp,
}

/// The digits of a query that reads as a full international phone number.
fn typed_number(query: &str) -> Option<String> {
    let trimmed = query.trim();
    let rest = trimmed.strip_prefix('+').unwrap_or(trimmed);
    if !rest
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, ' ' | '-' | '(' | ')'))
    {
        return None;
    }
    let digits: String = rest.chars().filter(char::is_ascii_digit).collect();
    (MIN_NUMBER_DIGITS..=MAX_NUMBER_DIGITS)
        .contains(&digits.len())
        .then_some(digits)
}

impl AppState {
    /// People offered by New chat: one-to-one chats and saved contacts without one, by name.
    pub fn new_chat_people(&self) -> Vec<Cow<'_, ChatSummary>> {
        self.people_matching(&self.new_chat_query)
    }

    /// One-to-one chats and saved contacts without one whose name or number matches `query`.
    pub fn people_matching(&self, query: &str) -> Vec<Cow<'_, ChatSummary>> {
        let needle = query.trim().to_lowercase();
        let digits = typed_number(query);
        let matches = |title: &str, phone: &str| {
            title.to_lowercase().contains(&needle)
                || digits
                    .as_deref()
                    .is_some_and(|digits| phone.contains(digits))
        };
        let chats = self
            .chats
            .iter()
            .filter(|chat| !chat.is_group && !chat.id.is_newsletter())
            .filter(|chat| matches(&chat.title, chat.id.as_str()))
            .map(Cow::Borrowed);
        let contacts = self
            .library
            .contacts
            .iter()
            .filter(|contact| contact.is_saved)
            .filter(|contact| !self.chats.iter().any(|chat| chat.id == contact.jid))
            .filter(|contact| {
                let phone: String = contact.phone.chars().filter(char::is_ascii_digit).collect();
                matches(&contact.name, &phone)
            })
            .map(|contact| {
                Cow::Owned(unlisted_chat(
                    contact.jid.clone(),
                    std::sync::Arc::clone(&contact.name),
                ))
            });
        let mut people: Vec<_> = chats.chain(contacts).collect();
        people.sort_by_cached_key(|chat| chat.title.to_lowercase());
        people
    }

    /// The typed number when nothing in New chat matches it, with what WhatsApp said about it.
    pub fn typed_number_lookup(&self) -> Option<(&str, &NumberLookup)> {
        let (digits, lookup) = self.number_lookup.as_ref()?;
        (typed_number(&self.new_chat_query).as_deref() == Some(digits.as_str()))
            .then_some((digits.as_str(), lookup))
    }

    pub(super) fn new_chat_query_changed(&mut self, query: String) -> Task<Message> {
        self.new_chat_query = query;
        let Some(digits) = typed_number(&self.new_chat_query) else {
            return Task::none();
        };
        if self
            .number_lookup
            .as_ref()
            .is_some_and(|(looked_up, _)| looked_up == &digits)
            || !self.new_chat_people().is_empty()
        {
            return Task::none();
        }
        if self.demo_store.is_some() {
            let chat_id = ChatId::new(format!("{digits}@s.whatsapp.net"));
            self.number_lookup = Some((digits, NumberLookup::OnWhatsApp(chat_id)));
            return Task::none();
        }
        self.number_lookup = Some((digits.clone(), NumberLookup::Waiting));
        Task::perform(
            async move {
                tokio::time::sleep(NUMBER_LOOKUP_DELAY).await;
                digits
            },
            Message::NumberLookupDue,
        )
    }

    pub(super) fn number_lookup_due(&mut self, digits: String) {
        let still_typed = typed_number(&self.new_chat_query).as_deref() == Some(digits.as_str());
        let waiting = self.number_lookup.as_ref() == Some(&(digits.clone(), NumberLookup::Waiting));
        if !waiting {
            return;
        }
        if !still_typed {
            self.number_lookup = None;
            return;
        }
        self.number_lookup = Some((digits.clone(), NumberLookup::Checking));
        self.send_feature(FeatureCommand::LookUpNumber { digits });
    }

    /// A failed check is forgotten so typing the number again retries it.
    pub(super) fn number_looked_up(
        &mut self,
        digits: String,
        chat_id: Result<Option<ChatId>, String>,
    ) {
        let Some((pending, _)) = &self.number_lookup else {
            return;
        };
        if pending != &digits {
            return;
        }
        self.number_lookup = match chat_id {
            Ok(chat_id) => Some((
                digits,
                chat_id.map_or(NumberLookup::NotOnWhatsApp, NumberLookup::OnWhatsApp),
            )),
            Err(error) => {
                self.toast_error = Some(error);
                None
            }
        };
    }
}

#[cfg(test)]
#[path = "new_chat_tests.rs"]
mod tests;
