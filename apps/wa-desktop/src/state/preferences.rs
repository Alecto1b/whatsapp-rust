use crate::backend::api::DisappearingTimer;
use crate::model::AppError;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Local notification choices. They are stored on this computer only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationPrefs {
    pub messages: bool,
    pub groups: bool,
    pub show_previews: bool,
    pub sounds: bool,
}

impl Default for NotificationPrefs {
    fn default() -> Self {
        Self {
            messages: true,
            groups: true,
            show_previews: true,
            sounds: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub notifications: NotificationPrefs,
    /// The server offers no read of this value, so the last one set is kept.
    pub default_timer: DisappearingTimer,
    /// `None` follows the desktop's animation setting.
    pub reduce_motion: Option<bool>,
    /// WA Web explains view once the first time it is turned on, then never again.
    pub view_once_intro_seen: bool,
}

fn file(data_dir: &Path) -> PathBuf {
    data_dir.join("preferences.json")
}

impl Preferences {
    pub fn load(data_dir: &Path) -> Self {
        std::fs::read(file(data_dir))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, data_dir: &Path) -> Result<(), AppError> {
        let json = serde_json::to_vec_pretty(self)
            .map_err(|e| AppError::Io(format!("encode preferences: {e}")))?;
        std::fs::create_dir_all(data_dir)
            .and_then(|()| std::fs::write(file(data_dir), json))
            .map_err(|e| AppError::Io(format!("save preferences: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::test_support::temp_dir;

    #[test]
    fn saved_preferences_come_back_and_missing_ones_use_defaults() {
        let dir = temp_dir("preferences");
        assert_eq!(Preferences::load(&dir), Preferences::default());
        let chosen = Preferences {
            notifications: NotificationPrefs {
                sounds: false,
                ..NotificationPrefs::default()
            },
            default_timer: DisappearingTimer::Week,
            reduce_motion: Some(true),
            view_once_intro_seen: true,
        };
        chosen.save(&dir).expect("save");
        assert_eq!(Preferences::load(&dir), chosen);
        let _ = std::fs::remove_dir_all(dir);
    }
}
