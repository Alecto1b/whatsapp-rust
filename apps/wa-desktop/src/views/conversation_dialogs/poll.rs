use super::super::overlays::{dialog_header, modal};
use super::{DIALOG_WIDTH, field, footer, list_height};
use crate::backend::api::MAX_POLL_OPTIONS;
use crate::state::compose::{ComposeAction, POLL_QUESTION_ID, PollDraft};
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, palette, spacing, styles, typography};
use iced::widget::{button, column, container, row, scrollable, text, toggler};
use iced::{Alignment, Element, Length, Padding};

pub fn view<'a>(state: &'a AppState, draft: &'a PollDraft) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let submit = Message::Compose(ComposeAction::SubmitPoll);
    let label = |value: &'static str| {
        text(value)
            .size(typography::CHAT_PREVIEW)
            .color(p.text_secondary)
    };
    let removable = draft.options.len() > 2;

    let options = column(draft.options.iter().enumerate().map(|(index, option)| {
        let input = field(
            mode,
            None,
            "+ Add",
            option,
            move |value| Message::Compose(ComposeAction::PollOptionChanged(index, value)),
            submit.clone(),
        );
        let remove = removable.then(|| {
            button(icon(Icon::Close, 14.0, p.text_secondary))
                .padding(spacing::SM)
                .style(styles::icon_button(mode))
                .on_press(Message::Compose(ComposeAction::RemovePollOption(index)))
        });
        row![input]
            .push(remove)
            .spacing(spacing::XS)
            .align_y(Alignment::Center)
            .into()
    }))
    .spacing(spacing::SM);

    let add = (draft.options.len() < MAX_POLL_OPTIONS).then(|| {
        button(text("Add option").size(typography::CHAT_PREVIEW))
            .padding(Padding::from([6.0, 0.0]))
            .style(styles::text_link_button(mode))
            .on_press(Message::Compose(ComposeAction::AddPollOption))
    });

    let multiple = toggler(draft.allow_multiple)
        .label("Allow multiple answers")
        .text_size(typography::MENU_ITEM)
        .style(styles::toggler(mode))
        .on_toggle(|_| Message::Compose(ComposeAction::TogglePollMultiple));

    let fields = column![
        label("Question"),
        field(
            mode,
            Some(POLL_QUESTION_ID),
            "Ask question",
            &draft.question,
            |value| Message::Compose(ComposeAction::PollQuestionChanged(value)),
            submit.clone(),
        ),
        label("Options"),
        options,
    ]
    .push(add)
    .spacing(spacing::SM);

    modal(
        mode,
        DIALOG_WIDTH,
        column![
            dialog_header(mode, "Create poll", Message::Compose(ComposeAction::Cancel)),
            container(
                scrollable(container(fields).padding(Padding::ZERO.right(spacing::MD)))
                    .direction(styles::thin_scrollbar())
                    .style(styles::scrollbar(mode))
            )
            .max_height(list_height(state))
            .width(Length::Fill),
            multiple,
            footer(
                mode,
                Message::Compose(ComposeAction::Cancel),
                ("Send", draft.can_submit().then_some(submit)),
            ),
        ]
        .spacing(spacing::MD),
    )
}
