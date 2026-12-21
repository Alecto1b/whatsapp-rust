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
use std::sync::Arc;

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

    fn begin_add(&mut self) -> Arc<()> {
        // Keep the real state transition, but do not poll the native picker.
        let task = self
            .state
            .update(Message::AttachPreview(PreviewAction::AddMore));
        assert!(task.units() > 0);
        Arc::clone(
            self.state
                .active_attach_preview()
                .and_then(|preview| preview.pending_add.as_ref())
                .expect("current picker request"),
        )
    }

    fn finish_add(
        &mut self,
        chat_id: &str,
        request: &Arc<()>,
        send_as: SendAs,
        paths: Vec<PathBuf>,
    ) {
        self.act(PreviewAction::Added {
            chat_id: ChatId::from(chat_id),
            request: Arc::clone(request),
            items: read_items(paths, send_as),
        });
    }

    fn sends(&self) -> Vec<(PathBuf, Option<String>, MediaQuality)> {
        std::iter::from_fn(|| self.commands.try_recv().ok())
            .filter_map(|cmd| match cmd {
                BackendCommand::SendMediaFile {
                    path,
                    caption,
                    quality,
                    ..
                } => Some((path, caption, quality)),
                _ => None,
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
fn files_added_after_the_selection_was_sent_do_not_reopen_it() {
    let mut live = live_chat("preview_late_add");
    let photo = live.photo("photo.png", (10, 10));
    live.load(SendAs::Detect, vec![photo.clone()]);
    let request = live.begin_add();
    live.act(PreviewAction::Send);

    assert_eq!(
        live.sends(),
        vec![(photo.clone(), None, MediaQuality::Standard)]
    );
    live.finish_add(CHAT_MAYA, &request, SendAs::Detect, vec![photo.clone()]);
    assert!(live.state.active_attach_preview().is_none());

    let replacement = live.photo("replacement.png", (10, 10));
    live.load(SendAs::Detect, vec![replacement.clone()]);
    live.finish_add(CHAT_MAYA, &request, SendAs::Detect, vec![photo]);
    let preview = live.state.active_attach_preview().expect("replacement");
    assert_eq!(preview.items.len(), 1);
    assert_eq!(preview.items[0].path, replacement);
    assert!(live.sends().is_empty());
}

#[test]
fn old_document_picker_cannot_change_a_replacement_media_preview() {
    let mut live = live_chat("preview_replace_picker");
    let original = live.photo("old.png", (10, 10));
    live.load(SendAs::Document, vec![original.clone()]);
    let old = live.begin_add();
    live.act(PreviewAction::Close);
    live.act(PreviewAction::Discard);

    let first = live.photo("first.png", (10, 10));
    let second = live.photo("second.png", (10, 10));
    live.load(SendAs::Detect, vec![first.clone(), second.clone()]);
    live.act(PreviewAction::Select(0));
    live.act(PreviewAction::CaptionChanged("keep this".into()));
    let current = live.begin_add();

    // Both cancellation/decode failure (empty result) and delayed files from
    // the old picker are ineligible, even while the new picker is in flight.
    live.finish_add(CHAT_MAYA, &old, SendAs::Document, Vec::new());
    live.finish_add(CHAT_MAYA, &old, SendAs::Document, vec![original]);
    let preview = live.state.active_attach_preview().expect("replacement");
    assert!(
        preview
            .pending_add
            .as_ref()
            .is_some_and(|p| Arc::ptr_eq(p, &current))
    );
    assert_eq!(preview.items.len(), 2);
    assert_eq!(preview.items[0].path, first);
    assert_eq!(preview.items[0].caption, "keep this");
    assert_eq!(preview.items[1].path, second);
    assert_eq!(preview.selected, 0);
    assert!(live.sends().is_empty());

    let extra = live.photo("extra.png", (10, 10));
    live.finish_add(CHAT_MAYA, &current, SendAs::Detect, vec![extra.clone()]);
    live.finish_add(CHAT_MAYA, &current, SendAs::Detect, vec![extra.clone()]);
    let preview = live.state.active_attach_preview().expect("replacement");
    assert!(preview.pending_add.is_none());
    assert_eq!(preview.items.len(), 3);
    assert_eq!(preview.current().map(|item| &item.path), Some(&extra));
    assert_eq!(preview.items[0].caption, "keep this");
    assert!(live.sends().is_empty());

    // A matching empty result clears only its own request and leaves editing intact.
    let canceled = live.begin_add();
    live.finish_add(CHAT_MAYA, &canceled, SendAs::Detect, Vec::new());
    let preview = live.state.active_attach_preview().expect("replacement");
    assert!(preview.pending_add.is_none());
    assert_eq!(preview.items.len(), 3);
    assert_eq!(preview.current().map(|item| &item.path), Some(&extra));
    assert_eq!(preview.items[0].caption, "keep this");
    assert!(live.sends().is_empty());
}

#[test]
fn current_document_picker_can_complete_for_a_parked_preview() {
    let mut live = live_chat("preview_parked_document_picker");
    let first = live.photo("scan.png", (10, 10));
    let added = live.photo("added.png", (10, 10));
    live.load(SendAs::Document, vec![first.clone()]);
    let request = live.begin_add();

    let _ = live
        .state
        .update(Message::SelectChat(ChatId::from(CHAT_OWEN)));
    let other = live.photo("other.png", (10, 10));
    live.act(PreviewAction::Loaded {
        chat_id: ChatId::from(CHAT_OWEN),
        send_as: SendAs::Detect,
        items: read_items(vec![other.clone()], SendAs::Detect),
    });
    live.act(PreviewAction::CaptionChanged("other draft".into()));

    live.finish_add(CHAT_MAYA, &request, SendAs::Document, vec![added.clone()]);
    let preview = live
        .state
        .active_attach_preview()
        .expect("other chat preview");
    assert_eq!(preview.items.len(), 1);
    assert_eq!(preview.items[0].path, other);
    assert_eq!(preview.items[0].caption, "other draft");
    assert!(live.sends().is_empty());

    let _ = live
        .state
        .update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
    let preview = live
        .state
        .active_attach_preview()
        .expect("document preview");
    assert_eq!(preview.items.len(), 2);
    assert_eq!(preview.current().map(|item| &item.path), Some(&added));
    assert!(preview.pending_add.is_none());
    assert!(
        preview
            .items
            .iter()
            .all(|item| item.kind == MediaKind::Document)
    );
    live.act(PreviewAction::Send);
    let sent: Vec<_> = std::iter::from_fn(|| live.commands.try_recv().ok())
        .filter_map(|cmd| match cmd {
            BackendCommand::SendMediaFile {
                chat_id,
                path,
                send_as,
                ..
            } => Some((chat_id, path, send_as)),
            _ => None,
        })
        .collect();
    assert_eq!(
        sent,
        vec![
            (ChatId::from(CHAT_MAYA), first, SendAs::Document),
            (ChatId::from(CHAT_MAYA), added, SendAs::Document),
        ]
    );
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
    let request = live.begin_add();
    live.finish_add(CHAT_MAYA, &request, SendAs::Detect, vec![later.clone()]);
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
fn completing_add_more_keeps_the_open_quality_choice_on_its_photo() {
    let mut live = live_chat("add_more_quality_target");
    live.state.account.chats.hd_uploads = false;
    let first = live.photo("first.png", (2560, 4));
    let second = live.photo("second.png", (2560, 4));
    live.load(SendAs::Detect, vec![first.clone()]);
    let request = live.begin_add();
    live.act(PreviewAction::QualityButton);
    assert_eq!(prompt(&live), Some(PreviewPrompt::Quality));

    live.finish_add(CHAT_MAYA, &request, SendAs::Detect, vec![second.clone()]);
    assert_eq!(prompt(&live), Some(PreviewPrompt::Quality));
    live.act(PreviewAction::SetQuality(MediaQuality::Hd));

    let preview = live.state.active_attach_preview().expect("preview");
    assert_eq!(preview.items.len(), 2);
    assert_eq!(preview.selected, 0);
    assert_eq!(preview.items[0].path, first);
    assert_eq!(preview.items[0].quality, MediaQuality::Hd);
    assert_eq!(preview.items[1].path, second);
    assert_eq!(preview.items[1].quality, MediaQuality::Standard);
    assert_eq!(preview.prompt, None);
    assert!(live.sends().is_empty());
}

#[test]
fn completing_add_more_normally_selects_the_first_new_photo() {
    let mut live = live_chat("add_more_no_quality_prompt");
    live.state.account.chats.hd_uploads = false;
    let first = live.photo("first.png", (2560, 4));
    let second = live.photo("second.png", (2560, 4));
    let third = live.photo("third.png", (2560, 4));
    live.load(SendAs::Detect, vec![first.clone()]);
    let request = live.begin_add();
    assert_eq!(prompt(&live), None);

    live.finish_add(
        CHAT_MAYA,
        &request,
        SendAs::Detect,
        vec![second.clone(), third],
    );
    let preview = live.state.active_attach_preview().expect("preview");
    assert_eq!(preview.items.len(), 3);
    assert_eq!(preview.selected, 1);
    assert_eq!(preview.items[0].path, first);
    assert_eq!(preview.items[1].path, second);
    assert_eq!(preview.items[1].quality, MediaQuality::Standard);
    assert_eq!(preview.prompt, None);
    assert!(live.sends().is_empty());
}

#[test]
fn completing_add_more_does_not_move_an_open_hd_unavailable_notice() {
    let mut live = live_chat("add_more_not_hd_target");
    live.state.account.chats.hd_uploads = true;
    let small = live.photo("small.png", (2559, 4));
    let large = live.photo("large.png", (2560, 4));
    live.load(SendAs::Detect, vec![small.clone()]);
    let request = live.begin_add();
    live.act(PreviewAction::QualityButton);
    assert_eq!(prompt(&live), Some(PreviewPrompt::NotHd));

    live.finish_add(CHAT_MAYA, &request, SendAs::Detect, vec![large.clone()]);
    let preview = live.state.active_attach_preview().expect("preview");
    assert_eq!(preview.selected, 0);
    assert_eq!(preview.items.len(), 2);
    assert_eq!(preview.items[0].path, small);
    assert_eq!(preview.items[0].quality, MediaQuality::Standard);
    assert_eq!(preview.items[1].path, large);
    assert_eq!(preview.items[1].quality, MediaQuality::Hd);
    assert_eq!(preview.prompt, Some(PreviewPrompt::NotHd));
    assert!(live.sends().is_empty());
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
