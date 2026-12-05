pub mod backend;
pub mod model;
pub mod phone;
pub mod state;
pub mod theme;
pub mod timefmt;
pub mod views;

use clap::Parser;
use model::{AppConfig, DemoMode, ThemeMode};
use state::AppState;
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "wa-desktop",
    about = "RAM-efficient pure-Rust WhatsApp Web client"
)]
struct Cli {
    #[arg(long, help = "Launch with populated sample chats for UI/RAM preview")]
    demo: bool,
    #[arg(long, help = "Launch on the QR/phone pairing screen in preview mode")]
    demo_pairing: bool,
    #[arg(long, help = "Start in WDS Light Mode instead of Dark Mode")]
    light: bool,
    #[arg(long, value_name = "DIR", help = "Override local data directory")]
    data_dir: Option<PathBuf>,
    #[arg(
        long,
        value_name = "PHONE",
        help = "Optional phone number for pair-code login"
    )]
    phone: Option<String>,
}

fn default_xdg_dir(env_key: &str, fallback_suffix: &str) -> PathBuf {
    if let Some(dir) = std::env::var_os(env_key) {
        return PathBuf::from(dir).join("wa-desktop");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(fallback_suffix).join("wa-desktop");
    }
    PathBuf::from(".wa-desktop")
}

fn main() -> iced::Result {
    let cli = Cli::parse();

    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let data_dir = cli
        .data_dir
        .unwrap_or_else(|| default_xdg_dir("XDG_DATA_HOME", ".local/share"));
    let cache_dir = default_xdg_dir("XDG_CACHE_HOME", ".cache");
    let demo_mode = if cli.demo_pairing {
        DemoMode::DemoPairing
    } else if cli.demo {
        DemoMode::DemoChats
    } else {
        DemoMode::Live
    };
    let initial_theme = if cli.light {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };

    let config = AppConfig {
        data_dir,
        cache_dir,
        demo_mode,
        initial_theme,
        phone_pair: cli.phone,
    };

    iced::application(
        move || AppState::boot(config.clone()),
        AppState::update,
        views::root,
    )
    .title(AppState::title)
    .subscription(AppState::subscription)
    .theme(AppState::theme)
    .default_font(theme::UI_FONT)
    .antialiasing(true)
    .window(iced::window::Settings {
        size: iced::Size::new(1360.0, 840.0),
        min_size: Some(iced::Size::new(420.0, 560.0)),
        ..Default::default()
    })
    .run()
}
