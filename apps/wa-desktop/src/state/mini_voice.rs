//! Cross-chat controls operate on the retained playback session, never a
//! message lookup in whichever chat happens to be selected.

use super::AppState;
use super::floating_date::TimelineRow;
use crate::model::{AuthState, ChatId, ChatSummary, MediaKind, MessageContent, NavTab};
use std::sync::Arc;

#[derive(Debug, Clone, Copy)]
pub enum MiniVoiceAction {
    Toggle(u64),
    Close(u64),
    Return(u64),
}

#[derive(Debug, Clone, Copy)]
pub struct MiniVoicePlayer {
    pub session: u64,
    pub playing: bool,
    pub can_return: bool,
}

pub(super) struct MiniVoiceSource {
    owner: Arc<str>,
    chat: ChatId,
    message: Arc<str>,
}

impl AppState {
    pub(super) fn track_mini_voice(&mut self) {
        self.mini_voice = self.mini_voice_source();
    }

    fn mini_voice_source(&self) -> Option<MiniVoiceSource> {
        let playback = self.playback.as_ref()?;
        let chat = self.active_chat()?;
        let owner = self.self_identity()?.0;
        if chat.is_locked || chat.id != playback.chat_id {
            return None;
        }
        let message = self
            .messages
            .iter()
            .find(|message| message.chat_id == chat.id && message.id == playback.message_id)?;
        if !matches!(&message.content, MessageContent::Media { attachment, .. }
            if attachment.kind == MediaKind::VoiceNote
                && attachment.local_path.as_ref() == Some(&playback.path))
        {
            return None;
        }
        Some(MiniVoiceSource {
            owner: Arc::from(owner),
            chat: chat.id.clone(),
            message: message.id.clone(),
        })
    }

    pub fn mini_voice_player(&self) -> Option<MiniVoicePlayer> {
        let source = self.mini_voice.as_ref()?;
        let playback = self.playback.as_ref()?;
        let chat = self.known_mini_voice_chat(source);
        if self.self_identity()?.0 != source.owner.as_ref()
            || chat.is_some_and(|chat| chat.is_locked)
            || playback.chat_id != source.chat
            || playback.message_id != source.message
            || self.mini_voice_inline_visible(source)
        {
            return None;
        }
        Some(MiniVoicePlayer {
            session: self.playback_engine.session(),
            playing: playback.playing,
            can_return: chat.is_some(),
        })
    }

    fn known_mini_voice_chat(&self, source: &MiniVoiceSource) -> Option<&ChatSummary> {
        self.chats
            .iter()
            .find(|chat| chat.id == source.chat)
            .or_else(|| self.active_chat().filter(|chat| chat.id == source.chat))
    }

    fn mini_voice_inline_visible(&self, source: &MiniVoiceSource) -> bool {
        let is_timeline = match self.nav_tab {
            NavTab::Chats | NavTab::Archived => true,
            NavTab::NewChat | NavTab::Starred => !self.is_narrow_single_pane(),
            _ => false,
        };
        is_timeline
            && self.active_chat_id.as_ref() == Some(&source.chat)
            && self.active_attach_preview().is_none()
            && self
                .floating_date
                .shows(&TimelineRow::Message(source.message.clone()))
    }

    pub(super) fn handle_mini_voice(&mut self, action: MiniVoiceAction) {
        let requested = match action {
            MiniVoiceAction::Toggle(id)
            | MiniVoiceAction::Close(id)
            | MiniVoiceAction::Return(id) => id,
        };
        let Some(player) = self
            .mini_voice_player()
            .filter(|player| player.session == requested)
        else {
            return;
        };
        match action {
            MiniVoiceAction::Toggle(_) if player.playing || player.can_return => {
                self.toggle_mini_voice_playback();
            }
            MiniVoiceAction::Toggle(_) => {}
            MiniVoiceAction::Close(_) => self.stop_playback(),
            MiniVoiceAction::Return(_) => {
                let Some(source) = &self.mini_voice else {
                    return;
                };
                let Some(chat) = self.known_mini_voice_chat(source) else {
                    return;
                };
                let (id, message) = (chat.id.clone(), source.message.clone());
                let tab = if chat.is_archived {
                    NavTab::Archived
                } else {
                    NavTab::Chats
                };
                if self.nav_tab != tab {
                    self.handle_select_nav_tab(tab);
                }
                self.open_at_message(id, message);
            }
        }
    }

    pub(super) fn mini_voice_auth_changed(&mut self, auth: &AuthState) {
        if let Some(source) = &self.mini_voice
            && !matches!(auth, AuthState::Connected { self_jid, .. } if *self_jid == source.owner)
        {
            self.clear_private_voice_playback();
        }
    }

    pub(super) fn stop_locked_mini_voice(&mut self) {
        if let Some(source) = &self.mini_voice
            && self
                .known_mini_voice_chat(source)
                .is_some_and(|chat| chat.is_locked)
        {
            self.clear_private_voice_playback();
        }
    }

    pub(super) fn stop_mini_voice_in(&mut self, chat: &ChatId, message: Option<&str>) {
        if self.mini_voice.as_ref().is_some_and(|source| {
            &source.chat == chat && message.is_none_or(|id| source.message.as_ref() == id)
        }) {
            self.clear_private_voice_playback();
        }
    }

    pub(super) fn mini_voice_did_replace(
        &mut self,
        chat: &ChatId,
        id: &str,
        content: &MessageContent,
    ) {
        if let Some(playback) = &self.playback
            && !matches!(content, MessageContent::Media { attachment, .. }
                if attachment.kind == MediaKind::VoiceNote
                    && attachment.local_path.as_ref() == Some(&playback.path))
        {
            self.stop_mini_voice_in(chat, Some(id));
        }
    }

    fn clear_private_voice_playback(&mut self) {
        let message = self
            .mini_voice
            .as_ref()
            .map(|source| source.message.clone());
        self.stop_playback();
        if let Some(message) = message {
            self.resume_positions.remove(&message);
            self.played_notes.remove(&message);
        }
    }
}
