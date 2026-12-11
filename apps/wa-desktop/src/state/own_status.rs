use super::AppState;
use crate::backend::api::FeatureCommand;
use crate::model::{Confirmation, Popup, StatusItem};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum OwnStatusAction {
    /// Asks before deleting, like WA Web.
    AskDelete(Arc<str>),
    Delete(Arc<str>),
}

impl AppState {
    pub fn can_delete_status(&self, status: &StatusItem) -> bool {
        status.author_jid == self.self_sender().0
    }

    pub(super) fn handle_own_status(&mut self, action: OwnStatusAction) {
        match action {
            OwnStatusAction::AskDelete(id) => {
                self.popup = Popup::None;
                if self.own_status(&id).is_some() {
                    self.confirm = Some(Confirmation::DeleteStatus(id));
                }
            }
            OwnStatusAction::Delete(id) => self.delete_own_status(id),
        }
    }

    fn own_status(&self, id: &str) -> Option<&StatusItem> {
        self.statuses
            .iter()
            .find(|status| *status.id == *id && self.can_delete_status(status))
    }

    /// A live delete waits for WhatsApp to take the revoke, then `StatusRemoved` takes it away.
    fn delete_own_status(&mut self, id: Arc<str>) {
        if self.own_status(&id).is_none() {
            return;
        }
        if self.demo_store.is_none() {
            self.send_feature(FeatureCommand::DeleteStatus { status_id: id });
            return;
        }
        if self.active_status_id.as_ref() == Some(&id) {
            self.show_status(None);
        }
        self.statuses.retain(|status| status.id != id);
    }
}

#[cfg(test)]
#[path = "own_status_tests.rs"]
mod tests;
