//! The Chats page of Settings, after WA Web's `WAWebChatsSettingsDrawer`, `WAWebThemePopup`
//! and `WAWebMediaUploadQualitySettings`.

use super::chats::LibraryDialog;
use super::preferences::ThemeChoice;
use super::{AppState, Message};
use crate::model::{NavTab, SettingsPage, ThemeMode, WallpaperPrefs, WallpaperPreset};
use iced::Task;
use std::process::{Command, Stdio};

impl ThemeChoice {
    pub const ALL: [Self; 3] = [Self::Light, Self::Dark, Self::System];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Dark => "Dark",
            Self::System => "System default",
        }
    }
}

#[derive(Debug, Clone)]
pub enum ChatSettingsAction {
    OpenTheme,
    ChooseTheme(ThemeChoice),
    ConfirmTheme,
    SystemTheme(Option<ThemeMode>),
    SetHdUploads(bool),
    SetEnterIsSend(bool),
    SetWallpaperPreset(WallpaperPreset),
    SetWallpaperDoodles(bool),
    ResetWallpaper,
}

pub(super) fn starting_theme(choice: Option<ThemeChoice>, started_with: ThemeMode) -> ThemeMode {
    match choice {
        Some(ThemeChoice::Light) => ThemeMode::Light,
        Some(ThemeChoice::Dark) => ThemeMode::Dark,
        Some(ThemeChoice::System) | None => started_with,
    }
}

pub(super) fn launch_theme(
    saved: Option<ThemeChoice>,
    default: ThemeMode,
    override_theme: Option<ThemeMode>,
) -> ThemeMode {
    override_theme.unwrap_or_else(|| starting_theme(saved, default))
}

impl AppState {
    pub fn theme_choice(&self) -> ThemeChoice {
        self.account.chats.theme.unwrap_or(match self.theme_mode {
            ThemeMode::Dark => ThemeChoice::Dark,
            ThemeMode::Light => ThemeChoice::Light,
        })
    }

    /// What the Theme row says under its title, as WA Web's `themeSystemLabel` or the mode.
    pub fn theme_summary(&self) -> &'static str {
        match self.theme_choice() {
            ThemeChoice::System => ThemeChoice::System.label(),
            ThemeChoice::Dark => "Dark mode",
            ThemeChoice::Light => "Light mode",
        }
    }

    pub(super) fn handle_chat_settings(&mut self, action: ChatSettingsAction) -> Task<Message> {
        match action {
            ChatSettingsAction::OpenTheme => {
                self.library.dialog = Some(LibraryDialog::Theme(self.theme_choice()));
            }
            ChatSettingsAction::ChooseTheme(choice) => {
                if let Some(LibraryDialog::Theme(picked)) = &mut self.library.dialog {
                    *picked = choice;
                }
            }
            ChatSettingsAction::ConfirmTheme => {
                let Some(LibraryDialog::Theme(choice)) = self.library.dialog.take() else {
                    return Task::none();
                };
                return self.apply_theme_choice(choice);
            }
            ChatSettingsAction::SystemTheme(mode) => {
                if self.account.chats.theme == Some(ThemeChoice::System)
                    && let Some(mode) = mode
                {
                    self.theme_mode = mode;
                }
            }
            ChatSettingsAction::SetWallpaperPreset(preset) => {
                self.change_wallpaper(|p| p.preset = preset);
            }
            ChatSettingsAction::SetWallpaperDoodles(on) => {
                self.change_wallpaper(|p| p.doodles = on);
            }
            ChatSettingsAction::ResetWallpaper => {
                self.change_wallpaper(|p| *p = WallpaperPrefs::default());
            }
            ChatSettingsAction::SetHdUploads(hd) => {
                self.account.chats.hd_uploads = hd;
                self.save_preferences();
            }
            ChatSettingsAction::SetEnterIsSend(on) => {
                self.account.chats.enter_is_send = on;
                self.save_preferences();
            }
        }
        Task::none()
    }

    fn change_wallpaper(&mut self, change: impl FnOnce(&mut WallpaperPrefs)) {
        if self.nav_tab != NavTab::Settings || self.settings_page != SettingsPage::Wallpaper {
            return;
        }
        let previous = self.account.chats.wallpaper;
        change(&mut self.account.chats.wallpaper);
        if previous != self.account.chats.wallpaper {
            self.save_preferences();
        }
    }

    pub(super) fn toggle_theme(&mut self) {
        let _ = self.apply_theme_choice(match self.theme_mode.toggled() {
            ThemeMode::Dark => ThemeChoice::Dark,
            ThemeMode::Light => ThemeChoice::Light,
        });
    }

    fn apply_theme_choice(&mut self, choice: ThemeChoice) -> Task<Message> {
        self.account.chats.theme = Some(choice);
        self.theme_mode = starting_theme(Some(choice), self.theme_mode);
        self.save_preferences();
        self.follow_system_theme()
    }

    /// The desktop's light or dark preference is read when System is picked and at start.
    pub(super) fn follow_system_theme(&self) -> Task<Message> {
        if self.account.chats.theme != Some(ThemeChoice::System) {
            return Task::none();
        }
        Task::perform(
            async {
                tokio::task::spawn_blocking(desktop_theme)
                    .await
                    .ok()
                    .flatten()
            },
            |mode| Message::ChatSettings(ChatSettingsAction::SystemTheme(mode)),
        )
    }
}

fn desktop_theme() -> Option<ThemeMode> {
    // ReadOne returns a single variant; older portal implementations only
    // implement Read, which wraps the returned variant a second time.
    portal_theme("org.freedesktop.portal.Settings.ReadOne")
        .or_else(|| portal_theme("org.freedesktop.portal.Settings.Read"))
        .flatten()
        .or_else(gnome_theme)
}

fn portal_theme(method: &str) -> Option<Option<ThemeMode>> {
    let output = Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--timeout",
            "2",
            "--dest",
            "org.freedesktop.portal.Desktop",
            "--object-path",
            "/org/freedesktop/portal/desktop",
            "--method",
            method,
            "org.freedesktop.appearance",
            "color-scheme",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| portal_color_scheme(&String::from_utf8_lossy(&output.stdout)))
        .flatten()
}

fn portal_color_scheme(reply: &str) -> Option<Option<ThemeMode>> {
    let value = reply.trim().strip_prefix('(')?.strip_suffix(')')?;
    let value = value.trim().strip_suffix(',')?.trim();
    let value = value.strip_prefix('<')?.strip_suffix('>')?;
    let value = value
        .strip_prefix('<')
        .and_then(|nested| nested.strip_suffix('>'))
        .unwrap_or(value)
        .strip_prefix("uint32 ")?
        .parse::<u32>()
        .ok()?;
    Some(match value {
        1 => Some(ThemeMode::Dark),
        2 => Some(ThemeMode::Light),
        _ => None,
    })
}

fn gnome_theme() -> Option<ThemeMode> {
    let output = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| theme_from_color_scheme(&String::from_utf8_lossy(&output.stdout)))
        .flatten()
}

fn theme_from_color_scheme(scheme: &str) -> Option<ThemeMode> {
    match scheme.trim().trim_matches('\'') {
        "prefer-dark" => Some(ThemeMode::Dark),
        "prefer-light" | "default" => Some(ThemeMode::Light),
        _ => None,
    }
}

#[cfg(test)]
#[path = "chat_settings_tests.rs"]
mod tests;
