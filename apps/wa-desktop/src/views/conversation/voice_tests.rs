use super::super::test_support::{demo_state, interact};
use super::view;
use super::voice::{BAR_COUNT, BAR_STRIDE, FIRST_BAR_CENTER, note_accent, seek_fraction};
use crate::backend::playback::PlaybackSpeed;
use crate::backend::playback::fake::{FakeDecoder, engine};
use crate::model::{ChatId, ThemeMode};
use crate::state::demo_seed::CHAT_RUST_CORE;
use crate::state::playback::{NotePlayback, PlaybackState, played_bars};
use crate::state::{AppState, Message};
use crate::theme::palette;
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
        chat_id: ChatId::from(CHAT_RUST_CORE),
        from_me: false,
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
fn a_note_that_was_played_keeps_the_content_read_accent_while_idle() {
    let p = palette(ThemeMode::Dark);
    let idle_played = NotePlayback {
        active: None,
        played: true,
    };
    let unplayed = NotePlayback {
        active: None,
        played: false,
    };

    assert_eq!(note_accent(p, false, idle_played), p.tick_read);
    assert_eq!(note_accent(p, true, idle_played), p.tick_read);
    assert_eq!(note_accent(p, false, unplayed), p.accent);
    assert_eq!(note_accent(p, true, unplayed), p.text_secondary);
}

#[test]
fn pressing_on_a_bar_of_the_draft_waveform_moves_the_thumb_onto_that_bar() {
    const DURATION_MS: u64 = 42_000;
    let played_at = |x: f32| {
        let position_ms = (DURATION_MS as f32 * seek_fraction(x)).round() as u64;
        played_bars(position_ms, DURATION_MS, BAR_COUNT)
    };

    for bar in [0, 1, BAR_COUNT / 2, BAR_COUNT - 1] {
        assert_eq!(played_at(FIRST_BAR_CENTER + BAR_STRIDE * bar as f32), bar);
    }
    assert_eq!(seek_fraction(0.0), 0.0);
    assert_eq!(seek_fraction(-20.0), 0.0);
    assert_eq!(seek_fraction(10_000.0), 1.0);
}
