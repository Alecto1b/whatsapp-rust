use super::AppState;
use crate::backend::api::{CodeSet, FeatureCommand};
use crate::model::ChatId;
use sha2::{Digest, Sha256};
use std::sync::Arc;

const GROUP_DIGITS: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecurityCode {
    Loading,
    Ready(ShownCode),
    Failed(String),
}

/// The codes WhatsApp Web would offer and which of them is on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownCode {
    codes: Vec<(CodeSet, Arc<str>)>,
    shown: usize,
}

impl ShownCode {
    fn new(codes: Vec<(CodeSet, Arc<str>)>) -> Option<Self> {
        (!codes.is_empty()).then_some(Self { codes, shown: 0 })
    }

    pub fn code(&self) -> &str {
        self.codes.get(self.shown).map_or("", |(_, code)| code)
    }

    /// The set the switch button leads to, when there is one to switch to.
    pub fn other_set(&self) -> Option<CodeSet> {
        let other = (self.shown + 1) % self.codes.len();
        (other != self.shown).then(|| self.codes[other].0)
    }

    fn switched(&self) -> Self {
        Self {
            codes: self.codes.clone(),
            shown: (self.shown + 1) % self.codes.len(),
        }
    }
}

/// The code split the way WhatsApp shows it: twelve groups of five digits.
pub fn digit_groups(code: &str) -> Vec<&str> {
    code.as_bytes()
        .chunks(GROUP_DIGITS)
        .filter_map(|group| std::str::from_utf8(group).ok())
        .collect()
}

fn demo_code(chat_id: &ChatId, set: CodeSet) -> Arc<str> {
    let digest = Sha256::digest(format!("{}:{set:?}", chat_id.as_str()).as_bytes());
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
        self.security_code = Some((chat_id.clone(), SecurityCode::Loading));
        if self.demo_store.is_some() {
            let codes = [CodeSet::Older, CodeSet::Newer]
                .map(|set| (set, demo_code(&chat_id, set)))
                .to_vec();
            self.security_code_loaded(chat_id, Ok(codes));
            return;
        }
        self.send_feature(FeatureCommand::LoadSecurityCode { chat_id });
    }

    pub(super) fn security_code_loaded(
        &mut self,
        chat_id: ChatId,
        codes: Result<Vec<(CodeSet, Arc<str>)>, String>,
    ) {
        if self
            .security_code
            .as_ref()
            .is_none_or(|(pending, _)| pending != &chat_id)
        {
            return;
        }
        let code = codes
            .and_then(|codes| {
                ShownCode::new(codes)
                    .ok_or_else(|| "this account has no security code to compare".to_string())
            })
            .map_or_else(SecurityCode::Failed, SecurityCode::Ready);
        self.security_code = Some((chat_id, code));
    }

    pub(super) fn switch_security_code(&mut self) {
        if let Some((_, SecurityCode::Ready(shown))) = &mut self.security_code {
            *shown = shown.switched();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{SecurityCode, digit_groups};
    use crate::backend::BackendHandle;
    use crate::backend::api::{CodeSet, FeatureCommand, FeatureEvent};
    use crate::backend::test_support::temp_dir;
    use crate::model::{BackendCommand, BackendEvent, ChatId, RightDrawerMode, ThemeMode};
    use crate::state::demo_seed::{CHAT_MAYA, CHAT_OWEN};
    use crate::state::{AppState, Message};
    use crate::views::test_support::demo_state_with;
    use std::sync::Arc;

    fn loaded(chat: &str, codes: Result<Vec<(CodeSet, Arc<str>)>, String>) -> Message {
        Message::BackendEvent(Box::new(BackendEvent::Feature(Box::new(
            FeatureEvent::SecurityCodeLoaded {
                chat_id: ChatId::from(chat),
                codes,
            },
        ))))
    }

    fn digits(digit: char) -> Arc<str> {
        Arc::from(digit.to_string().repeat(60))
    }

    fn live_encryption_drawer(label: &str) -> AppState {
        let mut state = demo_state_with(label, ThemeMode::Dark, false);
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_OWEN)));
        let (backend, _commands) =
            BackendHandle::with_command_receiver(&temp_dir(label)).expect("backend");
        state.backend = Some(backend);
        state.demo_store = None;
        let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::Encryption));
        state
    }

    fn shown(state: &AppState) -> Option<(&str, Option<CodeSet>)> {
        match state.active_security_code() {
            Some(SecurityCode::Ready(code)) => Some((code.code(), code.other_set())),
            _ => None,
        }
    }

    #[test]
    fn the_first_offered_code_shows_and_the_switch_flips_between_both() {
        let mut state = live_encryption_drawer("security-code-switch");
        let _ = state.update(loaded(
            CHAT_OWEN,
            Ok(vec![
                (CodeSet::Newer, digits('4')),
                (CodeSet::Older, digits('3')),
            ]),
        ));
        let newer = digits('4');
        let older = digits('3');
        assert_eq!(shown(&state), Some((&*newer, Some(CodeSet::Older))));

        let _ = state.update(Message::SwitchSecurityCode);
        assert_eq!(shown(&state), Some((&*older, Some(CodeSet::Newer))));

        let _ = state.update(Message::SwitchSecurityCode);
        assert_eq!(shown(&state), Some((&*newer, Some(CodeSet::Older))));
    }

    #[test]
    fn a_single_code_offers_nothing_to_switch_to() {
        let mut state = live_encryption_drawer("security-code-single");
        let _ = state.update(loaded(CHAT_OWEN, Ok(vec![(CodeSet::Older, digits('3'))])));
        let _ = state.update(Message::SwitchSecurityCode);
        let older = digits('3');
        assert_eq!(shown(&state), Some((&*older, None)));

        let _ = state.update(loaded(CHAT_OWEN, Ok(Vec::new())));
        assert!(matches!(
            state.active_security_code(),
            Some(SecurityCode::Failed(_))
        ));
    }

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

        let _ = state.update(loaded(CHAT_MAYA, Ok(vec![(CodeSet::Older, digits('0'))])));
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
