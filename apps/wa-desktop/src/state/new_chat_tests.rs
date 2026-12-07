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

fn lookups(commands: &async_channel::Receiver<BackendCommand>) -> Vec<String> {
    std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            BackendCommand::Feature(feature) => match *feature {
                FeatureCommand::LookUpNumber { digits } => Some(digits),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn answer(digits: &str, chat_id: Result<Option<ChatId>, String>) -> Message {
    Message::BackendEvent(Box::new(BackendEvent::Feature(Box::new(
        FeatureEvent::NumberLookedUp {
            digits: digits.to_string(),
            chat_id,
        },
    ))))
}

#[test]
fn only_the_number_the_user_stops_at_is_looked_up_and_offered() {
    let mut state = new_chat("new-chat-lookup");
    let dir = temp_dir("new-chat-lookup-backend");
    let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
    state.backend = Some(backend);
    state.demo_store = None;

    let _ = state.update(Message::NewChatQueryChanged("+1 555 0109".to_string()));
    let _ = state.update(Message::NewChatQueryChanged("+1 555 01099".to_string()));
    let _ = state.update(Message::NumberLookupDue("15550109".to_string()));
    assert!(lookups(&commands).is_empty());
    let _ = state.update(Message::NumberLookupDue("155501099".to_string()));
    let _ = state.update(Message::NewChatQueryChanged("+1 555 0109 9".to_string()));
    let _ = state.update(Message::NumberLookupDue("155501099".to_string()));
    assert_eq!(lookups(&commands), ["155501099"]);
    assert_eq!(
        state.typed_number_lookup(),
        Some(("155501099", &NumberLookup::Checking))
    );

    let _ = state.update(answer("15550109", Ok(None)));
    assert_eq!(
        state.typed_number_lookup(),
        Some(("155501099", &NumberLookup::Checking))
    );
    let _ = state.update(answer("155501099", Ok(Some(ChatId::from("8800001@lid")))));
    assert_eq!(
        state.typed_number_lookup(),
        Some((
            "155501099",
            &NumberLookup::OnWhatsApp(ChatId::from("8800001@lid"))
        ))
    );
}

#[test]
fn a_failed_lookup_is_retried_and_a_matching_contact_needs_none() {
    let mut state = new_chat("new-chat-lookup-retry");
    let dir = temp_dir("new-chat-lookup-retry-backend");
    let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
    state.backend = Some(backend);
    state.demo_store = None;

    let typed = "+1 555 010 9999";
    let _ = state.update(Message::NewChatQueryChanged(typed.to_string()));
    let _ = state.update(Message::NumberLookupDue("15550109999".to_string()));
    let _ = state.update(answer("15550109999", Err("Not connected".to_string())));
    assert_eq!(state.typed_number_lookup(), None);
    let _ = state.update(Message::NewChatQueryChanged(typed.to_string()));
    let _ = state.update(Message::NumberLookupDue("15550109999".to_string()));
    assert_eq!(lookups(&commands), ["15550109999", "15550109999"]);

    let _ = state.update(Message::NewChatQueryChanged("+1 555 0100 555".to_string()));
    let _ = state.update(Message::NumberLookupDue("15550100555".to_string()));
    assert_eq!(titles(&state), ["Ada Quill"]);
    assert!(lookups(&commands).is_empty());
}

#[test]
fn a_number_shortened_before_its_check_is_checked_once_typed_again() {
    let mut state = new_chat("new-chat-lookup-shortened");
    let dir = temp_dir("new-chat-lookup-shortened-backend");
    let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
    state.backend = Some(backend);
    state.demo_store = None;

    let _ = state.update(Message::NewChatQueryChanged("4420791".to_string()));
    let _ = state.update(Message::NewChatQueryChanged("442079".to_string()));
    let _ = state.update(Message::NumberLookupDue("4420791".to_string()));
    let retyped = state.update(Message::NewChatQueryChanged("4420791".to_string()));
    assert!(
        retyped.units() > 0,
        "typing the number again waits for a new check"
    );
    let _ = state.update(Message::NumberLookupDue("4420791".to_string()));
    assert_eq!(lookups(&commands), ["4420791"]);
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
