use super::*;
use crate::backend::{BackendHandle, test_support::temp_dir};
use crate::model::{BackendCommand, BackendEvent, MediaAttachment, NavTab, ReceiptStatus};
use crate::state::demo_seed::{CHAT_MAYA, CHAT_RUST_CORE};
use crate::views::test_support::{click_label, demo_state, shows_label};
use async_channel::Receiver;
use std::path::PathBuf;

fn hub(state: &AppState) -> &MediaHub {
    state.library.media_hub.as_ref().expect("hub")
}

fn act(state: &mut AppState, action: HubAction) {
    let _ = state.update(Message::MediaHub(action));
}

fn message(chat: &str, id: &str, timestamp: i64, content: MessageContent) -> UiMessage {
    UiMessage {
        id: Arc::from(id),
        chat_id: ChatId::from(chat),
        sender_jid: Arc::from("15550100001@s.whatsapp.net"),
        sender_name: Arc::from("Maya"),
        sender_color_idx: 0,
        from_me: false,
        timestamp,
        content,
        receipt: ReceiptStatus::Delivered,
        is_edited: false,
        is_starred: false,
        is_forwarded: false,
        quoted: None,
        reactions: Vec::new(),
    }
}

fn media(kind: MediaKind, name: &str, local_path: Option<PathBuf>) -> MessageContent {
    MessageContent::Media {
        attachment: Box::new(MediaAttachment {
            kind,
            mime_type: "application/pdf".to_string(),
            file_name: Some(name.to_string()),
            file_size_bytes: Some(2_048),
            duration_secs: None,
            width: None,
            height: None,
            waveform: Vec::new(),
            local_path,
            thumb_path: None,
            thumbnail: None,
            download_state: MediaDownloadState::RemoteAvailable,
            direct_path: None,
            media_key: None,
            file_sha256: None,
            file_enc_sha256: None,
        }),
        caption: None,
    }
}

/// Puts a document in a demo chat that is not open, `age` messages back from its end.
fn buried_document(state: &mut AppState, age: usize) {
    let chat = ChatId::from(CHAT_RUST_CORE);
    let filler = |index: usize| {
        message(
            CHAT_RUST_CORE,
            &format!("filler-{index}"),
            1_000 + index as i64,
            MessageContent::Text("chatter".to_string()),
        )
    };
    let history = std::iter::once(message(
        CHAT_RUST_CORE,
        "buried",
        999,
        media(MediaKind::Document, "roadmap.pdf", None),
    ))
    .chain((0..age).map(filler))
    .collect();
    state
        .demo_store
        .as_mut()
        .expect("demo")
        .messages_by_chat
        .insert(chat, history);
}

fn listed(state: &AppState, section: HubSection) -> Vec<String> {
    hub(state)
        .list(section)
        .items
        .iter()
        .map(|item| item.message.id.to_string())
        .collect()
}

#[test]
fn the_rail_button_opens_the_hub_over_the_chat_that_stays_open() {
    let mut state = demo_state("hub_open");

    // The rail buttons carry only icons, so each point down the rail is tried.
    let opens = (0..80).map(|step| step as f32 * 10.0).any(|y| {
        let mut ui = iced_test::simulator(crate::views::nav_rail::view(&state, false));
        ui.point_at(iced::Point::new(32.0, y));
        let _ = ui.simulate(iced_test::simulator::click());
        ui.into_messages()
            .any(|message| matches!(message, Message::MediaHub(HubAction::Open)))
    });
    assert!(opens, "no rail button opens the hub");
    act(&mut state, HubAction::Open);

    assert_eq!(hub(&state).tab, HubTab::Media);
    assert_eq!(state.nav_tab, NavTab::Chats);
    assert_eq!(state.active_chat_id, Some(ChatId::from(CHAT_MAYA)));
    assert!(shows_label(&state, "Media from all chats"));
}

#[test]
fn tabs_list_what_every_chat_shared() {
    let mut state = demo_state("hub_tabs");
    buried_document(&mut state, 3);
    act(&mut state, HubAction::Open);

    click_label(&mut state, "Docs");

    assert!(listed(&state, HubSection::Listing).contains(&"buried".to_string()));
    assert!(shows_label(&state, "Docs from all chats"));
}

#[test]
fn a_search_needs_two_characters_and_lists_names_before_captions() {
    let mut state = demo_state("hub_search");
    buried_document(&mut state, 3);
    act(&mut state, HubAction::Open);
    act(&mut state, HubAction::SelectTab(HubTab::Docs));
    act(&mut state, HubAction::OpenSearch);

    act(&mut state, HubAction::SearchInput("r".to_string()));
    assert_eq!(hub(&state).sections(), [HubSection::Listing]);

    act(&mut state, HubAction::SearchInput("roadmap".to_string()));
    assert_eq!(
        hub(&state).sections(),
        [HubSection::Names, HubSection::Text]
    );
    assert_eq!(listed(&state, HubSection::Names), Vec::<String>::new());
    assert_eq!(listed(&state, HubSection::Text), ["buried"]);
    assert!(shows_label(&state, "Caption"));

    act(
        &mut state,
        HubAction::SearchInput("nothing like it".to_string()),
    );
    assert!(shows_label(&state, "No recent results"));
}

#[test]
fn escape_closes_the_search_first_and_the_hub_after() {
    let mut state = demo_state("hub_escape");
    act(&mut state, HubAction::Open);
    act(&mut state, HubAction::OpenSearch);

    let _ = state.update(Message::EscapePressed);
    assert_eq!(hub(&state).search, None);

    let _ = state.update(Message::EscapePressed);
    assert!(state.library.media_hub.is_none());
    assert_eq!(state.active_chat_id, Some(ChatId::from(CHAT_MAYA)));
}

#[test]
fn go_to_message_opens_its_chat_and_pages_back_to_it() {
    let mut state = demo_state("hub_go_to");
    buried_document(&mut state, 200);
    act(&mut state, HubAction::Open);
    act(&mut state, HubAction::SelectTab(HubTab::Docs));

    act(
        &mut state,
        HubAction::GoToMessage {
            chat_id: ChatId::from(CHAT_RUST_CORE),
            message_id: Arc::from("buried"),
        },
    );

    assert!(state.library.media_hub.is_none());
    assert_eq!(state.active_chat_id, Some(ChatId::from(CHAT_RUST_CORE)));
    assert!(state.messages.iter().any(|m| m.id.as_ref() == "buried"));
    assert!(state.quote_jump_row("buried").is_some());
    assert_eq!(state.toast_error, None);
}

fn live(label: &str) -> (AppState, Receiver<BackendCommand>) {
    let mut state = demo_state(label);
    let (backend, commands) =
        BackendHandle::with_command_receiver(&temp_dir(label)).expect("backend");
    state.backend = Some(backend);
    state.demo_store = None;
    (state, commands)
}

fn requests(commands: &Receiver<BackendCommand>) -> Vec<(HubTicket, HubQuery)> {
    std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            BackendCommand::Feature(feature) => match *feature {
                FeatureCommand::LoadMediaHub { ticket, query } => Some((ticket, query)),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn answer(state: &mut AppState, ticket: HubTicket, ids: &[&str], more: bool) {
    let items = ids
        .iter()
        .map(|id| HubItem {
            chat_title: Arc::from("Maya"),
            is_group: false,
            expires_at: None,
            message: message(
                CHAT_MAYA,
                id,
                10,
                media(MediaKind::Image, "photo.jpg", None),
            ),
        })
        .collect();
    let next = more.then(|| HubCursor {
        key: 10,
        chat_id: ChatId::from(CHAT_MAYA),
        message_id: Arc::from("cursor"),
    });
    state.media_hub_loaded(ticket, Ok(HubPage { items, next }));
}

#[test]
fn scrolling_near_the_end_appends_the_next_page_once() {
    let (mut state, commands) = live("hub_pages");
    act(&mut state, HubAction::Open);
    let [(first, query)] = &requests(&commands)[..] else {
        panic!("one request");
    };
    assert_eq!((query.limit, query.after.clone()), (100, None));
    answer(&mut state, *first, &["a"], true);

    act(&mut state, HubAction::Scrolled(5_000.0));
    assert_eq!(requests(&commands).len(), 0);
    act(&mut state, HubAction::Scrolled(100.0));
    act(&mut state, HubAction::Scrolled(90.0));
    let [(second, query)] = &requests(&commands)[..] else {
        panic!("one request for the next page");
    };
    assert!(query.after.is_some());
    answer(&mut state, *second, &["b"], false);

    assert_eq!(listed(&state, HubSection::Listing), ["a", "b"]);
}

#[test]
fn a_page_overtaken_by_another_tab_is_dropped() {
    let (mut state, commands) = live("hub_stale");
    act(&mut state, HubAction::Open);
    act(&mut state, HubAction::SelectTab(HubTab::Docs));
    let [(media_page, _), (docs_page, _)] = &requests(&commands)[..] else {
        panic!("two requests");
    };

    answer(&mut state, *media_page, &["photo"], false);
    assert_eq!(listed(&state, HubSection::Listing), Vec::<String>::new());
    answer(&mut state, *docs_page, &["doc"], false);
    assert_eq!(listed(&state, HubSection::Listing), ["doc"]);
}

#[test]
fn a_message_removed_meanwhile_leaves_the_hub() {
    let (mut state, commands) = live("hub_revoked");
    act(&mut state, HubAction::Open);
    let [(first, _)] = &requests(&commands)[..] else {
        panic!("one request");
    };
    answer(&mut state, *first, &["kept", "gone"], false);

    let _ = state.update(Message::BackendEvent(Box::new(
        BackendEvent::MessageRevoked {
            chat_id: ChatId::from(CHAT_MAYA),
            message_id: Arc::from("gone"),
        },
    )));
    let [(again, query)] = &requests(&commands)[..] else {
        panic!("the list is asked for again");
    };
    assert_eq!(query.after, None);
    answer(&mut state, *again, &["kept"], false);

    assert_eq!(listed(&state, HubSection::Listing), ["kept"]);
}

#[test]
fn go_to_message_waits_for_the_page_of_a_chat_that_is_not_loaded() {
    let (mut state, commands) = live("hub_live_jump");
    act(&mut state, HubAction::Open);

    act(
        &mut state,
        HubAction::GoToMessage {
            chat_id: ChatId::from(CHAT_RUST_CORE),
            message_id: Arc::from("far"),
        },
    );
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
            command,
            BackendCommand::LoadMessages { chat_id, .. } if chat_id.as_str() == CHAT_RUST_CORE
        ))
    );
    assert_eq!(state.toast_error, None);

    let _ = state.update(Message::BackendEvent(Box::new(
        BackendEvent::MessagesLoaded {
            chat_id: ChatId::from(CHAT_RUST_CORE),
            messages: vec![message(
                CHAT_RUST_CORE,
                "far",
                5,
                MessageContent::Text("here".to_string()),
            )],
            has_more_local: false,
            prepend: false,
        },
    )));

    assert_eq!(state.toast_error, None);
    assert!(state.quote_jump_row("far").is_some());
}
