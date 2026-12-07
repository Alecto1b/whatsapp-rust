use super::{AppState, Message};
use crate::desktop::clipboard::{copied_image, save_pasted};
use crate::model::{ChatId, SendAs};
use iced::Task;
use std::path::PathBuf;

impl AppState {
    /// Text pastes stay with the focused input; an image opens the send preview.
    pub(super) fn paste_copied_image(&self) -> Task<Message> {
        let Some(chat_id) = self.active_chat_id.clone() else {
            return Task::none();
        };
        if self.has_modal() || !self.shows_conversation_pane() {
            return Task::none();
        }
        let dir = self.config.cache_dir.join("capture");
        let stamp = u64::try_from(wacore::time::now_millis()).unwrap_or_default();
        Task::perform(read_pasted(dir, stamp), move |pasted| {
            Message::ImagePasted(chat_id.clone(), pasted)
        })
    }

    pub(super) fn image_pasted(
        &mut self,
        chat_id: ChatId,
        pasted: Result<Option<PathBuf>, String>,
    ) -> Task<Message> {
        match pasted {
            Ok(Some(path)) if self.active_chat_id.as_ref() == Some(&chat_id) => {
                self.open_attach_preview(chat_id, SendAs::Detect, vec![path])
            }
            Ok(_) => Task::none(),
            Err(err) => {
                log::warn!("paste image: {err}");
                Task::none()
            }
        }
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
    use crate::model::{AppConfig, ChatId, DemoMode, ThemeMode};
    use crate::state::demo_seed::{CHAT_MAYA, CHAT_OWEN};
    use crate::state::shortcuts::Shortcut;
    use crate::state::{AppState, Message};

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
        let path = std::path::PathBuf::from("/tmp/pasted-1.png");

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
}
