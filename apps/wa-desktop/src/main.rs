pub mod backend;
pub mod benchmark;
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
use std::io::{self, Write};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "wa-desktop",
    about = "RAM-efficient pure-Rust WhatsApp Web client"
)]
struct Cli {
    #[arg(long, help = "Launch with populated sample chats for UI/RAM preview")]
    demo: bool,
    #[arg(
        long,
        help = "Print the pinned comparison workload (does not run a benchmark)"
    )]
    benchmark_plan: bool,
    #[arg(
        long,
        hide = true,
        value_names = ["REFERENCE_DEMO", "FRESH_CACHE"],
        num_args = 2,
        conflicts_with_all = [
            "benchmark_plan", "demo", "demo_pairing", "light", "data_dir", "phone",
            "start_hidden", "link",
        ]
    )]
    benchmark_child: Option<Vec<PathBuf>>,
    #[arg(
        long,
        hide = true,
        value_names = ["REFERENCE_DEMO", "FRESH_RUN_DIR"],
        num_args = 2,
        conflicts_with_all = [
            "benchmark_child", "benchmark_plan", "demo", "demo_pairing", "light",
            "data_dir", "phone", "start_hidden", "link",
        ]
    )]
    benchmark_measure: Option<Vec<PathBuf>>,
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
    views::root(state)
}

/// zbus logs every D-Bus call at info, including the tray icon pixels the
/// shell asks for, and iced_winit prints the window icon pixel by pixel, which
/// floods the log and leaves megabytes of formatting buffers behind.
const DEFAULT_LOG_FILTER: &str = "info,zbus=warn,tracing::span=warn,iced_winit=warn";

fn write_benchmark_plan() -> io::Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer_pretty(&mut out, &benchmark::Plan::ZEUS.export())
        .map_err(io::Error::other)?;
    writeln!(out)
}

#[cfg(target_os = "linux")]
fn measure_offline(reference_demo: &std::path::Path, run: &std::path::Path) -> io::Result<()> {
    benchmark::runner::measure_offline(reference_demo, run)
}

#[cfg(not(target_os = "linux"))]
fn measure_offline(_reference_demo: &std::path::Path, _run: &std::path::Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "process sampling requires Linux",
    ))
}

fn main() -> iced::Result {
    let cli = Cli::parse();
    if cli.benchmark_plan {
        if let Err(error) = write_benchmark_plan() {
            let _ = writeln!(
                io::stderr().lock(),
                "Could not write the benchmark plan: {error}"
            );
            std::process::exit(1);
        }
        return Ok(());
    }

    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(DEFAULT_LOG_FILTER))
        .init();

    if let Some(paths) = cli.benchmark_measure {
        let Ok([reference_demo, run]) = <[PathBuf; 2]>::try_from(paths) else {
            unreachable!("clap requires exactly two diagnostic benchmark paths");
        };
        if let Err(error) = measure_offline(&reference_demo, &run) {
            let _ = writeln!(
                io::stderr().lock(),
                "Offline benchmark measurement failed: {error}"
            );
            std::process::exit(1);
        }
        return Ok(());
    }

    if let Some(paths) = cli.benchmark_child {
        let Ok([reference_demo, cache]) = <[PathBuf; 2]>::try_from(paths) else {
            unreachable!("clap requires exactly two benchmark paths");
        };
        return run_ui(move || {
            const FIXTURE_TIME_MS: i64 = 1_704_067_200_000;
            let fixture = AppState::boot_benchmark_core(&reference_demo, &cache, FIXTURE_TIME_MS);
            let mut state = match fixture {
                Ok(state) => state,
                Err(error) => {
                    let _ = writeln!(
                        io::stderr().lock(),
                        "Could not prepare the offline benchmark fixture: {error}"
                    );
                    std::process::exit(1);
                }
            };
            let window = state.open_benchmark_window();
            (state, window)
        });
    }

    let data_dir = cli
        .data_dir
        .unwrap_or_else(|| default_xdg_dir("XDG_DATA_HOME", ".local/share"));
    let cache_dir = default_xdg_dir("XDG_CACHE_HOME", ".cache");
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

    run_ui(move || AppState::boot_desktop(config.clone(), launch.clone(), theme_override))
}

fn run_ui(boot: impl Fn() -> (AppState, iced::Task<state::Message>) + 'static) -> iced::Result {
    let app = iced::daemon(boot, state::desktop::update, view);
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

#[cfg(test)]
mod cli_tests {
    use super::*;

    #[test]
    fn measurement_entry_point_rejects_live_profile_and_other_modes() {
        let args = ["wa-desktop", "--benchmark-measure", "fixture", "fresh"];
        let cli = Cli::try_parse_from(args).unwrap();
        assert_eq!(
            cli.benchmark_measure.unwrap(),
            [PathBuf::from("fixture"), PathBuf::from("fresh")]
        );
        assert!(Cli::try_parse_from(&args[..3]).is_err());
        for conflicting in [
            ["--benchmark-child", "fixture", "cache"].as_slice(),
            &["--benchmark-plan"],
            &["--data-dir=live-profile"],
            &["--demo-pairing"],
            &["https://wa.me/15550001111"],
        ] {
            assert!(
                Cli::try_parse_from(args.into_iter().chain(conflicting.iter().copied())).is_err()
            );
        }
    }

    #[test]
    fn benchmark_child_requires_both_paths_and_rejects_live_or_demo_options() {
        let args = [
            "wa-desktop",
            "--benchmark-child",
            "reference",
            "fresh-cache",
        ];
        let cli = Cli::try_parse_from(args).unwrap();
        assert_eq!(
            cli.benchmark_child.unwrap(),
            [PathBuf::from("reference"), PathBuf::from("fresh-cache")]
        );
        assert!(Cli::try_parse_from(&args[..3]).is_err());
        for conflicting in [
            "--benchmark-plan",
            "--demo",
            "--demo-pairing",
            "--data-dir=live-profile",
            "--phone=15550001111",
            "--start-hidden",
            "--light",
            "https://wa.me/15550001111",
        ] {
            assert!(Cli::try_parse_from(args.into_iter().chain([conflicting])).is_err());
        }
    }
}
