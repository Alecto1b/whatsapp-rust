use super::{AppState, Message};
use crate::backend::api::{FeatureCommand, Reactor};
use crate::backend::store::fallback_display_name;
use crate::model::{ChatId, Popup, UiMessage};
use std::sync::Arc;

/// The list behind a message's reaction pill. `tab` is `None` for "All".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReactionDetails {
    pub message_id: Arc<str>,
    pub tab: Option<String>,
    pub reactors: Vec<Reactor>,
}

impl ReactionDetails {
    /// One tab per emoji with how many chose it, the most chosen first.
    pub fn emoji_tabs(&self) -> Vec<(&str, usize)> {
        let emojis = self.reactors.iter().map(|r| r.emoji.as_str()).fold(
            Vec::new(),
            |seen: Vec<&str>, emoji| match seen.contains(&emoji) {
                true => seen,
                false => seen.into_iter().chain([emoji]).collect(),
            },
        );
        let mut tabs: Vec<(&str, usize)> = emojis
            .into_iter()
            .map(|emoji| {
                let count = self.reactors.iter().filter(|r| r.emoji == emoji).count();
                (emoji, count)
            })
            .collect();
        tabs.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        tabs
    }

    pub fn visible(&self) -> impl Iterator<Item = &Reactor> {
        self.reactors
            .iter()
            .filter(|reactor| self.tab.as_deref().is_none_or(|tab| reactor.emoji == tab))
    }
}

#[derive(Debug, Clone)]
pub enum ReactionsAction {
    Open(Arc<str>),
    SelectTab(Option<String>),
    RemoveMine,
}

impl AppState {
    pub(super) fn handle_reactions(&mut self, action: ReactionsAction) {
        match action {
            ReactionsAction::Open(message_id) => self.open_reactions(message_id),
            ReactionsAction::SelectTab(tab) => {
                if let Some(details) = &mut self.reaction_details {
                    details.tab = tab;
                }
            }
            ReactionsAction::RemoveMine => self.remove_my_reaction(),
        }
    }

    fn open_reactions(&mut self, message_id: Arc<str>) {
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        let demo = self
            .is_demo_mode()
            .then(|| {
                let chat = self.chats.iter().find(|chat| chat.id == chat_id);
                let one_to_one = chat.filter(|chat| !chat.is_group);
                let peer = one_to_one.map(|chat| (chat.id.as_str(), chat.title.as_ref()));
                self.messages
                    .iter()
                    .find(|msg| msg.id == message_id)
                    .map(|msg| demo_reactors(msg, peer))
            })
            .flatten();
        self.popup = Popup::Reactions(Arc::clone(&message_id));
        self.reaction_details = Some(ReactionDetails {
            message_id: Arc::clone(&message_id),
            tab: None,
            reactors: demo.clone().unwrap_or_default(),
        });
        if demo.is_none() {
            self.send_feature(FeatureCommand::LoadReactors {
                chat_id,
                message_id,
            });
        }
    }

    fn remove_my_reaction(&mut self) {
        let Some(details) = self.reaction_details.take() else {
            return;
        };
        self.popup = Popup::None;
        if !details.reactors.iter().any(|reactor| reactor.from_me) {
            return;
        }
        let _ = self.update(Message::SendReaction {
            message_id: details.message_id,
            emoji: String::new(),
        });
    }

    pub(super) fn reactors_loaded(
        &mut self,
        chat_id: &ChatId,
        message_id: &str,
        reactors: Vec<Reactor>,
    ) {
        if self.active_chat_id.as_ref() != Some(chat_id) {
            return;
        }
        if let Some(details) = &mut self.reaction_details
            && *details.message_id == *message_id
        {
            details.reactors = reactors;
        }
    }
}

/// Demo chats keep only reaction counts, so the people behind them are made up: the other
/// side of a one-to-one chat, or numbered strangers in a group.
fn demo_reactors(msg: &UiMessage, peer: Option<(&str, &str)>) -> Vec<Reactor> {
    let reactor = |sender_jid: &str, name: String, emoji: &str, from_me: bool| Reactor {
        sender_jid: Arc::from(sender_jid),
        name,
        emoji: emoji.to_string(),
        from_me,
        timestamp: msg.timestamp,
    };
    let mine = msg
        .reactions
        .iter()
        .filter(|summary| summary.from_me)
        .map(|summary| reactor(DEMO_OWN_JID, "You".into(), &summary.emoji, true));
    let theirs = msg
        .reactions
        .iter()
        .flat_map(|summary| {
            let others = summary.count.saturating_sub(u32::from(summary.from_me));
            std::iter::repeat_n(summary.emoji.as_str(), others as usize)
        })
        .enumerate()
        .map(|(index, emoji)| match peer {
            Some((jid, name)) => reactor(jid, name.to_string(), emoji, false),
            None => {
                let jid = format!("1555010{:04}@s.whatsapp.net", 101 + index);
                reactor(&jid, fallback_display_name(&jid), emoji, false)
            }
        });
    mine.chain(theirs).collect()
}

const DEMO_OWN_JID: &str = "15550100000@s.whatsapp.net";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::BackendHandle;
    use crate::backend::api::FeatureEvent;
    use crate::model::{BackendCommand, BackendEvent, DemoMode, ThemeMode};
    use crate::state::demo_seed::CHAT_RUST_CORE;
    use crate::views::test_support::{click_label as click, demo_state_with, shows_label as shows};

    #[test]
    fn a_live_pill_loads_reactors_from_the_store_and_removes_with_an_empty_reaction() {
        let mut state = demo_state_with("reactors_live", ThemeMode::Light, false);
        let chat_id = ChatId::from(CHAT_RUST_CORE);
        let _ = state.update(Message::SelectChat(chat_id.clone()));
        let dir = crate::backend::test_support::temp_dir("reactors_live_backend");
        let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
        state.backend = Some(backend);
        state.demo_store = None;
        state.config.demo_mode = DemoMode::Live;
        let message_id: Arc<str> = Arc::from("rc-y-03");

        let _ = state.update(Message::Reactions(ReactionsAction::Open(Arc::clone(
            &message_id,
        ))));
        let Ok(BackendCommand::Feature(command)) = commands.try_recv() else {
            panic!("expected a feature command");
        };
        assert!(matches!(
            *command,
            FeatureCommand::LoadReactors { chat_id: ref c, message_id: ref m }
                if *c == chat_id && *m == message_id
        ));

        let reactor = |jid: &str, name: &str, emoji: &str, from_me: bool| Reactor {
            sender_jid: Arc::from(jid),
            name: name.into(),
            emoji: emoji.into(),
            from_me,
            timestamp: 1,
        };
        let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::Feature(
            Box::new(FeatureEvent::ReactorsLoaded {
                chat_id,
                message_id: Arc::clone(&message_id),
                reactors: vec![
                    reactor("15550100009@s.whatsapp.net", "Me", "👍", true),
                    reactor("15550100101@s.whatsapp.net", "Maya Test", "❤️", false),
                ],
            }),
        ))));
        assert!(shows(&state, "All 2") && shows(&state, "Maya Test") && shows(&state, "You"));

        click(&mut state, "Click to remove");
        let sent = std::iter::from_fn(|| commands.try_recv().ok()).find_map(|cmd| match cmd {
            BackendCommand::SendReaction {
                emoji,
                message_id: m,
                ..
            } if m == message_id => Some(emoji),
            _ => None,
        });
        assert_eq!(sent.as_deref(), Some(""));
    }
}
