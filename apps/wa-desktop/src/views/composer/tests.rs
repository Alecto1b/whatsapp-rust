use super::super::emoji_panel;
use super::super::test_support::{demo_state, interact, press, send_text};
use super::{attach_menu, view};
use crate::backend::api::StickerItem;
use crate::backend::capture::fake::FakeLauncher;
use crate::model::{
    MediaAttachment, MediaDownloadState, MediaKind, MessageContent, Popup, QuotedMessage,
};
use crate::state::compose::{ComposeAction, ExpressionTab};
use crate::state::recording::CaptureAction;
use crate::state::{AppState, COMPOSER_ID, Message};
use iced::keyboard::Modifiers;
use iced::keyboard::key::Named;
use iced::widget::text_editor::{Action, Motion};
use iced::{Element, Size};
use std::sync::{Arc, Mutex};

fn composer_id() -> iced::widget::Id {
    iced::widget::Id::new(COMPOSER_ID)
}

fn key_in_composer(state: &mut AppState, named: Named, modifiers: Modifiers) {
    interact(state, view, |ui| {
        ui.click(composer_id()).expect("composer");
        let _ = ui.simulate(press(named, modifiers));
    });
}

fn input_height(state: &mut AppState, lines: usize) -> f32 {
    state.type_draft(&vec!["line"; lines].join("\n"));
    let mut height = 0.0;
    interact(state, view, |ui| {
        height = ui.find(composer_id()).expect("composer").bounds().height;
    });
    height
}

#[test]
fn composer_input_starts_after_two_contiguous_forty_pixel_controls() {
    let mut state = demo_state("composer_control_geometry");
    for draft in ["", "draft"] {
        state.type_draft(draft);
        interact(&mut state, view, |ui| {
            let input = ui.find(composer_id()).expect("composer").bounds();
            // 12px outside the pill, 6px inside, two adjacent 40px controls.
            assert_eq!(input.x, 98.0);
        });
    }
}

#[test]
fn enter_sends_and_shift_enter_breaks_the_line() {
    let mut state = demo_state("composer_enter");
    let before = state.messages.len();
    state.type_draft("hi");

    key_in_composer(&mut state, Named::Enter, Modifiers::SHIFT);
    assert_eq!(state.messages.len(), before);
    assert_eq!(state.composer.text().matches('\n').count(), 1);

    key_in_composer(&mut state, Named::Enter, Modifiers::empty());
    assert_eq!(state.messages.len(), before + 1);
    assert!(state.composer.is_empty());
}

#[test]
fn with_enter_is_send_off_enter_breaks_the_line_and_ctrl_enter_sends() {
    let mut state = demo_state("composer_enter_off");
    let _ = state.update(Message::ChatSettings(
        crate::state::chat_settings::ChatSettingsAction::SetEnterIsSend(false),
    ));
    let before = state.messages.len();
    state.type_draft("hi");

    key_in_composer(&mut state, Named::Enter, Modifiers::empty());
    assert_eq!(state.messages.len(), before);
    assert_eq!(state.composer.text().matches('\n').count(), 1);

    for held in [Modifiers::CTRL, Modifiers::SHIFT] {
        state.type_draft("again");
        let sent = state.messages.len();
        key_in_composer(&mut state, Named::Enter, held);
        assert_eq!(state.messages.len(), sent + 1, "{held:?}+Enter sends");
        assert!(state.composer.is_empty());
    }
}

#[test]
fn arrow_up_edits_the_last_message_only_from_an_empty_composer() {
    let mut state = demo_state("composer_arrow");
    let id = send_text(&mut state, "mine");

    state.type_draft("draft");
    key_in_composer(&mut state, Named::ArrowUp, Modifiers::empty());
    assert!(state.edit_draft.is_none());

    state.type_draft("");
    key_in_composer(&mut state, Named::ArrowUp, Modifiers::empty());
    assert_eq!(state.edit_draft.map(|draft| draft.message_id), Some(id));
}

#[test]
fn escape_cancels_a_reply_before_anything_else() {
    let mut state = demo_state("composer_escape");
    let id = send_text(&mut state, "quoted");
    let _ = state.update(Message::StartReply(QuotedMessage {
        message_id: id,
        sender_name: "You".into(),
        sender_color_idx: 0,
        preview: "quoted".to_string(),
        media_badge: None,
        sender_jid: None,
        origin_chat: None,
    }));

    key_in_composer(&mut state, Named::Escape, Modifiers::empty());

    assert_eq!(state.composer_mode, crate::model::ComposerMode::Normal);
    assert!(state.active_chat_id.is_some());
}

#[test]
fn the_input_grows_with_its_text_and_stops_at_eight_lines() {
    let mut state = demo_state("composer_height");
    let one = input_height(&mut state, 1);
    let three = input_height(&mut state, 3);
    let eight = input_height(&mut state, 8);
    let thirty = input_height(&mut state, 30);

    assert_eq!(three - one, 2.0 * 22.0);
    assert_eq!(eight - one, 7.0 * 22.0);
    assert_eq!(thirty, eight);
}

#[test]
fn an_emoji_lands_at_the_cursor() {
    let mut state = demo_state("composer_emoji");
    state.type_draft("ab");
    let _ = state.update(Message::ComposerAction(Action::Move(Motion::Left)));
    let _ = state.update(Message::InsertEmoji("🎉".to_string()));
    assert_eq!(state.composer.text(), "a🎉b");
}

#[test]
fn a_recording_replaces_the_input_with_a_timer() {
    let mut state = demo_state("composer_recording");
    state.set_process_launcher(Arc::new(FakeLauncher {
        missing: Vec::new(),
        pcm: vec![0; 32_000],
        log: Arc::new(Mutex::new(Vec::new())),
        ..FakeLauncher::default()
    }));
    let _ = state.update(Message::Capture(CaptureAction::StartVoice));

    interact(&mut state, view, |ui| {
        assert!(ui.find("0:00").is_ok());
        assert!(ui.find(composer_id()).is_err());
    });
}

#[test]
fn the_attach_menu_opens_the_chosen_dialog() {
    fn menu(state: &AppState) -> Element<'_, Message> {
        attach_menu::view(state.theme_mode, 1.0)
    }
    let mut state = demo_state("composer_attach");
    state.popup = Popup::AttachMenu;

    interact(&mut state, menu, |ui| {
        ui.click("Poll").expect("entry");
    });

    assert!(state.drafts.poll.is_some());
    assert_eq!(state.popup, Popup::None);
}

#[test]
fn a_sticker_is_picked_from_its_own_segment_and_sent() {
    fn panel(state: &AppState) -> Element<'_, Message> {
        emoji_panel::view(state, Size::new(1200.0, 800.0))
    }
    let mut state = demo_state("composer_sticker");
    state.library.stickers = vec![StickerItem {
        id: Arc::from("sticker-1"),
        attachment: MediaAttachment {
            kind: MediaKind::Sticker,
            mime_type: "image/webp".to_string(),
            file_name: None,
            file_size_bytes: None,
            duration_secs: None,
            width: None,
            height: None,
            waveform: Vec::new(),
            local_path: None,
            thumb_path: None,
            thumbnail: None,
            download_state: MediaDownloadState::RemoteAvailable,
            direct_path: None,
            media_key: None,
            file_sha256: None,
            file_enc_sha256: None,
            view_once: false,
            album_parent: None,
        },
        is_animated: false,
        is_favorite: false,
        last_used_ts: 0,
    }];
    let _ = state.update(Message::Compose(ComposeAction::ShowExpressions(
        ExpressionTab::Sticker,
    )));

    interact(&mut state, panel, |ui| {
        ui.click("Sticker").expect("sticker");
    });

    assert!(matches!(
        &state.messages.last().expect("message").content,
        MessageContent::Media { attachment, .. } if attachment.kind == MediaKind::Sticker
    ));
}

#[test]
fn closing_the_emoji_panel_with_escape_restores_focus_to_the_composer() {
    use crate::state::shortcuts::Shortcut;
    use iced::{Event, Point, mouse};

    let mut state = demo_state("composer_emoji_escape");
    let _ = state.update(Message::Shortcut(Shortcut::EmojiPanel));
    assert_eq!(state.popup, Popup::EmojiPanel);

    let escape_messages: Vec<Message> = {
        let mut ui = iced_test::Simulator::with_size(
            iced::Settings::default(),
            (1200.0, 800.0),
            view(&state),
        );
        let _ = ui.click("Search emoji").expect("emoji search input");
        let _ = ui.simulate(press(Named::Escape, Modifiers::empty()));
        ui.into_messages().collect()
    };
    assert!(
        matches!(escape_messages.as_slice(), [Message::EscapePressed]),
        "{escape_messages:?}"
    );

    let focus_task = state.update(Message::EscapePressed);
    assert_eq!(state.popup, Popup::None);
    assert_eq!(focus_task.units(), 1);
    interact(&mut state, view, |ui| {
        assert!(ui.find(composer_id()).is_ok());
    });

    let _ = state.update(Message::Shortcut(Shortcut::EmojiPanel));
    assert_eq!(state.popup, Popup::EmojiPanel);
    let shortcut_task = state.update(Message::Shortcut(Shortcut::Escape));
    assert_eq!(state.popup, Popup::None);
    assert_eq!(shortcut_task.units(), 1);

    let _ = state.update(Message::Shortcut(Shortcut::EmojiPanel));
    let outside_messages: Vec<Message> = {
        let mut ui = iced_test::Simulator::with_size(
            iced::Settings::default(),
            (1200.0, 800.0),
            view(&state),
        );
        ui.point_at(Point::new(1100.0, 700.0));
        let _ = ui.simulate([Event::Mouse(mouse::Event::ButtonPressed(
            mouse::Button::Left,
        ))]);
        ui.into_messages().collect()
    };
    assert!(
        matches!(outside_messages.as_slice(), [Message::ClosePopup]),
        "{outside_messages:?}"
    );
    let outside_task = state.update(Message::ClosePopup);
    assert_eq!(state.popup, Popup::None);
    assert_eq!(outside_task.units(), 0);

    let _ = state.update(Message::TogglePopup(Popup::AttachMenu));
    let attach_task = state.update(Message::EscapePressed);
    assert_eq!(state.popup, Popup::None);
    assert_eq!(attach_task.units(), 0);

    state.active_chat_id = None;
    state.popup = Popup::EmojiPanel;
    let no_chat_task = state.update(Message::EscapePressed);
    assert_eq!(state.popup, Popup::None);
    assert_eq!(no_chat_task.units(), 0);
}

fn paste_key(
    key: &str,
    modifiers: Modifiers,
    text: Option<&str>,
    status: iced::widget::text_editor::Status,
) -> iced::widget::text_editor::KeyPress {
    use iced::keyboard::Key;
    use iced::keyboard::key::{Code, Physical};
    iced::widget::text_editor::KeyPress {
        key: Key::Character(key.into()),
        modified_key: Key::Character(text.unwrap_or(key).into()),
        physical_key: Physical::Code(Code::KeyV),
        modifiers,
        text: text.map(Into::into),
        status,
    }
}

#[test]
fn focused_paste_keeps_the_text_binding_alongside_the_image_shortcut() {
    use iced::widget::text_editor::{Binding, Status};
    for key in ["v", "V", "м"] {
        let press = paste_key(
            key,
            Modifiers::COMMAND,
            None,
            Status::Focused { is_hovered: false },
        );
        assert!(
            matches!(
                super::editor_binding(press, Message::SendComposerMessage, true),
                Some(Binding::Paste)
            ),
            "{key} should select Iced's text paste binding"
        );
    }
}

#[test]
fn paste_binding_never_steals_altgr_text_or_targets_an_unfocused_editor() {
    use iced::widget::text_editor::{Binding, Status};
    let altgr = paste_key(
        "v",
        Modifiers::CTRL | Modifiers::ALT,
        Some("ˇ"),
        Status::Focused { is_hovered: false },
    );
    assert!(matches!(
        super::editor_binding(altgr, Message::SendComposerMessage, true),
        Some(Binding::Insert('ˇ'))
    ));
    let inactive = paste_key("v", Modifiers::COMMAND, None, Status::Active);
    assert!(super::editor_binding(inactive, Message::SendComposerMessage, true).is_none());
}

#[test]
fn focused_composer_inserts_clipboard_text_through_iced() {
    use iced::advanced::renderer::Headless;
    use iced::advanced::widget::operation::focusable;
    use iced::keyboard::key::{Code, Physical};
    use iced::keyboard::{Event as KeyEvent, Key, Location};
    use iced_test::core::clipboard::{Clipboard, Kind};
    use iced_test::runtime::{UserInterface, user_interface::Cache};

    const TEXT: &str = "baris pertama\nHalo 🌿";

    struct TextClipboard;
    impl Clipboard for TextClipboard {
        fn read(&self, kind: Kind) -> Option<String> {
            assert_eq!(kind, Kind::Standard);
            Some(TEXT.to_owned())
        }

        fn write(&mut self, _kind: Kind, _contents: String) {
            panic!("A paste must not write to the clipboard");
        }
    }

    let mut state = demo_state("composer_iced_clipboard");
    let mut renderer = futures::executor::block_on(<iced::Renderer as Headless>::new(
        iced::Font::DEFAULT,
        iced::Pixels(16.0),
        None,
    ))
    .expect("headless renderer");
    let mut messages = Vec::new();
    {
        let mut ui = UserInterface::build(
            view(&state),
            Size::new(1200.0, 800.0),
            Cache::default(),
            &mut renderer,
        );
        ui.operate(&renderer, &mut focusable::focus(composer_id()));
        let key = Key::Character("v".into());
        let (_, statuses) = ui.update(
            &[iced::Event::Keyboard(KeyEvent::KeyPressed {
                key: key.clone(),
                modified_key: key,
                physical_key: Physical::Code(Code::KeyV),
                location: Location::Standard,
                modifiers: Modifiers::COMMAND,
                text: None,
                repeat: false,
            })],
            iced::mouse::Cursor::Unavailable,
            &mut renderer,
            &mut TextClipboard,
            &mut messages,
        );
        assert_eq!(statuses, [iced::event::Status::Captured]);
    }
    assert_eq!(messages.len(), 1, "one text action, no paste duplication");
    for message in messages {
        let _ = state.update(message);
    }
    assert_eq!(state.composer.text(), TEXT);
}
