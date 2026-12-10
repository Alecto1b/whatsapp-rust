//! WhatsApp Web's microphone and speaker list, as the call card's menu and as a
//! settings page.

use super::FONT_MEDIUM;
use super::calls::{ActionTone, action_style};
use super::ellipsis::ellipsis;
use super::popover::{Anchor, popover};
use crate::backend::audio_devices::{DeviceId, DeviceKind};
use crate::model::{Popup, ThemeMode};
use crate::state::audio_devices::AudioDeviceAction;
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, motion, palette, spacing, styles, typography};
use iced::widget::{button, column, container, row, scrollable, space, text, tooltip};
use iced::{Alignment, Element, Length, Padding};

pub const CALL_BUTTON_ID: &str = "call-audio-settings";
pub const TITLE: &str = "Mic and speaker settings";

const DEFAULT_LABEL: &str = "Default";
const MENU_WIDTH: f32 = 320.0;
const MENU_INSET: f32 = 5.0;
const CHECK_SIZE: f32 = 16.0;
const CHEVRON_WIDTH: f32 = 28.0;
/// Room the call card and the window edges keep from the menu.
const MENU_CLEARANCE: f32 = 280.0;
const MENU_MIN_HEIGHT: f32 = 200.0;

fn heading<'a>(mode: ThemeMode, label: &'static str, opacity: f32) -> Element<'a, Message> {
    container(
        text(label)
            .size(typography::FILTER_CHIP)
            .font(FONT_MEDIUM)
            .color(palette(mode).text_secondary.scale_alpha(opacity)),
    )
    .padding([spacing::SM, spacing::MD])
    .into()
}

fn choice_row<'a>(
    mode: ThemeMode,
    label: &str,
    checked: bool,
    on_press: Option<Message>,
    opacity: f32,
) -> Element<'a, Message> {
    let p = palette(mode);
    let color = if on_press.is_some() {
        p.text_primary
    } else {
        p.text_disabled
    };
    let mark: Element<'a, Message> = if checked {
        icon(Icon::CheckSingle, CHECK_SIZE, p.accent.scale_alpha(opacity)).into()
    } else {
        space().width(Length::Fixed(CHECK_SIZE)).into()
    };
    button(
        container(
            row![
                mark,
                ellipsis(label, typography::MENU_ITEM, color.scale_alpha(opacity)),
            ]
            .spacing(spacing::MD)
            .align_y(Alignment::Center),
        )
        .center_y(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fixed(layout::MENU_ROW_HEIGHT))
    .padding(Padding::from([0.0, spacing::MD]))
    .style(styles::faded_button(
        styles::menu_item_button(mode),
        opacity,
    ))
    .on_press_maybe(on_press)
    .into()
}

fn section(state: &AppState, kind: DeviceKind, opacity: f32) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let (title, none) = match kind {
        DeviceKind::Microphone => ("Microphone", "No microphones available"),
        DeviceKind::Speaker => ("Speaker", "No speakers available"),
    };
    let listed = state.audio.listed();
    let choice = state.audio.router().choice();
    // A chosen device that is gone shows as the default it fell back to.
    let selected: Option<DeviceId> = choice.get(kind).filter(|id| listed.has(kind, id)).cloned();
    let pick = |id: Option<DeviceId>| Message::AudioDevices(AudioDeviceAction::Choose(kind, id));

    let devices = listed.of(kind);
    let rows: Vec<Element<'_, Message>> = if devices.is_empty() {
        vec![choice_row(mode, none, false, None, opacity)]
    } else {
        std::iter::once(choice_row(
            mode,
            DEFAULT_LABEL,
            selected.is_none(),
            Some(pick(None)),
            opacity,
        ))
        .chain(devices.iter().map(|device| {
            choice_row(
                mode,
                &device.label,
                selected.as_ref() == Some(&device.id),
                Some(pick(Some(device.id.clone()))),
                opacity,
            )
        }))
        .collect()
    };

    column![heading(mode, title, opacity), column(rows)]
        .width(Length::Fill)
        .into()
}

fn sections(state: &AppState, opacity: f32) -> Element<'_, Message> {
    let divider = container(space())
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .style(styles::faded(styles::divider(state.theme_mode), opacity));
    column![
        section(state, DeviceKind::Microphone, opacity),
        divider,
        section(state, DeviceKind::Speaker, opacity),
    ]
    .spacing(spacing::XS)
    .width(Length::Fill)
    .into()
}

fn menu(state: &AppState, reveal: f32) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let opacity = motion::dropdown(reveal).opacity;
    let list = scrollable(sections(state, opacity))
        .direction(styles::thin_scrollbar())
        .style(styles::scrollbar(mode));
    container(list)
        .width(Length::Fixed(MENU_WIDTH))
        .max_height((state.window_height - MENU_CLEARANCE).max(MENU_MIN_HEIGHT))
        .padding(MENU_INSET)
        .style(styles::faded(styles::menu_panel(mode), opacity))
        .into()
}

/// The arrow beside the mute button that opens the device menu.
pub fn call_button(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let open = state.popup == Popup::CallAudio;
    let arrow = button(
        container(icon(Icon::ChevronDown, CHECK_SIZE, p.text_primary))
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::Fixed(CHEVRON_WIDTH))
    .height(Length::Fill)
    .padding(0.0)
    .style(action_style(mode, ActionTone::Neutral))
    .on_press(Message::AudioDevices(AudioDeviceAction::ToggleCallMenu));
    let hinted = tooltip(
        container(arrow).id(CALL_BUTTON_ID).height(Length::Fill),
        container(
            text(TITLE)
                .size(typography::CHAT_TIME)
                .color(p.text_primary),
        )
        .padding(Padding::from([4.0, 8.0]))
        .style(styles::context_menu(mode)),
        tooltip::Position::Bottom,
    );

    let reveal = state.motion.menu();
    popover(
        hinted,
        open.then(|| menu(state, reveal)),
        Anchor::BelowRight,
        MENU_WIDTH,
    )
    .reveal(reveal)
    .into()
}

pub fn settings_page(state: &AppState) -> Element<'_, Message> {
    container(sections(state, 1.0))
        .width(Length::Fill)
        .padding(spacing::SM)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::audio_devices::AudioRouter;
    use crate::backend::audio_devices::fake::FakeCatalog;
    use crate::backend::test_support::temp_dir;
    use crate::state::calls::CallsMessage;
    use crate::state::demo_seed::CHAT_MAYA;
    use crate::views::root;
    use crate::views::test_support::{click_label, demo_state, interact, shows_label};
    use std::sync::Arc;

    fn with_devices(state: &mut AppState, catalog: &Arc<FakeCatalog>) -> AudioRouter {
        let router = AudioRouter::new(catalog.clone());
        state.set_audio_router(router.clone());
        list(state);
        router
    }

    fn list(state: &mut AppState) {
        let listed = state.audio.router().devices();
        let _ = state.update(Message::AudioDevices(AudioDeviceAction::Listed(listed)));
    }

    fn start_call(state: &mut AppState) {
        let _ = state.update(Message::Calls(CallsMessage::SimulateIncoming(
            CHAT_MAYA.into(),
        )));
        let _ = state.update(Message::Calls(CallsMessage::Accept));
    }

    fn open_call_menu(state: &mut AppState) {
        interact(state, root, |ui| {
            ui.click(iced::widget::Id::new(CALL_BUTTON_ID))
                .expect("the device arrow");
        });
    }

    fn chosen(router: &AudioRouter, kind: DeviceKind) -> Option<String> {
        router.choice().get(kind).map(|id| id.as_str().to_string())
    }

    #[test]
    fn the_call_menu_picks_the_microphone_and_the_speaker() {
        let mut state = demo_state("audio_call_menu");
        let catalog = Arc::new(FakeCatalog::new(&["usb"], &["hdmi"]));
        let router = with_devices(&mut state, &catalog);
        start_call(&mut state);
        assert!(!shows_label(&state, "usb device"));

        open_call_menu(&mut state);
        click_label(&mut state, "usb device");
        assert_eq!(state.popup, Popup::None);
        open_call_menu(&mut state);
        click_label(&mut state, "hdmi device");

        assert_eq!(
            chosen(&router, DeviceKind::Microphone).as_deref(),
            Some("usb")
        );
        assert_eq!(
            chosen(&router, DeviceKind::Speaker).as_deref(),
            Some("hdmi")
        );
    }

    #[test]
    fn a_ringing_call_has_no_device_arrow() {
        let mut state = demo_state("audio_ringing");
        with_devices(&mut state, &Arc::new(FakeCatalog::new(&["usb"], &[])));
        let _ = state.update(Message::Calls(CallsMessage::SimulateIncoming(
            CHAT_MAYA.into(),
        )));

        let mut ui = iced_test::simulator(root(&state));
        assert!(ui.find(iced::widget::Id::new(CALL_BUTTON_ID)).is_err());
    }

    #[test]
    fn settings_offer_the_same_devices_and_the_choice_is_still_there_after_a_restart() {
        let dir = temp_dir("audio_settings");
        let catalog = Arc::new(FakeCatalog::new(&["usb"], &["hdmi"]));
        let mut state = demo_state("audio_settings_state");
        state.set_audio_router(AudioRouter::persistent(catalog.clone(), &dir));
        list(&mut state);
        let _ = state.update(Message::SelectNavTab(crate::model::NavTab::Settings));

        click_label(&mut state, TITLE);
        click_label(&mut state, "usb device");

        let restarted = AudioRouter::persistent(catalog, &dir);
        assert_eq!(
            chosen(&restarted, DeviceKind::Microphone).as_deref(),
            Some("usb")
        );
        click_label(&mut state, "Default");
        assert_eq!(chosen(state.audio.router(), DeviceKind::Microphone), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_unplugged_choice_leaves_the_list_and_an_empty_list_says_so() {
        let mut state = demo_state("audio_unplugged");
        let catalog = Arc::new(FakeCatalog::new(&["usb"], &["hdmi"]));
        with_devices(&mut state, &catalog);
        let _ = state.update(Message::SelectNavTab(crate::model::NavTab::Settings));
        click_label(&mut state, TITLE);
        click_label(&mut state, "usb device");

        catalog.set(&[], &["hdmi"]);
        list(&mut state);

        assert!(!shows_label(&state, "usb device"));
        assert!(shows_label(&state, "No microphones available"));
        assert!(!shows_label(&state, "No speakers available"));
    }
}
