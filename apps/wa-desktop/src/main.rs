pub mod backend;
pub mod desktop;
pub mod model;
pub mod phone;
pub mod state;
pub mod theme;
pub mod timefmt;
pub mod views;

use clap::Parser;
use desktop::Instance;
use desktop::link::LaunchRequest;
use model::{AppConfig, DemoMode, ThemeMode};
use state::AppState;
use state::desktop::DesktopLaunch;
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "wa-desktop",
    about = "RAM-efficient pure-Rust WhatsApp Web client"
)]
struct Cli {
    #[arg(long, help = "Launch with populated sample chats for UI/RAM preview")]
    demo: bool,
    #[cfg(all(wa_media_window_debug, debug_assertions, target_os = "linux"))]
    #[arg(long, hide = true, requires_all = ["demo", "data_dir"], conflicts_with_all = ["demo_pairing", "phone", "link", "start_hidden"])]
    qa_media_window: bool,
    #[arg(long, help = "Launch on the QR/phone pairing screen in preview mode")]
    demo_pairing: bool,
    #[arg(
        long,
        help = "Start in WDS Light Mode without changing the saved theme"
    )]
    light: bool,
    #[arg(long, value_name = "DIR", help = "Override local data directory")]
    data_dir: Option<PathBuf>,
    #[arg(
        long,
        value_name = "PHONE",
        help = "Optional phone number for pair-code login"
    )]
    phone: Option<String>,
    #[arg(long, help = "Start in the tray without opening the window")]
    start_hidden: bool,
    #[arg(
        value_name = "LINK",
        help = "A whatsapp://send?phone= or https://wa.me/ link to open"
    )]
    link: Option<String>,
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

fn view(state: &AppState, _window: iced::window::Id) -> iced::Element<'_, state::Message> {
    #[cfg(all(wa_media_window_debug, debug_assertions, target_os = "linux"))]
    if state::media_window_qa::show_witness(state) {
        return state::media_window_qa::witness(views::root(state));
    }
    views::root(state)
}

/// zbus logs every D-Bus call at info, including the tray icon pixels the
/// shell asks for, and iced_winit prints the window icon pixel by pixel, which
/// floods the log and leaves megabytes of formatting buffers behind.
const DEFAULT_LOG_FILTER: &str = "info,zbus=warn,tracing::span=warn,iced_winit=warn";

fn main() -> iced::Result {
    let cli = Cli::parse();

    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(DEFAULT_LOG_FILTER))
        .init();

    let data_dir = cli
        .data_dir
        .unwrap_or_else(|| default_xdg_dir("XDG_DATA_HOME", ".local/share"));
    let cache_dir = default_xdg_dir("XDG_CACHE_HOME", ".cache");
    #[cfg(all(wa_media_window_debug, debug_assertions, target_os = "linux"))]
    let qa_clip = cli.qa_media_window.then(|| {
        state::media_window_qa::locate(&data_dir).unwrap_or_else(|e| {
            eprintln!("Could not initialize the visual QA profile: {e}");
            std::process::exit(2);
        })
    });
    let request = LaunchRequest::from_arg(cli.link.as_deref());
    let later_requests = match desktop::claim_instance(&data_dir, &request) {
        Instance::Primary(requests) => requests,
        Instance::Forwarded => {
            log::info!("wa-desktop is already running for this data directory, handed it over");
            return Ok(());
        }
    };
    let launch = DesktopLaunch {
        start_hidden: cli.start_hidden,
        request,
        later_requests,
    };
    let demo_mode = if cli.demo_pairing {
        DemoMode::DemoPairing
    } else if cli.demo {
        DemoMode::DemoChats
    } else {
        DemoMode::Live
    };
    let theme_override = cli.light.then_some(ThemeMode::Light);

    let config = AppConfig {
        data_dir,
        cache_dir,
        demo_mode,
        initial_theme: theme_override.unwrap_or(ThemeMode::Dark),
        phone_pair: cli.phone,
    };

    let app = iced::daemon(
        move || {
            #[cfg(all(wa_media_window_debug, debug_assertions, target_os = "linux"))]
            if let Some(clip) = qa_clip.as_deref() {
                return state::media_window_qa::boot(
                    config.clone(),
                    launch.clone(),
                    theme_override,
                    clip,
                );
            }
            AppState::boot_desktop(config.clone(), launch.clone(), theme_override)
        },
        state::desktop::update,
        view,
    );
    theme::UI_FONT_FILES
        .into_iter()
        .fold(app, |app, file| app.font(file))
        .title(|state: &AppState, _window| state.title())
        .subscription(AppState::subscription)
        .theme(|state: &AppState, _window| state.theme())
        .scale_factor(AppState::window_scale)
        .default_font(theme::UI_FONT)
        .antialiasing(true)
        .run()
}
