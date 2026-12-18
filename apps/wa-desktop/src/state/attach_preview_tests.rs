use super::{PreviewAction, PreviewPrompt, read_items};
use crate::backend::BackendHandle;
use crate::backend::test_support::temp_dir;
use crate::model::{
    AppConfig, AuthState, BackendCommand, BackendEvent, ChatId, Confirmation, DemoMode, MediaKind,
    MediaQuality, SendAs, ThemeMode,
};
use crate::state::demo_seed::{CHAT_MAYA, CHAT_OWEN};
use crate::state::{AppState, Message};
use std::path::PathBuf;

struct Live {
    state: AppState,
    commands: async_channel::Receiver<BackendCommand>,
    dir: PathBuf,
}

fn live_chat(label: &str) -> Live {
    let dir = temp_dir(label);
    let (mut state, _) = AppState::boot(AppConfig {
        data_dir: dir.join("data"),
        cache_dir: dir.join("cache"),
        demo_mode: DemoMode::DemoChats,
        initial_theme: ThemeMode::Dark,
        phone_pair: None,
    });
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
    let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
    state.backend = Some(backend);
    state.demo_store = None;
    Live {
        state,
        commands,
        dir,
    }
}

impl Live {
    fn photo(&self, name: &str, (width, height): (u32, u32)) -> PathBuf {
        let path = self.dir.join(name);
        image::RgbImage::new(width, height)
            .save(&path)
            .expect("write photo");
        path
    }

    fn load(&mut self, send_as: SendAs, paths: Vec<PathBuf>) {
        let items = read_items(paths, send_as);
        self.act(PreviewAction::Loaded {
            chat_id: ChatId::from(CHAT_MAYA),
            send_as,
            items,
        });
    }

    fn act(&mut self, action: PreviewAction) {
        let _ = self.state.update(Message::AttachPreview(action));
    }

    fn sends(&self) -> Vec<(PathBuf, Option<String>, MediaQuality)> {
        std::iter::from_fn(|| self.commands.try_recv().ok())
            .flat_map(|cmd| match cmd {
                BackendCommand::SendMediaFile {
                    path,
                    caption,
                    quality,
                    ..
                } => vec![(path, caption, quality)],
                BackendCommand::SendMediaFiles { files, .. } => files
                    .into_iter()
                    .map(|file| (file.path, file.caption, file.quality))
                    .collect(),
                _ => Vec::new(),
            })
            .collect()
    }
}

#[test]
fn picked_photos_wait_in_the_preview_and_send_with_their_own_captions() {
    let mut live = live_chat("preview_captions");
    let first = live.photo("first.png", (40, 30));
    let second = live.photo("second.png", (30, 40));
    live.load(SendAs::Detect, vec![first.clone(), second.clone()]);

    assert!(live.sends().is_empty());
    let preview = live.state.active_attach_preview().expect("preview");
    assert_eq!(preview.items.len(), 2);
    assert_eq!(preview.items[0].dimensions, Some((40, 30)));

    live.act(PreviewAction::Select(0));
    live.act(PreviewAction::CaptionChanged("beach ".to_string()));
    live.act(PreviewAction::Select(1));
    live.act(PreviewAction::CaptionChanged("  ".to_string()));
    live.act(PreviewAction::Send);

    assert_eq!(
        live.sends(),
        vec![
            (first, Some("beach".to_string()), MediaQuality::Standard),
            (second, None, MediaQuality::Standard),
        ]
    );
    assert!(live.state.active_attach_preview().is_none());
}

#[test]
fn files_added_later_join_the_open_selection_and_are_shown() {
    let mut live = live_chat("preview_add_more");
    let first = live.photo("first.png", (10, 10));
    let second = live.photo("second.png", (10, 10));
    live.load(SendAs::Detect, vec![first]);
    live.load(SendAs::Detect, vec![second.clone()]);

    let preview = live.state.active_attach_preview().expect("preview");
    assert_eq!(preview.items.len(), 2);
    assert_eq!(preview.current().map(|item| &item.path), Some(&second));
}

#[test]
fn removing_every_file_closes_the_preview_without_sending() {
    let mut live = live_chat("preview_remove");
    let first = live.photo("first.png", (10, 10));
    let second = live.photo("second.png", (10, 10));
    live.load(SendAs::Detect, vec![first, second.clone()]);

    live.act(PreviewAction::Remove(0));
    let preview = live.state.active_attach_preview().expect("preview");
    assert_eq!(preview.current().map(|item| &item.path), Some(&second));

    live.act(PreviewAction::Remove(0));
    assert!(live.state.active_attach_preview().is_none());
    assert!(live.sends().is_empty());
}

#[test]
fn closing_or_escape_asks_before_discarding_the_selection() {
    let mut live = live_chat("preview_discard");
    let photo = live.photo("photo.png", (10, 10));
    live.load(SendAs::Detect, vec![photo]);

    live.act(PreviewAction::Close);
    assert_eq!(prompt(&live), Some(PreviewPrompt::Discard));
    live.act(PreviewAction::KeepEditing);
    assert_eq!(prompt(&live), None);

    let _ = live.state.update(Message::EscapePressed);
    assert_eq!(prompt(&live), Some(PreviewPrompt::Discard));
    let _ = live.state.update(Message::EscapePressed);
    assert_eq!(prompt(&live), None);
    assert!(live.state.active_chat_id.is_some());

    live.act(PreviewAction::Close);
    live.act(PreviewAction::Discard);
    assert!(live.state.active_attach_preview().is_none());
    assert!(live.sends().is_empty());
}

#[test]
fn an_open_prompt_keeps_typing_and_enter_from_reaching_the_selection() {
    let mut live = live_chat("preview_prompt_guard");
    let photo = live.photo("photo.png", (10, 10));
    live.load(SendAs::Detect, vec![photo.clone()]);

    live.act(PreviewAction::Close);
    live.act(PreviewAction::CaptionChanged("typed behind".to_string()));
    live.act(PreviewAction::Send);
    assert!(live.sends().is_empty());

    live.act(PreviewAction::KeepEditing);
    live.act(PreviewAction::Send);
    assert_eq!(live.sends(), vec![(photo, None, MediaQuality::Standard)]);
}

#[test]
fn cancel_discard_preserves_the_album_when_a_file_is_dropped_on_the_dialog() {
    let mut live = live_chat("album_discard_drop");
    let first = live.photo("first.png", (10, 10));
    let second = live.photo("second.png", (10, 10));
    let extra = live.photo("extra.png", (10, 10));
    live.load(SendAs::Detect, vec![first.clone(), second.clone()]);
    live.act(PreviewAction::CaptionChanged("one".into()));
    live.act(PreviewAction::Select(1));
    live.act(PreviewAction::CaptionChanged("two".into()));
    live.act(PreviewAction::Close);

    let dropped = live.state.update(Message::FileDropped(extra.clone()));
    assert_eq!(dropped.units(), 0, "a modal drop must not start a decoder");
    assert_eq!(prompt(&live), Some(PreviewPrompt::Discard));
    live.act(PreviewAction::KeepEditing);
    let preview = live.state.active_attach_preview().expect("kept album");
    assert_eq!(preview.items.len(), 2);
    assert_eq!(preview.current().map(|item| &item.path), Some(&second));
    assert!(live.sends().is_empty());
    // Ordinary drops work again once the modal has closed. Do not execute
    // this positive-control task: the two original items below stay unsent.
    assert!(live.state.update(Message::FileDropped(extra)).units() > 0);
    live.act(PreviewAction::Send);
    assert_eq!(
        live.sends(),
        vec![
            (first, Some("one".to_string()), MediaQuality::Standard),
            (second, Some("two".to_string()), MediaQuality::Standard),
        ]
    );
}

#[test]
fn files_added_after_the_selection_was_sent_do_not_reopen_it() {
    let mut live = live_chat("preview_late_add");
    let photo = live.photo("photo.png", (10, 10));
    live.load(SendAs::Detect, vec![photo.clone()]);
    live.act(PreviewAction::Send);

    live.act(PreviewAction::Added {
        chat_id: ChatId::from(CHAT_MAYA),
        items: read_items(vec![photo], SendAs::Detect),
    });

    assert!(live.state.active_attach_preview().is_none());
}

#[test]
fn escape_closes_a_confirmation_before_touching_the_selection_under_it() {
    let mut live = live_chat("preview_escape_order");
    let photo = live.photo("photo.png", (10, 10));
    live.load(SendAs::Detect, vec![photo]);
    live.state.confirm = Some(Confirmation::BlockChat(ChatId::from(CHAT_MAYA)));

    let _ = live.state.update(Message::EscapePressed);

    assert!(live.state.confirm.is_none());
    assert_eq!(prompt(&live), None);
}

#[test]
fn logging_out_drops_every_selection() {
    let mut live = live_chat("preview_logout");
    let photo = live.photo("photo.png", (10, 10));
    live.load(SendAs::Detect, vec![photo]);

    let _ = live
        .state
        .update(Message::BackendEvent(Box::new(BackendEvent::AuthChanged(
            AuthState::LoggedOut {
                reason: String::new(),
            },
        ))));
    let _ = live
        .state
        .update(Message::SelectChat(ChatId::from(CHAT_MAYA)));

    assert!(live.state.attach_previews.is_empty());
}

#[test]
fn each_chat_keeps_its_own_selection_while_another_chat_is_open() {
    let mut live = live_chat("preview_per_chat");
    let photo = live.photo("photo.png", (10, 10));
    live.load(SendAs::Detect, vec![photo.clone()]);

    let _ = live
        .state
        .update(Message::SelectChat(ChatId::from(CHAT_OWEN)));
    assert!(live.state.active_attach_preview().is_none());
    live.act(PreviewAction::Send);
    assert!(live.sends().is_empty());

    let _ = live
        .state
        .update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
    live.act(PreviewAction::Send);
    let sent: Vec<_> = live.sends().into_iter().map(|(path, ..)| path).collect();
    assert_eq!(sent, vec![photo]);
}

#[test]
fn hd_is_offered_only_from_2560_pixels_and_travels_with_the_send() {
    let mut live = live_chat("preview_hd");
    let small = live.photo("small.png", (2559, 4));
    let large = live.photo("large.png", (4, 2560));
    live.load(SendAs::Detect, vec![small.clone(), large.clone()]);

    live.act(PreviewAction::Select(0));
    live.act(PreviewAction::QualityButton);
    assert_eq!(prompt(&live), Some(PreviewPrompt::NotHd));
    live.act(PreviewAction::KeepEditing);

    live.act(PreviewAction::Select(1));
    live.act(PreviewAction::QualityButton);
    assert_eq!(prompt(&live), Some(PreviewPrompt::Quality));
    live.act(PreviewAction::SetQuality(MediaQuality::Hd));
    live.act(PreviewAction::Send);

    assert_eq!(
        live.sends(),
        vec![
            (small, None, MediaQuality::Standard),
            (large, None, MediaQuality::Hd),
        ]
    );
}

#[test]
fn with_hd_uploads_chosen_every_hd_sized_photo_starts_in_hd() {
    let mut live = live_chat("preview_hd_default");
    live.state.account.chats.hd_uploads = true;
    let small = live.photo("small.png", (2559, 4));
    let large = live.photo("large.png", (4, 2560));
    live.load(SendAs::Detect, vec![small.clone(), large.clone()]);
    let later = live.photo("later.png", (2560, 4));
    let items = read_items(vec![later.clone()], SendAs::Detect);
    live.act(PreviewAction::Added {
        chat_id: ChatId::from(CHAT_MAYA),
        items,
    });
    live.act(PreviewAction::Send);

    assert_eq!(
        live.sends(),
        vec![
            (small, None, MediaQuality::Standard),
            (large, None, MediaQuality::Hd),
            (later, None, MediaQuality::Hd),
        ]
    );

    let big_scan = live.photo("scan.png", (2560, 4));
    live.load(SendAs::Document, vec![big_scan.clone()]);
    live.act(PreviewAction::Send);
    assert_eq!(
        live.sends(),
        vec![(big_scan, None, MediaQuality::Standard)],
        "a photo sent as a document is never re-encoded"
    );
}

#[test]
fn files_from_the_document_menu_preview_as_documents() {
    let live = live_chat("preview_documents");
    let photo = live.photo("scan.png", (10, 10));
    let items = read_items(vec![photo, live.dir.join("missing.pdf")], SendAs::Document);

    assert!(items.iter().all(|item| item.kind == MediaKind::Document));
    assert!(items.iter().all(|item| item.image.is_none()));
    assert_eq!(items[0].mime_type, "image/png");
    assert_eq!(items[1].size_bytes, None);
}

#[test]
fn a_file_dropped_on_an_open_chat_starts_loading_its_preview() {
    let mut live = live_chat("preview_drop");
    let photo = live.photo("dropped.png", (10, 10));

    let opened = live.state.update(Message::FileDropped(photo.clone()));
    let _ = live.state.update(Message::CloseActiveChat);
    let ignored = live.state.update(Message::FileDropped(photo));

    assert!(opened.units() > 0);
    assert_eq!(ignored.units(), 0);
}

fn prompt(live: &Live) -> Option<PreviewPrompt> {
    live.state.active_attach_preview().and_then(|p| p.prompt)
}

#[test]
fn self_chat_photo_rejects_view_once_for_direct_and_mapped_chat_ids() {
    use crate::state::demo_seed::DEMO_SELF_JID;
    use std::sync::Arc;

    for destination in [DEMO_SELF_JID, "15550100042@lid"] {
        let mut live = live_chat("preview_self_photo");
        let chat_id = ChatId::from(destination);
        if destination != DEMO_SELF_JID {
            live.state.person_chats = crate::state::person_chats::PersonChats::new(vec![(
                Arc::from(DEMO_SELF_JID),
                chat_id.clone(),
            )]);
        }
        live.state.active_chat_id = Some(chat_id.clone());
        let photo = live.photo("self.png", (40, 30));
        live.act(PreviewAction::Loaded {
            chat_id,
            send_as: SendAs::Detect,
            items: read_items(vec![photo], SendAs::Detect),
        });
        live.act(PreviewAction::ToggleViewOnce);
        let preview = live.state.active_attach_preview().expect("self preview");
        assert!(!preview.items[0].view_once, "{destination}");
        assert_eq!(preview.prompt, None, "{destination}");
        assert!(!live.state.account.view_once_intro_seen);
    }
}

#[test]
fn view_once_is_explained_the_first_time_and_goes_out_with_that_photo_only() {
    let mut live = live_chat("preview_view_once");
    let once = live.photo("once.png", (40, 30));
    let kept = live.photo("kept.png", (40, 30));
    let notes = live.dir.join("notes.pdf");
    std::fs::write(&notes, b"%PDF").expect("write document");
    live.load(
        SendAs::Detect,
        vec![once.clone(), kept.clone(), notes.clone()],
    );

    live.act(PreviewAction::ToggleViewOnce);
    assert_eq!(prompt(&live), Some(PreviewPrompt::ViewOnceIntro));
    live.act(PreviewAction::KeepEditing);
    live.act(PreviewAction::ToggleViewOnce);
    live.act(PreviewAction::ToggleViewOnce);
    assert_eq!(prompt(&live), None, "the explanation shows only once");
    live.act(PreviewAction::Select(2));
    live.act(PreviewAction::ToggleViewOnce);
    live.act(PreviewAction::Send);

    let Some(BackendCommand::SendMediaFiles { files, .. }) =
        std::iter::from_fn(|| live.commands.try_recv().ok())
            .find(|command| matches!(command, BackendCommand::SendMediaFiles { .. }))
    else {
        panic!("expected a batch of three files");
    };
    let sent: Vec<_> = files
        .into_iter()
        .map(|file| (file.path, file.view_once))
        .collect();
    assert_eq!(sent, vec![(once, true), (kept, false), (notes, false)]);
    let pending_view_once = live
        .state
        .messages
        .iter()
        .filter(|m| {
            matches!(&m.content, crate::model::MessageContent::Media { attachment, .. }
                if attachment.view_once)
        })
        .count();
    assert_eq!(pending_view_once, 1);
}

#[test]
fn emoji_picked_from_the_caption_button_go_into_that_files_caption() {
    let mut live = live_chat("preview_caption_emoji");
    let first = live.photo("first.png", (40, 30));
    let second = live.photo("second.png", (40, 30));
    live.load(SendAs::Detect, vec![first.clone(), second.clone()]);
    let _ = live
        .state
        .update(Message::TogglePopup(crate::model::Popup::CaptionEmoji));

    live.act(PreviewAction::CaptionChanged("Sunset ".to_string()));
    live.act(PreviewAction::AppendToCaption("🌅"));
    live.act(PreviewAction::Close);
    live.act(PreviewAction::AppendToCaption("🙂"));
    live.act(PreviewAction::KeepEditing);
    live.act(PreviewAction::Send);

    assert_eq!(live.state.popup, crate::model::Popup::None);
    assert_eq!(
        live.sends(),
        vec![
            (first, Some("Sunset 🌅".to_string()), MediaQuality::Standard),
            (second, None, MediaQuality::Standard),
        ]
    );
}

#[test]
fn removing_the_last_attachment_closes_the_caption_emoji_picker() {
    use crate::model::Popup;

    let mut live = live_chat("remove_last_caption_emoji");
    let first = live.photo("first.png", (40, 30));
    let second = live.photo("second.png", (40, 30));
    live.load(SendAs::Detect, vec![first, second.clone()]);
    let _ = live.state.update(Message::TogglePopup(Popup::CaptionEmoji));
    assert_eq!(live.state.popup, Popup::CaptionEmoji);

    live.act(PreviewAction::Remove(0));
    assert!(live.state.active_attach_preview().is_some());
    assert_eq!(live.state.popup, Popup::CaptionEmoji);

    live.act(PreviewAction::Remove(0));
    assert!(live.state.active_attach_preview().is_none());
    assert_eq!(live.state.popup, Popup::None);

    live.load(SendAs::Detect, vec![second]);
    assert!(live.state.active_attach_preview().is_some());
    assert_eq!(live.state.popup, Popup::None);
}
