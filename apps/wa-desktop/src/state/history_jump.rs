//! Opening a message anywhere in a chat's stored history, from a search result or WhatsApp Web's
//! "Jump to date" calendar (`WAWebChatSearchDrawer`, `WAWebSearchByDateUtils`).

use super::AppState;
use super::demo_seed::DemoStore;
use super::quote_jump::NOT_FOUND;
use crate::backend::api::{Arrival, HistoryAnchor, HistoryPage, HistoryReply, HistoryRequest};
use crate::model::{
    ACTIVE_MESSAGE_WINDOW_LIMIT, BackendCommand, ChatId, MessageContent, Popup, ReceiptStatus,
    UiMessage,
};
use crate::state::chat_window::ChatWindow;
use crate::timefmt;
use chrono::{Datelike, Days, Months, NaiveDate};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum HistoryJumpAction {
    ShowMonth(NaiveDate),
    PickDay(NaiveDate),
    OpenMessage(Arc<str>),
    LoadNewer,
}

/// What is still on its way from the store for the open chat.
#[derive(Debug, Clone, Copy, Default)]
pub struct HistoryNav {
    /// Only the reply carrying the latest ticket may move the window.
    ticket: u64,
    awaiting: bool,
    reloading_latest: bool,
}

#[derive(Debug, Clone, Default)]
pub struct DatePicker {
    today: NaiveDate,
    month: NaiveDate,
    earliest: Option<NaiveDate>,
    picked: Option<(ChatId, NaiveDate)>,
}

fn first_of_month(day: NaiveDate) -> NaiveDate {
    day.with_day(1).unwrap_or(day)
}

/// The weeks, Sunday first, that cover `month`, including the neighbouring months' days.
pub fn weeks(month: NaiveDate) -> Vec<[NaiveDate; 7]> {
    let first = first_of_month(month);
    let lead = u64::from(first.weekday().num_days_from_sunday());
    let start = first - Days::new(lead);
    let length = (first + Months::new(1))
        .signed_duration_since(first)
        .num_days()
        .unsigned_abs();
    (0..(lead + length).div_ceil(7))
        .map(|week| std::array::from_fn(|day| start + Days::new(week * 7 + day as u64)))
        .collect()
}

impl DatePicker {
    pub fn month(&self) -> NaiveDate {
        self.month
    }

    /// The day last picked in `chat`, else today.
    pub fn selected(&self, chat: Option<&ChatId>) -> NaiveDate {
        self.picked
            .as_ref()
            .filter(|(picked_in, _)| Some(picked_in) == chat)
            .map_or(self.today, |(_, day)| *day)
    }

    /// No day after today, nor before the oldest message stored.
    pub fn allows(&self, day: NaiveDate) -> bool {
        day <= self.today && self.earliest.is_none_or(|earliest| day >= earliest)
    }

    pub fn previous_month(&self) -> Option<NaiveDate> {
        self.earliest
            .is_none_or(|earliest| first_of_month(earliest) < self.month)
            .then(|| self.month - Months::new(1))
    }

    pub fn next_month(&self) -> Option<NaiveDate> {
        (self.month < first_of_month(self.today)).then(|| self.month + Months::new(1))
    }
}

fn demo_page(messages: &[UiMessage], anchor: &HistoryAnchor) -> Option<HistoryPage> {
    let shown = |msg: &UiMessage| !matches!(msg.content, MessageContent::System(_));
    let at = match anchor {
        HistoryAnchor::Message(id) => messages.iter().position(|msg| &msg.id == id),
        HistoryAnchor::Since(start) => messages
            .iter()
            .position(|msg| msg.timestamp >= *start && shown(msg))
            .or_else(|| {
                messages
                    .iter()
                    .rposition(|msg| msg.timestamp < *start && shown(msg))
            }),
    }?;
    let newer = ACTIVE_MESSAGE_WINDOW_LIMIT - ACTIVE_MESSAGE_WINDOW_LIMIT / 3;
    let end = at.saturating_add(newer).min(messages.len());
    let start = at.saturating_sub(ACTIVE_MESSAGE_WINDOW_LIMIT - (end - at));
    Some(HistoryPage {
        target: Arc::clone(&messages[at].id),
        messages: messages[start..end].to_vec(),
        has_older: start > 0,
        has_newer: end < messages.len(),
    })
}

fn demo_reply(store: &DemoStore, request: HistoryRequest) -> HistoryReply {
    match request {
        HistoryRequest::Earliest => HistoryReply::Earliest(
            store
                .messages_by_chat
                .values()
                .flatten()
                .map(|msg| msg.timestamp)
                .filter(|timestamp| *timestamp > 0)
                .min(),
        ),
        HistoryRequest::Around {
            ticket,
            chat_id,
            anchor,
            arrival,
        } => HistoryReply::Around {
            ticket,
            page: store
                .messages_by_chat
                .get(&chat_id)
                .and_then(|messages| demo_page(messages, &anchor)),
            chat_id,
            anchor,
            arrival,
        },
    }
}

impl AppState {
    pub(super) fn open_date_picker(&mut self) {
        let today = timefmt::wall_clock(wacore::time::now_secs()).date();
        self.date_picker.today = today;
        self.date_picker.month =
            first_of_month(self.date_picker.selected(self.active_chat_id.as_ref()));
        self.request_history(HistoryRequest::Earliest);
    }

    pub(super) fn handle_history_jump(&mut self, action: HistoryJumpAction) {
        match action {
            HistoryJumpAction::ShowMonth(month) => self.date_picker.month = month,
            HistoryJumpAction::PickDay(day) => {
                let Some(chat_id) = self.active_chat_id.clone() else {
                    return;
                };
                self.popup = Popup::None;
                self.date_picker.picked = Some((chat_id, day));
                let since = HistoryAnchor::Since(timefmt::day_start(day));
                self.request_around(since, Arrival::Highlight);
            }
            HistoryJumpAction::OpenMessage(id) => {
                if self.messages.iter().any(|msg| msg.id == id) {
                    self.supersede_history();
                    self.jump_to(id, Arrival::Slide);
                } else {
                    self.request_around(HistoryAnchor::Message(id), Arrival::Slide);
                }
            }
            HistoryJumpAction::LoadNewer => {
                if let Some(newest) = self.messages.last().map(|msg| Arc::clone(&msg.id)) {
                    self.request_around(HistoryAnchor::Message(newest), Arrival::Quiet);
                }
            }
        }
    }

    fn request_around(&mut self, anchor: HistoryAnchor, arrival: Arrival) {
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        self.supersede_history();
        self.quote_jump = None;
        self.history_nav.awaiting = true;
        self.request_history(HistoryRequest::Around {
            ticket: self.history_nav.ticket,
            chat_id,
            anchor,
            arrival,
        });
    }

    /// Called on every navigation and send, so a reply asked for before it is dropped.
    pub(super) fn supersede_history(&mut self) {
        self.history_nav.ticket = self.history_nav.ticket.wrapping_add(1);
        self.history_nav.awaiting = false;
    }

    /// Whether a jump has still to put the view where it is going.
    pub(super) fn jump_in_progress(&self) -> bool {
        self.history_nav.awaiting || self.quote_jump_positioning()
    }

    pub(super) fn forget_latest_reload(&mut self) {
        self.history_nav.reloading_latest = false;
    }

    /// The next latest page may lack bubbles on screen that the store has not written yet.
    pub(super) fn expect_latest_reload(&mut self) {
        self.history_nav.reloading_latest = true;
    }

    /// Nothing asked for or aimed at the open chat's messages may land once they are gone.
    pub(super) fn abandon_history(&mut self) {
        self.supersede_history();
        self.forget_latest_reload();
        self.quote_jump = None;
    }

    #[cfg(test)]
    pub(crate) fn history_ticket(&self) -> u64 {
        self.history_nav.ticket
    }

    fn request_history(&mut self, request: HistoryRequest) {
        match &self.demo_store {
            Some(store) => {
                let reply = demo_reply(store, request);
                self.handle_history_reply(reply);
            }
            None => self.send_backend(BackendCommand::History(request)),
        }
    }

    pub(super) fn handle_history_reply(&mut self, reply: HistoryReply) {
        match reply {
            HistoryReply::Earliest(timestamp) => {
                self.date_picker.earliest =
                    timestamp.map(|timestamp| timefmt::wall_clock(timestamp).date());
            }
            HistoryReply::Failed { ticket } => {
                if ticket == self.history_nav.ticket {
                    self.history_nav.awaiting = false;
                    self.flush_pending_reads();
                }
            }
            HistoryReply::Around {
                ticket,
                chat_id,
                anchor,
                arrival,
                page,
            } => {
                if ticket != self.history_nav.ticket
                    || self.active_chat_id.as_ref() != Some(&chat_id)
                {
                    return;
                }
                self.history_nav.awaiting = false;
                let Some(page) = page else {
                    match anchor {
                        // A day with nothing to land on opens the chat at the bottom.
                        HistoryAnchor::Since(_) => self.return_to_latest(),
                        HistoryAnchor::Message(_) => {
                            self.toast_error = Some(NOT_FOUND.to_owned());
                        }
                    }
                    self.flush_pending_reads();
                    return;
                };
                if page.has_newer {
                    self.stash_open_chat();
                }
                self.with_chat_window(|win| {
                    win.load_page(&chat_id, page.messages, page.has_older, false)
                });
                self.has_newer_local_messages = page.has_newer;
                self.ask_group_sender_photos(&chat_id);
                self.jump_to(page.target, arrival);
            }
        }
    }

    pub(super) fn handle_messages_loaded(
        &mut self,
        chat_id: ChatId,
        messages: Vec<UiMessage>,
        has_more_local: bool,
        before_ts: Option<i64>,
    ) {
        let open = self.active_chat_id.as_ref() == Some(&chat_id);
        let prepend = before_ts.is_some();
        if let Some(anchor) = before_ts
            && open
        {
            // The window has been replaced since this page was asked for, so it would leave a gap.
            if self.messages.first().map(|msg| msg.timestamp) != Some(anchor) {
                self.loading_older_messages = false;
                self.continue_quote_jump();
                return;
            }
            if self.messages.len() + messages.len() > ACTIVE_MESSAGE_WINDOW_LIMIT {
                self.stash_open_chat();
            }
        }
        if !prepend {
            self.keep_warm(chat_id.clone(), messages.clone(), has_more_local);
        }
        let unsaved = if open && !prepend {
            self.bubbles_not_in(&messages)
        } else {
            Vec::new()
        };
        let loaded = self.with_chat_window(|win| {
            let loaded = win.load_page(&chat_id, messages, has_more_local, prepend);
            for bubble in unsaved {
                win.upsert_message(bubble);
            }
            loaded
        });
        if !loaded {
            return;
        }
        self.refresh_local_memory_stats();
        if prepend {
            self.continue_quote_jump();
        } else {
            self.report_unread_on_open(chat_id.clone());
        }
        self.ask_group_sender_photos(&chat_id);
    }

    /// The reload that follows a send can reach the store before an upload has written its row.
    fn bubbles_not_in(&mut self, page: &[UiMessage]) -> Vec<UiMessage> {
        if !std::mem::take(&mut self.history_nav.reloading_latest) {
            return Vec::new();
        }
        self.messages
            .iter()
            .filter(|msg| msg.from_me && msg.receipt == ReceiptStatus::Pending)
            .filter(|msg| page.iter().all(|stored| stored.id != msg.id))
            .cloned()
            .collect()
    }

    /// Whether `message_id` ends the chat, which a window short of the newest cannot tell itself.
    pub(super) fn is_newest_message(&self, chat_id: &ChatId, message_id: &str) -> bool {
        let short = self.has_newer_local_messages && self.active_chat_id.as_ref() == Some(chat_id);
        let newest = if short {
            self.warm.get(chat_id).and_then(ChatWindow::newest_message)
        } else {
            self.messages.last()
        };
        newest.is_some_and(|msg| &msg.chat_id == chat_id && msg.id.as_ref() == message_id)
    }

    /// Puts the open chat on its latest stretch ahead of a send into one of `targets`. Hand the
    /// result to `reload_latest` once the send is queued, so the page it asks for holds it.
    pub(super) fn show_latest_for(&mut self, targets: &[ChatId]) -> Option<ChatId> {
        let open = self.active_chat_id.clone()?;
        (targets.contains(&open) && self.show_latest()).then_some(open)
    }

    pub(super) fn reload_latest(&mut self, chat_id: Option<ChatId>) {
        let Some(chat_id) = chat_id else {
            return;
        };
        if self.demo_store.is_some() {
            return;
        }
        self.expect_latest_reload();
        self.send_backend(BackendCommand::LoadMessages {
            chat_id,
            before_ts: None,
            limit: ACTIVE_MESSAGE_WINDOW_LIMIT,
        });
    }

    /// Swaps a window that stops short of the newest message for the latest one.
    pub(super) fn return_to_latest(&mut self) {
        let reload = self
            .show_latest()
            .then(|| self.active_chat_id.clone())
            .flatten();
        self.reload_latest(reload);
    }

    /// Shows what is held of the latest stretch, and returns whether the window was short of it.
    pub(super) fn show_latest(&mut self) -> bool {
        self.supersede_history();
        self.quote_jump = None;
        let Some(chat_id) = self.active_chat_id.clone() else {
            return false;
        };
        if !self.has_newer_local_messages {
            self.flush_pending_reads();
            return false;
        }
        let (page, has_more) = match &self.demo_store {
            Some(store) => store.initial_page(&chat_id),
            None => self.warm.get(&chat_id).map_or_else(
                || (Vec::new(), true),
                |kept| (kept.messages().to_vec(), kept.has_more_local()),
            ),
        };
        self.with_chat_window(|win| win.load_page(&chat_id, page, has_more, false));
        self.scrolled_from_bottom = 0.0;
        self.timeline_snap_pending = true;
        self.flush_pending_reads();
        true
    }
}

#[cfg(test)]
#[path = "history_jump_live_tests.rs"]
mod live_tests;

#[cfg(test)]
#[path = "history_jump_tests.rs"]
mod tests;
