use super::super::overlays::check_indicator;
use super::super::popover::{Anchor, popover};
use crate::model::{MessageContent, PollOptionView, Popup, ThemeMode, UiMessage};
use crate::state::Message;
use crate::state::compose::ComposeAction;
use crate::theme::{Icon, icon, palette, radius, spacing, styles, typography};
use iced::border;
use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Alignment, Background, Element, Length, Padding};
use std::sync::Arc;

const POLL_WIDTH: f32 = 272.0;
const TRACK_WIDTH: f32 = 244.0;
const TRACK_HEIGHT: f32 = 6.0;

const PANEL_WIDTH: f32 = 280.0;
const PANEL_CONTENT_HEIGHT: f32 = 210.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Controls {
    Normal,
    InspectingThisPoll,
    InspectingAnotherPoll,
    SelectingMessages,
}

impl Controls {
    pub(super) fn for_message(popup: &Popup, msg: &UiMessage, selecting: bool) -> Self {
        if selecting {
            return Self::SelectingMessages;
        }
        match popup {
            Popup::PollResults(chat, id) if *chat == msg.chat_id && *id == msg.id => {
                Self::InspectingThisPoll
            }
            Popup::PollResults(..) => Self::InspectingAnotherPoll,
            _ => Self::Normal,
        }
    }
}

/// Poll records available on this device are not a complete voter history.
/// An option tally contains selections, not distinct voters or identities.
struct LocalPollResults {
    selections: u64,
}

impl LocalPollResults {
    fn from_options(options: &[PollOptionView]) -> Self {
        Self {
            selections: options.iter().map(|option| u64::from(option.votes)).sum(),
        }
    }

    fn summary(&self) -> String {
        match self.selections {
            0 => "No selections recorded on this device".to_string(),
            1 => "1 selection recorded on this device".to_string(),
            n => format!("{n} selections recorded on this device"),
        }
    }

    fn option_label(&self, votes: u32) -> String {
        if self.selections == 0 {
            "—".to_string()
        } else {
            votes.to_string()
        }
    }

    fn option_share(&self, votes: u32) -> f32 {
        if self.selections == 0 {
            0.0
        } else {
            votes as f32 / self.selections as f32
        }
    }
}

pub(super) fn view<'a>(
    mode: ThemeMode,
    msg: &'a UiMessage,
    controls: Controls,
) -> Option<Element<'a, Message>> {
    let MessageContent::Poll {
        question, options, ..
    } = &msg.content
    else {
        return None;
    };
    let p = palette(mode);
    let header = row![
        icon(Icon::Poll, 16.0, p.accent),
        text(question)
            .size(typography::MESSAGE_BODY)
            .font(super::medium_font())
            .color(p.text_primary)
            .shaping(text::Shaping::Advanced)
            .wrapping(text::Wrapping::WordOrGlyph),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center);

    let results = LocalPollResults::from_options(options);
    let choices = column(options.iter().enumerate().map(|(index, option)| {
        // Pressing outside the inspector to dismiss it must not also start a vote.
        let vote = (controls == Controls::Normal).then(|| {
            Message::Compose(ComposeAction::VotePoll {
                message_id: Arc::clone(&msg.id),
                option_index: index,
            })
        });
        choice(mode, option, &results, vote)
    }))
    .spacing(spacing::XS);

    let mut card = column![
        header,
        choices,
        text(results.summary())
            .size(typography::BUBBLE_TIME)
            .color(p.text_muted),
    ]
    .spacing(spacing::SM)
    .width(Length::Fixed(POLL_WIDTH));
    if matches!(controls, Controls::Normal | Controls::InspectingThisPoll) {
        let trigger = button(text("View votes").color(p.accent))
            .style(styles::menu_item_button(mode))
            .on_press(Message::TogglePopup(Popup::PollResults(
                msg.chat_id.clone(),
                Arc::clone(&msg.id),
            )));
        let panel = (controls == Controls::InspectingThisPoll)
            .then(|| results_panel(mode, question, options, &results));
        card = card.push(popover(trigger, panel, Anchor::BelowLeft, PANEL_WIDTH));
    }
    Some(card.into())
}

fn results_panel<'a>(
    mode: ThemeMode,
    question: &'a str,
    options: &'a [PollOptionView],
    results: &LocalPollResults,
) -> Element<'a, Message> {
    let p = palette(mode);
    let list = column(options.iter().map(|option| {
        row![
            text(option.name.as_str())
                .color(p.text_primary)
                .size(typography::MENU_ITEM)
                .width(Length::Fill)
                .shaping(text::Shaping::Advanced)
                .wrapping(text::Wrapping::WordOrGlyph),
            text(results.option_label(option.votes))
                .color(p.text_secondary)
                .size(typography::MENU_ITEM),
        ]
        .spacing(spacing::MD)
        .into()
    }))
    .spacing(spacing::SM);
    container(
        column![
            text("Poll results")
                .size(typography::SECTION_TITLE)
                .color(p.text_primary),
            text(results.summary())
                .size(typography::CHAT_PREVIEW)
                .color(p.text_secondary),
            text("This device may be missing votes.")
                .size(typography::CHAT_PREVIEW)
                .color(p.text_secondary),
            container(
                scrollable(
                    column![
                        text(question)
                            .size(typography::MESSAGE_BODY)
                            .color(p.text_secondary)
                            .shaping(text::Shaping::Advanced)
                            .wrapping(text::Wrapping::WordOrGlyph),
                        list,
                    ]
                    .spacing(spacing::SM),
                )
                .direction(styles::thin_scrollbar())
                .style(styles::scrollbar(mode)),
            )
            .max_height(PANEL_CONTENT_HEIGHT),
            button(text("Close results").color(p.accent))
                .style(styles::menu_item_button(mode))
                .on_press(Message::ClosePopup),
        ]
        .spacing(spacing::SM),
    )
    .width(Length::Fixed(PANEL_WIDTH))
    .padding(spacing::MD)
    .style(styles::menu_panel(mode))
    .into()
}

fn bar<'a>(width: f32, color: iced::Color) -> Element<'a, Message> {
    container(
        space()
            .width(Length::Fixed(width))
            .height(Length::Fixed(TRACK_HEIGHT)),
    )
    .style(move |_theme| container::Style {
        background: Some(Background::Color(color)),
        border: border::rounded(radius::PILL),
        ..Default::default()
    })
    .into()
}

fn choice<'a>(
    mode: ThemeMode,
    option: &'a PollOptionView,
    results: &LocalPollResults,
    vote: Option<Message>,
) -> Element<'a, Message> {
    let p = palette(mode);
    let ratio = results.option_share(option.votes);
    let fill = (ratio * TRACK_WIDTH).max(if option.votes > 0 { 6.0 } else { 0.0 });
    let (bar_color, count_color) = if option.selected_by_me {
        (p.accent, p.accent)
    } else {
        (p.accent_alt, p.text_secondary)
    };

    let label = row![
        text(option.name.as_str())
            .size(typography::CHAT_PREVIEW)
            .color(p.text_primary)
            .shaping(text::Shaping::Advanced)
            .width(Length::Fill),
        text(results.option_label(option.votes))
            .size(typography::DATE_PILL)
            .font(super::medium_font())
            .color(count_color),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center);

    let track = container(bar(fill, bar_color))
        .width(Length::Fill)
        .height(Length::Fixed(TRACK_HEIGHT))
        .style(move |_theme| container::Style {
            background: Some(Background::Color(p.border_divider)),
            border: border::rounded(radius::PILL),
            ..Default::default()
        });

    button(
        row![
            check_indicator(mode, option.selected_by_me, true),
            column![label, track].spacing(spacing::XS),
        ]
        .spacing(spacing::SM),
    )
    .width(Length::Fill)
    .padding(Padding::from([spacing::XS, 0.0]))
    .style(styles::menu_item_button(mode))
    .on_press_maybe(vote)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tally(counts: &[u32]) -> Vec<PollOptionView> {
        counts
            .iter()
            .enumerate()
            .map(|(index, &votes)| PollOptionView {
                name: format!("Choice {}", index + 1),
                votes,
                selected_by_me: false,
            })
            .collect()
    }

    #[test]
    fn multiple_selections_are_not_counted_as_people() {
        // A synthetic A+B ballot and an A ballot sum to three selections, not three voters.
        let results = LocalPollResults::from_options(&tally(&[2, 1]));
        assert_eq!(results.summary(), "3 selections recorded on this device");
        assert_eq!(results.option_label(2), "2");
        assert_eq!(results.option_label(1), "1");
        assert!((results.option_share(2) - 2.0 / 3.0).abs() < f32::EPSILON);
        assert!((results.option_share(1) - 1.0 / 3.0).abs() < f32::EPSILON);
    }

    #[test]
    fn absent_local_tallies_do_not_claim_zero_votes() {
        for counts in [&[][..], &[0, 0][..]] {
            let results = LocalPollResults::from_options(&tally(counts));
            assert_eq!(results.summary(), "No selections recorded on this device");
            assert_eq!(results.option_label(0), "—");
            assert_eq!(results.option_share(0), 0.0);
        }
    }

    #[test]
    fn one_local_selection_preserves_this_devices_per_option_zero() {
        let results = LocalPollResults::from_options(&tally(&[1, 0]));
        assert_eq!(results.summary(), "1 selection recorded on this device");
        assert_eq!(results.option_label(0), "0");
        assert_eq!(results.option_share(1), 1.0);
    }

    fn synthetic_poll_state(
        label: &str,
    ) -> (crate::state::AppState, crate::model::ChatId, Arc<str>) {
        let mut state = crate::views::test_support::demo_state(label);
        let chat_id = state.active_chat_id.clone().expect("demo active chat");
        let mut message = state.messages.last().cloned().expect("demo message");
        message.id = Arc::from("poll-results-fixture");
        message.chat_id = chat_id.clone();
        let mut options = tally(&[2, 1]);
        options[0].selected_by_me = true;
        message.content = MessageContent::Poll {
            question: "Synthetic poll".to_string(),
            options,
            total_votes: 3,
        };
        let id = Arc::clone(&message.id);
        state.messages = vec![message];
        (state, chat_id, id)
    }

    #[test]
    fn inspector_opens_and_closes_without_voting_or_changing_selection() {
        use crate::backend::BackendHandle;
        use crate::model::DemoMode;
        use crate::views::test_support::{click_label, interact, press, shows_label};
        use iced::keyboard::{Modifiers, key::Named};

        let (mut state, chat_id, id) = synthetic_poll_state("poll_results_inspector");
        let dir = crate::backend::test_support::temp_dir("poll_results_backend");
        let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
        state.config.demo_mode = DemoMode::Live;
        state.backend = Some(backend);

        let open: Vec<Message> = {
            let mut ui = iced_test::Simulator::with_size(
                iced::Settings::default(),
                (1200.0, 800.0),
                crate::views::root(&state),
            );
            ui.click("View votes").expect("click results action");
            ui.into_messages().collect()
        };
        assert!(open.iter().any(|message| matches!(
            message,
            Message::TogglePopup(Popup::PollResults(chat, poll)) if *chat == chat_id && *poll == id
        )));
        assert!(
            !open
                .iter()
                .any(|message| matches!(message, Message::Compose(ComposeAction::VotePoll { .. })))
        );
        for message in open {
            let _ = state.update(message);
        }
        assert_eq!(state.popup, Popup::PollResults(chat_id.clone(), id.clone()));
        assert!(shows_label(&state, "Poll results"));
        assert!(shows_label(&state, "This device may be missing votes."));
        click_label(&mut state, "Close results");
        assert_eq!(state.popup, Popup::None);
        assert!(!shows_label(&state, "Poll results"));

        click_label(&mut state, "View votes");
        interact(&mut state, crate::views::root, |ui| {
            let _ = ui.simulate(press(Named::Escape, Modifiers::empty()));
        });
        assert_eq!(state.popup, Popup::None);
        assert_eq!(state.active_chat_id, Some(chat_id));
        assert_eq!(state.messages[0].id, id);
        let MessageContent::Poll { options, .. } = &state.messages[0].content else {
            panic!("expected the same poll");
        };
        assert_eq!(options.iter().map(|o| o.votes).collect::<Vec<_>>(), [2, 1]);
        assert!(options[0].selected_by_me);
        assert!(!options[1].selected_by_me);
        assert!(
            commands.try_recv().is_err(),
            "results must never hit the backend"
        );
    }

    #[test]
    fn outside_clicking_another_poll_dismisses_without_voting_but_chat_navigation_still_works() {
        let (state, chat_id, id) = synthetic_poll_state("poll_results_outside_click");
        let alpha = &state.messages[0];
        let mut beta = alpha.clone();
        beta.id = Arc::from("poll-results-second-fixture");
        let MessageContent::Poll { options, .. } = &mut beta.content else {
            panic!("expected poll fixture");
        };
        options[0].name = "Exclusive Beta choice".to_string();

        let destination = crate::model::ChatId::from("sidebar-fixture");
        let click = |popup: &Popup, label: &str| -> Vec<Message> {
            let panel = |message| {
                view(
                    ThemeMode::Dark,
                    message,
                    Controls::for_message(popup, message, false),
                )
                .expect("poll card fixture")
            };
            let cards: Element<'_, Message> = row![
                panel(alpha),
                panel(&beta),
                button("Separate chat").on_press(Message::SelectChat(destination.clone())),
            ]
            .spacing(52.0)
            .into();
            let mut ui =
                iced_test::Simulator::with_size(iced::Settings::default(), (1050.0, 700.0), cards);
            ui.click(label).expect("visible fixture control");
            ui.into_messages().collect()
        };
        assert!(matches!(
            click(&Popup::None, "Exclusive Beta choice").as_slice(),
            [Message::Compose(ComposeAction::VotePoll { message_id, option_index: 0 })]
                if *message_id == beta.id
        ));
        assert!(matches!(
            click(&Popup::None, "View votes").as_slice(),
            [Message::TogglePopup(Popup::PollResults(chat, poll))]
                if *chat == chat_id && *poll == id
        ));

        let opened = Popup::PollResults(chat_id, id);
        assert!(matches!(
            click(&opened, "Exclusive Beta choice").as_slice(),
            [Message::ClosePopup]
        ));
        assert!(matches!(
            click(&opened, "Separate chat").as_slice(),
            [Message::ClosePopup, Message::SelectChat(chat)] if *chat == destination
        ));
    }

    #[test]
    fn stale_poll_targets_do_not_open_or_keep_an_inspector() {
        let (mut state, chat_id, id) = synthetic_poll_state("stale_poll_results");
        let other = crate::model::ChatId::from("stale-chat");
        let _ = state.update(Message::TogglePopup(Popup::PollResults(other, id.clone())));
        assert_eq!(state.popup, Popup::None);
        let _ = state.update(Message::TogglePopup(Popup::PollResults(
            chat_id.clone(),
            Arc::from("missing-message"),
        )));
        assert_eq!(state.popup, Popup::None);

        let _ = state.update(Message::TogglePopup(Popup::PollResults(
            chat_id.clone(),
            id.clone(),
        )));
        assert_eq!(state.popup, Popup::PollResults(chat_id, id));
        state.messages.clear();
        let _ = state.update(Message::WindowResized(1200.0, 800.0));
        assert_eq!(state.popup, Popup::None);
    }

    #[test]
    fn long_question_does_not_hide_close_and_wrapped_tallies_are_scrollable() {
        let question = "x\n".repeat(70) + "Which do you prefer?";
        let options: Vec<_> = (0..12)
            .map(|index| PollOptionView {
                name: format!("Choice {index}: {}", "W".repeat(88)),
                votes: 1,
                selected_by_me: false,
            })
            .collect();
        let totals = LocalPollResults::from_options(&options);
        for (width, height) in [(650.0, 550.0), (360.0, 360.0)] {
            let panel = results_panel(ThemeMode::Dark, &question, &options, &totals);
            let popup = popover(
                button("View votes"),
                Some(panel),
                Anchor::BelowLeft,
                PANEL_WIDTH,
            );
            let screen: Element<'_, Message> = iced::widget::column![
                space().height(Length::Fixed(height - 60.0)),
                row![space().width(Length::Fixed(width - 150.0)), popup],
            ]
            .into();
            let mut ui =
                iced_test::Simulator::with_size(iced::Settings::default(), (width, height), screen);
            let close = ui.find("Close results").expect("close label");
            assert!(
                close
                    .visible_bounds()
                    .is_some_and(|visible| visible.height >= close.bounds().height - 1.0),
                "close must be fully visible at {width}×{height}"
            );
            let question = ui
                .find(question.as_str())
                .expect("question label")
                .visible_bounds()
                .expect("visible question");
            ui.point_at(question.center());
            let _ = ui.simulate([iced::Event::Mouse(iced::mouse::Event::WheelScrolled {
                delta: iced::mouse::ScrollDelta::Pixels { x: 0.0, y: -6000.0 },
            })]);
            let last = ui
                .find(options.last().unwrap().name.as_str())
                .expect("last option");
            assert!(
                last.visible_bounds()
                    .is_some_and(|visible| visible.height >= last.bounds().height - 1.0),
                "last option must scroll fully into view at {width}×{height}"
            );
            ui.click("Close results").expect("visible close control");
            assert!(matches!(
                ui.into_messages().collect::<Vec<_>>().as_slice(),
                [Message::ClosePopup]
            ));
        }
    }

    #[test]
    fn total_of_valid_option_counts_can_exceed_the_storage_type_for_one_count() {
        let results = LocalPollResults::from_options(&tally(&[u32::MAX, u32::MAX]));
        assert_eq!(results.selections, 2 * u64::from(u32::MAX));
        assert_eq!(results.option_share(u32::MAX), 0.5);
    }
}
