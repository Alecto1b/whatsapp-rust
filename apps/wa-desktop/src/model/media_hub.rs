use super::{ChatId, MessageContent, UiMessage};
use crate::backend::outbound::extract_links;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HubTab {
    #[default]
    Media,
    Docs,
    Links,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HubSort {
    #[default]
    Newest,
    Oldest,
    Largest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SentBy {
    #[default]
    All,
    You,
    Others,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum HubFilter {
    #[default]
    Everything,
    Names(Arc<str>),
    /// Captions, file names and link titles.
    Text(Arc<str>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubSection {
    Listing,
    Names,
    Text,
}

/// Names the request a page answers, so one that was overtaken is dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HubTicket {
    pub generation: u64,
    pub section: HubSection,
    pub append: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubCursor {
    pub key: i64,
    pub chat_id: ChatId,
    pub message_id: Arc<str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubQuery {
    pub tab: HubTab,
    pub sort: HubSort,
    pub sent_by: SentBy,
    pub filter: HubFilter,
    pub after: Option<HubCursor>,
    pub limit: usize,
}

#[derive(Debug, Clone)]
pub struct HubItem {
    pub chat_title: Arc<str>,
    pub is_group: bool,
    pub expires_at: Option<i64>,
    pub message: UiMessage,
}

#[derive(Debug, Clone, Default)]
pub struct HubPage {
    pub items: Vec<HubItem>,
    pub next: Option<HubCursor>,
}

pub fn message_links(content: &MessageContent) -> Vec<String> {
    match content {
        MessageContent::Text(text) => extract_links(text),
        MessageContent::Link { text, preview } => {
            let found = extract_links(text);
            if found.is_empty() {
                vec![preview.url.clone()]
            } else {
                found
            }
        }
        MessageContent::Media { caption, .. } => {
            caption.as_deref().map(extract_links).unwrap_or_default()
        }
        _ => Vec::new(),
    }
}
