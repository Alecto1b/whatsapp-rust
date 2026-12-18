//! Full-screen media viewer, after WhatsApp Web's: it steps through the photos and videos it
//! was opened from, zooms twice on a photo click, plays a video in the player and saves the
//! shown file.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::Task;

use super::{AppState, Message};
use crate::model::{ChatId, MediaDownloadState, MediaKind, MessageContent, UiMessage};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewerSource {
    Chat,
    Library,
    Hub,
}

#[derive(Debug, Clone)]
pub enum ViewerAction {
    Open {
        message_id: Arc<str>,
        source: ViewerSource,
    },
    OpenAlbum {
        message_ids: Vec<Arc<str>>,
    },
    Step(isize),
    Show(usize),
    ToggleZoom,
    Save,
    Saved(Result<(), String>),
    /// Closes the viewer, then acts on the shown message as the conversation would.
    Then(Box<Message>),
    Close,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shown {
    Photo(PathBuf),
    /// Stays in an album even when there is no local file or preview yet.
    PhotoPending,
    /// Played in the video player; `poster` is its frame on disk once there is one.
    Video {
        poster: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViewerItem {
    pub message: Option<UiMessage>,
    pub shown: Shown,
}

impl ViewerItem {
    /// The file a Download copies: the photo, or the video once it is on disk.
    pub fn saved_file(&self) -> Option<&Path> {
        match &self.shown {
            Shown::Photo(path) => Some(path),
            Shown::PhotoPending => None,
            Shown::Video { .. } => self
                .message
                .as_ref()
                .and_then(local_media)
                .filter(|path| path.is_file()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MediaViewer {
    pub items: Vec<ViewerItem>,
    pub index: usize,
    pub zoomed: bool,
}

impl MediaViewer {
    pub fn current(&self) -> Option<&ViewerItem> {
        self.items.get(self.index)
    }

    pub fn has_previous(&self) -> bool {
        self.index > 0
    }

    pub fn has_next(&self) -> bool {
        self.index + 1 < self.items.len()
    }
}

fn local_media(message: &UiMessage) -> Option<&Path> {
    match &message.content {
        MessageContent::Media { attachment, .. } => attachment.local_path.as_deref(),
        _ => None,
    }
}

fn on_disk(path: Option<&Path>) -> Option<&Path> {
    path.filter(|path| path.is_file())
}

/// Every video stays in, file or not, so stepping through an album reaches all of it; a photo
/// needs its file or preview on disk.
fn shown(message: &UiMessage) -> Option<Shown> {
    let MessageContent::Media { attachment, .. } = &message.content else {
        return None;
    };
    if attachment.view_once {
        return None;
    }
    match attachment.kind {
        MediaKind::Image => on_disk(attachment.local_path.as_deref())
            .map(|path| Shown::Photo(path.to_path_buf()))
            .or_else(|| on_disk(attachment.thumb_path.as_deref()).map(|_| Shown::PhotoPending)),
        MediaKind::Video => Some(Shown::Video {
            poster: on_disk(attachment.thumb_path.as_deref()).map(Path::to_path_buf),
        }),
        _ => None,
    }
}

fn viewable(messages: &[UiMessage]) -> Vec<ViewerItem> {
    messages
        .iter()
        .filter_map(|message| {
            shown(message).map(|shown| ViewerItem {
                message: Some(message.clone()),
                shown,
            })
        })
        .collect()
}

async fn save_copy(from: PathBuf) -> Result<(), String> {
    let name = from
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("photo.jpg")
        .to_string();
    let Some(target) = rfd::AsyncFileDialog::new()
        .set_file_name(name)
        .save_file()
        .await
    else {
        return Ok(());
    };
    let to = target.path().to_path_buf();
    tokio::task::spawn_blocking(move || std::fs::copy(from, to).map(drop))
        .await
        .map_err(|err| err.to_string())?
        .map_err(|err| format!("Couldn't save the photo: {err}"))
}

impl AppState {
    pub(super) fn open_lightbox(&mut self, path: PathBuf) {
        self.media_viewer = Some(MediaViewer {
            items: vec![ViewerItem {
                message: None,
                shown: Shown::Photo(path),
            }],
            index: 0,
            zoomed: false,
        });
    }

    pub(super) fn handle_media_viewer(&mut self, action: ViewerAction) -> Task<Message> {
        match action {
            ViewerAction::Open { message_id, source } => {
                let items = match source {
                    ViewerSource::Chat => viewable(&self.messages),
                    ViewerSource::Library => viewable(
                        self.library
                            .media_index
                            .as_ref()
                            .map_or(&[][..], |index| index.media.as_slice()),
                    ),
                    ViewerSource::Hub => viewable(&self.hub_media_messages()),
                };
                let opened = items.iter().position(|item| {
                    item.message
                        .as_ref()
                        .is_some_and(|message| message.id == message_id)
                });
                if let Some(index) = opened {
                    self.media_viewer = Some(MediaViewer {
                        items,
                        index,
                        zoomed: false,
                    });
                }
            }
            ViewerAction::OpenAlbum { message_ids } => {
                let items: Vec<_> = message_ids
                    .into_iter()
                    .filter_map(|id| self.messages.iter().find(|message| message.id == id))
                    .filter_map(|message| {
                        let shown = shown(message).or_else(|| match &message.content {
                            MessageContent::Media { attachment, .. }
                                if !attachment.view_once && attachment.kind == MediaKind::Image =>
                            {
                                Some(Shown::PhotoPending)
                            }
                            _ => None,
                        })?;
                        Some(ViewerItem {
                            message: Some(message.clone()),
                            shown,
                        })
                    })
                    .collect();
                if !items.is_empty() {
                    self.media_viewer = Some(MediaViewer {
                        items,
                        index: 0,
                        zoomed: false,
                    });
                }
            }
            ViewerAction::Step(delta) => {
                if let Some(viewer) = &mut self.media_viewer
                    && let Some(index) = viewer.index.checked_add_signed(delta)
                    && index < viewer.items.len()
                {
                    viewer.index = index;
                    viewer.zoomed = false;
                }
            }
            ViewerAction::Show(index) => {
                if let Some(viewer) = &mut self.media_viewer
                    && index < viewer.items.len()
                {
                    viewer.index = index;
                    viewer.zoomed = false;
                }
            }
            ViewerAction::ToggleZoom => {
                if let Some(viewer) = &mut self.media_viewer
                    && viewer
                        .current()
                        .is_some_and(|item| matches!(item.shown, Shown::Photo(_)))
                {
                    viewer.zoomed = !viewer.zoomed;
                }
            }
            ViewerAction::Save => {
                if let Some(from) = self
                    .media_viewer
                    .as_ref()
                    .and_then(MediaViewer::current)
                    .and_then(ViewerItem::saved_file)
                {
                    let from = from.to_path_buf();
                    return Task::perform(save_copy(from), |result| {
                        Message::MediaViewer(ViewerAction::Saved(result))
                    });
                }
            }
            ViewerAction::Saved(result) => {
                if let Err(err) = result {
                    self.toast_error = Some(err);
                }
            }
            ViewerAction::Then(message) => {
                self.media_viewer = None;
                return self.update(*message);
            }
            ViewerAction::Close => self.media_viewer = None,
        }
        Task::none()
    }

    pub(super) fn patch_viewer_media_ready(
        &mut self,
        chat_id: &ChatId,
        id: &str,
        local_path: &Path,
        thumb_path: Option<&Path>,
    ) {
        let Some(viewer) = &mut self.media_viewer else {
            return;
        };
        for item in &mut viewer.items {
            let Some(message) = item.message.as_mut() else {
                continue;
            };
            if &message.chat_id != chat_id || message.id.as_ref() != id {
                continue;
            }
            if let MessageContent::Media { attachment, .. } = &mut message.content {
                attachment.local_path = Some(local_path.to_path_buf());
                attachment.thumb_path = thumb_path.map(Path::to_path_buf);
                attachment.download_state = MediaDownloadState::Ready;
            }
            if let Some(current) = shown(message) {
                item.shown = current;
            }
        }
    }

    /// Escape first undoes a zoom, as on WhatsApp Web, and only then closes.
    pub(super) fn dismiss_media_viewer(&mut self) -> bool {
        match &mut self.media_viewer {
            Some(viewer) if viewer.zoomed => viewer.zoomed = false,
            Some(_) => self.media_viewer = None,
            None => return false,
        }
        true
    }
}

#[cfg(test)]
#[path = "media_viewer_tests.rs"]
mod tests;
