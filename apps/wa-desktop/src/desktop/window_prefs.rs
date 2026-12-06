use crate::model::AppError;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_SIZE: iced::Size = iced::Size::new(1100.0, 700.0);
pub const MIN_SIZE: iced::Size = iced::Size::new(650.0, 550.0);

/// Chromium's zoom steps: the factor is `1.2^level`, and the desktop wrapper only steps
/// while the factor stays inside (0.5, 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(from = "i32", into = "i32")]
pub struct ZoomLevel(i32);

impl ZoomLevel {
    pub const MIN: Self = Self(-4);
    pub const MAX: Self = Self(7);

    pub fn factor(self) -> f32 {
        1.2_f32.powi(self.0)
    }

    pub fn zoom_in(self) -> Self {
        if self.factor() < 3.0 {
            Self(self.0 + 1)
        } else {
            self
        }
    }

    pub fn zoom_out(self) -> Self {
        if self.factor() > 0.5 {
            Self(self.0 - 1)
        } else {
            self
        }
    }
}

impl From<i32> for ZoomLevel {
    fn from(level: i32) -> Self {
        Self(level.clamp(Self::MIN.0, Self::MAX.0))
    }
}

impl From<ZoomLevel> for i32 {
    fn from(level: ZoomLevel) -> Self {
        level.0
    }
}

/// The outer top-left corner in the desktop's logical pixels, unaffected by the zoom.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowPosition {
    pub x: f32,
    pub y: f32,
}

/// Sizes are unzoomed logical pixels, so changing the zoom does not resize the window
/// on the next launch. Wayland gives clients no window position, so it stays `None` there.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowPrefs {
    pub width: f32,
    pub height: f32,
    pub position: Option<WindowPosition>,
    pub maximized: bool,
    pub zoom: ZoomLevel,
}

impl Default for WindowPrefs {
    fn default() -> Self {
        Self {
            width: DEFAULT_SIZE.width,
            height: DEFAULT_SIZE.height,
            position: None,
            maximized: false,
            zoom: ZoomLevel::default(),
        }
    }
}

fn file(data_dir: &Path) -> PathBuf {
    data_dir.join("window.json")
}

impl WindowPrefs {
    pub fn load(data_dir: &Path) -> Self {
        std::fs::read(file(data_dir))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, data_dir: &Path) -> Result<(), AppError> {
        let json = serde_json::to_vec_pretty(self)
            .map_err(|e| AppError::Io(format!("encode window settings: {e}")))?;
        std::fs::create_dir_all(data_dir)
            .and_then(|()| std::fs::write(file(data_dir), json))
            .map_err(|e| AppError::Io(format!("save window settings: {e}")))
    }

    /// The size iced should open with, since it multiplies it by the zoom factor.
    pub fn open_size(&self) -> iced::Size {
        let factor = self.zoom.factor();
        iced::Size::new(self.width / factor, self.height / factor)
    }

    pub fn open_position(&self) -> iced::window::Position {
        self.position.map_or(iced::window::Position::Default, |at| {
            iced::window::Position::Specific(iced::Point::new(at.x, at.y))
        })
    }

    /// `size` is what iced reports, already divided by the zoom factor, while `position`
    /// comes from `window::position`, which is not zoomed. A missing position keeps the old one.
    pub fn with_bounds(self, size: iced::Size, position: Option<iced::Point>) -> Self {
        let factor = self.zoom.factor();
        Self {
            width: size.width * factor,
            height: size.height * factor,
            position: position
                .map(|at| WindowPosition { x: at.x, y: at.y })
                .or(self.position),
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::test_support::temp_dir;

    fn repeat(level: ZoomLevel, step: fn(ZoomLevel) -> ZoomLevel) -> ZoomLevel {
        (0..20).fold(level, |level, _| step(level))
    }

    #[test]
    fn zoom_steps_stop_where_the_factor_leaves_half_to_triple() {
        assert_eq!(
            repeat(ZoomLevel::default(), ZoomLevel::zoom_in),
            ZoomLevel::MAX
        );
        assert_eq!(
            repeat(ZoomLevel::default(), ZoomLevel::zoom_out),
            ZoomLevel::MIN
        );
        assert_eq!(ZoomLevel(6).zoom_in(), ZoomLevel::MAX);
        assert_eq!(ZoomLevel(-3).zoom_out(), ZoomLevel::MIN);
        assert!(ZoomLevel::MAX.factor() < 3.6 && ZoomLevel::MIN.factor() > 0.48);
        assert!((ZoomLevel(1).factor() - 1.2).abs() < 1e-6);
    }

    #[test]
    fn window_settings_round_trip_and_fall_back_to_defaults() {
        let dir = temp_dir("window_prefs");
        assert_eq!(WindowPrefs::load(&dir), WindowPrefs::default());
        std::fs::write(dir.join("window.json"), b"{not json").expect("write");
        assert_eq!(WindowPrefs::load(&dir), WindowPrefs::default());
        let saved = WindowPrefs {
            width: 900.0,
            height: 640.0,
            position: Some(WindowPosition { x: 40.0, y: -12.0 }),
            maximized: true,
            zoom: ZoomLevel(2),
        };
        saved.save(&dir).expect("save");
        assert_eq!(WindowPrefs::load(&dir), saved);
        std::fs::write(dir.join("window.json"), br#"{"zoom": 40}"#).expect("write");
        assert_eq!(
            WindowPrefs::load(&dir),
            WindowPrefs {
                zoom: ZoomLevel::MAX,
                ..WindowPrefs::default()
            }
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn zoomed_sizes_are_stored_unzoomed_and_positions_as_reported() {
        let prefs = WindowPrefs {
            zoom: ZoomLevel(1),
            ..WindowPrefs::default()
        }
        .with_bounds(
            iced::Size::new(1000.0, 500.0),
            Some(iced::Point::new(30.0, 60.0)),
        );
        assert!((prefs.width - 1200.0).abs() < 1e-3);
        assert!((prefs.open_size().width - 1000.0).abs() < 1e-3);
        assert!(matches!(
            prefs.open_position(),
            iced::window::Position::Specific(at) if at == iced::Point::new(30.0, 60.0)
        ));
        let on_wayland = prefs.with_bounds(iced::Size::new(800.0, 500.0), None);
        assert_eq!(on_wayland.position, prefs.position);
    }
}
