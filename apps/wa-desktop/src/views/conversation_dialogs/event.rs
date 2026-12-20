use super::super::overlays::{dialog_header, modal};
use super::{DIALOG_WIDTH, field, footer};
use crate::model::ThemeMode;
use crate::state::Message;
use crate::state::compose::{ComposeAction, EVENT_NAME_ID, EventDraft};
use crate::theme::spacing;
use iced::widget::{column, row};
use iced::{Element, Length};

pub fn view<'a>(mode: ThemeMode, draft: &'a EventDraft) -> Element<'a, Message> {
    let submit = Message::Compose(ComposeAction::SubmitEvent);
    let input = |id, placeholder, value, change: fn(String) -> ComposeAction| {
        field(
            mode,
            id,
            placeholder,
            value,
            move |text| Message::Compose(change(text)),
            submit.clone(),
        )
    };
    let ready = [&draft.name, &draft.date, &draft.time]
        .iter()
        .all(|value| !value.trim().is_empty());

    modal(
        mode,
        DIALOG_WIDTH,
        column![
            dialog_header(
                mode,
                "Create event",
                Message::Compose(ComposeAction::Cancel)
            ),
            input(
                Some(EVENT_NAME_ID),
                "Event name",
                &draft.name,
                ComposeAction::EventNameChanged,
            ),
            input(
                None,
                "Description (optional)",
                &draft.description,
                ComposeAction::EventDescriptionChanged,
            ),
            input(
                None,
                "Location (optional)",
                &draft.location,
                ComposeAction::EventLocationChanged,
            ),
            row![
                input(
                    None,
                    "Date (YYYY-MM-DD)",
                    &draft.date,
                    ComposeAction::EventDateChanged,
                )
                .width(Length::FillPortion(3)),
                input(
                    None,
                    "Time (HH:MM)",
                    &draft.time,
                    ComposeAction::EventTimeChanged,
                )
                .width(Length::FillPortion(2)),
            ]
            .spacing(spacing::SM),
            row![
                input(
                    None,
                    "End date (optional, YYYY-MM-DD)",
                    &draft.end_date,
                    ComposeAction::EventEndDateChanged,
                )
                .width(Length::FillPortion(3)),
                input(
                    None,
                    "End time (HH:MM)",
                    &draft.end_time,
                    ComposeAction::EventEndTimeChanged,
                )
                .width(Length::FillPortion(2)),
            ]
            .spacing(spacing::SM),
            footer(
                mode,
                Message::Compose(ComposeAction::Cancel),
                ("Send", ready.then_some(submit.clone())),
            ),
        ]
        .spacing(spacing::MD),
    )
}
