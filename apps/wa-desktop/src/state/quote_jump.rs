//! Clicking a quoted reply, the way WhatsApp Web's `Cmd.openChatAt` handles it: the quoted message
//! slides to the middle of the timeline over 400 ms, then its row flashes the accent colour at 35%
//! for 580 ms (`WAWebMessageWrapper` keyframes `50% { background-color: rgba(accent, .35) }`).

use super::starred::StarredPageScope;
use super::{AppState, Message, TIMELINE_ID};
use crate::model::{AppError, BackendCommand, ChatId, NavTab, StarredPageTicket, UiMessage};
use crate::theme::motion::cubic_bezier;
use iced::time::{Duration, Instant};
use iced::widget::operation::{self, AbsoluteOffset};
use iced::widget::{Id, selector};
use iced::{Rectangle, Subscription, Task};
use std::sync::Arc;

pub const QUOTE_TARGET_ID: &str = "quote-jump-target";
pub const QUOTE_FLASH_ALPHA: f32 = 0.35;
const SLIDE: Duration = Duration::from_millis(400);
const FLASH: Duration = Duration::from_millis(580);
const FLASH_CURVE: Curve = Curve((0.24, 0.91), (0.01, 0.99));
const SLIDE_WHILE_VISIBLE: Curve = Curve((0.7, 0.0), (0.3, 1.0));
const SLIDE_FROM_EDGE: Curve = Curve((0.88, 0.64), (0.13, 0.99));
/// Older pages loaded while looking for the quoted message before giving up.
const MAX_PAGES: u8 = 25;
const MEASURE_ATTEMPTS: u8 = 3;
const NOT_FOUND: &str = "Couldn't find message";

#[derive(Debug, Clone)]
pub enum QuoteJumpAction {
    Start(Arc<str>),
    Measured {
        ticket: QuoteMeasureTicket,
        row: Option<Rectangle>,
        timeline: Option<TimelineGeometry>,
    },
    Frame(Instant),
}

/// Identity of one asynchronous layout measurement, even for repeat clicks on a quote.
#[derive(Debug, Clone)]
pub struct QuoteMeasureTicket(Arc<()>);

impl PartialEq for QuoteMeasureTicket {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for QuoteMeasureTicket {}

/// Where the timeline is and how far its content is scrolled from the top.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimelineGeometry {
    pub viewport: Rectangle,
    pub content: Rectangle,
    pub from_top: f32,
}

impl TimelineGeometry {
    fn max_scroll(&self) -> f32 {
        (self.content.height - self.viewport.height).max(0.0)
    }

    /// The timeline anchors to the bottom, so its offsets count from there.
    fn bottom_offset(&self, from_top: f32) -> f32 {
        self.max_scroll() - from_top.clamp(0.0, self.max_scroll())
    }

    fn row_top(&self, row: Rectangle) -> f32 {
        row.y - self.content.y
    }

    fn shows(&self, row: Rectangle) -> bool {
        let top = self.row_top(row) - self.from_top;
        top >= 0.0 && top + row.height <= self.viewport.height
    }
}

/// The offset from the bottom that puts `row` in the middle of the timeline.
fn centred(row: Rectangle, timeline: TimelineGeometry) -> f32 {
    let top = timeline.row_top(row);
    let from_top = if row.height > timeline.viewport.height {
        top
    } else {
        top - (timeline.viewport.height - row.height) / 2.0
    };
    timeline.bottom_offset(from_top)
}

/// Where the slide starts: from the current offset when the row is already on screen, otherwise
/// from the edge the row sits beyond, like `openChatAt` aligning it there first.
fn slide_start(row: Rectangle, timeline: TimelineGeometry) -> (f32, Curve) {
    if timeline.shows(row) {
        return (
            timeline.bottom_offset(timeline.from_top),
            SLIDE_WHILE_VISIBLE,
        );
    }
    let top = timeline.row_top(row);
    let edge = if top < timeline.from_top {
        top
    } else {
        top + row.height - timeline.viewport.height
    };
    (timeline.bottom_offset(edge), SLIDE_FROM_EDGE)
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Curve((f32, f32), (f32, f32));

impl Curve {
    fn ease(self, t: f32) -> f32 {
        cubic_bezier(self.0, self.1, t)
    }
}

fn progress(started: Instant, now: Instant, duration: Duration) -> f32 {
    (now.saturating_duration_since(started).as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0)
}

/// The flash rises to its peak halfway and falls back, each half on the flash curve.
fn flash_alpha(t: f32) -> f32 {
    let height = if t < 0.5 {
        FLASH_CURVE.ease(t * 2.0)
    } else {
        1.0 - FLASH_CURVE.ease((t - 0.5) * 2.0)
    };
    QUOTE_FLASH_ALPHA * height
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    /// The chat was just opened and its first page is on the way.
    Opening,
    Loading {
        pages: u8,
    },
    Measuring {
        due: bool,
        attempts: u8,
    },
    Sliding {
        from: f32,
        to: f32,
        curve: Curve,
        started: Option<Instant>,
    },
    Flashing {
        started: Option<Instant>,
    },
}

#[derive(Debug, Clone, PartialEq)]
struct WaitingStarredPage {
    ticket: StarredPageTicket,
    scope: StarredPageScope,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QuoteJump {
    target: Arc<str>,
    starred_chat: Option<ChatId>,
    first_page: Option<WaitingStarredPage>,
    measure_ticket: Option<QuoteMeasureTicket>,
    phase: Phase,
    now: Option<Instant>,
}

impl QuoteJump {
    fn flash(&self) -> f32 {
        match (self.phase, self.now) {
            (
                Phase::Flashing {
                    started: Some(started),
                },
                Some(now),
            ) => flash_alpha(progress(started, now, FLASH)),
            _ => 0.0,
        }
    }
}

fn measure(ticket: QuoteMeasureTicket) -> Task<Message> {
    selector::find(Id::new(QUOTE_TARGET_ID)).then(move |row| {
        let ticket = ticket.clone();
        selector::find(Id::new(TIMELINE_ID)).map(move |timeline| {
            Message::QuoteJump(QuoteJumpAction::Measured {
                ticket: ticket.clone(),
                row: row.as_ref().map(selector::Target::bounds),
                timeline: timeline.and_then(|target| match target {
                    selector::Target::Scrollable {
                        bounds,
                        content_bounds,
                        translation,
                        ..
                    } => Some(TimelineGeometry {
                        viewport: bounds,
                        content: content_bounds,
                        from_top: translation.y,
                    }),
                    _ => None,
                }),
            })
        })
    })
}

fn scroll_to(from_bottom: f32) -> Task<Message> {
    operation::scroll_to(
        TIMELINE_ID,
        AbsoluteOffset {
            x: None,
            y: Some(from_bottom),
        },
    )
}

impl AppState {
    pub(super) fn handle_quote_jump(&mut self, action: QuoteJumpAction) -> Task<Message> {
        match action {
            QuoteJumpAction::Start(target) => {
                self.quote_jump = Some(QuoteJump {
                    target,
                    starred_chat: None,
                    first_page: None,
                    measure_ticket: None,
                    phase: Phase::Loading { pages: 0 },
                    now: None,
                });
                self.continue_quote_jump();
                Task::none()
            }
            QuoteJumpAction::Measured {
                ticket,
                row,
                timeline,
            } => self.quote_measured(&ticket, row, timeline),
            QuoteJumpAction::Frame(at) => self.quote_frame(at),
        }
    }

    /// Opens the chat of a message found outside it, then goes to that message.
    pub(super) fn open_at_message(&mut self, chat_id: ChatId, message_id: Arc<str>) {
        self.open_at_message_with_starred_chat(chat_id, message_id, None);
    }

    pub(super) fn open_at_starred_message(&mut self, chat_id: ChatId, message_id: Arc<str>) {
        if self.demo_store.is_some() {
            // Demo selection installs its page synchronously from the same synthetic store.
            self.open_at_message_with_starred_chat(chat_id.clone(), message_id, Some(chat_id));
            return;
        }
        let Some(scope) = self.starred_page_scope() else {
            self.quote_jump = None;
            self.toast_error = Some(NOT_FOUND.to_owned());
            return;
        };
        self.select_chat_with_first_load(chat_id, move |state, id| {
            let ticket = StarredPageTicket::issue();
            state.quote_jump = Some(QuoteJump {
                target: message_id,
                starred_chat: Some(id.clone()),
                first_page: Some(WaitingStarredPage {
                    ticket: ticket.clone(),
                    scope,
                }),
                measure_ticket: None,
                phase: Phase::Opening,
                now: None,
            });
            let queued = state.backend.as_ref().is_some_and(|backend| {
                backend.try_send(BackendCommand::LoadStarredFirstPage {
                    ticket,
                    chat_id: id.clone(),
                })
            });
            if !queued {
                // A rejected command cannot produce a completion. A new click may retry.
                state.quote_jump = None;
                state.toast_error = Some(NOT_FOUND.to_owned());
            }
        });
    }

    pub(super) fn cancel_waiting_starred_page(&mut self) {
        if self
            .quote_jump
            .as_ref()
            .is_some_and(|jump| jump.first_page.is_some())
        {
            self.quote_jump = None;
        }
    }

    pub(super) fn finish_starred_first_page(
        &mut self,
        ticket: StarredPageTicket,
        chat_id: ChatId,
        outcome: Result<(Vec<UiMessage>, bool), AppError>,
    ) {
        let Some(jump) = self.quote_jump.as_ref() else {
            return;
        };
        let Some(waiting) = &jump.first_page else {
            return;
        };
        if waiting.ticket != ticket || jump.starred_chat.as_ref() != Some(&chat_id) {
            // Neither stale success nor stale failure may touch this visit's timeline or intent.
            return;
        }
        if self.active_chat_id.as_ref() != Some(&chat_id)
            || self.known_locked(&chat_id)
            || !self.listed_starred_message(&chat_id, &jump.target)
            || !matches!(self.nav_tab, NavTab::Chats | NavTab::Archived)
            || self.starred_page_scope().as_ref() != Some(&waiting.scope)
        {
            self.quote_jump = None;
            return;
        }
        let target = Arc::clone(&jump.target);
        let Ok((rows, more)) = outcome else {
            self.quote_jump = None;
            self.toast_error = Some(NOT_FOUND.to_owned());
            return;
        };
        if rows
            .iter()
            .any(|row| row.chat_id != chat_id || (row.id == target && !row.is_starred))
        {
            self.quote_jump = None;
            self.toast_error = Some(NOT_FOUND.to_owned());
            return;
        }
        if !self.install_message_page(&chat_id, rows, more, false) {
            self.quote_jump = None;
            return;
        }
        if let Some(jump) = &mut self.quote_jump {
            jump.first_page = None;
        }
        self.quote_jump_chat_opened();
        self.ask_group_sender_photos(&chat_id);
    }

    fn open_at_message_with_starred_chat(
        &mut self,
        chat_id: ChatId,
        message_id: Arc<str>,
        starred_chat: Option<ChatId>,
    ) {
        self.handle_select_chat(chat_id);
        let loaded = self.messages.iter().any(|msg| msg.id == message_id);
        self.quote_jump = Some(QuoteJump {
            target: message_id,
            starred_chat,
            first_page: None,
            measure_ticket: None,
            phase: if loaded || self.demo_store.is_some() {
                Phase::Loading { pages: 0 }
            } else {
                Phase::Opening
            },
            now: None,
        });
        self.continue_quote_jump();
    }

    /// Retire only Starred navigation when newer chat metadata locks its destination.
    pub(super) fn cancel_locked_starred_jump(&mut self) {
        if self
            .quote_jump
            .as_ref()
            .and_then(|jump| jump.starred_chat.as_ref())
            .is_some_and(|chat_id| self.known_locked(chat_id))
        {
            self.quote_jump = None;
        }
    }

    /// The first page of a chat that a jump is waiting for has arrived.
    pub(super) fn quote_jump_chat_opened(&mut self) {
        if self
            .quote_jump
            .as_ref()
            .is_some_and(|jump| jump.phase == Phase::Opening && jump.first_page.is_none())
        {
            self.set_quote_phase(Phase::Loading { pages: 0 });
            self.continue_quote_jump();
        }
    }

    /// Pages back through the chat until the quoted message is loaded, then asks for its place.
    pub(super) fn continue_quote_jump(&mut self) {
        loop {
            let Some(jump) = &self.quote_jump else {
                return;
            };
            let Phase::Loading { pages } = jump.phase else {
                return;
            };
            if self.messages.iter().any(|msg| msg.id == jump.target) {
                self.set_quote_phase(Phase::Measuring {
                    due: true,
                    attempts: 0,
                });
                return;
            }
            if pages >= MAX_PAGES || !self.has_more_local_messages {
                self.quote_jump = None;
                self.toast_error = Some(NOT_FOUND.to_owned());
                return;
            }
            self.set_quote_phase(Phase::Loading { pages: pages + 1 });
            self.handle_load_older_messages();
            if self.loading_older_messages {
                return;
            }
        }
    }

    fn set_quote_phase(&mut self, phase: Phase) {
        if let Some(jump) = &mut self.quote_jump {
            jump.phase = phase;
        }
    }

    pub(super) fn take_quote_measure(&mut self) -> Option<Task<Message>> {
        let jump = self.quote_jump.as_mut()?;
        let Phase::Measuring {
            due: true,
            attempts,
        } = jump.phase
        else {
            return None;
        };
        jump.phase = Phase::Measuring {
            due: false,
            attempts,
        };
        let ticket = QuoteMeasureTicket(Arc::new(()));
        jump.measure_ticket = Some(ticket.clone());
        Some(measure(ticket))
    }

    #[cfg(test)]
    pub(crate) fn quote_measure_ticket_for_test(&self) -> Option<QuoteMeasureTicket> {
        self.quote_jump.as_ref()?.measure_ticket.clone()
    }

    fn quote_measured(
        &mut self,
        ticket: &QuoteMeasureTicket,
        row: Option<Rectangle>,
        timeline: Option<TimelineGeometry>,
    ) -> Task<Message> {
        let Some(jump) = &self.quote_jump else {
            return Task::none();
        };
        let Phase::Measuring {
            due: false,
            attempts,
        } = jump.phase
        else {
            return Task::none();
        };
        if jump.measure_ticket.as_ref() != Some(ticket) {
            return Task::none();
        }
        let (Some(row), Some(timeline)) = (row, timeline) else {
            if attempts + 1 < MEASURE_ATTEMPTS {
                self.set_quote_phase(Phase::Measuring {
                    due: true,
                    attempts: attempts + 1,
                });
            } else {
                self.quote_jump = None;
            }
            return Task::none();
        };
        let to = centred(row, timeline);
        if self.motion.reduced() {
            self.quote_jump = None;
            return scroll_to(to);
        }
        let (from, curve) = slide_start(row, timeline);
        self.set_quote_phase(Phase::Sliding {
            from,
            to,
            curve,
            started: None,
        });
        scroll_to(from)
    }

    fn quote_frame(&mut self, at: Instant) -> Task<Message> {
        let Some(jump) = &mut self.quote_jump else {
            return Task::none();
        };
        let now = jump.now.map_or(at, |now| now.max(at));
        jump.now = Some(now);
        match jump.phase {
            Phase::Sliding {
                from,
                to,
                curve,
                started,
            } => {
                let started = started.unwrap_or(now);
                let t = progress(started, now, SLIDE);
                jump.phase = if t >= 1.0 {
                    Phase::Flashing { started: None }
                } else {
                    Phase::Sliding {
                        from,
                        to,
                        curve,
                        started: Some(started),
                    }
                };
                scroll_to(from + (to - from) * curve.ease(t))
            }
            Phase::Flashing { started } => {
                let started = started.unwrap_or(now);
                if progress(started, now, FLASH) >= 1.0 {
                    self.quote_jump = None;
                } else {
                    jump.phase = Phase::Flashing {
                        started: Some(started),
                    };
                }
                Task::none()
            }
            Phase::Opening | Phase::Loading { .. } | Phase::Measuring { .. } => Task::none(),
        }
    }

    pub(super) fn quote_jump_frames(&self) -> Option<Subscription<Message>> {
        self.quote_jump
            .as_ref()
            .filter(|jump| matches!(jump.phase, Phase::Sliding { .. } | Phase::Flashing { .. }))
            .map(|_| {
                iced::window::frames().map(|at| Message::QuoteJump(QuoteJumpAction::Frame(at)))
            })
    }

    /// The flash strength of `message_id`'s row while a jump is heading to it.
    pub fn quote_jump_row(&self, message_id: &str) -> Option<f32> {
        self.quote_jump
            .as_ref()
            .filter(|jump| jump.target.as_ref() == message_id)
            .map(QuoteJump::flash)
    }
}

#[cfg(test)]
#[path = "quote_jump_tests.rs"]
mod tests;
