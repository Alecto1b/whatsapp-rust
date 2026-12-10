//! Opening a message anywhere in a chat's stored history, from a search result or WhatsApp Web's
//! "Jump to date" calendar (`WAWebChatSearchDrawer`, `WAWebSearchByDateUtils`).

use super::AppState;
use super::demo_seed::DemoStore;
use super::quote_jump::NOT_FOUND;
use crate::backend::api::{Arrival, HistoryAnchor, HistoryPage, HistoryReply, HistoryRequest};
use crate::model::{
    ACTIVE_MESSAGE_WINDOW_LIMIT, BackendCommand, ChatId, MessageContent, Popup, UiMessage,
};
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
            chat_id,
            anchor,
            arrival,
        } => HistoryReply::Around {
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
                self.date_picker.picked = Some((chat_id.clone(), day));
                self.request_history(HistoryRequest::Around {
                    chat_id,
                    anchor: HistoryAnchor::Since(timefmt::day_start(day)),
                    arrival: Arrival::Highlight,
                });
            }
            HistoryJumpAction::OpenMessage(id) => {
                if self.messages.iter().any(|msg| msg.id == id) {
                    self.jump_to(id, Arrival::Slide);
                } else {
                    self.request_around(id, Arrival::Slide);
                }
            }
            HistoryJumpAction::LoadNewer => {
                if let Some(newest) = self.messages.last().map(|msg| Arc::clone(&msg.id)) {
                    self.request_around(newest, Arrival::Quiet);
                }
            }
        }
    }

    fn request_around(&mut self, message_id: Arc<str>, arrival: Arrival) {
        if let Some(chat_id) = self.active_chat_id.clone() {
            self.request_history(HistoryRequest::Around {
                chat_id,
                anchor: HistoryAnchor::Message(message_id),
                arrival,
            });
        }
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
            HistoryReply::Around {
                chat_id,
                anchor,
                arrival,
                page,
            } => {
                if self.active_chat_id.as_ref() != Some(&chat_id) {
                    return;
                }
                let Some(page) = page else {
                    match anchor {
                        // A day with nothing to land on opens the chat at the bottom.
                        HistoryAnchor::Since(_) => self.return_to_latest(),
                        HistoryAnchor::Message(_) => {
                            self.toast_error = Some(NOT_FOUND.to_owned());
                        }
                    }
                    return;
                };
                self.with_chat_window(|win| {
                    win.load_page(&chat_id, page.messages, page.has_older, false)
                });
                self.has_newer_local_messages = page.has_newer;
                self.ask_group_sender_photos(&chat_id);
                self.jump_to(page.target, arrival);
            }
        }
    }

    /// Swaps a window that stops short of the newest message for the latest one.
    pub(super) fn return_to_latest(&mut self) {
        if !self.has_newer_local_messages {
            return;
        }
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        self.quote_jump = None;
        self.scrolled_from_bottom = 0.0;
        self.timeline_snap_pending = true;
        if let Some(store) = &self.demo_store {
            let (page, has_more) = store.initial_page(&chat_id);
            self.with_chat_window(|win| win.load_page(&chat_id, page, has_more, false));
            return;
        }
        self.send_backend(BackendCommand::LoadMessages {
            chat_id,
            before_ts: None,
            limit: ACTIVE_MESSAGE_WINDOW_LIMIT,
        });
    }
}

#[cfg(test)]
#[path = "history_jump_tests.rs"]
mod tests;
