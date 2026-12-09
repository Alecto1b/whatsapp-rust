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

#[test]
#[ignore = "writes the quote jump flash at 60 fps to $WA_PARITY_DIR"]
fn render_quote_jump_flash_frames() {
    use crate::state::quote_jump::{QuoteJumpAction, TimelineGeometry};
    use iced::{Point, Rectangle, Size};

    let Some(dir) = std::env::var_os("WA_PARITY_DIR") else {
        eprintln!("WA_PARITY_DIR is unset, skipping motion frames");
        return;
    };
    let dir = std::path::PathBuf::from(dir).join("quote_jump_flash");
    std::fs::create_dir_all(&dir).expect("frame dir");
    let size = (1440, 900);
    let mut state = sized_demo_state("parity_motion_quote", ThemeMode::Dark, true, size);
    let _ = state.update(Message::Motion(MotionAction::SetReduced(false)));
    let target = state
        .messages
        .iter()
        .find_map(|msg| msg.quoted.as_ref().map(|quoted| quoted.message_id.clone()))
        .expect("a reply in the demo chat");
    let _ = state.update(Message::QuoteJump(QuoteJumpAction::Start(target)));
    let area = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
    let ticket = state
        .quote_measure_ticket_for_test()
        .expect("quote layout measurement dispatched");
    let _ = state.update(Message::QuoteJump(QuoteJumpAction::Measured {
        ticket,
        row: Some(Rectangle::new(
            Point::new(0.0, 200.0),
            Size::new(800.0, 60.0),
        )),
        timeline: Some(TimelineGeometry {
            viewport: area,
            content: area,
            from_top: 0.0,
        }),
    }));
    let start = origin();
    let slide_frames = 25;
    for index in 0..slide_frames {
        let _ = state.update(Message::QuoteJump(QuoteJumpAction::Frame(
            start + FRAME * index,
        )));
    }
    for index in 0..36 {
        let at = start + FRAME * (slide_frames + index);
        let _ = state.update(Message::QuoteJump(QuoteJumpAction::Frame(at)));
        render_png(&state, size, &dir.join(format!("frame_{index:03}.png"))).expect("render");
    }
}
