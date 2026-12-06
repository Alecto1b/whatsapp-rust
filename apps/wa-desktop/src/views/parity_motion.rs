use super::parity::{render_png, sized_demo_state};
use crate::model::{Popup, ThemeMode};
use crate::state::Message;
use crate::state::motion::MotionAction;
use iced::time::{Duration, Instant};

const FRAME: Duration = Duration::from_micros(16_667);
const FRAMES: u32 = 24;

#[expect(
    clippy::disallowed_methods,
    reason = "iced animations run on std instants, and the recording needs one to start from"
)]
fn origin() -> Instant {
    Instant::now()
}

#[test]
#[ignore = "writes 60 fps animation frames to $WA_PARITY_DIR"]
fn render_attach_menu_opening_frames() {
    let Some(dir) = std::env::var_os("WA_PARITY_DIR") else {
        eprintln!("WA_PARITY_DIR is unset, skipping motion frames");
        return;
    };
    let dir = std::path::PathBuf::from(dir).join("attach_menu_open");
    std::fs::create_dir_all(&dir).expect("frame dir");
    let size = (1440, 900);
    let mut state = sized_demo_state("parity_motion_attach", ThemeMode::Dark, true, size);
    let _ = state.update(Message::Motion(MotionAction::SetReduced(false)));
    let start = origin();
    let _ = state.update(Message::Motion(MotionAction::Frame(start)));
    let _ = state.update(Message::TogglePopup(Popup::AttachMenu));
    for index in 0..FRAMES {
        let _ = state.update(Message::Motion(MotionAction::Frame(start + FRAME * index)));
        render_png(&state, size, &dir.join(format!("frame_{index:03}.png"))).expect("render");
    }
}
