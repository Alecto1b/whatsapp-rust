//! Searchable multi-select lists: forward targets and contacts to share.

use super::super::avatar::{AvatarSubject, avatar};
use super::super::overlays::{check_indicator, dialog_header, modal, round_action};
use super::{DIALOG_WIDTH, field, footer, list_height, pill_button};
use crate::model::ThemeMode;
use crate::state::compose::{CONTACT_SEARCH_ID, ComposeAction, ContactPicker, DemoContactStage};
use crate::state::selection::{FORWARD_SEARCH_ID, ForwardAction, ForwardDraft};
use crate::state::{AppState, Message};
use crate::theme::{Icon, layout, palette, spacing, styles, typography};
use iced::widget::{button, column, container, row, scrollable, text};
use iced::{Alignment, Element, Length, Padding};
use std::path::Path;

struct PickerRow<'a> {
    subject: AvatarSubject,
    avatar_path: Option<&'a Path>,
    title: &'a str,
    detail: Option<&'a str>,
    checked: bool,
    toggle: Message,
}

struct Picker<'a, Query> {
    title: &'static str,
    close: Message,
    search_id: &'static str,
    query: &'a str,
    on_query: Query,
    rows: Vec<PickerRow<'a>>,
    chosen: Vec<&'a str>,
    send: Message,
}

pub fn forward<'a>(state: &'a AppState, draft: &'a ForwardDraft) -> Element<'a, Message> {
    let rows = state
        .forward_candidates()
        .into_iter()
        .map(|chat| PickerRow {
            subject: AvatarSubject::of_summary(chat),
            avatar_path: chat.avatar_path.as_deref(),
            title: chat.title.as_ref(),
            detail: None,
            checked: draft.targets.contains(&chat.id),
            toggle: Message::Forward(ForwardAction::ToggleTarget(chat.id.clone())),
        })
        .collect();
    let chosen = draft
        .targets
        .iter()
        .filter_map(|target| state.chats.iter().find(|chat| &chat.id == target))
        .map(|chat| chat.title.as_ref())
        .collect();

    view(
        state,
        Picker {
            title: "Forward message to",
            close: Message::Forward(ForwardAction::Cancel),
            search_id: FORWARD_SEARCH_ID,
            query: &draft.query,
            on_query: |query| Message::Forward(ForwardAction::QueryChanged(query)),
            rows,
            chosen,
            send: Message::Forward(ForwardAction::Send),
        },
    )
}

pub fn contacts<'a>(state: &'a AppState, picker: &'a ContactPicker) -> Element<'a, Message> {
    let cancel = match &picker.demo_stage {
        Some(DemoContactStage::Pick(ticket) | DemoContactStage::Review { ticket, .. }) => {
            Message::Compose(ComposeAction::CancelDemoContacts(ticket.clone()))
        }
        None => Message::Compose(ComposeAction::Cancel),
    };
    if !state.contact_picker_render_current(picker) {
        let mode = state.theme_mode;
        if picker.demo_stage.is_some() {
            return modal(
                mode,
                DIALOG_WIDTH,
                column![
                    dialog_header(mode, "Demo contact unavailable", cancel.clone()),
                    text("Return to the active fictional chat."),
                    footer(mode, cancel, ("Confirm demo share", None)),
                ]
                .spacing(spacing::MD),
            );
        }
        // No ticket exists for this mixed-state legacy snapshot. Reconcile
        // retires it; render no names, numbers, Send or unscoped dismiss action.
        return modal(
            mode,
            DIALOG_WIDTH,
            column![
                text("Contact picker unavailable"),
                text("No contacts can be shared from this state."),
            ]
            .spacing(spacing::MD),
        );
    }
    let (send, demo_ticket) = match &picker.demo_stage {
        Some(DemoContactStage::Pick(ticket)) => (
            ComposeAction::ReviewDemoContacts(ticket.clone()),
            Some(ticket.clone()),
        ),
        Some(DemoContactStage::Review {
            ticket,
            destination,
            cards,
        }) => {
            let mode = state.theme_mode;
            let details = column(cards.iter().map(|(_, card)| {
                column![text(card.name.as_str()), text(card.phone.as_str())].into()
            }));
            let back = Message::Compose(ComposeAction::BackFromDemoContactReview(ticket.clone()));
            let confirm = Message::Compose(ComposeAction::ConfirmDemoContacts(ticket.clone()));
            return modal(
                mode,
                DIALOG_WIDTH,
                column![
                    dialog_header(mode, "Review contacts", cancel.clone()),
                    text("Fictional demo · local simulation only"),
                    text("Share with"),
                    text(destination.as_ref()),
                    scrollable(details).height(Length::Fixed(list_height(state))),
                    pill_button("Back")
                        .style(styles::secondary_pill_button(mode))
                        .on_press(back),
                    footer(mode, cancel, ("Confirm demo share", Some(confirm))),
                ]
                .spacing(spacing::MD),
            );
        }
        None => (ComposeAction::SendContacts, None),
    };
    let rows = state
        .contact_candidates()
        .into_iter()
        .map(|contact| PickerRow {
            subject: AvatarSubject::Person,
            avatar_path: None,
            title: contact.name.as_ref(),
            detail: Some(&contact.phone),
            checked: picker.selected.contains(&contact.jid),
            toggle: Message::Compose(match &demo_ticket {
                Some(ticket) => ComposeAction::ToggleDemoContact {
                    ticket: ticket.clone(),
                    jid: contact.jid.clone(),
                },
                None => ComposeAction::ToggleContact(contact.jid.clone()),
            }),
        })
        .collect();
    let chosen = picker
        .selected
        .iter()
        .filter_map(|jid| state.library.contacts.iter().find(|c| &c.jid == jid))
        .map(|contact| contact.name.as_ref())
        .collect();

    view(
        state,
        Picker {
            title: if picker.demo_stage.is_some() {
                "Select contacts"
            } else {
                "Send contacts"
            },
            close: cancel,
            search_id: CONTACT_SEARCH_ID,
            query: &picker.query,
            on_query: move |query| {
                Message::Compose(match &demo_ticket {
                    Some(ticket) => ComposeAction::DemoContactQueryChanged {
                        ticket: ticket.clone(),
                        query,
                    },
                    None => ComposeAction::ContactQueryChanged(query),
                })
            },
            rows,
            chosen,
            send: Message::Compose(send),
        },
    )
}

fn view<'a>(
    state: &'a AppState,
    picker: Picker<'a, impl Fn(String) -> Message + 'a>,
) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let send = (!picker.chosen.is_empty()).then(|| picker.send.clone());
    let action = if matches!(
        &picker.send,
        Message::Compose(ComposeAction::ReviewDemoContacts(_))
    ) {
        pill_button("Review")
            .style(styles::primary_pill_button(mode))
            .on_press_maybe(send)
            .into()
    } else {
        round_action(mode, Icon::Send, send)
    };

    let list: Element<'a, Message> = if picker.rows.is_empty() {
        container(
            text("No results found")
                .size(typography::CHAT_PREVIEW)
                .color(p.text_secondary),
        )
        .padding(spacing::MD)
        .into()
    } else {
        column(picker.rows.into_iter().map(|entry| picker_row(mode, entry))).into()
    };

    let chosen = row![
        text(picker.chosen.join(", "))
            .size(typography::CHAT_PREVIEW)
            .color(p.text_secondary)
            .shaping(text::Shaping::Advanced)
            .width(Length::Fill),
        action,
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center);

    modal(
        mode,
        DIALOG_WIDTH,
        column![
            dialog_header(mode, picker.title, picker.close),
            field(
                mode,
                Some(picker.search_id),
                "Search name or number",
                picker.query,
                picker.on_query,
                picker.send,
            ),
            scrollable(list)
                .height(Length::Fixed(list_height(state)))
                .direction(styles::thin_scrollbar())
                .style(styles::scrollbar(mode)),
            chosen,
        ]
        .spacing(spacing::MD),
    )
}

fn picker_row<'a>(mode: ThemeMode, entry: PickerRow<'a>) -> Element<'a, Message> {
    let p = palette(mode);
    let identity = column![
        text(entry.title)
            .size(typography::CHAT_TITLE)
            .color(p.text_primary)
            .shaping(text::Shaping::Advanced)
            .wrapping(text::Wrapping::None),
    ]
    .push(entry.detail.map(|detail| {
        text(detail)
            .size(typography::CONV_SUBTITLE)
            .color(p.text_secondary)
    }))
    .width(Length::Fill)
    .clip(true);

    button(
        row![
            check_indicator(mode, entry.checked, false),
            avatar(
                mode,
                entry.subject,
                entry.avatar_path,
                layout::AVATAR_HEADER
            ),
            identity,
        ]
        .spacing(spacing::MD)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([spacing::SM, spacing::SM]))
    .style(styles::menu_item_button(mode))
    .on_press(entry.toggle)
    .into()
}
