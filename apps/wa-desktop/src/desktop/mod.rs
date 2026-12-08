//! Desktop integration matching the Electron wrapper: tray, single instance, window memory.

pub mod clipboard;
pub mod icon;
#[cfg(unix)]
pub mod instance;
pub mod link;
pub mod tray;
pub mod window_prefs;

use link::LaunchRequest;
use std::path::Path;
use window_prefs::{MIN_SIZE, WindowPrefs};

/// Also the Wayland app id, which must match `assets/wa-desktop.desktop`.
pub const APP_ID: &str = "wa-desktop";

pub enum Instance {
    /// Yields the request of every later launch for the same data directory.
    Primary(async_channel::Receiver<LaunchRequest>),
    Forwarded,
}

#[cfg(unix)]
pub fn claim_instance(data_dir: &Path, request: &LaunchRequest) -> Instance {
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map_or_else(|| data_dir.to_path_buf(), std::path::PathBuf::from);
    match instance::claim(&instance::socket_path(&runtime_dir, data_dir), request) {
        Ok(instance::Claim::Primary(owner)) => Instance::Primary(instance::requests(owner)),
        Ok(instance::Claim::Forwarded) => Instance::Forwarded,
        Err(e) => {
            log::warn!("running without single-instance detection: {e}");
            Instance::Primary(async_channel::unbounded().1)
        }
    }
}

#[cfg(not(unix))]
pub fn claim_instance(_data_dir: &Path, _request: &LaunchRequest) -> Instance {
    Instance::Primary(async_channel::unbounded().1)
}

pub fn window_settings(prefs: &WindowPrefs) -> iced::window::Settings {
    iced::window::Settings {
        size: prefs.open_size(),
        position: prefs.open_position(),
        maximized: prefs.maximized,
        min_size: Some(MIN_SIZE),
        icon: icon::window_icon(),
        exit_on_close_request: false,
        platform_specific: platform_specific(),
        ..Default::default()
    }
}

#[cfg(target_os = "linux")]
fn platform_specific() -> iced::window::settings::PlatformSpecific {
    iced::window::settings::PlatformSpecific {
        application_id: APP_ID.to_string(),
        ..Default::default()
    }
}

#[cfg(not(target_os = "linux"))]
fn platform_specific() -> iced::window::settings::PlatformSpecific {
    iced::window::settings::PlatformSpecific::default()
}
