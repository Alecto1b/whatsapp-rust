use super::AppState;
use crate::backend::api::{FeatureCommand, StatusViewers, StatusViews};
use crate::model::Popup;
use std::sync::Arc;

impl AppState {
    /// Asks who viewed the status now on screen, if it is your own.
    pub(super) fn load_status_viewers(&mut self) {
        self.status_viewers = None;
        if self.popup == Popup::StatusViewers {
            self.popup = Popup::None;
        }
        let Some(status_id) = self
            .active_status()
            .filter(|status| self.can_delete_status(status))
            .map(|status| Arc::clone(&status.id))
        else {
            return;
        };
        if self.demo_store.is_some() {
            self.status_viewers = Some(StatusViewers::Seen(StatusViews::default()));
        } else {
            self.send_feature(FeatureCommand::LoadStatusViewers { status_id });
        }
    }

    pub(super) fn status_viewers_loaded(&mut self, status_id: &str, viewers: StatusViewers) {
        if self.active_status_id.as_deref() != Some(status_id) {
            return;
        }
        if let StatusViewers::Seen(views) = &viewers {
            self.ask_photos(views.listed.iter().map(|viewer| viewer.jid.as_ref()));
        }
        self.status_viewers = Some(viewers);
    }
}

#[cfg(test)]
#[path = "status_viewers_tests.rs"]
mod tests;
