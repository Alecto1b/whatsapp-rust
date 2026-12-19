use super::avatar::{AvatarSubject, avatar};
use super::member_picker::{self, PickerScreen, back_header, round_button};
use crate::state::group_info::{GroupSubjectDraftError, checked_group_subject};
use crate::state::groups::{GroupAction, NEW_GROUP_SEARCH_ID, NewGroup, NewGroupStep};
use crate::state::{AppState, Message};
use crate::theme::{Icon, palette, spacing, styles, typography};
use iced::widget::{column, container, space, text, text_input};
use iced::{Element, Length, Padding};

const GROUP_ICON_SIZE: f32 = 200.0;

pub(super) fn view<'a>(state: &'a AppState, draft: &'a NewGroup) -> Element<'a, Message> {
    match draft.step {
        NewGroupStep::Members => member_picker::view(
            state,
            PickerScreen {
                header: back_header(
                    state.theme_mode,
                    Message::Groups(GroupAction::Back),
                    "Add group members",
                ),
                picker: &draft.picker,
                search_id: NEW_GROUP_SEARCH_ID,
                people: state.people_matching(&draft.picker.query),
                next: (Icon::ArrowForward, Message::Groups(GroupAction::Next)),
            },
        ),
        NewGroupStep::Subject => subject_step(state, draft),
    }
}

fn subject_step<'a>(state: &'a AppState, draft: &'a NewGroup) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let group_icon = container(avatar(mode, AvatarSubject::Group, None, GROUP_ICON_SIZE))
        .width(Length::Fill)
        .padding(Padding::from([spacing::XL, 0.0]))
        .center_x(Length::Fill);
    let status = checked_group_subject(&draft.subject);
    let submit = (!draft.creating && !draft.picker.picked.is_empty() && status.is_ok())
        .then_some(Message::Groups(GroupAction::Create));
    let subject = text_input("Group subject", &draft.subject)
        .on_input_maybe(
            (!draft.creating)
                .then_some(|subject| Message::Groups(GroupAction::SubjectChanged(subject))),
        )
        .on_submit_maybe(submit.clone())
        .size(typography::CHAT_TITLE)
        .padding(Padding::from([spacing::SM, 0.0]))
        .style(styles::search_input_borderless(mode));
    let underline = container(space())
        .width(Length::Fill)
        .height(Length::Fixed(2.0))
        .style(move |_theme| container::Style {
            background: Some(iced::Background::Color(p.accent)),
            ..Default::default()
        });
    let create =
        (!draft.subject.trim().is_empty()).then(|| round_button(mode, Icon::CheckSingle, submit));
    let hint = status
        .err()
        .filter(|error| matches!(error, GroupSubjectDraftError::TooLong(_)))
        .map(|error| {
            text(error.hint())
                .size(typography::INFO_META)
                .color(p.danger)
        });
    column![
        back_header(mode, Message::Groups(GroupAction::Back), "New group"),
        group_icon,
        container(column![subject, underline].push(hint))
            .padding(Padding::from([0.0, spacing::XL])),
        space::vertical(),
    ]
    .push(create)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}
