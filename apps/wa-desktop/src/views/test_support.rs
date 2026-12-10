//! Drives a view with real input events and applies the resulting messages to the state.

use crate::backend::test_support::temp_dir;
use crate::model::{AppConfig, ChatId, DemoMode, ThemeMode};
use crate::state::demo_seed::CHAT_MAYA;
use crate::state::{AppState, Message};
use iced::futures::StreamExt;
use iced::keyboard::key::{Named, NativeCode, Physical};
use iced::keyboard::{self, Key, Location, Modifiers};
use iced::{Element, Event, Task};
use iced_test::Simulator;
use std::sync::Arc;

pub type View = for<'a> fn(&'a AppState) -> Element<'a, Message>;

pub fn demo_state(label: &str) -> AppState {
    demo_state_with(label, ThemeMode::Dark, true)
}

pub fn demo_state_with(label: &str, theme: ThemeMode, select_chat: bool) -> AppState {
    let dir = temp_dir(label);
    let (mut state, _) = AppState::boot(AppConfig {
        data_dir: dir.join("data"),
        cache_dir: dir.join("cache"),
        demo_mode: DemoMode::DemoChats,
        initial_theme: theme,
        phone_pair: None,
    });
    let _ = state.update(if select_chat {
        Message::SelectChat(ChatId::from(CHAT_MAYA))
    } else {
        Message::CloseActiveChat
    });
    state
}

pub fn send_text(state: &mut AppState, text: &str) -> Arc<str> {
    state.type_draft(text);
    let _ = state.update(Message::SendComposerMessage);
    Arc::clone(&state.messages.last().expect("message").id)
}

/// Runs a task and applies everything it reports back, like the runtime does.
pub fn finish(state: &mut AppState, task: Task<Message>) {
    let Some(stream) = iced_test::runtime::task::into_stream(task) else {
        return;
    };
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    for action in runtime.block_on(stream.collect::<Vec<_>>()) {
        if let iced_test::runtime::Action::Output(message) = action {
            apply(state, message);
        }
    }
}

pub fn apply(state: &mut AppState, message: Message) {
    let task = state.update(message);
    finish(state, task);
}

pub fn interact(state: &mut AppState, view: View, drive: impl FnOnce(&mut Simulator<'_, Message>)) {
    let messages: Vec<Message> = {
        let mut ui = Simulator::with_size(iced::Settings::default(), (1200.0, 800.0), view(state));
        drive(&mut ui);
        ui.into_messages().collect()
    };
    for message in messages {
        let _ = state.update(message);
    }
}

pub fn click_label(state: &mut AppState, label: &str) {
    interact(state, super::root, |ui| {
        assert!(ui.click(label).is_ok(), "{label}");
    });
}

pub fn shows_label(state: &AppState, label: &str) -> bool {
    let mut ui = Simulator::with_size(
        iced::Settings::default(),
        (1200.0, 800.0),
        super::root(state),
    );
    ui.find(label).is_ok()
}

pub fn press(named: Named, modifiers: Modifiers) -> [Event; 1] {
    [Event::Keyboard(keyboard::Event::KeyPressed {
        key: Key::Named(named),
        modified_key: Key::Named(named),
        physical_key: Physical::Unidentified(NativeCode::Unidentified),
        location: Location::Standard,
        modifiers,
        repeat: false,
        text: None,
    })]
}
