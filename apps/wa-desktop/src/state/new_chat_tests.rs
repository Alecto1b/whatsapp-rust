use super::{NumberLookup, typed_number};
use crate::backend::BackendHandle;
use crate::backend::api::{ContactEntry, FeatureCommand, FeatureEvent};
use crate::backend::test_support::temp_dir;
use crate::model::{BackendCommand, BackendEvent, ChatId, NavTab, ThemeMode};
use crate::state::demo_seed::CHAT_MAYA;
use crate::state::{AppState, Message};
use crate::views::test_support::demo_state_with;
use std::sync::Arc;

const SAVED: &str = "15550100555@s.whatsapp.net";
const UNSAVED: &str = "15550100556@s.whatsapp.net";

fn contact(jid: &str, name: &str, is_saved: bool) -> ContactEntry {
    ContactEntry {
        jid: ChatId::from(jid),
        name: Arc::from(name),
        phone: format!("+{}", jid.trim_end_matches("@s.whatsapp.net")),
        is_saved,
    }
}

fn new_chat(label: &str) -> AppState {
    let mut state = demo_state_with(label, ThemeMode::Dark, false);
    let _ = state.update(Message::SelectNavTab(NavTab::NewChat));
    state.library.contacts = vec![
        contact(SAVED, "Ada Quill", true),
        contact(UNSAVED, "Bo Unsaved", false),
        contact(CHAT_MAYA, "Maya Lin", true),
    ];
    state
}

fn titles(state: &AppState) -> Vec<String> {
    state
        .new_chat_people()
        .iter()
        .map(|chat| chat.title.to_string())
        .collect()
}

#[test]
fn new_chat_offers_saved_contacts_without_a_chat_once_and_by_name() {
    let mut state = new_chat("new-chat-people");
    let people = titles(&state);

    assert_eq!(people.first().map(String::as_str), Some("Ada Quill"));
    assert_eq!(people.iter().filter(|name| *name == "Maya Lin").count(), 1);
    assert!(!people.iter().any(|name| name == "Bo Unsaved"));
    assert!(!state.new_chat_people().iter().any(|chat| chat.is_group));

    let _ = state.update(Message::NewChatQueryChanged("quill".to_string()));
    assert_eq!(titles(&state), ["Ada Quill"]);
    let _ = state.update(Message::NewChatQueryChanged("0100555".to_string()));
    assert_eq!(titles(&state), ["Ada Quill"]);
}

#[test]
fn starting_a_chat_with_a_contact_opens_it_before_any_message() {
    let mut state = new_chat("new-chat-start");
    let _ = state.update(Message::StartChat(
        ChatId::from(SAVED),
        Arc::from("Ada Quill"),
    ));

    assert_eq!(state.active_chat_id, Some(ChatId::from(SAVED)));
    assert_eq!(
        state.active_chat().map(|chat| chat.title.as_ref()),
        Some("Ada Quill")
    );
}

#[test]
fn a_typed_number_is_looked_up_once_and_offered_when_it_is_on_whatsapp() {
    let mut state = new_chat("new-chat-lookup");
    let dir = temp_dir("new-chat-lookup-backend");
    let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
    state.backend = Some(backend);
    state.demo_store = None;

    let _ = state.update(Message::NewChatQueryChanged("+1 555 0109".to_string()));
    let _ = state.update(Message::NewChatQueryChanged("+1 555 01099".to_string()));
    let _ = state.update(Message::NewChatQueryChanged("+1 555 0109 9".to_string()));
    let lookups: Vec<String> = std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            BackendCommand::Feature(feature) => match *feature {
                FeatureCommand::LookUpNumber { digits } => Some(digits),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(lookups, ["15550109", "155501099"]);
    assert_eq!(
        state.typed_number_lookup(),
        Some(("155501099", &NumberLookup::Checking))
    );

    let answer = |digits: &str, chat: Option<&str>| {
        Message::BackendEvent(Box::new(BackendEvent::Feature(Box::new(
            FeatureEvent::NumberLookedUp {
                digits: digits.to_string(),
                chat_id: chat.map(ChatId::from),
            },
        ))))
    };
    let _ = state.update(answer("15550109", None));
    assert_eq!(
        state.typed_number_lookup(),
        Some(("155501099", &NumberLookup::Checking))
    );
    let _ = state.update(answer("155501099", Some("8800001@lid")));
    assert_eq!(
        state.typed_number_lookup(),
        Some((
            "155501099",
            &NumberLookup::OnWhatsApp(ChatId::from("8800001@lid"))
        ))
    );
}

#[test]
fn only_a_full_phone_number_counts_as_a_typed_number() {
    assert_eq!(
        typed_number("+62 812-3456-7890").as_deref(),
        Some("6281234567890")
    );
    assert_eq!(
        typed_number("(555) 0100 999").as_deref(),
        Some("5550100999")
    );
    assert_eq!(typed_number("12345"), None);
    assert_eq!(typed_number("maya 5550100999"), None);
    assert_eq!(typed_number("1234567890123456"), None);
}
