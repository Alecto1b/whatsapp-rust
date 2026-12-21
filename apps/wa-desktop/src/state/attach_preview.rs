//! The screen between picking files and sending them: one caption per file,
//! removing and adding files, and the photo quality choice. Like WA Web, each
//! chat keeps its own selection while the user looks at other chats.

use super::{AppState, Message};
use crate::backend::client_bridge::local_attachment;
use crate::backend::media_prep::{PhotoPreview, photo_preview};
use crate::model::{ChatId, MediaKind, MediaQuality, NavTab, Popup, SendAs};
use iced::Task;
use iced::widget::image;
use std::path::PathBuf;
use std::sync::Arc;

/// WA Web offers HD only when the longest side reaches this.
pub const HD_MIN_SIDE: u32 = 2560;
/// Bounds the decoded picture each item holds; larger photos are scaled down once.
const VIEW_SIDE: u32 = 1600;
/// The selected strip tile is 58 logical pixels, drawn at up to 2x.
const THUMB_SIDE: u32 = 116;

#[derive(Debug, Clone)]
pub struct PreviewItem {
    pub path: PathBuf,
    pub file_name: String,
    pub kind: MediaKind,
    pub mime_type: String,
    pub size_bytes: Option<u64>,
    pub dimensions: Option<(u32, u32)>,
    pub image: Option<image::Handle>,
    pub thumb: Option<image::Handle>,
    pub caption: String,
    pub quality: MediaQuality,
}

impl PreviewItem {
    pub fn hd_capable(&self) -> bool {
        self.dimensions
            .is_some_and(|(w, h)| w.max(h) >= HD_MIN_SIDE)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewPrompt {
    Discard,
    NotHd,
    Quality,
}

#[derive(Debug, Clone)]
pub struct AttachPreview {
    pub send_as: SendAs,
    pub items: Vec<PreviewItem>,
    pub selected: usize,
    pub prompt: Option<PreviewPrompt>,
    // The in-flight picker owns a clone, so its identity cannot be reused by
    // another request even if this chat's preview is removed and replaced.
    pending_add: Option<Arc<()>>,
}

impl AttachPreview {
    pub fn current(&self) -> Option<&PreviewItem> {
        self.items.get(self.selected)
    }
}

#[derive(Debug, Clone)]
pub enum PreviewAction {
    Loaded {
        chat_id: ChatId,
        send_as: SendAs,
        items: Vec<PreviewItem>,
    },
    Added {
        chat_id: ChatId,
        request: Arc<()>,
        items: Vec<PreviewItem>,
    },
    Select(usize),
    Remove(usize),
    CaptionChanged(String),
    AddMore,
    Close,
    Discard,
    KeepEditing,
    QualityButton,
    SetQuality(MediaQuality),
    AppendToCaption(&'static str),
    Send,
}

async fn load_items(paths: Vec<PathBuf>, send_as: SendAs) -> Vec<PreviewItem> {
    tokio::task::spawn_blocking(move || read_items(paths, send_as))
        .await
        .unwrap_or_default()
}

/// Blocking: reads each file's size and decodes photos once, upright.
pub(crate) fn read_items(paths: Vec<PathBuf>, send_as: SendAs) -> Vec<PreviewItem> {
    paths
        .into_iter()
        .map(|path| read_item(path, send_as))
        .collect()
}

fn read_item(path: PathBuf, send_as: SendAs) -> PreviewItem {
    let size_bytes = std::fs::metadata(&path).ok().map(|meta| meta.len());
    let attachment = local_attachment(&path, send_as, size_bytes);
    let photo = (attachment.kind == MediaKind::Image)
        .then(|| std::fs::read(&path).ok())
        .flatten()
        .and_then(|bytes| photo_preview(&bytes, VIEW_SIDE, THUMB_SIDE).ok());
    let rgba = |picture: ::image::RgbaImage| {
        let (width, height) = picture.dimensions();
        image::Handle::from_rgba(width, height, picture.into_raw())
    };
    let (dimensions, image, thumb) = match photo {
        Some(PhotoPreview {
            width,
            height,
            view,
            thumb,
        }) => (Some((width, height)), Some(rgba(view)), Some(rgba(thumb))),
        None => (None, None, None),
    };
    PreviewItem {
        image,
        thumb,
        file_name: attachment.file_name.unwrap_or_default(),
        kind: attachment.kind,
        mime_type: attachment.mime_type,
        size_bytes,
        dimensions,
        caption: String::new(),
        quality: MediaQuality::Standard,
        path,
    }
}

impl AppState {
    /// `None` while another screen covers the conversation pane.
    pub fn active_attach_preview(&self) -> Option<&AttachPreview> {
        if !self.shows_attach_preview() {
            return None;
        }
        self.attach_previews.get(self.active_chat_id.as_ref()?)
    }

    fn active_attach_preview_mut(&mut self) -> Option<&mut AttachPreview> {
        if !self.shows_attach_preview() {
            return None;
        }
        self.attach_previews.get_mut(self.active_chat_id.as_ref()?)
    }

    /// A group that turns admins-only while files wait shows its notice and keeps them unsent.
    fn shows_attach_preview(&self) -> bool {
        self.shows_conversation_pane() && self.compose_block().is_none()
    }

    pub(super) fn shows_conversation_pane(&self) -> bool {
        matches!(
            self.nav_tab,
            NavTab::Chats | NavTab::Archived | NavTab::Starred | NavTab::NewChat
        )
    }

    pub(super) fn forget_attach_preview(&mut self, chat_id: &ChatId) {
        self.attach_previews.remove(chat_id);
    }

    pub(super) fn forget_attach_previews(&mut self) {
        self.attach_previews.clear();
    }

    pub(super) fn open_attach_preview(
        &mut self,
        chat_id: ChatId,
        send_as: SendAs,
        paths: Vec<PathBuf>,
    ) -> Task<Message> {
        if paths.is_empty() || self.compose_block().is_some() {
            return Task::none();
        }
        Task::perform(load_items(paths, send_as), move |items| {
            Message::AttachPreview(PreviewAction::Loaded {
                chat_id: chat_id.clone(),
                send_as,
                items,
            })
        })
    }

    /// Escape asks before throwing the selection away; a second Escape keeps it.
    pub(super) fn dismiss_attach_preview(&mut self) -> bool {
        let Some(preview) = self.active_attach_preview_mut() else {
            return false;
        };
        preview.prompt = match preview.prompt {
            None => Some(PreviewPrompt::Discard),
            Some(_) => None,
        };
        true
    }

    pub(super) fn handle_attach_preview(&mut self, action: PreviewAction) -> Task<Message> {
        match action {
            PreviewAction::Loaded {
                chat_id,
                send_as,
                items,
            } => {
                if self.compose_block_in(&chat_id).is_none() {
                    self.add_preview_items(chat_id, send_as, items);
                }
                return Task::none();
            }
            PreviewAction::Added {
                chat_id,
                request,
                items,
            } => {
                let quality = self.upload_quality();
                if let Some(preview) = self.attach_previews.get_mut(&chat_id)
                    && preview
                        .pending_add
                        .as_ref()
                        .is_some_and(|pending| Arc::ptr_eq(pending, &request))
                {
                    preview.pending_add = None;
                    append(preview, items, quality);
                }
                return Task::none();
            }
            _ => {}
        }
        let Some(chat_id) = self.active_chat_id.clone() else {
            return Task::none();
        };
        let Some(preview) = self.active_attach_preview_mut() else {
            return Task::none();
        };
        if preview.prompt.is_some()
            && matches!(
                action,
                PreviewAction::Send
                    | PreviewAction::CaptionChanged(_)
                    | PreviewAction::AppendToCaption(_)
                    | PreviewAction::AddMore
            )
        {
            return Task::none();
        }
        match action {
            PreviewAction::AddMore => {
                if preview.pending_add.is_some() {
                    return Task::none();
                }
                let request = Arc::new(());
                preview.pending_add = Some(Arc::clone(&request));
                let send_as = preview.send_as;
                return Task::perform(
                    async move { load_items(super::pick_attachments(send_as).await, send_as).await },
                    move |items| {
                        Message::AttachPreview(PreviewAction::Added {
                            chat_id: chat_id.clone(),
                            request: Arc::clone(&request),
                            items,
                        })
                    },
                );
            }
            PreviewAction::Send => {
                self.close_caption_emoji();
                self.send_attach_preview(chat_id);
            }
            PreviewAction::Discard => {
                self.close_caption_emoji();
                self.attach_previews.remove(&chat_id);
            }
            PreviewAction::Remove(index) => self.remove_preview_item(chat_id, index),
            action => edit_preview(preview, action),
        }
        Task::none()
    }

    fn add_preview_items(&mut self, chat_id: ChatId, send_as: SendAs, items: Vec<PreviewItem>) {
        if items.is_empty() {
            return;
        }
        let quality = self.upload_quality();
        let preview = self
            .attach_previews
            .entry(chat_id)
            .or_insert_with(|| AttachPreview {
                send_as,
                items: Vec::new(),
                selected: 0,
                prompt: None,
                pending_add: None,
            });
        append(preview, items, quality);
    }

    /// Settings > Chats > Media upload quality picks where every new photo starts.
    fn upload_quality(&self) -> MediaQuality {
        if self.account.chats.hd_uploads {
            MediaQuality::Hd
        } else {
            MediaQuality::Standard
        }
    }

    fn remove_preview_item(&mut self, chat_id: ChatId, index: usize) {
        let Some(preview) = self.attach_previews.get_mut(&chat_id) else {
            return;
        };
        if index >= preview.items.len() {
            return;
        }
        preview.items.remove(index);
        preview.prompt = None;
        if preview.items.is_empty() {
            self.attach_previews.remove(&chat_id);
            self.close_caption_emoji();
            return;
        }
        if preview.selected >= index && preview.selected > 0 {
            preview.selected -= 1;
        }
    }

    fn close_caption_emoji(&mut self) {
        if self.popup == Popup::CaptionEmoji {
            self.popup = Popup::None;
        }
    }

    fn send_attach_preview(&mut self, chat_id: ChatId) {
        let Some(preview) = self.attach_previews.remove(&chat_id) else {
            return;
        };
        for item in preview.items {
            let caption = Some(item.caption.trim().to_string()).filter(|c| !c.is_empty());
            self.handle_send_attachment(
                chat_id.clone(),
                item.path,
                caption,
                preview.send_as,
                item.quality,
            );
        }
    }
}

fn edit_preview(preview: &mut AttachPreview, action: PreviewAction) {
    match action {
        PreviewAction::Select(index) if index < preview.items.len() => {
            preview.selected = index;
            preview.prompt = None;
        }
        PreviewAction::CaptionChanged(caption) => {
            if let Some(item) = preview.items.get_mut(preview.selected) {
                item.caption = caption;
            }
        }
        PreviewAction::AppendToCaption(emoji) => {
            if let Some(item) = preview.items.get_mut(preview.selected) {
                item.caption.push_str(emoji);
            }
        }
        PreviewAction::Close => preview.prompt = Some(PreviewPrompt::Discard),
        PreviewAction::KeepEditing => preview.prompt = None,
        PreviewAction::QualityButton => {
            let next = if preview.current().is_some_and(PreviewItem::hd_capable) {
                PreviewPrompt::Quality
            } else {
                PreviewPrompt::NotHd
            };
            preview.prompt = (preview.prompt != Some(next)).then_some(next);
        }
        PreviewAction::SetQuality(quality) => {
            if let Some(item) = preview.items.get_mut(preview.selected)
                && (quality == MediaQuality::Standard || item.hd_capable())
            {
                item.quality = quality;
            }
            preview.prompt = None;
        }
        _ => {}
    }
}

/// HD only holds for a photo big enough to be HD; the rest start in standard quality.
fn append(preview: &mut AttachPreview, items: Vec<PreviewItem>, quality: MediaQuality) {
    if items.is_empty() {
        return;
    }
    // Keep the target of an open quality control even when a load completes.
    if !matches!(
        preview.prompt,
        Some(PreviewPrompt::Quality | PreviewPrompt::NotHd)
    ) {
        preview.selected = preview.items.len();
    }
    let sent_as_media = preview.send_as == SendAs::Detect;
    preview
        .items
        .extend(items.into_iter().map(|item| PreviewItem {
            quality: if sent_as_media && item.hd_capable() {
                quality
            } else {
                MediaQuality::Standard
            },
            ..item
        }));
}

#[cfg(test)]
#[path = "attach_preview_tests.rs"]
mod tests;
