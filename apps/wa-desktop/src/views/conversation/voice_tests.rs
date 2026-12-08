use super::super::test_support::{demo_state, interact};
use super::view;
use super::voice::note_accent;
use crate::backend::playback::PlaybackSpeed;
use crate::backend::playback::fake::{FakeDecoder, engine};
use crate::model::{ChatId, ThemeMode, UiMessage};
use crate::state::demo_seed::CHAT_RUST_CORE;
use crate::state::pins::Pins;
use crate::state::playback::{NotePlayback, PlaybackState};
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
    // The demo thread is dated from the clock, so shortly after midnight a day separator
    // pushes the note out of view. Keeping it last keeps it on screen at any hour.
    if let Some(index) = state
        .messages
        .iter()
        .position(|msg| msg.id.as_ref() == VOICE)
    {
        let note = state.messages.remove(index);
        let latest = state
            .messages
            .last()
            .map_or(note.timestamp, |msg| msg.timestamp);
        state.messages.push(UiMessage {
            timestamp: latest,
            ..note
        });
    }
    // The demo chat's pinned banner would push the note out of the test viewport.
    state.pins = Pins::default();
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
