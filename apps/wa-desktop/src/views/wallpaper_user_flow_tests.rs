//! These acceptance tests use only entry points that already existed before #271.
//! No live backend, operating-system setting, new artwork or real profile is used.
use super::test_support::{click_label, demo_state_with, shows_label};
use crate::model::{DemoMode, NavTab, ThemeMode};
use crate::state::preferences::Preferences;
use crate::state::{AppState, Message};
use serde_json::Value;

fn settings(state: &mut AppState) {
    drop(state.update(Message::SelectNavTab(NavTab::Settings)));
    click_label(state, "Chats");
    assert!(
        shows_label(state, "Wallpaper"),
        "Chats needs a wallpaper control"
    );
    click_label(state, "Wallpaper");
}
fn wallpaper_json(state: &AppState) -> Value {
    let stored: Value = serde_json::from_slice(
        &std::fs::read(state.config.data_dir.join("preferences.json")).expect("private prefs"),
    )
    .unwrap();
    stored["chats"]["wallpaper"].clone()
}

#[test]
fn wallpaper_user_flow_separate_controls_persist_without_changing_theme_messages_or_other_profile()
{
    let mut state = demo_state_with("wallpaper-user-flow", ThemeMode::Dark, true);
    let second = crate::backend::test_support::temp_dir("wallpaper-other-profile");
    let original = state.active_chat_id.clone();
    state.account.chats.enter_is_send = false;
    state.account.chats.hd_uploads = true;
    state.account.notifications.sounds = false;
    settings(&mut state);
    // Only fake data; no transport is attached. Exercise the standard saving path.
    state.config.demo_mode = DemoMode::Live;
    let messages = state.messages.clone();
    click_label(&mut state, "Ocean");
    let after = wallpaper_json(&state);
    assert_eq!(after["preset"], "ocean");
    assert_eq!(after["doodles"], true);
    click_label(&mut state, "Show doodles");
    let after = wallpaper_json(&state);
    assert_eq!(after["preset"], "ocean");
    assert_eq!(after["doodles"], false);
    click_label(&mut state, "Rose");
    assert_eq!(wallpaper_json(&state)["doodles"], false);
    let saved = Preferences::load(&state.config.data_dir);
    assert_eq!(saved.chats.theme, None);
    assert!(saved.chats.hd_uploads);
    assert!(!saved.chats.enter_is_send);
    assert!(!saved.notifications.sounds);
    assert_eq!(state.theme_mode, ThemeMode::Dark);
    assert_eq!(state.active_chat_id, original);
    assert_eq!(state.messages, messages);
    let other = serde_json::to_value(Preferences::load(&second)).unwrap();
    assert_eq!(other["chats"]["wallpaper"]["preset"], "default");
    assert_eq!(other["chats"]["wallpaper"]["doodles"], true);
    let mut config = state.config.clone();
    config.demo_mode = DemoMode::DemoChats;
    let restarted = AppState::reopen_disposable_profile(config.clone());
    assert_eq!(restarted.account.chats, saved.chats);
    assert_eq!(restarted.account.notifications, saved.notifications);
    assert_eq!(restarted.theme_mode, ThemeMode::Dark);
    config.data_dir = second;
    assert_eq!(
        AppState::reopen_disposable_profile(config).account.chats,
        crate::state::preferences::ChatPrefs::default()
    );

    // Capture the real control callback, leave the page, then deliver it. Moving the
    // private test file aside catches any redundant disk writes, even identical bytes.
    let delayed = {
        let mut ui = iced_test::Simulator::with_size(
            iced::Settings::default(),
            (1200., 800.),
            super::root(&state),
        );
        ui.click("Sage").unwrap();
        let msgs: Vec<_> = ui.into_messages().collect();
        assert_eq!(msgs.len(), 1);
        msgs.into_iter().next().unwrap()
    };
    let path = state.config.data_dir.join("preferences.json");
    let held = path.with_extension("test-backup");
    std::fs::rename(&path, &held).unwrap();
    drop(state.update(Message::OpenSettingsPage(crate::model::SettingsPage::Chats)));
    drop(state.update(delayed));
    assert_eq!(state.account.chats, saved.chats);
    assert!(
        !path.exists(),
        "dispatched a stale control after leaving Wallpaper"
    );
    std::fs::rename(&held, &path).unwrap();
    click_label(&mut state, "Wallpaper");
    click_label(&mut state, "Reset wallpaper");
    assert_eq!(wallpaper_json(&state), other["chats"]["wallpaper"]);
}

#[test]
fn wallpaper_user_flow_malformed_new_preferences_do_not_discard_existing_choices() {
    for (nested, preset, pattern) in [
        (
            r#"{"preset":"future-colour","doodles":false}"#,
            "default",
            false,
        ),
        (
            r#"{"preset":{"unexpected":1},"doodles":false}"#,
            "default",
            false,
        ),
        (r#"{"preset":"sage","doodles":"false"}"#, "sage", true),
        (r#"{"doodles":false}"#, "default", false),
        (r#"{}"#, "default", true),
        ("null", "default", true),
        ("3", "default", true),
    ] {
        let raw = format!(
            r#"{{"reduce_motion":true,"chats":{{"theme":"dark","hd_uploads":true,"enter_is_send":false,"wallpaper":{nested}}}}}"#
        );
        let p: Preferences = serde_json::from_str(&raw).expect("other known fields should survive");
        let normalized = serde_json::to_value(p).unwrap();
        assert_eq!(normalized["chats"]["wallpaper"]["preset"], preset);
        assert_eq!(normalized["chats"]["wallpaper"]["doodles"], pattern);
        assert_eq!(normalized["reduce_motion"], true);
        assert_eq!(normalized["chats"]["theme"], "dark");
        assert_eq!(normalized["chats"]["enter_is_send"], false);
        assert_eq!(normalized["chats"]["hd_uploads"], true);
    }
    let legacy: Preferences =
        serde_json::from_str(r#"{"chats":{"theme":"system","enter_is_send":false}}"#).unwrap();
    let legacy = serde_json::to_value(legacy).unwrap();
    assert_eq!(legacy["chats"]["wallpaper"]["preset"], "default");
    assert_eq!(legacy["chats"]["wallpaper"]["doodles"], true);
    assert_eq!(legacy["chats"]["theme"], "system");
}

#[test]
fn wallpaper_user_flow_real_transcript_changes_on_current_and_second_chat_without_recoloring_bubbles()
 {
    use super::parity::{render_png, sized_demo_state};
    use crate::model::ChatId;
    use crate::state::demo_seed::{CHAT_MAYA, CHAT_RUST_CORE};
    const W: u32 = 1000;
    const H: u32 = 650;
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let mut state = sized_demo_state("wallpaper-transcript-frame", mode, true, (W, H));
        let dir = crate::backend::test_support::temp_dir("wallpaper-frames");
        let render = |state: &AppState, name: &str| {
            let path = dir.join(format!("{name}.png"));
            render_png(state, (W, H), &path).expect("synthetic frame");
            image::open(path).unwrap().to_rgba8()
        };
        let expected = match mode {
            ThemeMode::Light => [0xe6, 0xef, 0xf8, 255],
            ThemeMode::Dark => [0x14, 0x24, 0x30, 255],
        };
        let c = crate::theme::palette(mode);
        let fills = [
            c.bubble_incoming.into_rgba8(),
            c.bubble_outgoing.into_rgba8(),
        ];
        // Opening a demo chat marks its unread rows read. Warm both chats and
        // leave each once BEFORE reference capture so navigation cannot remove
        // an unread divider from only one side and move the entire timeline.
        for chat in [CHAT_MAYA, CHAT_RUST_CORE] {
            drop(state.update(Message::SelectChat(ChatId::from(chat))));
        }
        let mut before = Vec::new();
        let mut before_messages = Vec::new();
        for (i, chat) in [CHAT_MAYA, CHAT_RUST_CORE].into_iter().enumerate() {
            drop(state.update(Message::SelectChat(ChatId::from(chat))));
            assert!(
                state.unread_divider.is_none(),
                "reference has transient unread cue"
            );
            before_messages.push(state.messages.clone());
            before.push(render(&state, &format!("original-{i}")));
        }
        let selected = state.active_chat_id.clone();
        settings(&mut state);
        click_label(&mut state, "Ocean");
        click_label(&mut state, "Show doodles");
        assert_eq!(state.active_chat_id, selected);
        drop(state.update(Message::SelectNavTab(NavTab::Chats)));
        for (i, chat) in [CHAT_MAYA, CHAT_RUST_CORE].into_iter().enumerate().rev() {
            if Some(ChatId::from(chat)) != state.active_chat_id {
                drop(state.update(Message::SelectChat(ChatId::from(chat))));
            }
            assert!(
                state.unread_divider.is_none(),
                "comparison has transient unread cue"
            );
            assert_eq!(
                state.messages, before_messages[i],
                "navigation changed message fixture"
            );
            let after = render(&state, &format!("chosen-{i}"));
            let (mut new_color, mut original_bubbles, mut preserved) = (0, 0, 0);
            let (mut text_inside_bubbles, mut kept_text) = (0, 0);
            let fg = c.text_primary.into_rgba8();
            for y in 100..H - 100 {
                for x in W / 2..W - 12 {
                    let a = before[i].get_pixel(x, y).0;
                    let b = after.get_pixel(x, y).0;
                    if a != expected && b == expected {
                        new_color += 1;
                    }
                    // Locate rendered foreground cores next to known bubble-fill pixels,
                    // so a sidebar heading or wallpaper motif cannot count as bubble text.
                    if (0..3).all(|ch| a[ch].abs_diff(fg[ch]) <= 10)
                        && [(x - 3, y), (x + 3, y), (x, y - 3), (x, y + 3)]
                            .iter()
                            .any(|&(mx, my)| fills.contains(&before[i].get_pixel(mx, my).0))
                    {
                        text_inside_bubbles += 1;
                        if (0..3).all(|ch| a[ch].abs_diff(b[ch]) <= 2) {
                            kept_text += 1;
                        }
                    }
                    if fills.contains(&a) {
                        original_bubbles += 1;
                        if a == b {
                            preserved += 1;
                        }
                    }
                }
            }
            eprintln!(
                "Transcript {mode:?}/{i}: recolored {new_color}, glyph core {kept_text}/{text_inside_bubbles}, bubble fill {preserved}/{original_bubbles}"
            );
            assert!(
                new_color > 4_000,
                "{mode:?}/{i}: {new_color} wallpaper pixels updated"
            );
            assert!(
                text_inside_bubbles > 8 && kept_text * 100 >= text_inside_bubbles * 93,
                "{mode:?}/{i}: {kept_text}/{text_inside_bubbles} synthetic bubble foreground pixels preserved"
            );
            assert!(
                original_bubbles > 200,
                "{mode:?}/{i}: no rendered bubble evidence"
            );
            assert!(
                preserved * 100 >= original_bubbles * 97,
                "{mode:?}/{i}: {preserved}/{original_bubbles} original bubble pixels stayed unchanged"
            );
        }
        assert!(
            !state.config.data_dir.join("preferences.json").exists(),
            "demo preview should not save a real profile"
        );
    }
}
