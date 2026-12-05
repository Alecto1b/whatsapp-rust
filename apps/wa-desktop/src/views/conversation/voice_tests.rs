use super::super::test_support::{demo_state, interact};
use super::view;
use crate::backend::playback::PlaybackSpeed;
use crate::backend::playback::fake::{FakeDecoder, engine};
use crate::model::ChatId;
use crate::state::demo_seed::CHAT_RUST_CORE;
use crate::state::playback::PlaybackState;
use crate::state::{AppState, Message};
use std::path::PathBuf;
use std::sync::Arc;

const VOICE: &str = "rc-t-04";
const VOICE_TOTAL: &str = "0:42";

fn with_voice_note(label: &str, playing: bool) -> AppState {
    let mut state = demo_state(label);
    state.set_playback_engine(engine(&FakeDecoder::default()));
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_RUST_CORE)));
    state.playback = Some(PlaybackState {
        message_id: Arc::from(VOICE),
        path: PathBuf::from("/tmp/wa-voice-view.ogg"),
        position_ms: 12_400,
        duration_ms: 42_000,
        speed: PlaybackSpeed::X1,
        playing,
    });
    state
}

#[test]
fn a_playing_note_shows_elapsed_time_and_a_speed_pill_that_cycles() {
    let mut state = with_voice_note("voice_view_playing", true);
    interact(&mut state, view, |ui| {
        assert!(ui.find("0:12").is_ok());
        assert!(ui.find(VOICE_TOTAL).is_err());
        ui.click("1×").expect("speed pill");
    });
    assert_eq!(
        state.playback.as_ref().expect("playback").speed,
        PlaybackSpeed::X1_5
    );
    interact(&mut state, view, |ui| {
        assert!(ui.find("1.5×").is_ok());
    });
}

#[test]
fn a_paused_note_shows_its_total_duration_without_a_speed_pill() {
    let mut state = with_voice_note("voice_view_paused", false);
    interact(&mut state, view, |ui| {
        assert!(ui.find(VOICE_TOTAL).is_ok());
        assert!(ui.find("1×").is_err());
    });
}
