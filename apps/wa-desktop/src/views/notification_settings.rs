//! The Notifications settings page, laid out like WA Web's `WAWebDoNotDisturbSettings`
//! without granular notifications (`wa_web_enable_granular_notifications` defaults off).

use crate::model::ThemeMode;
use crate::state::account::AccountAction;
use crate::state::preferences::NotificationPrefs;
use crate::state::{AppState, Message};
use crate::theme::{palette, spacing, styles, typography};
use iced::widget::{button, checkbox, column, container, row, text};
use iced::{Alignment, Element, Length, Padding};

struct Choice {
    title: &'static str,
    detail: Option<&'static str>,
    checked: bool,
    enabled: bool,
    changed: NotificationPrefs,
}

pub(super) fn page<'a>(state: &AppState) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let prefs = state.account.notifications;
    let messages = [
        Choice {
            title: "Message notifications",
            detail: Some("Show notifications for new messages"),
            checked: prefs.messages,
            enabled: true,
            changed: NotificationPrefs {
                messages: !prefs.messages,
                ..prefs
            },
        },
        Choice {
            title: "Show previews",
            detail: None,
            checked: prefs.messages && prefs.show_previews,
            enabled: prefs.messages,
            changed: NotificationPrefs {
                show_previews: !prefs.show_previews,
                ..prefs
            },
        },
        Choice {
            title: "Show reaction notifications",
            detail: None,
            checked: prefs.messages && prefs.reactions,
            enabled: prefs.messages,
            changed: NotificationPrefs {
                reactions: !prefs.reactions,
                ..prefs
            },
        },
    ];
    let calls = [
        Choice {
            title: "Call notifications",
            detail: Some("Show notifications for incoming calls"),
            checked: prefs.calls,
            enabled: true,
            changed: NotificationPrefs {
                calls: !prefs.calls,
                ..prefs
            },
        },
        Choice {
            title: "Incoming calls",
            detail: Some("Play sounds for incoming calls"),
            checked: prefs.calls && prefs.call_sounds,
            enabled: prefs.calls,
            changed: NotificationPrefs {
                call_sounds: !prefs.call_sounds,
                ..prefs
            },
        },
    ];
    let tones = [
        Choice {
            title: "Incoming sounds",
            detail: Some("Play sounds for incoming messages"),
            checked: prefs.sounds,
            enabled: true,
            changed: NotificationPrefs {
                sounds: !prefs.sounds,
                ..prefs
            },
        },
        Choice {
            title: "Outgoing sounds",
            detail: Some("Play sounds for outgoing messages"),
            checked: prefs.outgoing_sounds,
            enabled: true,
            changed: NotificationPrefs {
                outgoing_sounds: !prefs.outgoing_sounds,
                ..prefs
            },
        },
    ];
    column![
        section(mode, "Messages", messages),
        section(mode, "Calls", calls),
        section(mode, "Notification tones", tones),
    ]
    .spacing(spacing::XL)
    .padding(Padding::from([spacing::MD, spacing::XL]))
    .width(Length::Fill)
    .into()
}

fn section<'a, const N: usize>(
    mode: ThemeMode,
    title: &'a str,
    choices: [Choice; N],
) -> Element<'a, Message> {
    let heading = text(title)
        .size(typography::FILTER_CHIP)
        .color(palette(mode).text_secondary);
    column(std::iter::once(heading.into()).chain(choices.into_iter().map(|c| item(mode, c))))
        .spacing(spacing::LG)
        .into()
}

fn item<'a>(mode: ThemeMode, choice: Choice) -> Element<'a, Message> {
    let p = palette(mode);
    let ink = if choice.enabled {
        p.text_primary
    } else {
        p.text_disabled
    };
    let label = column![
        text(choice.title)
            .size(typography::SECTION_TITLE)
            .color(ink)
    ]
    .push(choice.detail.map(|detail| {
        text(detail)
            .size(typography::FILTER_CHIP)
            .color(p.text_secondary)
    }))
    .spacing(spacing::XS);
    let toggle = choice
        .enabled
        .then_some(Message::Account(AccountAction::SetNotifications(
            choice.changed,
        )));
    let tick = checkbox(choice.checked)
        .size(18.0)
        .style(styles::checkbox(mode))
        .on_toggle_maybe(toggle.clone().map(|toggle| move |_| toggle.clone()));
    button(
        row![container(label).width(Length::Fill), tick]
            .align_y(Alignment::Center)
            .spacing(spacing::MD),
    )
    .on_press_maybe(toggle)
    .padding(Padding::from([spacing::SM, spacing::MD]))
    .width(Length::Fill)
    .style(styles::drawer_row_button(mode))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::test_state;

    fn shows(state: &AppState, label: &str) -> bool {
        iced_test::simulator(page(state)).find(label).is_ok()
    }

    #[test]
    fn the_page_lists_wa_webs_sections_and_options() {
        let (state, _) = test_state("notification_settings_page");

        for label in [
            "Messages",
            "Message notifications",
            "Show notifications for new messages",
            "Show previews",
            "Show reaction notifications",
            "Calls",
            "Call notifications",
            "Incoming calls",
            "Play sounds for incoming calls",
            "Notification tones",
            "Incoming sounds",
            "Play sounds for incoming messages",
            "Outgoing sounds",
            "Play sounds for outgoing messages",
        ] {
            assert!(shows(&state, label), "{label}");
        }
        assert!(!shows(&state, "Groups"));
    }

    #[test]
    fn clicking_an_option_flips_only_that_choice() {
        let (state, _) = test_state("notification_settings_click");

        let mut ui = iced_test::simulator(page(&state));
        ui.click("Show reaction notifications").expect("option");

        let changed: Vec<_> = ui.into_messages().collect();
        assert!(matches!(
            changed.as_slice(),
            [Message::Account(AccountAction::SetNotifications(prefs))]
                if *prefs == NotificationPrefs { reactions: false, ..NotificationPrefs::default() }
        ));
    }

    #[test]
    fn outgoing_tones_can_be_enabled_independently_of_incoming_alerts() {
        let (mut state, _) = test_state("notification_settings_outgoing");
        state.account.notifications.messages = false;
        state.account.notifications.sounds = false;
        let mut ui = iced_test::simulator(page(&state));
        ui.click("Outgoing sounds").expect("outgoing option");
        let changed: Vec<_> = ui.into_messages().collect();
        assert!(matches!(
            changed.as_slice(),
            [Message::Account(AccountAction::SetNotifications(prefs))]
                if *prefs == NotificationPrefs { outgoing_sounds: true, ..state.account.notifications }
        ));
    }

    #[test]
    fn turning_message_notifications_off_locks_previews_and_reactions_unticked() {
        let (mut state, _) = test_state("notification_settings_lock");
        state.account.notifications.messages = false;

        let mut ui = iced_test::simulator(page(&state));
        let _ = ui.click("Show previews");
        let _ = ui.click("Show reaction notifications");

        assert_eq!(ui.into_messages().count(), 0);
    }
}
