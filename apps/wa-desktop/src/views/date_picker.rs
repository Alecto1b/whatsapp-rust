//! The "Jump to date" button of in-chat search and its calendar (`WAWebDatePickerContainer`).

use super::conversation::header_icon_button;
use super::popover::{Anchor, popover};
use super::{FONT_MEDIUM, horizontal_divider};
use crate::model::{Popup, ThemeMode};
use crate::state::history_jump::{DatePicker, HistoryJumpAction, weeks};
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, palette, spacing, styles, typography};
use chrono::{Datelike, NaiveDate};
use iced::widget::{Id, button, column, container, row, space, text};
use iced::{Alignment, Element, Length, Padding};

pub const JUMP_TO_DATE_ID: &str = "jump-to-date";
const DAY_SIZE: f32 = 32.0;
const DAY_GAP: f32 = 4.0;
const WIDTH: f32 = 7.0 * DAY_SIZE + 6.0 * DAY_GAP + 2.0 * spacing::MD;
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

pub fn day_id(day: NaiveDate) -> String {
    format!("calendar-day-{day}")
}

pub(super) fn jump_button(state: &AppState) -> Element<'_, Message> {
    let open = state.popup == Popup::DatePicker;
    let trigger = container(header_icon_button(
        state.theme_mode,
        Icon::CalendarSearch,
        open,
        "Jump to date",
        Message::TogglePopup(Popup::DatePicker),
    ))
    .id(JUMP_TO_DATE_ID);
    popover(
        trigger,
        open.then(|| calendar(state)),
        Anchor::BelowLeft,
        WIDTH,
    )
    .reveal(state.motion.menu())
    .into()
}

fn calendar(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let picker = &state.date_picker;
    let selected = picker.selected(state.active_chat_id.as_ref());
    let weekdays = row(WEEKDAYS.map(|name| {
        container(
            text(name)
                .size(typography::BUBBLE_TIME)
                .color(palette(mode).text_secondary),
        )
        .center_x(Length::Fixed(DAY_SIZE))
        .into()
    }))
    .spacing(DAY_GAP);
    let days = weeks(picker.month()).into_iter().map(|week| {
        row(week.map(|day| day_cell(mode, picker, selected, day)))
            .spacing(DAY_GAP)
            .into()
    });

    container(
        column![
            month_row(mode, picker),
            weekdays,
            horizontal_divider(mode),
            column(days).spacing(DAY_GAP),
        ]
        .spacing(spacing::SM),
    )
    .width(Length::Fixed(WIDTH))
    .padding(Padding::from([spacing::SM, spacing::MD]))
    .style(styles::menu_panel(mode))
    .into()
}

fn month_row(mode: ThemeMode, picker: &DatePicker) -> Element<'_, Message> {
    row![
        text(picker.month().format("%B %Y").to_string())
            .size(typography::MENU_ITEM)
            .font(FONT_MEDIUM)
            .color(palette(mode).text_primary),
        space().width(Length::Fill),
        month_button(mode, Icon::ChevronLeft, picker.previous_month()),
        month_button(mode, Icon::ChevronRight, picker.next_month()),
    ]
    .align_y(Alignment::Center)
    .into()
}

fn month_button<'a>(mode: ThemeMode, kind: Icon, month: Option<NaiveDate>) -> Element<'a, Message> {
    let p = palette(mode);
    let tint = if month.is_some() {
        p.text_primary
    } else {
        p.text_disabled
    };
    let id = match kind {
        Icon::ChevronLeft => "calendar-previous-month",
        _ => "calendar-next-month",
    };
    container(
        button(
            container(icon(kind, 20.0, tint))
                .center_x(Length::Fill)
                .center_y(Length::Fill),
        )
        .width(Length::Fixed(DAY_SIZE))
        .height(Length::Fixed(DAY_SIZE))
        .padding(0)
        .style(styles::icon_button(mode))
        .on_press_maybe(
            month.map(|month| Message::HistoryJump(HistoryJumpAction::ShowMonth(month))),
        ),
    )
    .id(Id::new(id))
    .into()
}

fn day_cell<'a>(
    mode: ThemeMode,
    picker: &DatePicker,
    selected: NaiveDate,
    day: NaiveDate,
) -> Element<'a, Message> {
    let in_month = day.month() == picker.month().month();
    let allowed = picker.allows(day);
    container(
        button(
            container(text(day.day()).size(typography::CHAT_PREVIEW))
                .center_x(Length::Fill)
                .center_y(Length::Fill),
        )
        .width(Length::Fixed(DAY_SIZE))
        .height(Length::Fixed(DAY_SIZE))
        .padding(0)
        .style(styles::calendar_day(mode, day == selected, in_month))
        .on_press_maybe(allowed.then_some(Message::HistoryJump(HistoryJumpAction::PickDay(day)))),
    )
    .id(Id::from(day_id(day)))
    .into()
}
