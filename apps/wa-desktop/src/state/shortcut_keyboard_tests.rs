use super::{COMPOSER_ID, EditAction, Message, Shortcut, from_event};
use crate::desktop::link::LaunchRequest;
use crate::model::{NavTab, RightDrawerMode};
use crate::state::compose::ComposeAction;
use crate::state::desktop::DesktopAction;
use crate::state::selection::ForwardAction;
use crate::theme::UI_FONT;
use crate::views::test_support::{demo_state, press, send_text};
use futures::{StreamExt, executor::block_on};
use iced::advanced::renderer::Headless;
use iced::keyboard::key::{Code, Named, Physical};
use iced::keyboard::{self, Key, Location, Modifiers};
use iced::{Event, Pixels, Renderer, Size, Theme, mouse};
use iced_test::core::{clipboard, input_method, widget::operation::focusable};
use iced_test::runtime::{Action, UserInterface, task, user_interface};

type DesktopUi<'a> = UserInterface<'a, Message, Theme, Renderer>;

fn new_chat_key() -> Event {
    let key = Key::Character("n".into());
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: key.clone(),
        modified_key: key,
        physical_key: Physical::Code(Code::KeyN),
        location: Location::Standard,
        modifiers: Modifiers::CTRL | Modifiers::ALT,
        repeat: false,
        text: None,
    })
}

fn apply_widget_tasks(ui: &mut DesktopUi<'_>, renderer: &Renderer, task: iced::Task<Message>) {
    if let Some(mut actions) = task::into_stream(task) {
        block_on(async {
            while let Some(action) = actions.next().await {
                if let Action::Widget(mut operation) = action {
                    ui.operate(renderer, operation.as_mut());
                }
            }
        });
    }
}

fn run_keys(
    ui: &mut DesktopUi<'_>,
    renderer: &mut Renderer,
    events: &[Event],
) -> (Vec<iced::event::Status>, Vec<Message>) {
    let mut messages = Vec::new();
    let (_, statuses) = ui.update(
        events,
        mouse::Cursor::Unavailable,
        renderer,
        &mut clipboard::Null,
        &mut messages,
    );
    (statuses, messages)
}

fn new_group_key(extra: Modifiers) -> Event {
    key_character(
        "N",
        Code::KeyN,
        Modifiers::CTRL | Modifiers::SHIFT | extra,
        false,
    )
}

fn apply_new_group_shortcut(
    state: &mut crate::state::AppState,
    extra: Modifiers,
) -> iced::Task<Message> {
    state.update(
        from_event(
            new_group_key(extra),
            iced::event::Status::Ignored,
            iced::window::Id::unique(),
        )
        .expect("documented New group shortcut"),
    )
}

#[test]
fn new_group_shortcuts_open_existing_picker_and_leave_draft_unsent() {
    use crate::state::groups::{GroupAction, NewGroupStep};

    for extra in [Modifiers::empty(), Modifiers::ALT] {
        let mut state = demo_state("keyboard-new-group-picker");
        let size = Size::new(1440.0, 900.0);
        let _ = state.update(Message::WindowResized(size.width, size.height));
        state.type_draft("Keep this unsent draft.");
        let active = state.active_chat_id.clone();
        let initial_chats = state.chats.len();
        let initial_messages = state.messages.len();
        let mut renderer = block_on(Renderer::new(UI_FONT, Pixels(16.0), Some("tiny-skia")))
            .expect("headless renderer");
        let mut ui = DesktopUi::build(
            crate::views::root(&state),
            size,
            user_interface::Cache::default(),
            &mut renderer,
        );
        ui.operate(&renderer, &mut focusable::focus(COMPOSER_ID.into()));
        let event = new_group_key(extra);
        let (statuses, _) = run_keys(&mut ui, &mut renderer, std::slice::from_ref(&event));
        let cache = ui.into_cache();
        let task = state.update(
            from_event(event, statuses[0], iced::window::Id::unique())
                .expect("documented New group shortcut"),
        );

        assert_eq!(state.nav_tab, NavTab::NewChat);
        let group = state
            .groups
            .new_group
            .as_ref()
            .expect("existing member picker");
        assert_eq!(group.step, NewGroupStep::Members);
        assert!(group.picker.picked.is_empty());
        assert!(!group.creating);
        let mut clicked = demo_state("mouse-new-group-picker");
        let _ = clicked.update(Message::SelectNavTab(NavTab::NewChat));
        let _ = clicked.update(Message::Groups(GroupAction::StartNewGroup));
        assert_eq!(state.groups.new_group, clicked.groups.new_group);

        let mut ui = DesktopUi::build(crate::views::root(&state), size, cache, &mut renderer);
        apply_widget_tasks(&mut ui, &renderer, task);
        let (_, typed) = run_keys(
            &mut ui,
            &mut renderer,
            &[key_character("s", Code::KeyS, Modifiers::empty(), true)],
        );
        let (_, enter) = run_keys(
            &mut ui,
            &mut renderer,
            &press(Named::Enter, Modifiers::empty()),
        );
        drop(ui);
        assert!(
            enter.is_empty(),
            "Enter must not send the draft or create a group"
        );
        for message in typed {
            let _ = state.update(message);
        }
        let group = state.groups.new_group.as_ref().expect("member picker");
        assert_eq!(group.picker.query, "s");
        assert!(!group.creating);
        assert_eq!(state.active_chat_id, active);
        assert_eq!(state.chats.len(), initial_chats);
        assert_eq!(state.messages.len(), initial_messages);
        assert_eq!(state.composer.text(), "Keep this unsent draft.");

        let _ = apply_new_group_shortcut(&mut state, extra);
        assert_eq!(state.groups.new_group.as_ref().unwrap().picker.query, "s");
    }
}

#[test]
fn new_group_shortcuts_leave_foreground_layers_and_inactive_shell_alone() {
    use crate::model::AuthState;

    for extra in [Modifiers::empty(), Modifiers::ALT] {
        let mut state = demo_state("keyboard-new-group-foreground");
        send_text(&mut state, "An editable message");
        let _ = state.update(Message::Edit(EditAction::OpenLast));
        assert!(state.edit_draft.is_some());
        let _ = apply_new_group_shortcut(&mut state, extra);
        assert_eq!(state.nav_tab, NavTab::Chats);
        assert!(state.groups.new_group.is_none());
        assert!(state.edit_draft.is_some());
        let _ = state.update(Message::Edit(EditAction::Cancel));

        let _ = state.update(Message::WindowResized(820.0, 720.0));
        let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));
        assert!(state.is_right_drawer_overlay());
        let _ = apply_new_group_shortcut(&mut state, extra);
        assert_eq!(state.nav_tab, NavTab::Chats);
        assert!(state.groups.new_group.is_none());
        assert_eq!(state.right_drawer, RightDrawerMode::ChatInfo);

        let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));
        state.auth = AuthState::LoggedOut {
            reason: "synthetic logged-out session".into(),
        };
        let _ = apply_new_group_shortcut(&mut state, extra);
        assert_eq!(state.nav_tab, NavTab::Chats);
        assert!(state.groups.new_group.is_none());
    }
}

#[test]
fn new_chat_shortcut_routes_typing_and_ime_to_search_not_the_open_draft() {
    let mut state = demo_state("keyboard-open-contact-search");
    let size = Size::new(1440.0, 900.0);
    let _ = state.update(Message::WindowResized(size.width, size.height));
    state.type_draft("Keep this unsent draft.");
    state.scrolled_from_bottom = 240.0;
    let active = state.active_chat_id.clone();
    let initial_messages = state.messages.len();
    let mut renderer = block_on(Renderer::new(UI_FONT, Pixels(16.0), Some("tiny-skia")))
        .expect("headless renderer");
    let mut ui = DesktopUi::build(
        crate::views::root(&state),
        size,
        user_interface::Cache::default(),
        &mut renderer,
    );
    ui.operate(&renderer, &mut focusable::focus(COMPOSER_ID.into()));
    let event = new_chat_key();
    let (statuses, _) = run_keys(&mut ui, &mut renderer, std::slice::from_ref(&event));
    let cache = ui.into_cache();
    let task = state.update(
        from_event(event, statuses[0], iced::window::Id::unique())
            .expect("documented New Chat shortcut"),
    );
    assert_eq!(state.nav_tab, NavTab::NewChat);

    let mut ui = DesktopUi::build(crate::views::root(&state), size, cache, &mut renderer);
    apply_widget_tasks(&mut ui, &renderer, task);

    let key = Key::Character("M".into());
    let (_, typed) = run_keys(
        &mut ui,
        &mut renderer,
        &[Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: Physical::Code(Code::KeyM),
            location: Location::Standard,
            modifiers: Modifiers::SHIFT,
            repeat: false,
            text: Some("M".into()),
        })],
    );
    let (_, ime) = run_keys(
        &mut ui,
        &mut renderer,
        &[
            Event::InputMethod(input_method::Event::Opened),
            Event::InputMethod(input_method::Event::Preedit("候".to_string(), None)),
            Event::InputMethod(input_method::Event::Preedit(String::new(), None)),
            Event::InputMethod(input_method::Event::Commit("候".to_string())),
            Event::InputMethod(input_method::Event::Closed),
        ],
    );
    let (_, enter) = run_keys(
        &mut ui,
        &mut renderer,
        &press(Named::Enter, Modifiers::empty()),
    );
    let [escape] = press(Named::Escape, Modifiers::empty());
    let (escaped, _) = run_keys(&mut ui, &mut renderer, std::slice::from_ref(&escape));
    drop(ui);

    for message in typed.into_iter().chain(ime).chain(enter) {
        let _ = state.update(message);
    }
    assert_eq!(state.active_chat_id, active);
    assert_eq!(
        state.new_chat_query,
        "M候",
        "New chat search never got focus; composer={:?}, messages sent={}",
        state.composer.text(),
        state.messages.len().saturating_sub(initial_messages),
    );
    assert!(
        from_event(escape, escaped[0], iced::window::Id::unique()).is_none(),
        "Escape must stay with the focused search input"
    );
    assert_eq!(state.composer.text(), "Keep this unsent draft.");
    assert_eq!(state.scrolled_from_bottom, 240.0);
    assert_eq!(
        state.messages.len(),
        initial_messages,
        "Enter sent an old draft"
    );
}

#[test]
fn new_chat_shortcut_does_not_move_focus_behind_the_edit_dialog() {
    let mut state = demo_state("keyboard-contact-shortcut-modal");
    send_text(&mut state, "An editable message");
    let _ = state.update(Message::Edit(EditAction::OpenLast));
    assert!(state.edit_draft.is_some());

    let _ = state.update(
        from_event(
            new_chat_key(),
            iced::event::Status::Ignored,
            iced::window::Id::unique(),
        )
        .expect("documented New Chat shortcut"),
    );
    assert_eq!(state.nav_tab, NavTab::Chats);
    assert!(state.edit_draft.is_some());
}

#[test]
fn new_chat_shortcut_leaves_an_attachment_discard_prompt_in_front() {
    use crate::backend::test_support::temp_dir;
    use crate::model::SendAs;
    use crate::state::attach_preview::{PreviewAction, PreviewPrompt, read_items};

    let mut state = demo_state("keyboard-contact-attach-modal");
    let chat_id = state.active_chat_id.clone().unwrap();
    let file = temp_dir("keyboard-attachment").join("draft.txt");
    std::fs::write(&file, "synthetic fixture").unwrap();
    let _ = state.update(Message::AttachPreview(PreviewAction::Loaded {
        chat_id,
        send_as: SendAs::Document,
        items: read_items(vec![file], SendAs::Document),
    }));
    let _ = state.update(Message::AttachPreview(PreviewAction::Close));
    let prompt = |state: &crate::state::AppState| state.active_attach_preview().unwrap().prompt;
    assert_eq!(prompt(&state), Some(PreviewPrompt::Discard));

    let _ = state.update(
        from_event(
            new_chat_key(),
            iced::event::Status::Ignored,
            iced::window::Id::unique(),
        )
        .expect("documented New Chat shortcut"),
    );
    assert_eq!(state.nav_tab, NavTab::Chats);
    assert_eq!(prompt(&state), Some(PreviewPrompt::Discard));
}

#[test]
fn new_chat_shortcut_leaves_a_compact_chat_info_overlay_in_front() {
    let mut state = demo_state("keyboard-contact-info-overlay");
    let _ = state.update(Message::WindowResized(820.0, 720.0));
    assert!(state.is_right_drawer_overlay());
    assert!(!state.is_narrow_single_pane());
    let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));

    let _ = state.update(
        from_event(
            new_chat_key(),
            iced::event::Status::Ignored,
            iced::window::Id::unique(),
        )
        .expect("documented New Chat shortcut"),
    );
    assert_eq!(state.nav_tab, NavTab::Chats);
    assert_eq!(state.right_drawer, RightDrawerMode::ChatInfo);
}

#[test]
fn new_chat_shortcut_keeps_wide_chat_info_as_a_side_by_side_panel() {
    let mut state = demo_state("keyboard-contact-info-side-by-side");
    let _ = state.update(Message::WindowResized(1440.0, 900.0));
    assert!(!state.is_right_drawer_overlay());
    let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));

    let _ = state.update(
        from_event(
            new_chat_key(),
            iced::event::Status::Ignored,
            iced::window::Id::unique(),
        )
        .expect("documented New Chat shortcut"),
    );
    assert_eq!(state.nav_tab, NavTab::NewChat);
    assert_eq!(state.right_drawer, RightDrawerMode::ChatInfo);
}

fn key_character(value: &str, code: Code, modifiers: Modifiers, typed: bool) -> Event {
    let key = Key::Character(value.into());
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: key.clone(),
        modified_key: key,
        physical_key: Physical::Code(code),
        location: Location::Standard,
        modifiers,
        repeat: false,
        text: typed.then(|| value.into()),
    })
}

#[test]
fn escape_from_contact_picker_returns_typing_to_the_unsent_draft() {
    let mut state = demo_state("keyboard-dismiss-contact-picker");
    let size = Size::new(1440.0, 900.0);
    let _ = state.update(Message::WindowResized(size.width, size.height));
    state.type_draft("Draft");
    let active = state.active_chat_id.clone();
    let focus = state.update(Message::Compose(ComposeAction::OpenContactPicker));
    let mut renderer = block_on(Renderer::new(UI_FONT, Pixels(16.0), Some("tiny-skia")))
        .expect("headless renderer");
    let mut ui = DesktopUi::build(
        crate::views::root(&state),
        size,
        user_interface::Cache::default(),
        &mut renderer,
    );
    apply_widget_tasks(&mut ui, &renderer, focus);

    let [escape] = press(Named::Escape, Modifiers::empty());
    let (statuses, messages) = run_keys(&mut ui, &mut renderer, &[escape.clone(), escape.clone()]);
    assert!(messages.is_empty());
    let window = iced::window::Id::unique();
    assert!(from_event(escape.clone(), statuses[0], window).is_none());
    let dismiss =
        from_event(escape, statuses[1], window).expect("dismiss after search loses focus");
    let cache = ui.into_cache();
    let focus = state.update(dismiss);
    assert!(state.drafts.contacts.is_none());
    assert_eq!(state.active_chat_id, active);
    assert_eq!(state.composer.text(), "Draft");

    let mut ui = DesktopUi::build(crate::views::root(&state), size, cache, &mut renderer);
    apply_widget_tasks(&mut ui, &renderer, focus);
    let (_, messages) = run_keys(
        &mut ui,
        &mut renderer,
        &[
            Event::InputMethod(input_method::Event::Opened),
            Event::InputMethod(input_method::Event::Preedit("候".into(), None)),
            Event::InputMethod(input_method::Event::Preedit(String::new(), None)),
            Event::InputMethod(input_method::Event::Commit("候".into())),
            Event::InputMethod(input_method::Event::Closed),
        ],
    );
    let (_, enter) = run_keys(
        &mut ui,
        &mut renderer,
        &press(Named::Enter, Modifiers::empty()),
    );
    drop(ui);
    for message in messages {
        let _ = state.update(message);
    }
    assert_eq!(state.composer.text(), "Draft候");
    assert!(matches!(enter.as_slice(), [Message::SendComposerMessage]));
}

#[test]
fn escape_keeps_existing_dismissal_when_a_desktop_link_stacks_a_contact_form() {
    let mut state = demo_state("keyboard-dismiss-stacked-contact-dialogs");
    state.type_draft("Draft");
    let chat = state.active_chat_id.clone();
    assert!(chat.is_some());
    let _ = state.update(Message::Compose(ComposeAction::OpenContactPicker));

    let incoming = LaunchRequest::from_line("open 15550109876").expect("test number");
    let _ = state.update(Message::Desktop(DesktopAction::Launched(incoming)));
    assert_eq!(state.nav_tab, NavTab::NewChat);
    assert!(state.drafts.contacts.is_some());
    assert!(state.drafts.contact_form.is_some());
    assert_eq!(state.active_chat_id, chat);

    let _ = state.update(Message::Shortcut(Shortcut::Escape));
    assert!(state.drafts.contacts.is_none());
    assert!(state.drafts.contact_form.is_none());
    assert_eq!(state.active_chat_id, chat);
    assert_eq!(state.composer.text(), "Draft");
}

#[test]
fn chat_search_shortcut_keeps_keyboard_input_in_the_forward_dialog() {
    let mut state = demo_state("keyboard-search-behind-forward");
    let size = Size::new(1440.0, 900.0);
    let _ = state.update(Message::WindowResized(size.width, size.height));
    let source = send_text(&mut state, "A forwardable fixture");
    state.type_draft("Keep this unsent draft.");
    let focus = state.update(Message::Forward(ForwardAction::Open(vec![source])));
    let mut renderer = block_on(Renderer::new(UI_FONT, Pixels(16.0), Some("tiny-skia")))
        .expect("headless renderer");
    let mut ui = DesktopUi::build(
        crate::views::root(&state),
        size,
        user_interface::Cache::default(),
        &mut renderer,
    );
    apply_widget_tasks(&mut ui, &renderer, focus);

    let shortcuts = [
        (Modifiers::CTRL | Modifiers::SHIFT, "a"),
        (Modifiers::CTRL | Modifiers::ALT | Modifiers::SHIFT, "b"),
    ];
    let mut expected = String::new();
    for (chord, letter) in shortcuts {
        let key = key_character("f", Code::KeyF, chord, false);
        let (statuses, _) = run_keys(&mut ui, &mut renderer, std::slice::from_ref(&key));
        let cache = ui.into_cache();
        let focus = state.update(
            from_event(key, statuses[0], iced::window::Id::unique()).expect("search shortcut"),
        );
        assert_eq!(
            state.right_drawer,
            RightDrawerMode::Closed,
            "covered drawer must stay closed"
        );
        ui = DesktopUi::build(crate::views::root(&state), size, cache, &mut renderer);
        apply_widget_tasks(&mut ui, &renderer, focus);

        let code = if letter == "a" {
            Code::KeyA
        } else {
            Code::KeyB
        };
        let (_, messages) = run_keys(
            &mut ui,
            &mut renderer,
            &[key_character(letter, code, Modifiers::empty(), true)],
        );
        expected.push_str(letter);
        assert!(
            matches!(messages.as_slice(), [Message::Forward(ForwardAction::QueryChanged(query))] if query == &expected),
            "keyboard input went outside the forward dialog: {messages:?}"
        );
        let cache = ui.into_cache();
        for message in messages {
            let _ = state.update(message);
        }
        ui = DesktopUi::build(crate::views::root(&state), size, cache, &mut renderer);
    }

    let cache = ui.into_cache();
    assert_eq!(state.forward.as_ref().unwrap().query, "ab");
    assert!(state.search_in_chat_query.is_empty());
    assert_eq!(state.composer.text(), "Keep this unsent draft.");

    // Closing the dialog restores ordinary shortcut routing to the drawer.
    let _ = state.update(Message::Forward(ForwardAction::Cancel));
    let mut ui = DesktopUi::build(crate::views::root(&state), size, cache, &mut renderer);
    let key = key_character("f", Code::KeyF, shortcuts[0].0, false);
    let (statuses, _) = run_keys(&mut ui, &mut renderer, std::slice::from_ref(&key));
    let cache = ui.into_cache();
    let focus = state
        .update(from_event(key, statuses[0], iced::window::Id::unique()).expect("search shortcut"));
    assert_eq!(state.right_drawer, RightDrawerMode::SearchInChat);
    let mut ui = DesktopUi::build(crate::views::root(&state), size, cache, &mut renderer);
    apply_widget_tasks(&mut ui, &renderer, focus);
    let (_, messages) = run_keys(
        &mut ui,
        &mut renderer,
        &[key_character("c", Code::KeyC, Modifiers::empty(), true)],
    );
    assert!(
        matches!(messages.as_slice(), [Message::SearchInChatChanged(query)] if query == "c"),
        "ordinary drawer search should receive keyboard input: {messages:?}"
    );
}

#[test]
fn global_chat_search_respects_edit_focus_and_resumes_after_cancel() {
    let mut state = demo_state("keyboard-global-search-behind-edit");
    let size = Size::new(1440.0, 900.0);
    let _ = state.update(Message::WindowResized(size.width, size.height));
    send_text(&mut state, "Editable fixture");
    state.type_draft("Keep this unsent draft.");
    let open = state.update(Message::Edit(EditAction::OpenLast));
    let mut renderer = block_on(Renderer::new(UI_FONT, Pixels(16.0), Some("tiny-skia")))
        .expect("headless renderer");
    let mut cache = user_interface::Cache::default();
    let mut focus = open;

    for editing in [true, false] {
        let mut ui = DesktopUi::build(crate::views::root(&state), size, cache, &mut renderer);
        apply_widget_tasks(&mut ui, &renderer, focus);
        let key = key_character("/", Code::Slash, Modifiers::CTRL | Modifiers::ALT, false);
        let (statuses, _) = run_keys(&mut ui, &mut renderer, std::slice::from_ref(&key));
        cache = ui.into_cache();
        let search = state.update(
            from_event(key, statuses[0], iced::window::Id::unique())
                .expect("Search chats shortcut"),
        );
        let mut ui = DesktopUi::build(crate::views::root(&state), size, cache, &mut renderer);
        apply_widget_tasks(&mut ui, &renderer, search);
        let (_, messages) = run_keys(
            &mut ui,
            &mut renderer,
            &[key_character("a", Code::KeyA, Modifiers::empty(), true)],
        );
        cache = ui.into_cache();
        if editing {
            assert!(
                matches!(messages.as_slice(), [Message::Edit(EditAction::Input(_))]),
                "edit field should keep the keystroke: {messages:?}"
            );
        } else {
            assert!(
                matches!(messages.as_slice(), [Message::SearchChatsChanged(query)] if query == "a"),
                "visible chat search should receive the keystroke: {messages:?}"
            );
        }
        for message in messages {
            let _ = state.update(message);
        }
        assert_eq!(state.composer.text(), "Keep this unsent draft.");
        focus = if editing {
            state.update(Message::Edit(EditAction::Cancel))
        } else {
            iced::Task::none()
        };
    }
}

fn assert_adjacent_chat_shortcut_respects_edit(
    key: &str,
    code: Code,
    modifiers: Modifiers,
    shortcut: Shortcut,
    neighbor: usize,
) {
    use crate::backend::{BackendHandle, test_support::temp_dir};
    use crate::model::MessageContent;

    let label = format!("keyboard-adjacent-chat-{code:?}-{:x}", modifiers.bits());
    let mut state = demo_state(&label);
    let size = Size::new(1440.0, 900.0);
    let _ = state.update(Message::WindowResized(size.width, size.height));
    let chats: Vec<_> = state
        .visible_chats()
        .into_iter()
        .filter(|chat| chat.unread_count == 0 && !chat.is_group)
        .take(3)
        .map(|chat| chat.id.clone())
        .collect();
    assert_eq!(chats.len(), 3, "the fixture needs two visible neighbors");
    let middle = &chats[1];
    let _ = state.update(Message::SelectChat(middle.clone()));
    let original = "Editable fixture";
    let target = send_text(&mut state, original);
    // Sending the seed message reorders the demo list; fix its order for this test.
    state.chats.retain(|chat| chats.contains(&chat.id));
    state
        .chats
        .sort_by_key(|chat| chats.iter().position(|id| id == &chat.id));
    let ordinary = "Keep this unsent composer draft.";
    let unsaved = "Unsaved edit";
    state.type_draft(ordinary);
    let open = state.update(Message::Edit(EditAction::Open(target.clone())));
    state.type_edit(unsaved);

    let dir = temp_dir(&format!("{label}-commands"));
    let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("fake backend");
    state.backend = Some(backend);

    let mut renderer = block_on(Renderer::new(UI_FONT, Pixels(16.0), Some("tiny-skia")))
        .expect("headless renderer");
    let mut ui = DesktopUi::build(
        crate::views::root(&state),
        size,
        user_interface::Cache::default(),
        &mut renderer,
    );
    apply_widget_tasks(&mut ui, &renderer, open);
    let chord = || key_character(key, code, modifiers, false);
    let event = chord();
    let (statuses, messages) = run_keys(&mut ui, &mut renderer, std::slice::from_ref(&event));
    assert!(
        messages.is_empty(),
        "unexpected widget action: {messages:?}"
    );
    let cache = ui.into_cache();
    let mapped = from_event(event, statuses[0], iced::window::Id::unique());
    assert!(matches!(mapped, Some(Message::Shortcut(action)) if action == shortcut));
    let focus = state.update(mapped.expect("existing chat navigation shortcut"));

    assert_eq!(state.active_chat_id.as_ref(), Some(middle));
    let edit = state
        .edit_draft
        .as_ref()
        .expect("the unsaved Edit stays open");
    assert_eq!(&edit.chat_id, middle);
    assert_eq!(edit.message_id, target);
    assert_eq!(edit.input.text(), unsaved);
    assert_eq!(state.composer.text(), ordinary);

    let mut ui = DesktopUi::build(crate::views::root(&state), size, cache, &mut renderer);
    apply_widget_tasks(&mut ui, &renderer, focus);
    let (_, typed) = run_keys(
        &mut ui,
        &mut renderer,
        &[key_character("x", Code::KeyX, Modifiers::empty(), true)],
    );
    assert!(matches!(
        typed.as_slice(),
        [Message::Edit(EditAction::Input(_))]
    ));
    let cache = ui.into_cache();
    for message in typed {
        let _ = state.update(message);
    }
    assert_eq!(
        state.edit_draft.as_ref().unwrap().input.text(),
        "Unsaved editx"
    );
    assert_eq!(state.composer.text(), ordinary);
    assert!(
        commands.try_recv().is_err(),
        "the blocked shortcut emitted a command"
    );
    assert!(state.messages.iter().any(|message| {
        message.id == target
            && matches!(&message.content, MessageContent::Text(text) if text == original)
    }));

    let cancel = state.update(Message::Edit(EditAction::Cancel));
    assert!(state.edit_draft.is_none());
    let mut ui = DesktopUi::build(crate::views::root(&state), size, cache, &mut renderer);
    apply_widget_tasks(&mut ui, &renderer, cancel);
    let event = chord();
    let (statuses, messages) = run_keys(&mut ui, &mut renderer, std::slice::from_ref(&event));
    assert!(messages.is_empty(), "the chord reached the composer");
    drop(ui);
    let mapped = from_event(event, statuses[0], iced::window::Id::unique());
    assert!(matches!(mapped, Some(Message::Shortcut(action)) if action == shortcut));
    let _ = state.update(mapped.expect("navigation works after Cancel"));
    assert_eq!(state.active_chat_id.as_ref(), Some(&chats[neighbor]));
    assert_eq!(state.draft_of(middle), Some(ordinary));
    let _ = state.update(Message::SelectChat(middle.clone()));
    assert_eq!(state.composer.text(), ordinary);
    assert!(state.messages.iter().any(|message| {
        message.id == target
            && matches!(&message.content, MessageContent::Text(text) if text == original)
    }));
}

#[test]
fn next_chat_shortcut_respects_edit() {
    assert_adjacent_chat_shortcut_respects_edit(
        "}",
        Code::BracketRight,
        Modifiers::CTRL | Modifiers::ALT | Modifiers::SHIFT,
        Shortcut::NextChat,
        2,
    );
}

#[test]
fn previous_chat_shortcut_respects_edit() {
    assert_adjacent_chat_shortcut_respects_edit(
        "{",
        Code::BracketLeft,
        Modifiers::CTRL | Modifiers::ALT | Modifiers::SHIFT,
        Shortcut::PreviousChat,
        0,
    );
}

#[test]
fn ctrl_bracket_aliases_keep_unsaved_edit_and_navigate_from_the_composer() {
    assert_adjacent_chat_shortcut_respects_edit(
        "]",
        Code::BracketRight,
        Modifiers::CTRL,
        Shortcut::NextChat,
        2,
    );
    assert_adjacent_chat_shortcut_respects_edit(
        "[",
        Code::BracketLeft,
        Modifiers::CTRL,
        Shortcut::PreviousChat,
        0,
    );
}

#[test]
fn plain_brackets_still_type_in_the_composer() {
    let mut state = demo_state("keyboard-plain-brackets");
    let active = state.active_chat_id.clone();
    let size = Size::new(1440.0, 900.0);
    let _ = state.update(Message::WindowResized(size.width, size.height));
    let mut renderer = block_on(Renderer::new(UI_FONT, Pixels(16.0), Some("tiny-skia")))
        .expect("headless renderer");
    let mut cache = user_interface::Cache::default();

    for (key, code) in [("[", Code::BracketLeft), ("]", Code::BracketRight)] {
        let mut ui = DesktopUi::build(crate::views::root(&state), size, cache, &mut renderer);
        ui.operate(&renderer, &mut focusable::focus(COMPOSER_ID.into()));
        let event = key_character(key, code, Modifiers::empty(), true);
        let (statuses, messages) = run_keys(&mut ui, &mut renderer, std::slice::from_ref(&event));
        assert!(matches!(messages.as_slice(), [Message::ComposerAction(_)]));
        assert!(from_event(event, statuses[0], iced::window::Id::unique()).is_none());
        cache = ui.into_cache();
        for message in messages {
            let _ = state.update(message);
        }
    }

    assert_eq!(state.composer.text(), "[]");
    assert_eq!(state.active_chat_id, active);
}

fn voice_adjacent_fixture(label: &str) -> (crate::state::AppState, [crate::model::ChatId; 3]) {
    let mut state = demo_state(label);
    let ids: [_; 3] = state
        .visible_chats()
        .into_iter()
        .filter(|chat| chat.unread_count == 0 && !chat.is_group)
        .take(3)
        .map(|chat| chat.id.clone())
        .collect::<Vec<_>>()
        .try_into()
        .expect("the fixture needs two visible neighbors");
    state.chats.retain(|chat| ids.contains(&chat.id));
    state
        .chats
        .sort_by_key(|chat| ids.iter().position(|id| id == &chat.id));
    let _ = state.update(Message::SelectChat(ids[1].clone()));
    (state, ids)
}

#[test]
fn adjacent_voice_draft_blocks_every_chat_navigation_binding_without_moving_focus() {
    use crate::state::recording::VoiceState;

    let (mut state, [_, active, _]) = voice_adjacent_fixture("adjacent-starting-voice");
    state.type_draft("Ordinary unsent text");
    state.voice = VoiceState::Starting {
        chat_id: active.clone(),
    };

    let ctrl_alt = Modifiers::CTRL | Modifiers::ALT;
    let [next_tab] = press(Named::Tab, ctrl_alt);
    let [previous_tab] = press(Named::Tab, ctrl_alt | Modifiers::SHIFT);
    for (event, expected) in [
        (
            key_character("]", Code::BracketRight, Modifiers::CTRL, false),
            Shortcut::NextChat,
        ),
        (
            key_character("[", Code::BracketLeft, Modifiers::CTRL, false),
            Shortcut::PreviousChat,
        ),
        (
            key_character("}", Code::BracketRight, ctrl_alt | Modifiers::SHIFT, false),
            Shortcut::NextChat,
        ),
        (
            key_character("{", Code::BracketLeft, ctrl_alt | Modifiers::SHIFT, false),
            Shortcut::PreviousChat,
        ),
        (next_tab, Shortcut::NextChat),
        (previous_tab, Shortcut::PreviousChat),
    ] {
        let Some(Message::Shortcut(shortcut)) = from_event(
            event,
            iced::event::Status::Captured,
            iced::window::Id::unique(),
        ) else {
            panic!("adjacent chat binding must still be mapped");
        };
        assert_eq!(shortcut, expected);
        assert_eq!(state.handle_shortcut(shortcut).units(), 0);
        assert_eq!(state.active_chat_id.as_ref(), Some(&active));
        assert!(matches!(&state.voice, VoiceState::Starting { chat_id } if chat_id == &active));
        assert_eq!(state.composer.text(), "Ordinary unsent text");
        assert_eq!(
            state.toast_error.as_deref(),
            Some("Shortcut ignored to keep your voice draft.")
        );
    }
}

#[test]
fn adjacent_voice_draft_only_hints_for_a_different_existing_neighbor() {
    use crate::state::recording::VoiceState;

    let (mut state, [_, _, last]) = voice_adjacent_fixture("adjacent-voice-at-boundary");
    let _ = state.update(Message::SelectChat(last.clone()));
    state.voice = VoiceState::Starting {
        chat_id: last.clone(),
    };

    assert!(state.select_adjacent_chat(0).units() > 0);
    assert!(state.toast_error.is_none());
    assert_eq!(state.handle_shortcut(Shortcut::NextChat).units(), 0);
    assert!(state.toast_error.is_none());
    assert_eq!(state.active_chat_id.as_ref(), Some(&last));
    assert!(matches!(&state.voice, VoiceState::Starting { chat_id } if chat_id == &last));
}

#[test]
fn adjacent_voice_draft_does_not_replace_edit_behavior_or_an_existing_notice() {
    use crate::state::edit_draft::EditDraft;
    use crate::state::recording::VoiceState;

    let (mut state, [_, active, _]) = voice_adjacent_fixture("adjacent-voice-and-edit");
    state.voice = VoiceState::Starting {
        chat_id: active.clone(),
    };
    state.edit_draft = Some(EditDraft::new(
        active.clone(),
        "synthetic-edit".into(),
        "Synthetic text".into(),
    ));

    assert_eq!(state.handle_shortcut(Shortcut::NextChat).units(), 0);
    assert!(state.toast_error.is_none());
    assert!(state.edit_draft.is_some());
    state.edit_draft = None;

    state.toast_error = Some("Earlier notice".into());
    assert_eq!(state.handle_shortcut(Shortcut::NextChat).units(), 0);
    assert_eq!(state.toast_error.as_deref(), Some("Earlier notice"));
    assert_eq!(state.active_chat_id.as_ref(), Some(&active));
    assert!(matches!(&state.voice, VoiceState::Starting { chat_id } if chat_id == &active));
}

#[test]
fn adjacent_voice_draft_guard_keeps_idle_and_post_send_encoding_navigation() {
    use crate::state::recording::VoiceState;

    for encoding in [false, true] {
        let (mut state, [_, active, next]) = voice_adjacent_fixture("adjacent-voice-idle-encoding");
        if encoding {
            state.voice = VoiceState::Encoding { chat_id: active };
        }

        assert!(state.handle_shortcut(Shortcut::NextChat).units() > 0);
        assert_eq!(state.active_chat_id.as_ref(), Some(&next));
        assert_eq!(
            matches!(&state.voice, VoiceState::Encoding { .. }),
            encoding
        );
        assert!(state.toast_error.is_none());
    }
}

#[test]
fn adjacent_chat_shortcut_keeps_non_edit_popup_behavior() {
    use crate::model::Popup;

    let mut state = demo_state("keyboard-adjacent-chat-non-edit-popup");
    let ids: Vec<_> = state
        .visible_chats()
        .into_iter()
        .take(2)
        .map(|chat| chat.id.clone())
        .collect();
    let [first, next] = ids.as_slice() else {
        panic!("the fixture needs a visible adjacent chat");
    };
    let _ = state.update(Message::SelectChat(first.clone()));
    state.popup = Popup::EmojiPanel;
    assert!(state.edit_draft.is_none());
    assert!(state.blocks_background_focus());

    let event = key_character(
        "}",
        Code::BracketRight,
        Modifiers::CTRL | Modifiers::ALT | Modifiers::SHIFT,
        false,
    );
    let mapped = from_event(
        event,
        iced::event::Status::Captured,
        iced::window::Id::unique(),
    );
    assert!(matches!(
        mapped,
        Some(Message::Shortcut(Shortcut::NextChat))
    ));
    let _ = state.update(mapped.expect("existing Next chat shortcut"));
    assert_eq!(state.active_chat_id.as_ref(), Some(next));
    assert_eq!(state.popup, Popup::None);
}

fn sticker_panel_shortcut() -> Message {
    let event = key_character("s", Code::KeyS, Modifiers::CTRL | Modifiers::ALT, false);
    from_event(
        event,
        iced::event::Status::Captured,
        iced::window::Id::unique(),
    )
    .expect("Ctrl+Alt+S must reach the chat's sticker picker")
}

#[test]
fn sticker_shortcut_opens_from_closed_or_emoji_without_sending() {
    use crate::model::Popup;
    use crate::views::test_support::shows_label;
    use iced::widget::text_editor::Action;

    for open_emoji_first in [false, true] {
        let mut state = demo_state("keyboard-sticker-picker");
        state.type_draft("Keep my selection");
        let _ = state.update(Message::ComposerAction(Action::SelectAll));
        let active = state.active_chat_id.clone();
        let messages = state.messages.len();
        if open_emoji_first {
            let _ = state.update(emoji_panel_shortcut());
            assert!(shows_label(&state, "Search emoji"));
        }
        let _ = state.update(sticker_panel_shortcut());
        assert_eq!(state.popup, Popup::EmojiPanel);
        assert!(shows_label(&state, "Stickers"));
        assert!(!shows_label(&state, "Search emoji"));
        let _ = state.update(sticker_panel_shortcut());
        assert!(shows_label(&state, "Stickers"));
        let _ = state.update(Message::EscapePressed);
        assert_eq!(state.popup, Popup::None);
        assert_eq!(state.active_chat_id, active);
        assert_eq!(state.messages.len(), messages);
        assert_eq!(state.composer.text(), "Keep my selection");
        state.composer.insert("replacement");
        assert_eq!(state.composer.text(), "replacement");

        let _ = state.update(emoji_panel_shortcut());
        assert!(shows_label(&state, "Search emoji"));
    }
}

#[test]
fn sticker_shortcut_leaves_foreground_layers_and_no_chat_alone() {
    use crate::model::Popup;
    use crate::state::compose::ExpressionTab;

    let mut state = demo_state("keyboard-sticker-foreground");
    let _ = state.update(Message::TogglePopup(Popup::AttachMenu));
    let _ = state.update(sticker_panel_shortcut());
    assert_eq!(state.popup, Popup::AttachMenu);
    assert_eq!(state.expression_tab, ExpressionTab::Emoji);
    let _ = state.update(Message::ClosePopup);

    send_text(&mut state, "Editable fixture");
    let _ = state.update(Message::Edit(EditAction::OpenLast));
    assert!(state.edit_draft.is_some());
    let _ = state.update(sticker_panel_shortcut());
    assert_eq!(state.popup, Popup::None);
    assert!(state.edit_draft.is_some());
    let _ = state.update(Message::Edit(EditAction::Cancel));

    let _ = state.update(Message::CloseActiveChat);
    let _ = state.update(sticker_panel_shortcut());
    assert!(state.active_chat_id.is_none());
    assert_eq!(state.popup, Popup::None);
    assert_eq!(state.expression_tab, ExpressionTab::Emoji);
}

#[test]
fn sticker_shortcut_waits_for_the_active_voice_encoding_bar() {
    use crate::model::Popup;
    use crate::state::compose::ExpressionTab;
    use crate::state::recording::VoiceState;
    use crate::views::test_support::shows_label;

    let mut state = demo_state("keyboard-sticker-encoding");
    let active = state.active_chat_id.clone().expect("active demo chat");
    let other = state
        .chats
        .iter()
        .find(|chat| chat.id != active)
        .expect("another demo chat")
        .id
        .clone();
    state.voice = VoiceState::Encoding { chat_id: active };
    let _ = state.update(sticker_panel_shortcut());
    assert_eq!(state.popup, Popup::None);
    assert_eq!(state.expression_tab, ExpressionTab::Emoji);

    // Returning the composer must not surface a picker from the ignored keypress.
    state.voice = VoiceState::Idle;
    assert!(!shows_label(&state, "Stickers"));

    // Encoding a different note does not replace this chat's composer.
    state.voice = VoiceState::Encoding { chat_id: other };
    let _ = state.update(sticker_panel_shortcut());
    assert_eq!(state.popup, Popup::EmojiPanel);
    assert!(shows_label(&state, "Stickers"));
}

fn emoji_panel_shortcut() -> Message {
    let event = key_character("e", Code::KeyE, Modifiers::CTRL | Modifiers::ALT, false);
    from_event(
        event,
        iced::event::Status::Captured,
        iced::window::Id::unique(),
    )
    .expect("the Emoji shortcut works even with a focused input")
}

#[test]
fn emoji_shortcut_selects_emoji_after_stickers_without_sending() {
    use crate::model::Popup;
    use crate::state::compose::ExpressionTab;
    use crate::views::test_support::{interact, shows_label};

    let mut state = demo_state("keyboard-emoji-after-stickers");
    state.type_draft("Keep this draft");
    let active = state.active_chat_id.clone();
    let messages = state.messages.len();
    for close_first in [true, false] {
        let _ = state.update(Message::TogglePopup(Popup::EmojiPanel));
        let _ = state.update(Message::Compose(ComposeAction::ShowExpressions(
            ExpressionTab::Sticker,
        )));
        assert!(shows_label(&state, "Stickers"));
        if close_first {
            let _ = state.update(Message::EscapePressed);
            // The composer button still reopens the last tab; only the key targets Emoji.
            let _ = state.update(Message::TogglePopup(Popup::EmojiPanel));
            assert!(shows_label(&state, "Stickers"));
            interact(&mut state, crate::views::root, |ui| {
                let _ = ui.simulate(press(Named::Escape, Modifiers::empty()));
            });
            assert_eq!(state.popup, Popup::None);
        }

        let _ = state.update(emoji_panel_shortcut());
        assert_eq!(state.popup, Popup::EmojiPanel);
        assert!(shows_label(&state, "Search emoji"));
        assert!(shows_label(&state, "Smileys & People"));
        assert!(!shows_label(&state, "Stickers"));
        assert_eq!(state.composer.text(), "Keep this draft");
        assert_eq!(state.active_chat_id, active);
        assert_eq!(state.messages.len(), messages);

        let _ = state.update(emoji_panel_shortcut());
        assert_eq!(state.popup, Popup::None, "visible Emoji still toggles off");
    }
}

fn settings_chords() -> [(&'static str, Code, Modifiers); 2] {
    [
        (",", Code::Comma, Modifiers::CTRL | Modifiers::ALT),
        ("s", Code::KeyS, Modifiers::ALT),
    ]
}

fn dispatch_settings_key(
    state: &mut crate::state::AppState,
    event: Event,
    size: Size,
) -> iced::Task<Message> {
    let mut renderer = block_on(Renderer::new(UI_FONT, Pixels(16.0), Some("tiny-skia")))
        .expect("headless renderer");
    let mut ui = DesktopUi::build(
        crate::views::root(state),
        size,
        user_interface::Cache::default(),
        &mut renderer,
    );
    let (statuses, messages) = run_keys(&mut ui, &mut renderer, std::slice::from_ref(&event));
    assert!(
        messages.is_empty(),
        "unexpected widget action: {messages:?}"
    );
    drop(ui);
    let mapped = from_event(event, statuses[0], iced::window::Id::unique());
    assert!(matches!(
        mapped,
        Some(Message::Shortcut(Shortcut::Settings))
    ));
    state.update(mapped.expect("Settings shortcut routed from real widget event"))
}

#[test]
fn settings_shortcuts_open_one_settings_panel_without_editing_the_composer() {
    use crate::backend::{BackendHandle, test_support::temp_dir};
    use crate::model::{BackendCommand, SettingsPage};
    use crate::views::test_support::shows_label;

    for (key, code, chord) in settings_chords() {
        let mut state = demo_state("keyboard-settings");
        let size = Size::new(1440.0, 900.0);
        let _ = state.update(Message::WindowResized(size.width, size.height));
        state.type_draft("Draft ");
        let active = state.active_chat_id.clone();
        let messages = state.messages.len();
        let mut renderer = block_on(Renderer::new(UI_FONT, Pixels(16.0), Some("tiny-skia")))
            .expect("headless renderer");
        let mut ui = DesktopUi::build(
            crate::views::root(&state),
            size,
            user_interface::Cache::default(),
            &mut renderer,
        );
        ui.operate(&renderer, &mut focusable::focus(COMPOSER_ID.into()));
        let plain = key_character("s", Code::KeyS, Modifiers::empty(), true);
        let (statuses, typed) = run_keys(&mut ui, &mut renderer, std::slice::from_ref(&plain));
        assert!(matches!(typed.as_slice(), [Message::ComposerAction(_)]));
        assert!(from_event(plain, statuses[0], iced::window::Id::unique()).is_none());
        let cache = ui.into_cache();
        for message in typed {
            let _ = state.update(message);
        }
        assert_eq!(state.composer.text(), "Draft s");
        let (backend, commands) =
            BackendHandle::with_command_receiver(&temp_dir("keyboard-settings-commands"))
                .expect("private fake backend");
        state.backend = Some(backend);

        let mut ui = DesktopUi::build(crate::views::root(&state), size, cache, &mut renderer);
        ui.operate(&renderer, &mut focusable::focus(COMPOSER_ID.into()));
        // Even an event carrying a printable text payload is a shortcut, not composer input.
        let event = key_character(key, code, chord, true);
        let (statuses, actions) = run_keys(&mut ui, &mut renderer, std::slice::from_ref(&event));
        drop(ui);
        assert!(
            actions.is_empty(),
            "shortcut typed into the composer: {actions:?}"
        );
        let mapped = from_event(event, statuses[0], iced::window::Id::unique());
        assert!(matches!(
            mapped,
            Some(Message::Shortcut(Shortcut::Settings))
        ));
        let _ = state.update(mapped.unwrap());

        assert_eq!(state.nav_tab, NavTab::Settings);
        assert_eq!(state.settings_page, SettingsPage::Root);
        assert!(shows_label(&state, "Account"));
        assert_eq!(state.active_chat_id, active);
        assert_eq!(state.messages.len(), messages);
        assert_eq!(state.composer.text(), "Draft s");
        let observed: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        assert!(matches!(
            observed.as_slice(),
            [BackendCommand::RequestMemoryStats]
        ));
        let _ = state.update(Message::SelectNavTab(NavTab::Chats));
        assert_eq!(state.nav_tab, NavTab::Chats);
        assert_eq!(state.active_chat_id, active);
        assert_eq!(state.composer.text(), "Draft s");
        assert_eq!(state.messages.len(), messages);
        let returned: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        assert!(
            returned.is_empty()
                || matches!(returned.as_slice(), [BackendCommand::LoadChats { .. }])
        );
    }
}

#[test]
fn settings_shortcuts_keep_an_unsaved_edit_in_front() {
    use crate::backend::{BackendHandle, test_support::temp_dir};
    use crate::model::MessageContent;

    for (key, code, chord) in settings_chords() {
        let mut state = demo_state("keyboard-settings-edit");
        let size = Size::new(1440.0, 900.0);
        let _ = state.update(Message::WindowResized(size.width, size.height));
        let target = send_text(&mut state, "Original");
        state.type_draft("Ordinary draft");
        let focus = state.update(Message::Edit(EditAction::Open(target.clone())));
        state.type_edit("Unsaved edit");
        let (backend, commands) =
            BackendHandle::with_command_receiver(&temp_dir("keyboard-settings-edit-commands"))
                .expect("private fake backend");
        state.backend = Some(backend);
        let mut renderer = block_on(Renderer::new(UI_FONT, Pixels(16.0), Some("tiny-skia")))
            .expect("headless renderer");
        let mut ui = DesktopUi::build(
            crate::views::root(&state),
            size,
            user_interface::Cache::default(),
            &mut renderer,
        );
        apply_widget_tasks(&mut ui, &renderer, focus);
        let event = key_character(key, code, chord, true);
        let (statuses, actions) = run_keys(&mut ui, &mut renderer, std::slice::from_ref(&event));
        let cache = ui.into_cache();
        assert!(actions.is_empty());
        let mapped = from_event(event, statuses[0], iced::window::Id::unique());
        assert!(matches!(
            mapped,
            Some(Message::Shortcut(Shortcut::Settings))
        ));
        let task = state.update(mapped.unwrap());
        assert_eq!(state.nav_tab, NavTab::Chats);
        let edit = state.edit_draft.as_ref().expect("Edit stays open");
        assert_eq!(edit.message_id, target);
        assert_eq!(edit.input.text(), "Unsaved edit");
        let mut ui = DesktopUi::build(crate::views::root(&state), size, cache, &mut renderer);
        apply_widget_tasks(&mut ui, &renderer, task);
        let (_, typed) = run_keys(
            &mut ui,
            &mut renderer,
            &[key_character("x", Code::KeyX, Modifiers::empty(), true)],
        );
        drop(ui);
        assert!(matches!(
            typed.as_slice(),
            [Message::Edit(EditAction::Input(_))]
        ));
        for message in typed {
            let _ = state.update(message);
        }
        assert_eq!(
            state.edit_draft.as_ref().unwrap().input.text(),
            "Unsaved editx"
        );
        assert_eq!(state.composer.text(), "Ordinary draft");
        assert!(state.messages.iter().any(|message| {
            message.id == target
                && matches!(&message.content, MessageContent::Text(text) if text == "Original")
        }));
        assert!(
            commands.try_recv().is_err(),
            "blocked chord dispatched a command"
        );
    }
}

#[test]
fn settings_shortcuts_keep_attachment_discard_in_front() {
    use crate::backend::{BackendHandle, test_support::temp_dir};
    use crate::model::SendAs;
    use crate::state::attach_preview::{PreviewAction, PreviewPrompt, read_items};

    let mut state = demo_state("keyboard-settings-attachment");
    let size = Size::new(1440.0, 900.0);
    let _ = state.update(Message::WindowResized(size.width, size.height));
    let chat_id = state.active_chat_id.clone().unwrap();
    let file = temp_dir("keyboard-settings-attachment-file").join("draft.txt");
    std::fs::write(&file, "synthetic fixture").unwrap();
    let _ = state.update(Message::AttachPreview(PreviewAction::Loaded {
        chat_id,
        send_as: SendAs::Document,
        items: read_items(vec![file], SendAs::Document),
    }));
    let _ = state.update(Message::AttachPreview(PreviewAction::Close));
    let (backend, commands) =
        BackendHandle::with_command_receiver(&temp_dir("keyboard-settings-attachment-commands"))
            .expect("private fake backend");
    state.backend = Some(backend);
    for (key, code, chord) in settings_chords() {
        let _ = dispatch_settings_key(&mut state, key_character(key, code, chord, false), size);
        assert_eq!(state.nav_tab, NavTab::Chats);
        assert_eq!(
            state.active_attach_preview().unwrap().prompt,
            Some(PreviewPrompt::Discard)
        );
        assert!(commands.try_recv().is_err());
    }
}

#[test]
fn settings_shortcuts_do_not_navigate_behind_drawer_scrims_or_pairing() {
    use crate::model::AuthState;

    for width in [820.0, 650.0] {
        let mut state = demo_state("keyboard-settings-covered-drawer");
        let size = Size::new(width, 720.0);
        let _ = state.update(Message::WindowResized(size.width, size.height));
        let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));
        assert!(state.is_right_drawer_overlay());
        for (key, code, chord) in settings_chords() {
            let _ = dispatch_settings_key(&mut state, key_character(key, code, chord, false), size);
            assert_eq!(state.right_drawer, RightDrawerMode::ChatInfo);
            assert_eq!(state.nav_tab, NavTab::Chats);
        }
    }

    // On a wide shell, the drawer is beside the nav rail, not covering it.
    for (key, code, chord) in settings_chords() {
        let mut state = demo_state("keyboard-settings-wide-drawer");
        let size = Size::new(1440.0, 900.0);
        let _ = state.update(Message::WindowResized(size.width, size.height));
        let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));
        assert!(!state.is_right_drawer_overlay());
        let _ = dispatch_settings_key(&mut state, key_character(key, code, chord, false), size);
        assert_eq!(state.nav_tab, NavTab::Settings);
        assert_eq!(state.right_drawer, RightDrawerMode::Closed);
    }

    let mut state = demo_state("keyboard-settings-pairing");
    state.auth = AuthState::LoggedOut {
        reason: "synthetic logged-out session".into(),
    };
    let size = Size::new(1440.0, 900.0);
    assert!(!crate::views::shows_shell(
        &state.auth,
        !state.chats.is_empty()
    ));
    for (key, code, chord) in settings_chords() {
        let _ = dispatch_settings_key(&mut state, key_character(key, code, chord, false), size);
        assert_eq!(state.nav_tab, NavTab::Chats);
    }
}

#[test]
fn settings_shortcut_does_not_steal_stickers_or_other_modifiers() {
    use crate::model::Popup;
    use crate::views::test_support::shows_label;

    let mut state = demo_state("keyboard-settings-stickers");
    let _ = state.update(sticker_panel_shortcut());
    assert!(shows_label(&state, "Stickers"));
    assert_eq!(state.popup, Popup::EmojiPanel);
    for modifiers in [
        Modifiers::empty(),
        Modifiers::CTRL,
        Modifiers::SHIFT,
        Modifiers::ALT | Modifiers::SHIFT,
        Modifiers::ALT | Modifiers::LOGO,
        Modifiers::CTRL | Modifiers::ALT | Modifiers::SHIFT,
    ] {
        let event = key_character("s", Code::KeyS, modifiers, false);
        assert!(
            from_event(
                event,
                iced::event::Status::Ignored,
                iced::window::Id::unique()
            )
            .is_none()
        );
    }
    assert_eq!(state.nav_tab, NavTab::Chats);
    let _ = state.update(Message::EscapePressed);
    assert_eq!(state.popup, Popup::None);
}

#[test]
fn settings_shortcuts_keep_unsent_new_group_draft_visible() {
    use crate::backend::{BackendHandle, test_support::temp_dir};
    use crate::model::ChatId;
    use crate::state::demo_seed::CHAT_OWEN;
    use crate::state::groups::{GroupAction, NewGroupStep};
    use crate::views::test_support::shows_label;

    let mut state = demo_state("keyboard-settings-unsent-new-group");
    let size = Size::new(1440.0, 900.0);
    let _ = state.update(Message::WindowResized(size.width, size.height));
    let _ = state.update(Message::SelectNavTab(NavTab::NewChat));
    let _ = state.update(Message::Groups(GroupAction::StartNewGroup));
    let _ = state.update(Message::Groups(GroupAction::TogglePick(
        ChatId::from(CHAT_OWEN),
        "Owen Brooks".into(),
    )));
    let _ = state.update(Message::Groups(GroupAction::Next));
    let _ = state.update(Message::Groups(GroupAction::SubjectChanged(
        "Unsent group".into(),
    )));
    let draft = state.groups.new_group.clone().expect("new-group draft");
    assert_eq!(draft.step, NewGroupStep::Subject);
    assert_eq!(draft.picker.picked.len(), 1);
    assert_eq!(draft.subject, "Unsent group");
    let chats = state.chats.len();
    let messages = state.messages.len();
    let (backend, commands) =
        BackendHandle::with_command_receiver(&temp_dir("keyboard-settings-new-group-commands"))
            .expect("private fake backend");
    state.backend = Some(backend);
    for (key, code, chord) in settings_chords() {
        let _ = dispatch_settings_key(&mut state, key_character(key, code, chord, false), size);
        assert_eq!(state.nav_tab, NavTab::NewChat);
        assert_eq!(state.groups.new_group.as_ref(), Some(&draft));
        assert!(shows_label(&state, "New group"));
        assert_eq!(state.chats.len(), chats);
        assert_eq!(state.messages.len(), messages);
        assert!(commands.try_recv().is_err());
    }
}
