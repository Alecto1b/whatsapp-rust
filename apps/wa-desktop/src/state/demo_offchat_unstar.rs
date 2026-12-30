//! Single off-chat bookmark removal in populated fictional demo only.
//! No normal chat selection, read receipts, or backend command path.
use super::{AppState, Message, demo_seed::DEMO_SELF_JID};
use crate::model::{
    BackendEvent, ChatId, ChatSummary, DemoMode, NavTab, StarredMessageItem, UiMessage,
};
use std::sync::Arc;

#[derive(Debug, Clone)]
struct Scope {
    seed: Arc<()>,
    qr_nonce: u64,
    active_chat: ChatId,
}

impl Scope {
    fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.seed, &other.seed)
            && self.qr_nonce == other.qr_nonce
            && self.active_chat == other.active_chat
    }
}

/// Exact rendered row in one demo projection and one opening generation.
#[derive(Debug, Clone)]
pub struct Target {
    scope: Scope,
    projection: Arc<()>,
    opener: Arc<()>,
    item: StarredMessageItem,
}

/// Identity is the Arc allocation, not the equal row values or message ID alone.
#[derive(Debug)]
pub struct MenuTicket {
    target: Arc<Target>,
}

#[derive(Debug, Clone)]
pub enum Action {
    Open(Arc<Target>),
    Cancel(Arc<MenuTicket>),
    Confirm(Arc<MenuTicket>),
}

#[derive(Default)]
pub(super) struct State {
    scope: Option<Scope>,
    opener: Arc<()>,
    menu: Option<Arc<MenuTicket>>,
}

fn ordinary(row: &ChatSummary) -> bool {
    let Some((user, server)) = row.id.as_str().split_once('@') else {
        return false;
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    !row.is_locked
        && match server {
            "s.whatsapp.net" | "lid" => !row.is_group && digits(user),
            "g.us" => {
                row.is_group
                    && (digits(user)
                        || user
                            .split_once('-')
                            .is_some_and(|(a, b)| digits(a) && digits(b)))
            }
            _ => false,
        }
}

impl AppState {
    fn demo_offchat_scope(&self) -> Option<Scope> {
        if self.config.demo_mode != DemoMode::DemoChats
            || self.backend.is_some()
            || self.self_identity().map(|(jid, _, _)| jid) != Some(DEMO_SELF_JID)
            || self.nav_tab != NavTab::Starred
            || self.has_modal()
            || self.groups.confirm.is_some()
            || self.groups.add_members.is_some()
            || self.groups.editing.is_some()
            || self.active_attach_preview().is_some()
            || self.has_voice_draft()
            || self.library.channel_preview.is_some()
        {
            return None;
        }
        let store = self.demo_store.as_ref()?;
        Some(Scope {
            seed: Arc::clone(store.offchat_unstar_seed.as_ref()?),
            qr_nonce: store.qr_refresh_nonce,
            active_chat: self.active_chat_id.clone()?,
        })
    }

    /// Validate exact unique physical chat/message, the visible projection, and
    /// details count before exposing or accepting any local bookmark action.
    fn demo_offchat_row(&self, item: &StarredMessageItem) -> Option<&UiMessage> {
        let scope = self.demo_offchat_scope()?;
        if item.chat_id == scope.active_chat || item.message.chat_id != item.chat_id {
            return None;
        }
        let mut chats = self.chats.iter().filter(|row| row.id == item.chat_id);
        let row = chats.next()?;
        if chats.next().is_some() || !ordinary(row) || row.title != item.chat_title {
            return None;
        }
        let store = self.demo_store.as_ref()?;
        let details = store.details_by_chat.get(&item.chat_id)?;
        let rows = store.messages_by_chat.get(&item.chat_id)?;
        if details.chat_id != item.chat_id
            || details.is_group != row.is_group
            || details.starred_count
                != u32::try_from(rows.iter().filter(|m| m.is_starred).count()).ok()?
            || rows.iter().any(|m| m.chat_id != item.chat_id)
        {
            return None;
        }
        let mut matches = rows.iter().filter(|m| m.id == item.message.id);
        let msg = matches.next()?;
        if matches.next().is_some() || !msg.is_starred || msg != &item.message {
            return None;
        }
        let mut shown = self
            .starred_messages
            .iter()
            .filter(|r| r.chat_id == item.chat_id && r.message.id == item.message.id);
        (shown.next() == Some(item) && shown.next().is_none()).then_some(msg)
    }

    pub(super) fn retire_offchat_starred_projection(&mut self) {
        self.starred_projection_epoch = Arc::new(());
        self.demo_offchat_unstar.opener = Arc::new(());
        self.demo_offchat_unstar.menu = None;
    }

    pub(super) fn reconcile_demo_offchat_scope(&mut self) {
        let current = self.demo_offchat_scope();
        let same = match (&current, &self.demo_offchat_unstar.scope) {
            (Some(a), Some(b)) => a.same(b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.retire_offchat_starred_projection();
            self.demo_offchat_unstar.scope = current;
        }
        if let Some(ticket) = &self.demo_offchat_unstar.menu
            && !self.demo_offchat_target_current(&ticket.target)
        {
            self.retire_offchat_starred_projection();
        }
    }

    pub(super) fn prepare_demo_offchat_unstar(&mut self, message: &Message) {
        self.reconcile_demo_offchat_scope();
        if self.config.demo_mode != DemoMode::DemoChats {
            return;
        }
        // Any new observation of the projection or its account retires old
        // rendered actions even if the refreshed row happens to be identical.
        if matches!(
            message,
            Message::Logout
                | Message::ReconnectSession
                | Message::SelectNavTab(_)
                | Message::SelectChat(_)
                | Message::CloseActiveChat
                | Message::NotificationClicked(_)
                | Message::ToggleStarMessage(_)
                | Message::ClearChat(_)
                | Message::DeleteChat(_)
        ) || matches!(
            message, Message::BackendEvent(event)
                if matches!(event.as_ref(), BackendEvent::AuthChanged(_) | BackendEvent::AccountRemoved
                    | BackendEvent::StarredMessagesLoaded(_) | BackendEvent::MessageStarred { .. }
                    | BackendEvent::ChatsLoaded { .. } | BackendEvent::ChatUpserted(_)
                    | BackendEvent::ChatRemoved(_) | BackendEvent::MessageUpserted(_)
                    | BackendEvent::LiveMessageReceived { .. })
        ) {
            self.retire_offchat_starred_projection();
        }
    }

    fn demo_offchat_target_current(&self, target: &Target) -> bool {
        self.demo_offchat_scope()
            .is_some_and(|scope| scope.same(&target.scope))
            && self
                .demo_offchat_unstar
                .scope
                .as_ref()
                .is_some_and(|scope| scope.same(&target.scope))
            && Arc::ptr_eq(&target.projection, &self.starred_projection_epoch)
            && self.demo_offchat_row(&target.item).is_some()
    }

    pub(crate) fn demo_offchat_open_action(&self, item: &StarredMessageItem) -> Option<Message> {
        if self.demo_offchat_unstar.menu.is_some() {
            return None;
        }
        self.demo_offchat_row(item)?;
        let target = Target {
            scope: self.demo_offchat_scope()?,
            projection: Arc::clone(&self.starred_projection_epoch),
            opener: Arc::clone(&self.demo_offchat_unstar.opener),
            item: item.clone(),
        };
        self.demo_offchat_target_current(&target)
            .then(|| Message::DemoOffChatUnstar(Action::Open(Arc::new(target))))
    }

    pub(crate) fn demo_offchat_menu_actions(
        &self,
        item: &StarredMessageItem,
    ) -> Option<(Message, Message)> {
        let ticket = self.demo_offchat_unstar.menu.as_ref()?;
        if &ticket.target.item != item || !self.demo_offchat_target_current(&ticket.target) {
            return None;
        }
        Some((
            Message::DemoOffChatUnstar(Action::Cancel(Arc::clone(ticket))),
            Message::DemoOffChatUnstar(Action::Confirm(Arc::clone(ticket))),
        ))
    }

    fn matches_offchat_menu(&self, ticket: &Arc<MenuTicket>) -> bool {
        self.demo_offchat_unstar
            .menu
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, ticket))
            && self.demo_offchat_target_current(&ticket.target)
    }

    fn close_demo_offchat_menu(&mut self) {
        self.demo_offchat_unstar.menu = None;
        self.demo_offchat_unstar.opener = Arc::new(());
    }

    /// Escape closes only the actual current inline disclosure, before
    /// falling through to the underlying reply, drawer or chat handling.
    pub(super) fn dismiss_demo_offchat_unstar(&mut self) -> bool {
        let valid = self
            .demo_offchat_unstar
            .menu
            .as_ref()
            .is_some_and(|ticket| self.matches_offchat_menu(ticket));
        if valid {
            self.close_demo_offchat_menu();
        }
        valid
    }

    pub(super) fn handle_demo_offchat_unstar(&mut self, action: Action) {
        match action {
            Action::Open(target) => {
                if self.demo_offchat_unstar.menu.is_some()
                    || !Arc::ptr_eq(&target.opener, &self.demo_offchat_unstar.opener)
                    || !self.demo_offchat_target_current(&target)
                {
                    return;
                }
                self.demo_offchat_unstar.opener = Arc::new(());
                self.demo_offchat_unstar.menu = Some(Arc::new(MenuTicket { target }));
            }
            Action::Cancel(ticket) => {
                if self.matches_offchat_menu(&ticket) {
                    self.close_demo_offchat_menu();
                }
            }
            Action::Confirm(ticket) => {
                if !self.matches_offchat_menu(&ticket) {
                    return;
                }
                let shown = &ticket.target.item;
                let id = &shown.chat_id;
                // All preimages were validated above. No fallible or remote
                // operation follows the local mutation, and no active-chat path
                // or normal ToggleStarMessage is involved.
                let Some(store) = self.demo_store.as_mut() else {
                    return;
                };
                let Some(rows) = store.messages_by_chat.get_mut(id) else {
                    return;
                };
                let Some(details) = store.details_by_chat.get_mut(id) else {
                    return;
                };
                let Some(message) = rows.iter_mut().find(|m| **m == shown.message) else {
                    return;
                };
                message.is_starred = false;
                details.starred_count = details.starred_count.saturating_sub(1);
                self.warm.remove(id); // don't resurrect the removed star from this old off-chat page
                self.starred_messages.retain(|r| r != shown);
                self.retire_offchat_starred_projection();
            }
        }
    }
}
