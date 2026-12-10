//! The Media hub: media, documents and links from every chat, after WA Web's
//! `WAWebMediaHubModal`.

use super::media_viewer::{ViewerAction, ViewerSource};
use super::{AppState, COMPOSER_ID, Message};
use crate::backend::api::FeatureCommand;
use crate::backend::store::UiCacheStore;
use crate::model::{
    AppError, ChatId, HubCursor, HubFilter, HubItem, HubPage, HubQuery, HubSection, HubSort,
    HubTab, HubTicket, MediaDownloadState, MediaKind, MessageContent, Popup, SentBy, UiMessage,
};
use iced::Task;
use iced::widget::operation;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

pub const HUB_SEARCH_ID: &str = "media-hub-search";
pub const HUB_LIST_ID: &str = "media-hub-list";
const LOAD_AHEAD: f32 = 600.0;
const LISTING_PAGE: usize = 100;
const SEARCH_PAGE: usize = 5;
const SEARCH_MORE: usize = 10;
const SEARCH_DELAY: Duration = Duration::from_millis(300);
pub(super) const REFRESH_DELAY: Duration = Duration::from_secs(1);

#[derive(Debug, Clone)]
pub enum HubAction {
    Open,
    Close,
    SelectTab(HubTab),
    OpenSearch,
    SearchInput(String),
    CloseSearch,
    Sort(HubSort),
    SentBy(SentBy),
    LoadMore(HubSection),
    /// How far the listing still scrolls before its end.
    Scrolled(f32),
    SearchDue(u64),
    RefreshDue,
    View(Arc<str>),
    Download {
        chat_id: ChatId,
        message_id: Arc<str>,
    },
    GoToMessage {
        chat_id: ChatId,
        message_id: Arc<str>,
    },
}

#[derive(Debug, Default)]
pub struct HubList {
    pub items: Vec<HubItem>,
    pub next: Option<HubCursor>,
    pub loading: bool,
}

#[derive(Debug, Default)]
pub struct MediaHub {
    pub tab: HubTab,
    pub sort: HubSort,
    pub sent_by: SentBy,
    /// `Some` while the search bar is open.
    pub search: Option<String>,
    listing: HubList,
    names: HubList,
    text: HubList,
    /// Something changed since the lists were asked for.
    stale: bool,
}

impl MediaHub {
    /// The search once it is long enough to run: two characters, or a single
    /// emoji, kana or Chinese character (`WAFtsIsSearchQueryEligibleForMessageSearch`).
    pub fn needle(&self) -> Option<&str> {
        let query = self.search.as_deref()?.trim();
        let mut chars = query.chars();
        let first = chars.next()?;
        let alone = matches!(
            first,
            '\u{2600}'..='\u{27BF}'
                | '\u{3040}'..='\u{30FF}'
                | '\u{3400}'..='\u{4DBF}'
                | '\u{4E00}'..='\u{9FFF}'
                | '\u{F900}'..='\u{FAFF}'
                | '\u{1F000}'..='\u{1FAFF}'
                | '\u{20000}'..='\u{2FFFF}'
        );
        (chars.next().is_some() || alone).then_some(query)
    }

    /// Search results come names first, then captions, as on WA Web.
    pub fn sections(&self) -> &'static [HubSection] {
        if self.needle().is_some() {
            &[HubSection::Names, HubSection::Text]
        } else {
            &[HubSection::Listing]
        }
    }

    pub const fn list(&self, section: HubSection) -> &HubList {
        match section {
            HubSection::Listing => &self.listing,
            HubSection::Names => &self.names,
            HubSection::Text => &self.text,
        }
    }

    const fn list_mut(&mut self, section: HubSection) -> &mut HubList {
        match section {
            HubSection::Listing => &mut self.listing,
            HubSection::Names => &mut self.names,
            HubSection::Text => &mut self.text,
        }
    }

    fn clear_lists(&mut self) {
        self.listing = HubList::default();
        self.names = HubList::default();
        self.text = HubList::default();
    }

    pub fn loading(&self) -> bool {
        self.sections()
            .iter()
            .any(|section| self.list(*section).loading)
    }

    fn items(&self) -> impl Iterator<Item = &HubItem> {
        [&self.listing, &self.names, &self.text]
            .into_iter()
            .flat_map(|list| &list.items)
    }

    fn items_mut(&mut self) -> impl Iterator<Item = &mut HubItem> {
        [&mut self.listing, &mut self.names, &mut self.text]
            .into_iter()
            .flat_map(|list| &mut list.items)
    }

    pub fn item(&self, chat_id: &ChatId, message_id: &str) -> Option<&HubItem> {
        self.items()
            .find(|item| &item.message.chat_id == chat_id && item.message.id.as_ref() == message_id)
    }

    fn query(&self, section: HubSection, after: Option<HubCursor>, limit: usize) -> HubQuery {
        let needle = || Arc::from(self.needle().unwrap_or_default());
        HubQuery {
            tab: self.tab,
            sort: self.sort,
            sent_by: self.sent_by,
            filter: match section {
                HubSection::Listing => HubFilter::Everything,
                HubSection::Names => HubFilter::Names(needle()),
                HubSection::Text => HubFilter::Text(needle()),
            },
            after,
            limit,
        }
    }
}

const fn page_size(section: HubSection) -> usize {
    match section {
        HubSection::Listing => LISTING_PAGE,
        HubSection::Names | HubSection::Text => SEARCH_PAGE,
    }
}

fn to_top() -> Task<Message> {
    operation::snap_to(HUB_LIST_ID, operation::RelativeOffset::START)
}

fn patch_download(item: &mut HubItem, state: MediaDownloadState) {
    if let MessageContent::Media { attachment, .. } = &mut item.message.content {
        attachment.download_state = state;
    }
}

impl AppState {
    #[cfg(test)]
    pub(crate) fn share_in_demo_chat(&mut self, message: UiMessage) {
        if let Some(demo) = &mut self.demo_store {
            demo.messages_by_chat
                .entry(message.chat_id.clone())
                .or_default()
                .push(message);
        }
    }

    #[cfg(test)]
    pub(crate) fn finish_hub_typing(&mut self) {
        let latest = self.library.media_hub_generation;
        drop(self.handle_media_hub(HubAction::SearchDue(latest)));
    }

    pub(super) fn handle_media_hub(&mut self, action: HubAction) -> Task<Message> {
        match action {
            HubAction::Open => {
                self.popup = Popup::None;
                self.library.media_hub = Some(MediaHub::default());
                self.refresh_media_hub();
            }
            HubAction::Close => {
                self.popup = Popup::None;
                self.library.media_hub = None;
            }
            HubAction::SelectTab(tab) => {
                self.change_media_hub(|hub| {
                    hub.tab = tab;
                    if tab == HubTab::Links && hub.sort == HubSort::Largest {
                        hub.sort = HubSort::Newest;
                    }
                });
                return to_top();
            }
            HubAction::OpenSearch => {
                if let Some(hub) = &mut self.library.media_hub {
                    hub.search = Some(String::new());
                    return operation::focus(HUB_SEARCH_ID);
                }
            }
            HubAction::SearchInput(query) => return self.change_media_hub_search(Some(query)),
            HubAction::CloseSearch => return self.change_media_hub_search(None),
            HubAction::Sort(sort) => {
                self.change_media_hub(|hub| hub.sort = sort);
                return to_top();
            }
            HubAction::SentBy(sent_by) => {
                self.change_media_hub(|hub| hub.sent_by = sent_by);
                return to_top();
            }
            HubAction::LoadMore(section) => self.load_more_hub(section),
            HubAction::Scrolled(from_end) => {
                if from_end < LOAD_AHEAD {
                    self.load_more_hub(HubSection::Listing);
                }
            }
            HubAction::SearchDue(generation) => {
                if generation == self.library.media_hub_generation {
                    self.refresh_media_hub();
                }
            }
            HubAction::RefreshDue => {
                if self.media_hub_refresh_due() {
                    self.refresh_media_hub();
                }
            }
            HubAction::View(message_id) => return self.view_hub_media(message_id),
            HubAction::Download {
                chat_id,
                message_id,
            } => self.download_hub_media(chat_id, message_id),
            HubAction::GoToMessage {
                chat_id,
                message_id,
            } => {
                self.library.media_hub = None;
                self.media_viewer = None;
                self.close_video();
                self.popup = Popup::None;
                self.open_at_message(chat_id, message_id);
                return operation::focus(COMPOSER_ID);
            }
        }
        Task::none()
    }

    fn load_more_hub(&mut self, section: HubSection) {
        let Some(hub) = &self.library.media_hub else {
            return;
        };
        let list = hub.list(section);
        if list.loading || !hub.sections().contains(&section) {
            return;
        }
        let Some(after) = list.next.clone() else {
            return;
        };
        let limit = match section {
            HubSection::Listing => LISTING_PAGE,
            HubSection::Names | HubSection::Text => SEARCH_MORE,
        };
        self.request_hub_page(section, Some(after), limit);
    }

    fn change_media_hub(&mut self, change: impl FnOnce(&mut MediaHub)) {
        let Some(hub) = &mut self.library.media_hub else {
            return;
        };
        change(hub);
        hub.clear_lists();
        self.refresh_media_hub();
    }

    /// A new search is only asked for once the typing pauses.
    fn change_media_hub_search(&mut self, search: Option<String>) -> Task<Message> {
        let Some(hub) = &mut self.library.media_hub else {
            return Task::none();
        };
        let before = hub.needle().map(ToOwned::to_owned);
        hub.search = search;
        if hub.needle() == before.as_deref() {
            return Task::none();
        }
        if hub.needle().is_none() {
            self.change_media_hub(|_| {});
            return Task::none();
        }
        hub.clear_lists();
        for section in hub.sections() {
            hub.list_mut(*section).loading = true;
        }
        self.library.media_hub_generation += 1;
        let generation = self.library.media_hub_generation;
        Task::perform(
            async { tokio::time::sleep(SEARCH_DELAY).await },
            move |()| Message::MediaHub(HubAction::SearchDue(generation)),
        )
    }

    /// Asks again for everything on screen, keeping it there until the answer.
    fn refresh_media_hub(&mut self) {
        let Some(hub) = &mut self.library.media_hub else {
            return;
        };
        hub.stale = false;
        let wanted: Vec<(HubSection, usize)> = hub
            .sections()
            .iter()
            .map(|section| {
                let held = hub.list(*section).items.len();
                (*section, held.max(page_size(*section)))
            })
            .collect();
        self.library.media_hub_generation += 1;
        for (section, limit) in wanted {
            self.request_hub_page(section, None, limit);
        }
    }

    /// Chat updates come in bursts, so the refresh waits for the next tick.
    pub(super) fn media_hub_outdated(&mut self) {
        if let Some(hub) = &mut self.library.media_hub {
            hub.stale = true;
        }
    }

    pub(super) fn media_hub_refresh_due(&self) -> bool {
        self.library
            .media_hub
            .as_ref()
            .is_some_and(|hub| hub.stale && !hub.loading())
    }

    fn request_hub_page(&mut self, section: HubSection, after: Option<HubCursor>, limit: usize) {
        let generation = self.library.media_hub_generation;
        let Some(hub) = &mut self.library.media_hub else {
            return;
        };
        let append = after.is_some();
        let query = hub.query(section, after, limit);
        hub.list_mut(section).loading = true;
        let ticket = HubTicket {
            generation,
            section,
            append,
        };
        if self.demo_store.is_some() {
            let page = self.demo_hub_page(&query).map_err(|err| err.to_string());
            self.media_hub_loaded(ticket, page);
            return;
        }
        self.send_feature(FeatureCommand::LoadMediaHub { ticket, query });
    }

    fn demo_hub_page(&self, query: &HubQuery) -> Result<HubPage, AppError> {
        let store = UiCacheStore::open_in_memory()?;
        if let Some(demo) = &self.demo_store {
            store.seed_media_hub(&self.chats, demo.messages_by_chat.values().flatten())?;
        }
        store.query_media_hub(query, wacore::time::now_secs())
    }

    pub(super) fn media_hub_loaded(&mut self, ticket: HubTicket, page: Result<HubPage, String>) {
        if ticket.generation != self.library.media_hub_generation {
            return;
        }
        let Some(hub) = &mut self.library.media_hub else {
            return;
        };
        let list = hub.list_mut(ticket.section);
        list.loading = false;
        match page {
            Ok(page) => {
                list.next = page.next;
                if ticket.append {
                    list.items.extend(page.items);
                } else {
                    list.items = page.items;
                }
            }
            Err(err) => self.toast_error = Some(format!("Couldn't load media: {err}")),
        }
        if let Some(hub) = &self.library.media_hub {
            self.ask_photos(hub.items().map(|item| item.message.sender_jid.as_ref()));
        }
    }

    pub(super) fn dismiss_media_hub(&mut self) {
        match &self.library.media_hub {
            // Closing the search is never delayed, so there is no task to run.
            Some(hub) if hub.search.is_some() => drop(self.change_media_hub_search(None)),
            _ => self.library.media_hub = None,
        }
    }

    /// The photos the viewer steps through when opened from the hub, oldest first.
    pub(super) fn hub_media_messages(&self) -> Vec<UiMessage> {
        let Some(hub) = &self.library.media_hub else {
            return Vec::new();
        };
        let now = wacore::time::now_secs();
        let mut messages: Vec<UiMessage> = hub
            .sections()
            .iter()
            .flat_map(|section| &hub.list(*section).items)
            .filter(|item| item.expires_at.is_none_or(|at| at > now))
            .map(|item| item.message.clone())
            .collect();
        messages.sort_by(|a, b| (a.timestamp, &a.id).cmp(&(b.timestamp, &b.id)));
        messages.dedup_by(|a, b| a.id == b.id && a.chat_id == b.chat_id);
        messages
    }

    fn view_hub_media(&mut self, message_id: Arc<str>) -> Task<Message> {
        let Some(message) = self
            .library
            .media_hub
            .as_ref()
            .and_then(|hub| hub.items().find(|item| item.message.id == message_id))
            .map(|item| item.message.clone())
        else {
            return Task::none();
        };
        let MessageContent::Media { attachment, .. } = &message.content else {
            return Task::none();
        };
        let cached_file = attachment.local_path.as_deref().is_some_and(Path::is_file);
        match attachment.kind {
            MediaKind::Video if cached_file => {
                self.open_video_message(&message);
            }
            MediaKind::Image
                if cached_file || attachment.thumb_path.as_deref().is_some_and(Path::is_file) =>
            {
                return self.handle_media_viewer(ViewerAction::Open {
                    message_id,
                    source: ViewerSource::Hub,
                });
            }
            _ => self.download_hub_media(message.chat_id.clone(), message_id),
        }
        Task::none()
    }

    fn download_hub_media(&mut self, chat_id: ChatId, message_id: Arc<str>) {
        let state = if self.demo_store.is_some() {
            MediaDownloadState::Ready
        } else {
            MediaDownloadState::Downloading
        };
        self.patch_media_hub(&chat_id, &message_id, |item| {
            patch_download(item, state.clone());
        });
        self.handle_download_media(chat_id, message_id);
    }

    fn patch_media_hub(
        &mut self,
        chat_id: &ChatId,
        message_id: &str,
        patch: impl Fn(&mut HubItem),
    ) {
        let Some(hub) = &mut self.library.media_hub else {
            return;
        };
        hub.items_mut()
            .filter(|item| {
                &item.message.chat_id == chat_id && item.message.id.as_ref() == message_id
            })
            .for_each(patch);
    }

    pub(super) fn media_hub_downloaded(
        &mut self,
        chat_id: &ChatId,
        message_id: &str,
        local_path: &Path,
        thumb_path: Option<&Path>,
    ) {
        self.patch_media_hub(chat_id, message_id, |item| {
            if let MessageContent::Media { attachment, .. } = &mut item.message.content {
                attachment.local_path = Some(local_path.to_path_buf());
                attachment.thumb_path = thumb_path
                    .map(Path::to_path_buf)
                    .or_else(|| attachment.thumb_path.take());
                attachment.download_state = MediaDownloadState::Ready;
            }
        });
    }

    pub(super) fn media_hub_download_failed(
        &mut self,
        chat_id: &ChatId,
        message_id: &str,
        error: &str,
    ) {
        self.patch_media_hub(chat_id, message_id, |item| {
            patch_download(item, MediaDownloadState::Failed(error.to_owned()));
        });
    }
}

#[cfg(test)]
#[path = "media_hub_tests.rs"]
mod tests;
