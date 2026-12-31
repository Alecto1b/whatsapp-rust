//! All-chat wallpaper choices local to this installation. Never deserialize paths or custom colors.
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WallpaperPreset {
    #[default]
    Default,
    Sage,
    Ocean,
    Rose,
}

impl WallpaperPreset {
    pub const ALL: [Self; 4] = [Self::Default, Self::Sage, Self::Ocean, Self::Rose];
    pub const fn label(self) -> &'static str {
        match self {
            Self::Default => "Theme default",
            Self::Sage => "Sage",
            Self::Ocean => "Ocean",
            Self::Rose => "Rose",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct WallpaperPrefs {
    pub preset: WallpaperPreset,
    pub doodles: bool,
}

impl Default for WallpaperPrefs {
    fn default() -> Self {
        Self {
            preset: WallpaperPreset::Default,
            doodles: true,
        }
    }
}

impl<'de> Deserialize<'de> for WallpaperPrefs {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        // Unknown or malformed wallpaper values should not reset the user's other choices.
        let raw = serde_json::Value::deserialize(input)?;
        Ok(Self {
            preset: raw
                .get("preset")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default(),
            doodles: raw
                .get("doodles")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true),
        })
    }
}
