use super::super::test_support::{demo_state, interact};
use super::view;
use super::voice::{BAR_COUNT, BAR_STRIDE, FIRST_BAR_CENTER, note_accent, seek_fraction};
use crate::backend::playback::PlaybackSpeed;
use crate::backend::playback::fake::{FakeDecoder, engine};
use crate::model::{
    ChatId, Confirmation, MediaDownloadState, MessageContent, Popup, ThemeMode, UiMessage,
};
use crate::state::demo_seed::CHAT_RUST_CORE;
use crate::state::playback::{NotePlayback, PlaybackState, played_bars};
use crate::state::selection::SelectionAction;
use crate::state::{AppState, Message};
use crate::theme::{layout, palette};
use iced::{Event, Point, mouse};
use iced_test::Simulator;
use std::path::PathBuf;
use std::sync::Arc;

const VOICE: &str = "rc-t-04";
const VOICE_TOTAL: &str = "0:42";

fn with_voice_note_on_screen(label: &str) -> AppState {
    let mut state = demo_state(label);
    state.set_playback_engine(engine(&FakeDecoder::default()));
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_RUST_CORE)));
    // The demo thread is dated from the clock, so shortly after midnight a day separator
    // pushes the note out of view. Keeping it last keeps it on screen at any hour.
    let index = state
        .messages
        .iter()
        .position(|msg| msg.id.as_ref() == VOICE)
        .expect("voice note");
    let note = state.messages.remove(index);
    let latest = state
        .messages
        .last()
        .map_or(note.timestamp, |msg| msg.timestamp);
    state.messages.push(UiMessage {
        timestamp: latest,
        ..note
    });
    state
}

fn with_voice_note(label: &str, playing: bool) -> AppState {
    let mut state = with_voice_note_on_screen(label);
    if playing {
        let note = state
            .messages
            .iter_mut()
            .find(|message| message.id.as_ref() == VOICE)
            .expect("voice note");
        let MessageContent::Media { attachment, .. } = &mut note.content else {
            panic!("expected voice note");
        };
        attachment.local_path = Some(PathBuf::from("synthetic-voice-view.ogg"));
        attachment.download_state = MediaDownloadState::Ready;
        let _ = state.update(Message::TogglePlayback(Arc::from(VOICE)));
        state.playback.as_mut().expect("playback").position_ms = 12_400;
        return state;
    }
    state.playback = Some(PlaybackState {
        message_id: Arc::from(VOICE),
        chat_id: ChatId::from(CHAT_RUST_CORE),
        from_me: false,
        path: PathBuf::from("/tmp/wa-voice-view.ogg"),
        position_ms: 12_400,
        duration_ms: 42_000,
        speed: PlaybackSpeed::X1,
        playing: false,
        ordinary_voice: true,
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
fn speed_pill_actions_collected_before_visibility_changes_are_ignored() {
    let mut state = with_voice_note("voice_view_old_rate_action", true);
    for (hide, restore) in [
        (
            Message::WindowFocusChanged(false),
            Message::WindowFocusChanged(true),
        ),
        (
            Message::RequestConfirm(Confirmation::Logout),
            Message::CancelConfirm,
        ),
    ] {
        let old = {
            let mut ui =
                Simulator::with_size(iced::Settings::default(), (1200.0, 800.0), view(&state));
            ui.click("1×").expect("old speed pill");
            let mut messages = ui
                .into_messages()
                .filter(|message| matches!(message, Message::CyclePlaybackSpeed(_)));
            let old = messages.next().expect("one rendered action");
            assert!(messages.next().is_none());
            old
        };
        let _ = state.update(hide);
        assert!(state.note_playback(VOICE).rate_claim.is_none());
        let _ = state.update(restore);
        let _ = state.update(old);
        assert_eq!(state.playback.as_ref().unwrap().speed, PlaybackSpeed::X1);
    }

    interact(&mut state, view, |ui| {
        ui.click("1×").expect("fresh speed pill");
    });
    assert_eq!(state.playback.as_ref().unwrap().speed, PlaybackSpeed::X1_5);
}

fn active_voice_card(state: &AppState) -> iced::Element<'_, Message> {
    let row = state
        .messages
        .iter()
        .find(|m| m.id.as_ref() == VOICE)
        .expect("synthetic note");
    let MessageContent::Media { attachment, .. } = &row.content else {
        panic!("expected voice note");
    };
    super::voice::voice_audio_card(ThemeMode::Dark, row, attachment, state.note_playback(VOICE))
}

fn held_speed_click(rotate: bool) {
    use iced_test::Selector;
    use iced_test::core::clipboard;
    use iced_test::core::renderer::Headless;
    use iced_test::core::widget::{Operation, operation};
    use iced_test::futures::futures::executor::block_on;
    use iced_test::runtime::{UserInterface, user_interface::Cache};

    let label = if rotate {
        "speed_hold_seek"
    } else {
        "speed_hold_same"
    };
    let mut state = with_voice_note(label, true);
    let settings = iced::Settings::default();
    let mut renderer = block_on(<iced::Renderer as Headless>::new(
        settings.default_font,
        settings.default_text_size,
        Some("tiny-skia"),
    ))
    .expect("software renderer");
    let bounds = iced::Size::new(500.0, 96.0);
    let mut ui = UserInterface::build(
        active_voice_card(&state),
        bounds,
        Cache::new(),
        &mut renderer,
    );
    let mut find = Selector::find("1×");
    ui.operate(&renderer, &mut operation::black_box(&mut find));
    let operation::Outcome::Some(Some(label)) = find.finish() else {
        panic!("speed label not rendered");
    };
    let center = label.visible_bounds().expect("visible speed pill").center();
    let cursor = mouse::Cursor::Available(center);
    let down = || Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    let up = || Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
    let mut messages = Vec::new();
    let (_, statuses) = ui.update(
        &[down()],
        cursor,
        &mut renderer,
        &mut clipboard::Null,
        &mut messages,
    );
    assert_eq!(statuses, [iced::event::Status::Captured]);
    assert!(messages.is_empty());
    let cache = ui.into_cache();

    let original = Arc::clone(state.note_playback(VOICE).rate_claim.expect("first lease"));
    if rotate {
        // A fake seek restarts this same local note, without removing its speed pill.
        let _ = state.update(Message::SeekVoiceNote(Arc::from(VOICE), 0.5));
    }
    let current = state
        .note_playback(VOICE)
        .rate_claim
        .expect("current lease");
    assert_eq!(Arc::ptr_eq(&original, current), !rotate);

    let mut ui = UserInterface::build(active_voice_card(&state), bounds, cache, &mut renderer);
    let _ = ui.update(
        &[up()],
        cursor,
        &mut renderer,
        &mut clipboard::Null,
        &mut messages,
    );
    let is_current = |batch: &[Message]| matches!(batch, [Message::CyclePlaybackSpeed(claim)] if Arc::ptr_eq(claim, current));
    if rotate {
        assert!(
            messages.is_empty(),
            "release alone cannot act on the new lease"
        );
    } else {
        assert!(
            is_current(&messages),
            "ordinary rebuild must preserve a valid click"
        );
    }
    messages.clear();
    let _ = ui.update(
        &[down(), up()],
        cursor,
        &mut renderer,
        &mut clipboard::Null,
        &mut messages,
    );
    assert!(
        is_current(&messages),
        "a fresh click must emit the current lease exactly once"
    );
}

#[test]
fn speed_pill_keeps_a_held_click_across_an_ordinary_rebuild() {
    held_speed_click(false);
}

#[test]
fn speed_pill_cancels_a_held_click_when_the_same_note_restarts() {
    held_speed_click(true);
}

#[test]
fn a_note_that_was_played_keeps_the_content_read_accent_while_idle() {
    let p = palette(ThemeMode::Dark);
    let idle_played = NotePlayback {
        active: None,
        rate_claim: None,
        played: true,
        resume_ms: 0,
    };
    let unplayed = NotePlayback {
        active: None,
        rate_claim: None,
        played: false,
        resume_ms: 0,
    };

    assert_eq!(note_accent(p, false, idle_played), p.tick_read);
    assert_eq!(note_accent(p, true, idle_played), p.tick_read);
    assert_eq!(note_accent(p, false, unplayed), p.accent);
    assert_eq!(note_accent(p, true, unplayed), p.text_secondary);
}

fn with_received_or_sent_note(label: &str, from_me: bool, downloaded: bool) -> AppState {
    let mut state = with_voice_note_on_screen(label);
    let note = state
        .messages
        .iter_mut()
        .find(|m| m.id.as_ref() == VOICE)
        .expect("voice note");
    note.from_me = from_me;
    let MessageContent::Media { attachment, .. } = &mut note.content else {
        panic!("expected a voice note");
    };
    attachment.local_path = downloaded.then(|| PathBuf::from("/tmp/wa-voice-view.ogg"));
    state
}

/// The point on a bar of the waveform, which sits right above the note's duration.
fn on_bar(ui: &mut Simulator<'_, Message>, bar: usize) -> Point {
    let label = ui
        .find(VOICE_TOTAL)
        .expect("duration label")
        .visible_bounds()
        .expect("voice note on screen");
    Point::new(
        label.x + FIRST_BAR_CENTER + BAR_STRIDE * bar as f32,
        label.y - layout::PTT_WAVEFORM_HEIGHT / 2.0,
    )
}

fn click_on_bar(state: &mut AppState, bar: usize, button: mouse::Button) {
    interact(state, view, |ui| {
        let at = on_bar(ui, bar);
        ui.point_at(at);
        let _ = ui.simulate([
            Event::Mouse(mouse::Event::ButtonPressed(button)),
            Event::Mouse(mouse::Event::ButtonReleased(button)),
        ]);
    });
}

fn resume_bar(state: &AppState) -> usize {
    played_bars(state.note_playback(VOICE).resume_ms, 42_000, BAR_COUNT)
}

#[test]
fn clicking_the_waveform_of_a_sent_or_received_note_picks_where_play_starts() {
    for from_me in [false, true] {
        let mut state = with_received_or_sent_note("voice_view_seek", from_me, true);

        click_on_bar(&mut state, 30, mouse::Button::Left);

        assert_eq!(resume_bar(&state), 30, "from_me: {from_me}");
        assert!(state.playback.is_none());
    }
}

#[test]
fn dragging_along_the_waveform_seeks_to_where_it_is_released() {
    let mut state = with_received_or_sent_note("voice_view_drag", false, true);

    interact(&mut state, view, |ui| {
        let from = on_bar(ui, 5);
        let to = on_bar(ui, 20);
        ui.point_at(from);
        let _ = ui.simulate([Event::Mouse(mouse::Event::ButtonPressed(
            mouse::Button::Left,
        ))]);
        ui.point_at(to);
        let _ = ui.simulate([
            Event::Mouse(mouse::Event::CursorMoved { position: to }),
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        ]);
    });

    assert_eq!(resume_bar(&state), 20);
}

#[test]
fn the_waveform_of_a_note_that_is_not_downloaded_does_not_seek() {
    let mut state = with_received_or_sent_note("voice_view_remote", false, false);

    click_on_bar(&mut state, 30, mouse::Button::Left);

    assert_eq!(resume_bar(&state), 0);
    assert!(state.playback.is_none());
}

#[test]
fn in_selection_mode_a_click_on_the_waveform_selects_the_note_and_does_not_seek() {
    let mut state = with_received_or_sent_note("voice_view_selection", false, true);
    let _ = state.update(Message::Selection(SelectionAction::Start(None)));

    click_on_bar(&mut state, 30, mouse::Button::Left);

    assert_eq!(state.selected_messages().len(), 1);
    assert_eq!(resume_bar(&state), 0);
}

#[test]
fn right_clicking_the_waveform_opens_the_message_menu() {
    let mut state = with_received_or_sent_note("voice_view_menu", false, true);

    click_on_bar(&mut state, 30, mouse::Button::Right);

    assert_eq!(state.popup, Popup::MessageMenu(Arc::from(VOICE)));
    assert_eq!(resume_bar(&state), 0);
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
