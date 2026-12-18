use crate::backend::api::BlockedContact;
use crate::model::ChatId;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlockedPhase {
    #[default]
    NotRequested,
    Loading,
    Ready,
    Failed,
}

/// Contacts are the last available rows, not a confirmation that the current
/// request succeeded. The phase decides how the list may be presented.
#[derive(Debug, Clone, Default)]
pub struct BlockedContacts {
    contacts: Vec<BlockedContact>,
    phase: BlockedPhase,
    last_ticket: u64,
    owner: Option<Arc<str>>,
}

impl BlockedContacts {
    pub fn contacts(&self) -> &[BlockedContact] {
        &self.contacts
    }

    pub fn phase(&self) -> BlockedPhase {
        self.phase
    }

    /// Identifies the request shown by an explicit retry button; never grants
    /// permission for Unblock (only a current ready_ticket can do that).
    pub(crate) fn request_ticket(&self) -> u64 {
        self.last_ticket
    }

    pub(super) fn ready_ticket(&self) -> Option<u64> {
        (self.phase == BlockedPhase::Ready).then_some(self.last_ticket)
    }

    pub(super) fn begin(&mut self) -> u64 {
        self.last_ticket = self.last_ticket.wrapping_add(1);
        self.phase = BlockedPhase::Loading;
        self.last_ticket
    }

    pub(in crate::state) fn finish(&mut self, ticket: u64, contacts: Option<Vec<BlockedContact>>) {
        if self.phase != BlockedPhase::Loading || self.last_ticket != ticket {
            return;
        }
        self.phase = if let Some(contacts) = contacts {
            self.contacts = contacts;
            BlockedPhase::Ready
        } else {
            BlockedPhase::Failed
        };
    }

    pub(super) fn disconnect(&mut self) {
        if self.phase != BlockedPhase::NotRequested {
            self.phase = BlockedPhase::Failed;
        }
    }

    pub(super) fn remove_local(&mut self, jid: &ChatId) {
        self.contacts.retain(|contact| &contact.jid != jid);
    }

    pub(super) fn set_owner(&mut self, owner: &Arc<str>) {
        if self.owner.as_ref() != Some(owner) {
            self.reset();
            self.owner = Some(Arc::clone(owner));
        }
    }

    pub(in crate::state) fn reset(&mut self) {
        self.contacts.clear();
        self.phase = BlockedPhase::NotRequested;
        self.owner = None;
        // Never reuse a ticket simply because the account changed.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contact() -> BlockedContact {
        BlockedContact {
            jid: ChatId::from("15550100001@s.whatsapp.net"),
            name: Arc::from("Synthetic contact"),
        }
    }

    #[test]
    fn only_success_can_confirm_an_empty_list() {
        let mut list = BlockedContacts::default();
        assert_eq!(list.phase(), BlockedPhase::NotRequested);
        let initial = list.begin();
        assert_eq!(list.phase(), BlockedPhase::Loading);
        list.finish(initial, None);
        assert_eq!(list.phase(), BlockedPhase::Failed);
        let retry = list.begin();
        list.finish(retry, Some(Vec::new()));
        assert_eq!(list.phase(), BlockedPhase::Ready);
        assert!(list.contacts().is_empty());
    }

    #[test]
    fn refresh_retains_previous_rows_but_ignores_an_obsolete_response() {
        let mut list = BlockedContacts::default();
        let initial = list.begin();
        list.finish(initial, Some(vec![contact()]));
        let obsolete = list.begin();
        let current = list.begin();
        list.finish(obsolete, Some(Vec::new()));
        assert_eq!(list.phase(), BlockedPhase::Loading);
        assert_eq!(list.contacts(), [contact()]);
        list.finish(current, None);
        assert_eq!(list.phase(), BlockedPhase::Failed);
        assert_eq!(list.contacts(), [contact()]);
    }

    #[test]
    fn disconnect_preserves_rows_but_retires_old_clicks_and_pending_reads() {
        let mut list = BlockedContacts::default();
        let owner = Arc::from("synthetic-owner");
        list.set_owner(&owner);
        let old = list.begin();
        list.finish(old, Some(vec![contact()]));
        list.disconnect();
        list.set_owner(&owner);
        assert_eq!(list.contacts(), [contact()]);
        assert_eq!(list.ready_ticket(), None);
        let pending = list.begin();
        list.disconnect();
        list.finish(pending, Some(vec![]));
        assert_eq!(list.contacts(), [contact()]);
        assert_eq!(list.phase(), BlockedPhase::Failed);
        let fresh = list.begin();
        list.finish(fresh, Some(vec![]));
        assert_eq!(list.ready_ticket(), Some(fresh));
        assert_ne!(fresh, old);
    }

    #[test]
    fn reset_and_relink_cannot_repopulate_from_an_old_request() {
        let mut list = BlockedContacts::default();
        let old = Arc::from("synthetic-owner-old");
        let new = Arc::from("synthetic-owner-new");
        list.set_owner(&old);
        let obsolete = list.begin();
        list.set_owner(&old);
        assert_eq!(list.phase(), BlockedPhase::Loading);
        list.set_owner(&new);
        let current = list.begin();
        assert_ne!(current, obsolete);
        list.finish(obsolete, Some(vec![contact()]));
        assert_eq!(list.phase(), BlockedPhase::Loading);
        assert!(list.contacts().is_empty());
        list.reset();
        list.finish(current, Some(vec![contact()]));
        assert_eq!(list.phase(), BlockedPhase::NotRequested);
        assert!(list.contacts().is_empty());
    }
}
