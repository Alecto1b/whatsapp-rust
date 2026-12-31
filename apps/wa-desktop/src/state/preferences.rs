use crate::backend::api::DisappearingTimer;
use crate::backend::playback::PlaybackSpeed;
use crate::model::AppError;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Local notification choices. They are stored on this computer only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationPrefs {
    pub messages: bool,
    pub show_previews: bool,
    pub reactions: bool,
    pub calls: bool,
    pub call_sounds: bool,
    pub sounds: bool,
    pub outgoing_sounds: bool,
}

impl Default for NotificationPrefs {
    fn default() -> Self {
        Self {
            messages: true,
            show_previews: true,
            reactions: true,
            calls: true,
            call_sounds: true,
            sounds: true,
            outgoing_sounds: false,
        }
    }
}

/// The theme picked in Settings > Chats > Theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    Light,
    Dark,
    System,
}

/// Choices from the Chats page of Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatPrefs {
    /// `None` keeps the theme the app was started with.
    pub theme: Option<ThemeChoice>,
    pub hd_uploads: bool,
    pub enter_is_send: bool,
    pub wallpaper: crate::model::WallpaperPrefs,
}

impl Default for ChatPrefs {
    fn default() -> Self {
        Self {
            theme: None,
            hd_uploads: false,
            enter_is_send: true,
            wallpaper: crate::model::WallpaperPrefs::default(),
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
    pub chats: ChatPrefs,
    #[serde(with = "voice_speed")]
    pub voice_speed: PlaybackSpeed,
}

mod voice_speed {
    use super::PlaybackSpeed;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(value: &PlaybackSpeed, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_f32(value.factor())
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<PlaybackSpeed, D::Error> {
        // An unknown rate must not discard the rest of the local profile.
        let value = serde_json::Value::deserialize(d)?;
        Ok(match value.as_f64() {
            Some(1.5) => PlaybackSpeed::X1_5,
            Some(2.0) => PlaybackSpeed::X2,
            _ => PlaybackSpeed::X1,
        })
    }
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
                outgoing_sounds: true,
                ..NotificationPrefs::default()
            },
            default_timer: DisappearingTimer::Week,
            voice_speed: PlaybackSpeed::X2,
            reduce_motion: Some(true),
            chats: ChatPrefs {
                theme: Some(ThemeChoice::System),
                hd_uploads: true,
                enter_is_send: false,
                ..ChatPrefs::default()
            },
        };
        chosen.save(&dir).expect("save");
        assert_eq!(Preferences::load(&dir), chosen);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn invalid_or_missing_voice_speed_preserves_unrelated_preferences() {
        for field in [
            "",
            r#","voice_speed":"2""#,
            r#","voice_speed":3"#,
            r#","voice_speed":{}"#,
        ] {
            let json =
                format!(r#"{{"reduce_motion":true,"chats":{{"enter_is_send":false}}{field}}}"#);
            let prefs: Preferences = serde_json::from_str(&json).expect("parse profile");
            assert_eq!(prefs.voice_speed, PlaybackSpeed::X1);
            assert_eq!(prefs.reduce_motion, Some(true));
            assert!(!prefs.chats.enter_is_send);
        }
    }

    #[test]
    fn preferences_saved_before_the_chats_page_keep_enter_sending() {
        let dir = temp_dir("preferences-old");
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(file(&dir), br#"{"reduce_motion":true}"#).expect("write");
        let loaded = Preferences::load(&dir);
        assert_eq!(loaded.reduce_motion, Some(true));
        assert_eq!(loaded.chats, ChatPrefs::default());
        assert!(loaded.chats.enter_is_send);
        let _ = std::fs::remove_dir_all(dir);
    }
}
