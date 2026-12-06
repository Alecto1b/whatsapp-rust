use super::icon::{APP_ICON_PNG, UNREAD_ICON_PNG, tray_pixmap};
use ksni::TrayMethods;
use ksni::menu::{MenuItem, StandardItem};

const TOOLTIP: &str = "WhatsApp Desktop";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    Show,
    ToggleWindow,
    Quit,
    HostAvailable(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrayModel {
    pub unread_chats: u32,
    pub window_visible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Info(String),
    Separator,
    ToggleWindow(&'static str),
    Quit,
}

impl TrayModel {
    pub fn tooltip(self) -> String {
        match self.unread_chats {
            0 => TOOLTIP.to_string(),
            n => format!("{TOOLTIP} - {n} unread chats"),
        }
    }

    pub fn entries(self) -> Vec<Entry> {
        let toggle = Entry::ToggleWindow(if self.window_visible {
            "Minimize to tray"
        } else {
            "Show WhatsApp"
        });
        let unread = match self.unread_chats {
            0 => None,
            n => Some([Entry::Info(format!("{n} unread chats")), Entry::Separator]),
        };
        unread
            .into_iter()
            .flatten()
            .chain([toggle, Entry::Quit])
            .collect()
    }
}

pub struct WaTray {
    model: TrayModel,
    revision: u64,
    events: async_channel::Sender<TrayEvent>,
    icon: Vec<ksni::Icon>,
    unread_icon: Vec<ksni::Icon>,
}

impl WaTray {
    fn emit(&self, event: TrayEvent) {
        let _ = self.events.try_send(event);
    }
}

impl ksni::Tray for WaTray {
    fn id(&self) -> String {
        super::APP_ID.to_string()
    }

    fn title(&self) -> String {
        TOOLTIP.to_string()
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.emit(TrayEvent::Show);
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        match self.model.unread_chats {
            0 => self.icon.clone(),
            _ => self.unread_icon.clone(),
        }
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self.model.tooltip(),
            ..Default::default()
        }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        self.model
            .entries()
            .into_iter()
            .map(|entry| match entry {
                Entry::Info(label) => StandardItem {
                    label,
                    enabled: false,
                    ..Default::default()
                }
                .into(),
                Entry::Separator => MenuItem::Separator,
                Entry::ToggleWindow(label) => StandardItem {
                    label: label.to_string(),
                    activate: Box::new(|tray: &mut Self| tray.emit(TrayEvent::ToggleWindow)),
                    ..Default::default()
                }
                .into(),
                Entry::Quit => StandardItem {
                    label: "Quit WhatsApp".to_string(),
                    activate: Box::new(|tray: &mut Self| tray.emit(TrayEvent::Quit)),
                    ..Default::default()
                }
                .into(),
            })
            .collect()
    }

    fn watcher_online(&self) {
        self.emit(TrayEvent::HostAvailable(true));
    }

    fn watcher_offline(&self, reason: ksni::OfflineReason) -> bool {
        log::warn!("tray host went away: {reason:?}");
        self.emit(TrayEvent::HostAvailable(false));
        true
    }
}

#[derive(Clone)]
pub struct TrayHandle(ksni::Handle<WaTray>);

impl std::fmt::Debug for TrayHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TrayHandle")
    }
}

impl TrayHandle {
    /// Updates run as independent tasks, so an older one may land last.
    pub async fn show(self, model: TrayModel, revision: u64) {
        self.0
            .update(|tray| {
                if revision > tray.revision {
                    tray.model = model;
                    tray.revision = revision;
                }
            })
            .await;
    }
}

/// `None` when no StatusNotifierHost is running, so there is no tray to hide into.
pub async fn spawn(
    model: TrayModel,
    events: async_channel::Sender<TrayEvent>,
) -> Option<TrayHandle> {
    let tray = WaTray {
        model,
        revision: 0,
        events,
        icon: tray_pixmap(APP_ICON_PNG).into_iter().collect(),
        unread_icon: tray_pixmap(UNREAD_ICON_PNG).into_iter().collect(),
    };
    tray.spawn()
        .await
        .map(TrayHandle)
        .map_err(|e| log::warn!("tray unavailable, closing the window will quit: {e}"))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unread_chats_lead_the_menu_and_tooltip() {
        let model = TrayModel {
            unread_chats: 3,
            window_visible: true,
        };
        assert_eq!(model.tooltip(), "WhatsApp Desktop - 3 unread chats");
        assert_eq!(
            model.entries(),
            [
                Entry::Info("3 unread chats".to_string()),
                Entry::Separator,
                Entry::ToggleWindow("Minimize to tray"),
                Entry::Quit,
            ]
        );
    }

    #[test]
    fn a_hidden_window_without_unread_offers_to_show_it() {
        let model = TrayModel {
            unread_chats: 0,
            window_visible: false,
        };
        assert_eq!(model.tooltip(), "WhatsApp Desktop");
        assert_eq!(
            model.entries(),
            [Entry::ToggleWindow("Show WhatsApp"), Entry::Quit]
        );
    }
}
