//! The screen between picking files and sending them: one caption per file,
//! removing and adding files, and the photo quality choice. Like WA Web, each
//! chat keeps its own selection while the user looks at other chats.

use super::{AppState, Message};
use crate::backend::client_bridge::local_attachment;
use crate::model::{ChatId, MediaKind, MediaQuality, SendAs};
use iced::Task;
use iced::widget::image;
use std::path::PathBuf;

/// WA Web offers HD only when the longest side reaches this.
pub const HD_MIN_SIDE: u32 = 2560;

#[derive(Debug, Clone)]
pub struct PreviewItem {
    pub path: PathBuf,
    pub file_name: String,
    pub kind: MediaKind,
    pub mime_type: String,
    pub size_bytes: Option<u64>,
    pub dimensions: Option<(u32, u32)>,
    pub image: Option<image::Handle>,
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
    Select(usize),
    Remove(usize),
    CaptionChanged(String),
    AddMore,
    Close,
    Discard,
    KeepEditing,
    QualityButton,
    SetQuality(MediaQuality),
    Send,
}

async fn load_items(paths: Vec<PathBuf>, send_as: SendAs) -> Vec<PreviewItem> {
    tokio::task::spawn_blocking(move || read_items(paths, send_as))
        .await
        .unwrap_or_default()
}

/// Blocking: reads each file's size and, for photos, the image header.
pub(crate) fn read_items(paths: Vec<PathBuf>, send_as: SendAs) -> Vec<PreviewItem> {
    paths
        .into_iter()
        .map(|path| read_item(path, send_as))
        .collect()
}

fn read_item(path: PathBuf, send_as: SendAs) -> PreviewItem {
    let size_bytes = std::fs::metadata(&path).ok().map(|meta| meta.len());
    let attachment = local_attachment(&path, send_as, size_bytes);
    let dimensions = (attachment.kind == MediaKind::Image)
        .then(|| ::image::image_dimensions(&path).ok())
        .flatten();
    PreviewItem {
        image: dimensions.map(|_| image::Handle::from_path(&path)),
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
    pub fn active_attach_preview(&self) -> Option<&AttachPreview> {
        self.attach_previews.get(self.active_chat_id.as_ref()?)
    }

    fn active_attach_preview_mut(&mut self) -> Option<&mut AttachPreview> {
        self.attach_previews.get_mut(self.active_chat_id.as_ref()?)
    }

    pub(super) fn open_attach_preview(
        &mut self,
        chat_id: ChatId,
        send_as: SendAs,
        paths: Vec<PathBuf>,
    ) -> Task<Message> {
        if paths.is_empty() {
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
        if let PreviewAction::Loaded {
            chat_id,
            send_as,
            items,
        } = action
        {
            self.add_preview_items(chat_id, send_as, items);
            return Task::none();
        }
        let Some(chat_id) = self.active_chat_id.clone() else {
            return Task::none();
        };
        match action {
            PreviewAction::AddMore => {
                if let Some(send_as) = self.active_attach_preview().map(|p| p.send_as) {
                    return Task::perform(super::pick_attachments(send_as), move |paths| {
                        Message::AttachmentPicked(chat_id.clone(), send_as, paths)
                    });
                }
            }
            PreviewAction::Send => self.send_attach_preview(chat_id),
            PreviewAction::Discard => {
                self.attach_previews.remove(&chat_id);
            }
            PreviewAction::Remove(index) => self.remove_preview_item(chat_id, index),
            action => {
                if let Some(preview) = self.active_attach_preview_mut() {
                    edit_preview(preview, action);
                }
            }
        }
        Task::none()
    }

    fn add_preview_items(&mut self, chat_id: ChatId, send_as: SendAs, items: Vec<PreviewItem>) {
        if items.is_empty() {
            return;
        }
        let preview = self
            .attach_previews
            .entry(chat_id)
            .or_insert_with(|| AttachPreview {
                send_as,
                items: Vec::new(),
                selected: 0,
                prompt: None,
            });
        preview.selected = preview.items.len();
        preview.items.extend(items);
    }

    fn remove_preview_item(&mut self, chat_id: ChatId, index: usize) {
        let Some(preview) = self.attach_previews.get_mut(&chat_id) else {
            return;
        };
        if index >= preview.items.len() {
            return;
        }
        preview.items.remove(index);
        if preview.items.is_empty() {
            self.attach_previews.remove(&chat_id);
            return;
        }
        if preview.selected >= index && preview.selected > 0 {
            preview.selected -= 1;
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
            if let Some(item) = preview.items.get_mut(preview.selected) {
                item.quality = quality;
            }
            preview.prompt = None;
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "attach_preview_tests.rs"]
mod tests;
