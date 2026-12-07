use super::AppState;
use crate::backend::api::FeatureCommand;
use crate::model::ChatId;
use sha2::{Digest, Sha256};
use std::sync::Arc;

const GROUP_DIGITS: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecurityCode {
    Loading,
    Ready(Arc<str>),
    Failed(String),
}

/// The code split the way WhatsApp shows it: twelve groups of five digits.
pub fn digit_groups(code: &str) -> Vec<&str> {
    code.as_bytes()
        .chunks(GROUP_DIGITS)
        .filter_map(|group| std::str::from_utf8(group).ok())
        .collect()
}

fn demo_code(chat_id: &ChatId) -> Arc<str> {
    let digest = Sha256::digest(chat_id.as_str().as_bytes());
    let digits: String = digest
        .iter()
        .cycle()
        .take(60)
        .map(|byte| char::from(b'0' + byte % 10))
        .collect();
    Arc::from(digits)
}

impl AppState {
    pub fn active_security_code(&self) -> Option<&SecurityCode> {
        let (chat_id, code) = self.security_code.as_ref()?;
        (self.active_chat_id.as_ref() == Some(chat_id)).then_some(code)
    }

    pub(super) fn request_security_code(&mut self) {
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        if self.demo_store.is_some() {
            let code = SecurityCode::Ready(demo_code(&chat_id));
            self.security_code = Some((chat_id, code));
            return;
        }
        self.security_code = Some((chat_id.clone(), SecurityCode::Loading));
        self.send_feature(FeatureCommand::LoadSecurityCode { chat_id });
    }

    pub(super) fn security_code_loaded(&mut self, chat_id: ChatId, code: Result<Arc<str>, String>) {
        if self
            .security_code
            .as_ref()
            .is_none_or(|(pending, _)| pending != &chat_id)
        {
            return;
        }
        let code = code.map_or_else(SecurityCode::Failed, SecurityCode::Ready);
        self.security_code = Some((chat_id, code));
    }
}

#[cfg(test)]
mod tests {
    use super::{SecurityCode, digit_groups};
    use crate::backend::BackendHandle;
    use crate::backend::api::{FeatureCommand, FeatureEvent};
    use crate::backend::test_support::temp_dir;
    use crate::model::{BackendCommand, BackendEvent, ChatId, RightDrawerMode, ThemeMode};
    use crate::state::Message;
    use crate::state::demo_seed::{CHAT_MAYA, CHAT_OWEN};
    use crate::views::test_support::demo_state_with;
    use std::sync::Arc;

    #[test]
    fn the_code_reads_as_twelve_groups_of_five() {
        let code = "123456789012345678901234567890123456789012345678901234567890";
        let groups = digit_groups(code);
        assert_eq!(groups.len(), 12);
        assert!(groups.iter().all(|group| group.len() == 5));
        assert_eq!(groups.concat(), code);
    }

    #[test]
    fn opening_encryption_fetches_the_code_of_that_chat_only() {
        let mut state = demo_state_with("security-code", ThemeMode::Dark, false);
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_OWEN)));
        let dir = temp_dir("security-code-backend");
        let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
        state.backend = Some(backend);
        state.demo_store = None;

        let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::Encryption));
        let asked: Vec<ChatId> = std::iter::from_fn(|| commands.try_recv().ok())
            .filter_map(|command| match command {
                BackendCommand::Feature(feature) => match *feature {
                    FeatureCommand::LoadSecurityCode { chat_id } => Some(chat_id),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(asked, [ChatId::from(CHAT_OWEN)]);
        assert_eq!(state.active_security_code(), Some(&SecurityCode::Loading));

        let loaded = |chat: &str, code: Result<Arc<str>, String>| {
            Message::BackendEvent(Box::new(BackendEvent::Feature(Box::new(
                FeatureEvent::SecurityCodeLoaded {
                    chat_id: ChatId::from(chat),
                    code,
                },
            ))))
        };
        let _ = state.update(loaded(CHAT_MAYA, Ok(Arc::from("0".repeat(60)))));
        assert_eq!(state.active_security_code(), Some(&SecurityCode::Loading));
        let _ = state.update(loaded(CHAT_OWEN, Err("device list incomplete".to_string())));
        assert_eq!(
            state.active_security_code(),
            Some(&SecurityCode::Failed("device list incomplete".to_string()))
        );

        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
        assert_eq!(state.active_security_code(), None);
        assert_eq!(state.right_drawer, RightDrawerMode::ChatInfo);
    }
}
