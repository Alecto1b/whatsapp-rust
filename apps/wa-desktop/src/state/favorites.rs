//! The live Favorites page contains only favorites. Only the explicit picker
//! requests a label-only list of ordinary contacts from this account's cache.
use super::{AppState, chats::LibraryDialog};
use crate::backend::api::{FavoriteScope, FeatureCommand};
use crate::model::{AuthState, ChatFilter, ChatId, ChatSummary, NavTab};

#[derive(Debug, Default)]
pub(super) struct FavoritePage {
    requested: Option<u64>,
    ready: bool,
    pending: Option<u64>,
    scope: Option<FavoriteScope>,
}

/// A replaced Library (or AppState in the same process) must not reuse identifiers
/// from a previous page, picker, pending write, or timeout.
fn next_favorite_ticket() -> Option<u64> {
    static NEXT: std::sync::Mutex<u64> = std::sync::Mutex::new(1);
    let mut n = NEXT.lock().ok()?;
    let ticket = *n;
    *n = ticket.checked_add(1)?;
    Some(ticket)
}

pub(super) fn eligible(chat: &ChatSummary) -> bool {
    !chat.is_locked
        && !chat.is_archived
        && !chat.is_favorite
        && !chat.is_group
        && (chat.id.as_str().ends_with("@s.whatsapp.net") || chat.id.as_str().ends_with("@lid"))
}

impl AppState {
    pub(super) fn favorite_scope(&self) -> Option<FavoriteScope> {
        let AuthState::Connected { self_jid, .. } = &self.auth else {
            return None;
        };
        Some(FavoriteScope {
            owner: self_jid.clone(),
            session: self.connected_block_scope()?,
        })
    }
    fn favorites_view(&self) -> bool {
        self.nav_tab == NavTab::Chats
            && self.chat_filter == ChatFilter::Favorites
            && self.library.selected_list.is_none()
            && self.search_query.trim().is_empty()
    }
    fn favorite_scope_matches(&self) -> bool {
        self.is_demo_mode()
            || self
                .library
                .favorites
                .scope
                .as_ref()
                .is_some_and(|s| Some(s) == self.favorite_scope().as_ref())
    }
    pub(super) fn discard_outdated_favorite_scope(&mut self) {
        if !self.favorite_scope_matches() {
            self.library.favorites.ready = false;
            self.library.favorites.requested = None;
            self.library.favorites.pending = None;
            self.close_favorite_picker();
        }
    }
    pub(super) fn close_favorite_picker(&mut self) {
        if matches!(
            self.library.dialog,
            Some(LibraryDialog::FavoritePicker { .. })
        ) {
            self.library.dialog = None;
        }
    }
    pub(super) fn begin_favorites_page(&mut self) -> Option<u64> {
        self.close_favorite_picker();
        let view = self.favorites_view();
        let demo = self.is_demo_mode();
        let scope = if view && !demo {
            self.favorite_scope()
        } else {
            None
        };
        let page = &mut self.library.favorites;
        page.ready = demo && view;
        page.scope = scope;
        page.pending = None;
        page.requested = None;
        if view && !demo && page.scope.is_some() {
            page.requested = next_favorite_ticket();
        }
        page.requested
    }
    pub(super) fn observe_favorites_page(&mut self, ticket: u64, empty: bool) {
        if self.favorites_view()
            && self.favorite_scope_matches()
            && self.library.favorites.requested == Some(ticket)
        {
            self.library.favorites.ready = empty;
        }
    }
    fn favorite_empty_context(&self) -> bool {
        self.favorites_view()
            && self.library.favorites.ready
            && self.favorite_scope_matches()
            && self.visible_chats().is_empty()
    }
    pub(crate) fn can_open_favorite_picker(&self) -> bool {
        self.library.dialog.is_none() && self.favorite_empty_context()
    }
    pub(crate) fn favorite_picker_current(&self, ticket: u64) -> bool {
        self.favorite_empty_context()
            && matches!(&self.library.dialog, Some(LibraryDialog::FavoritePicker { ticket: t, .. }) if *t == ticket)
    }
    pub(super) fn open_favorite_picker(&mut self) {
        if !self.can_open_favorite_picker() {
            return;
        }
        let Some(ticket) = next_favorite_ticket() else {
            return;
        };
        let demo = self.is_demo_mode();
        let rows = demo.then(|| {
            self.chats
                .iter()
                .filter(|c| eligible(c))
                .map(|c| (c.id.clone(), c.title.to_string()))
                .collect()
        });
        self.library.dialog = Some(LibraryDialog::FavoritePicker {
            ticket,
            rows,
            failed: false,
        });
        if !demo
            && let Some(scope) = self.favorite_scope()
            && !self.queue_favorite(FeatureCommand::LoadFavoriteCandidates { ticket, scope })
        {
            self.receive_favorite_candidates(ticket, None);
        }
    }
    pub(super) fn forget_favorite_candidate(&mut self, id: &ChatId) {
        // A direct chat may be another address of a displayed contact. A fresh
        // lookup is safer than leaving an old label when its eligibility changes.
        if id.as_str().ends_with("@s.whatsapp.net") || id.as_str().ends_with("@lid") {
            self.close_favorite_picker();
        }
    }
    pub(super) fn receive_favorite_candidates(
        &mut self,
        ticket: u64,
        result: Option<Vec<(ChatId, String)>>,
    ) {
        if !self.favorite_picker_current(ticket) {
            return;
        }
        if let Some(LibraryDialog::FavoritePicker { rows, failed, .. }) =
            self.library.dialog.as_mut()
        {
            *failed = result.is_none();
            *rows = result;
        }
    }
    fn queue_favorite(&self, command: FeatureCommand) -> bool {
        self.backend
            .as_ref()
            .is_some_and(|b| b.try_send(crate::model::BackendCommand::Feature(Box::new(command))))
    }
    pub(super) fn favorite_pending(&self, ticket: u64) -> bool {
        self.library.favorites.pending == Some(ticket)
    }
    pub(super) fn finish_favorite_selection(&mut self, ticket: u64, applied: bool) {
        if !self.favorite_pending(ticket)
            || !self.favorites_view()
            || !self.favorite_scope_matches()
        {
            return;
        }
        self.library.favorites.pending = None;
        if !applied {
            self.toast_error = Some("Couldn't confirm this favorite. Refreshing the list.".into());
        }
        // Re-read once, never repeat the write. Late completion or timeout is ignored.
        self.request_live_chats();
    }
    pub(super) fn add_picked_favorite(&mut self, ticket: u64, id: ChatId) {
        if !self.favorite_picker_current(ticket) {
            return;
        }
        let Some(LibraryDialog::FavoritePicker {
            rows: Some(rows), ..
        }) = &self.library.dialog
        else {
            return;
        };
        if !rows.iter().any(|(candidate, _)| candidate == &id) {
            return;
        }
        self.close_favorite_picker();
        if self.is_demo_mode() {
            if self.chats.iter().any(|c| c.id == id && eligible(c)) {
                self.handle_toggle_favorite_chat(id);
            }
        } else if let Some(scope) = self.favorite_scope() {
            // Avoid reopening a second picker while the first selection awaits its upsert.
            self.library.favorites.ready = false;
            self.library.favorites.requested = None;
            self.library.favorites.pending = Some(ticket);
            if !self.queue_favorite(FeatureCommand::SetFavorite {
                chat_id: id,
                favorite: true,
                picker_scope: Some((ticket, scope)),
            }) {
                // Nothing was queued; the last confirmed empty page is still valid.
                self.library.favorites.pending = None;
                self.library.favorites.ready = true;
                self.toast_error = Some("Couldn't add this favorite. Please try again.".into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{BackendHandle, api::FeatureEvent, test_support::temp_dir};
    use crate::model::{BackendCommand, BackendEvent, DemoMode, ThemeMode};
    use crate::state::{Message, chats::ChatsAction};
    use crate::views::test_support::demo_state_with;

    #[test]
    fn favorite_tickets_do_not_repeat_when_library_is_replaced() {
        let mut s = demo_state_with("favorite-reset-epochs", ThemeMode::Dark, true);
        for c in &mut s.chats {
            c.is_favorite = false;
        }
        let _ = s.update(Message::SelectChatFilter(ChatFilter::Favorites));
        s.open_favorite_picker();
        let Some(LibraryDialog::FavoritePicker { ticket: old, .. }) = s.library.dialog else {
            panic!("old picker")
        };
        s.library = Default::default();
        let _ = s.update(Message::SelectChatFilter(ChatFilter::Favorites));
        s.open_favorite_picker();
        let Some(LibraryDialog::FavoritePicker { ticket: new, .. }) = s.library.dialog else {
            panic!("new picker")
        };
        assert_ne!(old, new);
        assert!(!s.favorite_picker_current(old));
    }

    #[test]
    fn favorites_requires_loaded_page_current_ticket_and_account_before_one_explicit_write() {
        let mut s = demo_state_with("favorite-first-use-live", ThemeMode::Dark, true);
        s.config.demo_mode = DemoMode::Live;
        s.demo_store = None;
        s.chats.clear();
        s.auth = AuthState::Connected {
            self_jid: "fixture".into(),
            self_name: String::new(),
            self_about: String::new(),
        };
        let (backend, queue) =
            BackendHandle::with_command_receiver(&temp_dir("favorite-lane")).unwrap();
        backend.account_session.fixture("fixture".into(), 1);
        s.backend = Some(backend.clone());
        let _ = s.update(Message::SelectChatFilter(ChatFilter::Favorites));
        let BackendCommand::LoadChats {
            favorites_ticket: Some(page),
            ..
        } = queue.try_recv().unwrap()
        else {
            panic!("page")
        };
        assert!(!s.can_open_favorite_picker());
        let _ = s.update(Message::BackendEvent(Box::new(BackendEvent::ChatsLoaded {
            favorites_ticket: Some(page),
            chats: vec![],
            archived_count: 0,
            total_unread: 0,
        })));
        while queue.try_recv().is_ok() {}
        let id = ChatId::from("10003@lid");
        let open = |s: &mut AppState| {
            let _ = s.update(Message::Chats(ChatsAction::OpenFavoritePicker));
            let BackendCommand::Feature(cmd) = queue.try_recv().unwrap() else {
                panic!("lookup")
            };
            let FeatureCommand::LoadFavoriteCandidates { ticket, .. } = *cmd else {
                panic!("lookup")
            };
            ticket
        };
        let rows = |s: &mut AppState, ticket| {
            let _ = s.update(Message::BackendEvent(Box::new(BackendEvent::Feature(
                Box::new(FeatureEvent::FavoriteCandidates {
                    ticket,
                    scope: s.favorite_scope().unwrap(),
                    rows: Some(vec![(id.clone(), "Fiction".to_string())]),
                }),
            ))));
        };
        let stale = open(&mut s);
        let _ = s.update(Message::Chats(ChatsAction::CloseDialog));
        let fresh = open(&mut s);
        let old_scope = FavoriteScope {
            owner: "fixture".into(),
            session: crate::backend::account_session::AccountSession::Fixture {
                owner: "fixture".into(),
                generation: 0,
            },
        };
        let _ = s.update(Message::BackendEvent(Box::new(BackendEvent::Feature(
            Box::new(FeatureEvent::FavoriteCandidates {
                ticket: fresh,
                scope: old_scope,
                rows: Some(vec![(id.clone(), "Old account".into())]),
            }),
        ))));
        s.add_picked_favorite(fresh, id.clone());
        assert!(queue.try_recv().is_err());
        rows(&mut s, stale);
        s.add_picked_favorite(fresh, id.clone());
        assert!(queue.try_recv().is_err());
        rows(&mut s, fresh);
        s.add_picked_favorite(stale, id.clone());
        assert!(queue.try_recv().is_err());
        s.add_picked_favorite(fresh, id.clone());
        let BackendCommand::Feature(cmd) = queue.try_recv().unwrap() else {
            panic!("explicit favorite")
        };
        assert!(
            matches!(*cmd,FeatureCommand::SetFavorite{chat_id, favorite:true,picker_scope:Some(_)} if chat_id==id)
        );
        s.add_picked_favorite(fresh, id.clone());
        assert!(queue.try_recv().is_err());
        assert!(!s.can_open_favorite_picker());
        let scope = s.favorite_scope().unwrap();
        let finish = |s: &mut AppState, ticket, scope: FavoriteScope, applied| {
            let _ = s.update(Message::BackendEvent(Box::new(BackendEvent::Feature(
                Box::new(FeatureEvent::FavoriteSelectionFinished {
                    ticket,
                    scope,
                    applied,
                }),
            ))));
        };
        // Both unsuitable candidates and failed writes return applied=false, prompting
        // exactly one read-only retry; duplicates and a later timeout don't reissue a write.
        finish(&mut s, fresh, scope.clone(), false);
        let BackendCommand::LoadChats {
            favorites_ticket: Some(retry),
            ..
        } = queue.try_recv().unwrap()
        else {
            panic!("retry read")
        };
        finish(&mut s, fresh, scope.clone(), false);
        s.finish_favorite_selection(fresh, false);
        assert!(queue.try_recv().is_err());
        s.observe_favorites_page(retry, true);
        let next = open(&mut s);
        rows(&mut s, next);
        s.add_picked_favorite(next, id.clone());
        let BackendCommand::Feature(cmd) = queue.try_recv().unwrap() else {
            panic!("second explicit choice")
        };
        assert!(matches!(*cmd,FeatureCommand::SetFavorite{picker_scope:Some((t,_)),..} if t==next));
        finish(&mut s, next, scope.clone(), true);
        let BackendCommand::LoadChats {
            favorites_ticket: Some(reload),
            ..
        } = queue.try_recv().unwrap()
        else {
            panic!("after acknowledgment")
        };
        let mut acknowledged = crate::views::test_chat(id.as_str(), "Fiction");
        acknowledged.is_favorite = true;
        let _ = s.update(Message::BackendEvent(Box::new(BackendEvent::ChatsLoaded {
            favorites_ticket: Some(reload),
            chats: vec![acknowledged],
            archived_count: 0,
            total_unread: 0,
        })));
        while queue.try_recv().is_ok() {}
        assert_eq!(
            s.visible_chats()
                .iter()
                .map(|chat| &chat.id)
                .collect::<Vec<_>>(),
            [&id]
        );
        // A later first-use page for another picker generation.
        s.chats.clear();
        // Simulate an explicit new page load for the next generation.
        let _ = s.update(Message::SelectChatFilter(ChatFilter::Favorites));
        let BackendCommand::LoadChats {
            favorites_ticket: Some(page),
            ..
        } = queue.try_recv().unwrap()
        else {
            panic!("new page")
        };
        s.observe_favorites_page(page, true);
        let pending = open(&mut s);
        rows(&mut s, pending);
        s.add_picked_favorite(pending, id.clone());
        let _ = queue.try_recv().expect("accepted old account action");
        backend.account_session.fixture("fixture".into(), 2);
        finish(&mut s, pending, scope, false);
        s.finish_favorite_selection(pending, false);
        s.add_picked_favorite(pending, id);
        assert!(!s.favorite_picker_current(pending));
        assert!(queue.try_recv().is_err());
    }
}
