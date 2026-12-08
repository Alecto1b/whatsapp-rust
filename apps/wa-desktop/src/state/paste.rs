use super::{AppState, Message};
use crate::desktop::clipboard::{copied_image, save_pasted};
use crate::model::{ChatId, SendAs};
use iced::Task;
use std::path::{Path, PathBuf};

impl AppState {
    /// Text pastes stay with the focused input; an image opens the send preview.
    pub(super) fn paste_copied_image(&self) -> Task<Message> {
        let Some(chat_id) = self.active_chat_id.clone() else {
            return Task::none();
        };
        if !self.takes_pasted_image(&chat_id) {
            return Task::none();
        }
        let dir = self.config.cache_dir.join("capture");
        let stamp = u64::try_from(wacore::time::now_millis()).unwrap_or_default();
        Task::perform(read_pasted(dir, stamp), move |pasted| {
            Message::ImagePasted(chat_id.clone(), pasted)
        })
    }

    /// Checked again when the read finishes, since a large image gives the user
    /// time to open a dialog or leave the chat.
    fn takes_pasted_image(&self, chat_id: &ChatId) -> bool {
        self.active_chat_id.as_ref() == Some(chat_id)
            && !self.has_modal()
            && self.shows_conversation_pane()
    }

    pub(super) fn image_pasted(
        &mut self,
        chat_id: ChatId,
        pasted: Result<Option<PathBuf>, String>,
    ) -> Task<Message> {
        match pasted {
            Ok(Some(path)) if self.takes_pasted_image(&chat_id) => {
                self.open_attach_preview(chat_id, SendAs::Detect, vec![path])
            }
            Ok(Some(path)) => {
                discard_pasted(&path);
                Task::none()
            }
            Ok(None) => Task::none(),
            Err(err) => {
                log::warn!("paste image: {err}");
                Task::none()
            }
        }
    }
}

/// Unlinking only touches metadata, so it stays on the UI thread.
fn discard_pasted(path: &Path) {
    if let Err(err) = std::fs::remove_file(path) {
        log::warn!("discard pasted image {}: {err}", path.display());
    }
}

async fn read_pasted(dir: PathBuf, stamp: u64) -> Result<Option<PathBuf>, String> {
    tokio::task::spawn_blocking(move || {
        copied_image()?
            .map(|image| save_pasted(image, &dir, stamp))
            .transpose()
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use crate::backend::test_support::temp_dir;
    use crate::model::{AppConfig, ChatId, DemoMode, NavTab, Popup, ThemeMode};
    use crate::state::demo_seed::{CHAT_MAYA, CHAT_OWEN};
    use crate::state::shortcuts::{Shortcut, from_event};
    use crate::state::{AppState, Message};
    use iced::keyboard::key::{Code, Physical};
    use iced::keyboard::{Key, Location, Modifiers};

    fn demo(label: &str) -> AppState {
        let dir = temp_dir(label);
        AppState::boot(AppConfig {
            data_dir: dir.join("data"),
            cache_dir: dir.join("cache"),
            demo_mode: DemoMode::DemoChats,
            initial_theme: ThemeMode::Dark,
            phone_pair: None,
        })
        .0
    }

    #[test]
    fn ctrl_v_reads_the_clipboard_only_while_a_chat_is_open() {
        let mut state = demo("paste_needs_chat");
        state.active_chat_id = None;
        let without_chat = state.update(Message::Shortcut(Shortcut::Paste)).units();

        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));

        assert!(state.update(Message::Shortcut(Shortcut::Paste)).units() > without_chat);
    }

    #[test]
    fn a_pasted_image_opens_the_preview_of_the_chat_it_was_pasted_into() {
        let mut state = demo("paste_preview");
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
        let path = state.config.cache_dir.join("capture").join("pasted-1.png");

        let in_chat = state
            .update(Message::ImagePasted(
                ChatId::from(CHAT_MAYA),
                Ok(Some(path.clone())),
            ))
            .units();
        let elsewhere = state
            .update(Message::ImagePasted(
                ChatId::from(CHAT_OWEN),
                Ok(Some(path)),
            ))
            .units();
        let no_image = state
            .update(Message::ImagePasted(ChatId::from(CHAT_MAYA), Ok(None)))
            .units();

        assert!(in_chat > elsewhere);
        assert_eq!(elsewhere, no_image);
    }

    fn ctrl_v(status: iced::event::Status) -> Option<Message> {
        let event = iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: Key::Character("v".into()),
            modified_key: Key::Character("v".into()),
            physical_key: Physical::Code(Code::KeyV),
            location: Location::Standard,
            modifiers: Modifiers::CTRL,
            text: None,
            repeat: false,
        });
        from_event(event, status, iced::window::Id::unique())
    }

    #[test]
    fn ctrl_v_typed_into_the_composer_still_reads_the_clipboard() {
        let mut state = demo("paste_ctrl_v");
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));

        let message = ctrl_v(iced::event::Status::Captured).expect("Ctrl+V is a shortcut");
        let reads = state.update(message).units();
        let _ = state.update(Message::TogglePopup(Popup::AttachMenu));
        let under_menu = state
            .update(ctrl_v(iced::event::Status::Ignored).expect("Ctrl+V is a shortcut"))
            .units();

        assert!(reads > 0);
        assert_eq!(under_menu, 0);
    }

    fn pending_paste(label: &str) -> (AppState, std::path::PathBuf) {
        let mut state = demo(label);
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
        assert!(state.update(Message::Shortcut(Shortcut::Paste)).units() > 0);
        let dir = state.config.cache_dir.join("capture");
        std::fs::create_dir_all(&dir).expect("capture dir");
        let path = dir.join("pasted-1.png");
        std::fs::write(&path, b"png").expect("write");
        (state, path)
    }

    #[test]
    fn a_paste_that_lands_after_the_view_changed_opens_nothing_and_drops_its_file() {
        let changes: [(&str, Message); 3] = [
            ("paste_late_modal", Message::TogglePopup(Popup::AttachMenu)),
            ("paste_late_tab", Message::SelectNavTab(NavTab::Settings)),
            (
                "paste_late_chat",
                Message::SelectChat(ChatId::from(CHAT_OWEN)),
            ),
        ];
        for (label, change) in changes {
            let (mut state, path) = pending_paste(label);
            let _ = state.update(change);

            let opened = state
                .update(Message::ImagePasted(
                    ChatId::from(CHAT_MAYA),
                    Ok(Some(path.clone())),
                ))
                .units();

            assert_eq!(opened, 0, "{label}");
            assert!(state.attach_previews.is_empty(), "{label}");
            assert!(!path.exists(), "{label}");
        }
    }
}
