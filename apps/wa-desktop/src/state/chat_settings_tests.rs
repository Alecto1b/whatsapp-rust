use super::{
    ChatSettingsAction, launch_theme, portal_color_scheme, starting_theme, theme_from_color_scheme,
};
use crate::backend::test_support::temp_dir;
use crate::model::{DemoMode, ThemeMode};
use crate::state::chats::{ChatsAction, LibraryDialog};
use crate::state::preferences::{Preferences, ThemeChoice};
use crate::state::{AppState, Message};
use crate::views::test_support::demo_state;

/// A demo state that saves its preferences like a linked account does.
fn saving_state(label: &str) -> AppState {
    let mut state = demo_state(label);
    state.config.demo_mode = DemoMode::Live;
    state.config.data_dir = temp_dir(label);
    state
}

fn act(state: &mut AppState, action: ChatSettingsAction) {
    let _ = state.update(Message::ChatSettings(action));
}

#[test]
fn a_theme_picked_in_the_dialog_applies_on_ok_and_is_the_one_the_next_start_uses() {
    let mut state = saving_state("chat-settings-theme");
    assert_eq!(state.theme_mode, ThemeMode::Dark);

    act(&mut state, ChatSettingsAction::OpenTheme);
    act(
        &mut state,
        ChatSettingsAction::ChooseTheme(ThemeChoice::Light),
    );
    assert_eq!(
        state.theme_mode,
        ThemeMode::Dark,
        "nothing changes before OK"
    );
    act(&mut state, ChatSettingsAction::ConfirmTheme);

    assert_eq!(state.theme_mode, ThemeMode::Light);
    assert!(state.library.dialog.is_none());
    assert_eq!(state.theme_summary(), "Light mode");
    let saved = Preferences::load(&state.config.data_dir).chats.theme;
    assert_eq!(saved, Some(ThemeChoice::Light));
    assert_eq!(starting_theme(saved, ThemeMode::Dark), ThemeMode::Light);
}

#[test]
fn cancelling_the_theme_dialog_keeps_the_theme() {
    let mut state = saving_state("chat-settings-cancel");
    act(&mut state, ChatSettingsAction::OpenTheme);
    act(
        &mut state,
        ChatSettingsAction::ChooseTheme(ThemeChoice::Light),
    );
    let _ = state.update(Message::Chats(ChatsAction::CloseDialog));

    assert_eq!(state.theme_mode, ThemeMode::Dark);
    assert_eq!(Preferences::load(&state.config.data_dir).chats.theme, None);
}

#[test]
fn system_follows_the_desktop_only_while_it_is_the_choice() {
    let mut state = saving_state("chat-settings-system");
    act(&mut state, ChatSettingsAction::OpenTheme);
    act(
        &mut state,
        ChatSettingsAction::ChooseTheme(ThemeChoice::System),
    );
    act(&mut state, ChatSettingsAction::ConfirmTheme);
    assert_eq!(state.theme_summary(), "System default");

    act(
        &mut state,
        ChatSettingsAction::SystemTheme(Some(ThemeMode::Light)),
    );
    assert_eq!(state.theme_mode, ThemeMode::Light);
    act(&mut state, ChatSettingsAction::SystemTheme(None));
    assert_eq!(
        state.theme_mode,
        ThemeMode::Light,
        "an unreadable desktop keeps it"
    );

    act(&mut state, ChatSettingsAction::OpenTheme);
    act(
        &mut state,
        ChatSettingsAction::ChooseTheme(ThemeChoice::Dark),
    );
    act(&mut state, ChatSettingsAction::ConfirmTheme);
    act(
        &mut state,
        ChatSettingsAction::SystemTheme(Some(ThemeMode::Light)),
    );
    assert_eq!(state.theme_mode, ThemeMode::Dark);
}

#[test]
fn the_dialog_opens_on_the_theme_in_use() {
    let mut state = demo_state("chat-settings-open");
    act(&mut state, ChatSettingsAction::OpenTheme);
    assert!(matches!(
        state.library.dialog,
        Some(LibraryDialog::Theme(ThemeChoice::Dark))
    ));
}

#[test]
fn gnome_color_schemes_map_to_a_theme() {
    assert_eq!(
        theme_from_color_scheme("'prefer-dark'\n"),
        Some(ThemeMode::Dark)
    );
    assert_eq!(
        theme_from_color_scheme("'default'\n"),
        Some(ThemeMode::Light)
    );
    assert_eq!(
        theme_from_color_scheme("'prefer-light'"),
        Some(ThemeMode::Light)
    );
    assert_eq!(theme_from_color_scheme(""), None);
}

#[test]
fn upload_quality_and_enter_choices_are_kept() {
    let mut state = saving_state("chat-settings-upload");
    act(&mut state, ChatSettingsAction::SetHdUploads(true));
    act(&mut state, ChatSettingsAction::SetEnterIsSend(false));
    let saved = Preferences::load(&state.config.data_dir).chats;
    assert!(saved.hd_uploads);
    assert!(!saved.enter_is_send);
}

#[test]
fn settings_portal_parses_both_read_signatures_and_unknown_preferences() {
    assert_eq!(
        portal_color_scheme("(<uint32 1>,)\n"),
        Some(Some(ThemeMode::Dark))
    );
    assert_eq!(
        portal_color_scheme("(<<uint32 2>>, )"),
        Some(Some(ThemeMode::Light))
    );
    assert_eq!(portal_color_scheme("(<uint32 0>,)"), Some(None));
    assert_eq!(portal_color_scheme("(<uint32 9>,)"), Some(None));
    assert_eq!(portal_color_scheme("(<int32 1>,)"), None);
    assert_eq!(portal_color_scheme("Error"), None);
}

#[test]
fn light_launch_override_does_not_change_saved_dark_or_system() {
    let mut state = saving_state("chat-settings-override");
    for saved in [ThemeChoice::Dark, ThemeChoice::System] {
        state.account.chats.theme = Some(saved);
        state.save_preferences();
        let preferences = Preferences::load(&state.config.data_dir);
        assert_eq!(
            launch_theme(
                preferences.chats.theme,
                ThemeMode::Dark,
                Some(ThemeMode::Light)
            ),
            ThemeMode::Light
        );
        assert_eq!(
            Preferences::load(&state.config.data_dir).chats.theme,
            Some(saved)
        );
    }
}
