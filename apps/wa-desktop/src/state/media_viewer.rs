//! Full-screen photo viewer, after WhatsApp Web's media viewer: it steps through the
//! photos it was opened from, zooms twice on a click and saves the shown file.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::Task;

use super::{AppState, Message};
use crate::model::{MediaKind, MessageContent, UiMessage};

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
pub struct ViewerItem {
    pub message: Option<UiMessage>,
    pub path: PathBuf,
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

    /// Closes if the photo on show is one of `gone`.
    pub(super) fn without(self, gone: impl Fn(&UiMessage) -> bool) -> Option<Self> {
        let is_gone = |item: &ViewerItem| item.message.as_ref().is_some_and(&gone);
        if self.current().is_none_or(is_gone) {
            return None;
        }
        let dropped_before = self.items[..self.index]
            .iter()
            .filter(|item| is_gone(item))
            .count();
        Some(Self {
            index: self.index - dropped_before,
            items: self
                .items
                .into_iter()
                .filter(|item| !is_gone(item))
                .collect(),
            zoomed: self.zoomed,
        })
    }
}

fn shown_file(message: &UiMessage) -> Option<&Path> {
    let MessageContent::Media { attachment, .. } = &message.content else {
        return None;
    };
    if attachment.kind != MediaKind::Image {
        return None;
    }
    [&attachment.local_path, &attachment.thumb_path]
        .into_iter()
        .filter_map(|path| path.as_deref())
        .find(|path| path.is_file())
}

fn viewable(messages: &[UiMessage]) -> Vec<ViewerItem> {
    messages
        .iter()
        .filter_map(|message| {
            shown_file(message).map(|path| ViewerItem {
                message: Some(message.clone()),
                path: path.to_path_buf(),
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
                path,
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
                if let Some(viewer) = &mut self.media_viewer {
                    viewer.zoomed = !viewer.zoomed;
                }
            }
            ViewerAction::Save => {
                if let Some(item) = self.media_viewer.as_ref().and_then(MediaViewer::current) {
                    let from = item.path.clone();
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
