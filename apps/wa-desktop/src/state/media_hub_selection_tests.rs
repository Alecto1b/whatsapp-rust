//! Positive identity, stale-view and no-command checks with disposable two-chat fixtures.
use super::*;
use crate::backend::video::VideoDecoder;
use crate::state::media_viewer::ViewerAction;
use crate::views::click_hub_tile_for_test;

const ID: &str = "fixture-media-id";
const LIST: HubSection = HubSection::Listing;

fn item(chat: &str, time: i64, kind: MediaKind, path: Option<PathBuf>) -> HubItem {
    let mut content = media(kind, "fixture", path);
    let MessageContent::Media { attachment, .. } = &mut content else {
        unreachable!()
    };
    attachment.mime_type = if kind == MediaKind::Image {
        "image/png"
    } else {
        "video/mp4"
    }
    .into();
    HubItem {
        chat_title: Arc::from("Fixture"),
        is_group: false,
        expires_at: None,
        message: message(chat, ID, time, content),
    }
}

fn swatch(dir: &Path, name: &str, rgba: [u8; 4]) -> PathBuf {
    let path = dir.join(name);
    ::image::RgbaImage::from_pixel(3, 2, ::image::Rgba(rgba))
        .save(&path)
        .expect("fixture PNG");
    path
}

fn ticket(commands: &Receiver<BackendCommand>) -> HubTicket {
    let tickets = requests(commands);
    assert_eq!(tickets.len(), 1);
    tickets[0].0
}

fn page(state: &mut AppState, t: HubTicket, items: Vec<HubItem>) {
    state.media_hub_loaded(t, Ok(HubPage { items, next: None }));
}

fn drain(commands: &Receiver<BackendCommand>) {
    while commands.try_recv().is_ok() {}
}

fn silent(state: &AppState, commands: &Receiver<BackendCommand>) {
    assert!(
        state.media_viewer.is_none() && state.video.is_none(),
        "nothing opened"
    );
    assert!(commands.try_recv().is_err(), "nothing was dispatched");
}

#[test]
fn pressed_photo_owns_the_displayed_bytes_and_gallery_position_across_chats() {
    let (mut state, commands) = live("hub_identity_png");
    let dir = temp_dir("hub_identity_png_colors");
    let red = [209, 26, 39, 255];
    let blue = [18, 45, 233, 255];
    let a = swatch(&dir, "a.png", red);
    let b = swatch(&dir, "b.png", blue);
    act(&mut state, HubAction::Open);
    page(
        &mut state,
        ticket(&commands),
        vec![
            item(CHAT_MAYA, 10, MediaKind::Image, Some(a.clone())),
            item(CHAT_RUST_CORE, 20, MediaKind::Image, Some(b.clone())),
        ],
    );
    drain(&commands);
    for (idx, chat, path, color) in [(1, CHAT_RUST_CORE, &b, blue), (0, CHAT_MAYA, &a, red)] {
        let click = click_hub_tile_for_test(&state, LIST, idx).expect("enabled tile");
        act(&mut state, click);
        let gallery = state.media_viewer.as_ref().expect("photo viewer");
        assert_eq!(gallery.index, idx);
        let shown = gallery.current().unwrap();
        let msg = shown.message.as_ref().unwrap();
        assert_eq!((msg.chat_id.as_str(), msg.id.as_ref()), (chat, ID));
        assert_eq!(&shown.path, path);
        let data = ::image::open(&shown.path)
            .expect("actual selected PNG")
            .to_rgba8();
        assert_eq!(data.get_pixel(1, 1).0, color);
        assert_eq!(gallery.items.len(), 2);
        let other = if idx == 1 { CHAT_MAYA } else { CHAT_RUST_CORE };
        let step = if idx == 1 { -1 } else { 1 };
        let _ = state.update(Message::MediaViewer(ViewerAction::Step(step)));
        let neighbor = state.media_viewer.as_ref().unwrap().current().unwrap();
        assert_eq!(neighbor.message.as_ref().unwrap().chat_id.as_str(), other);
        let _ = state.update(Message::MediaViewer(ViewerAction::Close));
    }
    silent(&state, &commands);
}

#[test]
fn pressed_remote_image_downloads_exact_pair_instead_of_opening_another_chats_video() {
    let (mut state, commands) = live("hub_identity_fake_sink");
    state.video_decoder = VideoDecoder::missing();
    let dir = temp_dir("hub_identity_no_player");
    let video = dir.join("synthetic.placeholder");
    std::fs::write(&video, b"not video").unwrap();
    act(&mut state, HubAction::Open);
    page(
        &mut state,
        ticket(&commands),
        vec![
            item(CHAT_MAYA, 10, MediaKind::Video, Some(video)),
            item(CHAT_RUST_CORE, 20, MediaKind::Image, None),
        ],
    );
    drain(&commands);
    let click = click_hub_tile_for_test(&state, LIST, 1).unwrap();
    act(&mut state, click);
    assert!(state.video.is_none() && state.media_viewer.is_none());
    let [
        BackendCommand::DownloadMedia {
            chat_id,
            message_id,
        },
    ] = &std::iter::from_fn(|| commands.try_recv().ok()).collect::<Vec<_>>()[..]
    else {
        panic!("exactly one explicit download in the private command receiver")
    };
    assert_eq!(
        (chat_id.as_str(), message_id.as_ref()),
        (CHAT_RUST_CORE, ID)
    );
}

#[test]
fn outdated_and_replaced_pages_cannot_reanimate_the_old_tile() {
    let (mut state, commands) = live("hub_identity_refresh");
    act(&mut state, HubAction::Open);
    let original = item(CHAT_RUST_CORE, 20, MediaKind::Image, None);
    page(&mut state, ticket(&commands), vec![original.clone()]);
    drain(&commands);
    let old = click_hub_tile_for_test(&state, LIST, 0).unwrap();
    let _ = state.update(Message::BackendEvent(Box::new(
        BackendEvent::MessageRevoked {
            chat_id: ChatId::from(CHAT_RUST_CORE),
            message_id: Arc::from(ID),
        },
    )));
    act(&mut state, old.clone());
    silent(&state, &commands);
    act(&mut state, HubAction::RefreshDue);
    let new = ticket(&commands);
    assert!(
        click_hub_tile_for_test(&state, LIST, 0).is_none(),
        "retained old rows are inert while refreshing"
    );
    state.media_hub_loaded(new, Err("fixture unavailable".into()));
    assert!(hub(&state).list(LIST).items.is_empty() && hub(&state).list(LIST).next.is_none());
    assert!(state.toast_error.as_deref().unwrap().contains("Reopen"));
    assert!(
        click_hub_tile_for_test(&state, LIST, 0).is_none(),
        "retained row is still inert after failed replacement"
    );
    state.media_hub_outdated();
    act(&mut state, HubAction::RefreshDue);
    page(&mut state, ticket(&commands), vec![original]);
    drain(&commands);
    act(&mut state, old);
    silent(&state, &commands);
    let current = click_hub_tile_for_test(&state, LIST, 0).expect("fresh row is enabled");
    act(&mut state, current);
    assert!(
        matches!(commands.try_recv(), Ok(BackendCommand::DownloadMedia {chat_id,..}) if chat_id.as_str()==CHAT_RUST_CORE)
    );
}

#[test]
fn old_account_callback_and_page_do_not_bind_to_the_new_hub() {
    let (mut state, commands) = live("hub_identity_session");
    act(&mut state, HubAction::Open);
    let first = ticket(&commands);
    let row = item(CHAT_RUST_CORE, 20, MediaKind::Image, None);
    page(&mut state, first, vec![row.clone()]);
    let old = click_hub_tile_for_test(&state, LIST, 0).unwrap();
    state.forget_account();
    drain(&commands);
    act(&mut state, HubAction::Open);
    let next = ticket(&commands);
    page(&mut state, first, vec![row.clone()]);
    assert!(
        hub(&state).list(LIST).items.is_empty(),
        "old account result did not populate the hub"
    );
    page(&mut state, next, vec![row]);
    drain(&commands);
    act(&mut state, old);
    silent(&state, &commands);
}

#[test]
fn invalidated_and_expired_selected_rows_do_not_dispatch() {
    let (mut state, commands) = live("hub_identity_expired");
    act(&mut state, HubAction::Open);
    let row = item(CHAT_RUST_CORE, 20, MediaKind::Image, None);
    page(&mut state, ticket(&commands), vec![row]);
    drain(&commands);
    let click = click_hub_tile_for_test(&state, LIST, 0).unwrap();
    // Deterministically model expiry between rendering and pressing, without a real clock delay.
    state
        .library
        .media_hub
        .as_mut()
        .unwrap()
        .list_mut(LIST)
        .items[0]
        .expires_at = Some(0);
    act(&mut state, click.clone());
    silent(&state, &commands);
    act(&mut state, HubAction::SelectTab(HubTab::Docs));
    page(&mut state, ticket(&commands), Vec::new());
    act(&mut state, HubAction::SelectTab(HubTab::Media));
    page(
        &mut state,
        ticket(&commands),
        vec![item(CHAT_RUST_CORE, 20, MediaKind::Image, None)],
    );
    drain(&commands);
    act(&mut state, click);
    silent(&state, &commands);
}

#[test]
fn active_search_sections_merge_identical_rows_but_never_guess_conflicting_ones() {
    let (mut state, commands) = live("hub_identity_ambiguous");
    let dir = temp_dir("hub_identity_ambiguous_png");
    let a = swatch(&dir, "a.png", [218, 11, 41, 255]);
    let b = swatch(&dir, "b.png", [27, 36, 212, 255]);
    let row = item(CHAT_RUST_CORE, 10, MediaKind::Image, Some(a));
    act(&mut state, HubAction::Open);
    page(&mut state, ticket(&commands), vec![row.clone()]);
    let old = click_hub_tile_for_test(&state, LIST, 0).unwrap();
    act(&mut state, HubAction::OpenSearch);
    for (needle, conflicting) in [("first", false), ("second", true)] {
        act(&mut state, HubAction::SearchInput(needle.into()));
        let due = state.library.media_hub_generation;
        act(&mut state, HubAction::SearchDue(due));
        let pages = requests(&commands);
        assert_eq!(pages.len(), 2);
        for (request, _) in pages {
            let received = if request.section == HubSection::Text && conflicting {
                item(CHAT_RUST_CORE, 10, MediaKind::Image, Some(b.clone()))
            } else {
                row.clone()
            };
            page(&mut state, request, vec![received]);
        }
        drain(&commands);
        act(&mut state, old.clone());
        silent(&state, &commands);
        let pick = click_hub_tile_for_test(&state, HubSection::Names, 0).unwrap();
        act(&mut state, pick);
        if conflicting {
            silent(&state, &commands);
        } else {
            let gallery = state
                .media_viewer
                .as_ref()
                .expect("identical copies represent one photo");
            assert_eq!(gallery.items.len(), 1);
            assert_eq!(
                gallery
                    .current()
                    .unwrap()
                    .message
                    .as_ref()
                    .unwrap()
                    .chat_id
                    .as_str(),
                CHAT_RUST_CORE
            );
            let _ = state.update(Message::MediaViewer(ViewerAction::Close));
        }
    }
}

#[test]
fn an_explicit_demo_download_does_not_change_the_other_chats_open_transcript() {
    let mut state = demo_state("hub_identity_demo_chat");
    let a = item(CHAT_MAYA, 11, MediaKind::Image, None).message;
    let b = item(CHAT_RUST_CORE, 22, MediaKind::Image, None).message;
    state.share_in_demo_chat(a.clone());
    state.share_in_demo_chat(b);
    state.messages.push(a);
    act(&mut state, HubAction::Open);
    let index = hub(&state)
        .list(LIST)
        .items
        .iter()
        .position(|r| r.message.chat_id.as_str() == CHAT_RUST_CORE && r.message.id.as_ref() == ID)
        .unwrap();
    let click = click_hub_tile_for_test(&state, LIST, index).unwrap();
    act(&mut state, click);
    let active = state
        .messages
        .iter()
        .find(|m| m.id.as_ref() == ID && m.chat_id.as_str() == CHAT_MAYA)
        .unwrap();
    assert!(
        matches!(&active.content,MessageContent::Media{attachment,..} if attachment.download_state==MediaDownloadState::RemoteAvailable)
    );
    let current = hub(&state).item(&ChatId::from(CHAT_RUST_CORE), ID).unwrap();
    assert!(
        matches!(&current.message.content,MessageContent::Media{attachment,..} if attachment.download_state==MediaDownloadState::Ready)
    );
}

fn connected(state: &mut AppState, owner: &str) {
    let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::AuthChanged(
        crate::model::AuthState::Connected {
            self_jid: Arc::from(owner),
            self_name: "Fixture".into(),
            self_about: String::new(),
        },
    ))));
}

#[test]
fn actual_connected_owner_change_retires_both_old_page_and_visible_reader() {
    let (mut state, commands) = live("hub_identity_connected_owner");
    let a = "owner-a@fixture.invalid";
    let b = "owner-b@fixture.invalid";
    connected(&mut state, a);
    drain(&commands);
    act(&mut state, HubAction::Open);
    let t = ticket(&commands);
    let file = swatch(
        &temp_dir("hub_identity_owner_colors"),
        "a.png",
        [44, 26, 101, 255],
    );
    let row = item(CHAT_MAYA, 1, MediaKind::Image, Some(file));
    page(&mut state, t, vec![row.clone()]);
    drain(&commands);
    let old = click_hub_tile_for_test(&state, LIST, 0).unwrap();
    act(&mut state, old.clone());
    assert!(state.media_viewer.is_some());
    connected(&mut state, a);
    assert!(
        state.library.media_hub.is_some() && state.media_viewer.is_some(),
        "same owner keeps current reader"
    );
    connected(&mut state, b);
    assert!(
        state.library.media_hub.is_none() && state.video.is_none() && state.media_viewer.is_none()
    );
    drain(&commands);
    let mut unconsumed: Option<HubAction> = None;
    for owner in [b, a, b] {
        connected(&mut state, owner);
        drain(&commands);
        if let Some(pick) = &unconsumed {
            // This pick was valid at the moment of the actual owner change; it was
            // never dispatched and no reader acceptance had rotated its snapshot.
            assert!(state.library.media_hub.is_none());
            act(&mut state, pick.clone());
            silent(&state, &commands);
        }
        act(&mut state, HubAction::Open);
        let next = ticket(&commands);
        page(&mut state, t, vec![row.clone()]);
        assert!(hub(&state).list(LIST).items.is_empty());
        page(&mut state, next, vec![row.clone()]);
        drain(&commands);
        act(&mut state, old.clone());
        silent(&state, &commands);
        if let Some(previous) = unconsumed.take() {
            act(&mut state, previous);
            silent(&state, &commands);
        }
        unconsumed = click_hub_tile_for_test(&state, LIST, 0);
        assert!(unconsumed.is_some());
    }
    act(&mut state, unconsumed.unwrap());
    assert!(
        state.media_viewer.is_some(),
        "current owner can still open the current row"
    );
}

#[test]
fn queued_tile_cannot_replace_open_reader_or_dispatch_a_download_under_it() {
    let (mut state, commands) = live("hub_identity_reader_priority");
    let file = swatch(
        &temp_dir("hub_identity_reader_png"),
        "a.png",
        [27, 42, 119, 255],
    );
    act(&mut state, HubAction::Open);
    page(
        &mut state,
        ticket(&commands),
        vec![
            item(CHAT_MAYA, 10, MediaKind::Image, Some(file)),
            item(CHAT_RUST_CORE, 20, MediaKind::Image, None),
        ],
    );
    drain(&commands);
    let open = click_hub_tile_for_test(&state, LIST, 0).unwrap();
    let queued = click_hub_tile_for_test(&state, LIST, 1).unwrap();
    act(&mut state, open);
    act(&mut state, queued.clone());
    assert_eq!(
        state
            .media_viewer
            .as_ref()
            .unwrap()
            .current()
            .unwrap()
            .message
            .as_ref()
            .unwrap()
            .chat_id
            .as_str(),
        CHAT_MAYA
    );
    assert!(commands.try_recv().is_err());
    let _ = state.update(Message::MediaViewer(ViewerAction::Close));
    act(&mut state, queued);
    silent(&state, &commands);
    let fresh = click_hub_tile_for_test(&state, LIST, 1).unwrap();
    act(&mut state, fresh);
    assert!(
        matches!(commands.try_recv(),Ok(BackendCommand::DownloadMedia{chat_id,..}) if chat_id.as_str()==CHAT_RUST_CORE)
    );
}

#[test]
fn two_remote_tiles_from_one_snapshot_emit_their_own_distinct_downloads() {
    let (mut state, commands) = live("hub_identity_two_downloads");
    act(&mut state, HubAction::Open);
    page(
        &mut state,
        ticket(&commands),
        vec![
            item(CHAT_MAYA, 10, MediaKind::Image, None),
            item(CHAT_RUST_CORE, 20, MediaKind::Image, None),
        ],
    );
    drain(&commands);
    let clicks = [0, 1].map(|n| click_hub_tile_for_test(&state, LIST, n).expect("tile"));
    for click in clicks {
        act(&mut state, click);
    }
    let mut keys = Vec::new();
    while let Ok(command) = commands.try_recv() {
        let BackendCommand::DownloadMedia {
            chat_id,
            message_id,
        } = command
        else {
            panic!("unexpected dispatch");
        };
        keys.push((chat_id, message_id));
    }
    assert_eq!(
        keys,
        [
            (ChatId::from(CHAT_MAYA), Arc::from(ID)),
            (ChatId::from(CHAT_RUST_CORE), Arc::from(ID))
        ]
    );
    assert!(state.media_viewer.is_none() && state.video.is_none());
}
