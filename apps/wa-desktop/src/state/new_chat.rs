use super::AppState;
use super::open_chat::unlisted_chat;
use crate::backend::api::FeatureCommand;
use crate::model::{ChatId, ChatSummary};
use std::borrow::Cow;

const MIN_NUMBER_DIGITS: usize = 7;
const MAX_NUMBER_DIGITS: usize = 15;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NumberLookup {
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
        let needle = self.new_chat_query.trim().to_lowercase();
        let digits = typed_number(&self.new_chat_query);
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

    pub(super) fn new_chat_query_changed(&mut self, query: String) {
        self.new_chat_query = query;
        let Some(digits) = typed_number(&self.new_chat_query) else {
            return;
        };
        if self
            .number_lookup
            .as_ref()
            .is_some_and(|(looked_up, _)| looked_up == &digits)
        {
            return;
        }
        if self.demo_store.is_some() {
            let chat_id = ChatId::new(format!("{digits}@s.whatsapp.net"));
            self.number_lookup = Some((digits, NumberLookup::OnWhatsApp(chat_id)));
            return;
        }
        self.number_lookup = Some((digits.clone(), NumberLookup::Checking));
        self.send_feature(FeatureCommand::LookUpNumber { digits });
    }

    pub(super) fn number_looked_up(&mut self, digits: String, chat_id: Option<ChatId>) {
        let Some((pending, _)) = &self.number_lookup else {
            return;
        };
        if pending != &digits {
            return;
        }
        let lookup = chat_id.map_or(NumberLookup::NotOnWhatsApp, NumberLookup::OnWhatsApp);
        self.number_lookup = Some((digits, lookup));
    }
}

#[cfg(test)]
#[path = "new_chat_tests.rs"]
mod tests;
