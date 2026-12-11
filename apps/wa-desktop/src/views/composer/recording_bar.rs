use super::super::conversation::draft_waveform;
use super::super::overlays::round_action;
use super::{BUTTON_SIZE, composer_button};
use crate::backend::api::VoiceClip;
use crate::model::ThemeMode;
use crate::state::playback::PlaybackState;
use crate::state::recording::{CaptureAction, VOICE_DRAFT_ID, VoiceState};
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, palette, radius, spacing, styles, typography};
use iced::border;
use iced::widget::{button, container, row, space, text, tooltip};
use iced::{Alignment, Background, Element, Length, Padding};

const DOT_SIZE: f32 = 10.0;

/// Replaces the input while the open chat has a voice note in progress.
pub fn view(state: &AppState) -> Option<Element<'_, Message>> {
    let mode = state.theme_mode;
    let here = |chat_id| state.active_chat_id.as_ref() == Some(chat_id);
    let elapsed = state.voice_elapsed_secs().unwrap_or_default();
    match &state.voice {
        VoiceState::Idle | VoiceState::Starting { .. } => None,
        VoiceState::Recording { chat_id, .. } => here(chat_id).then(|| recording(mode, elapsed)),
        VoiceState::Pausing { ticket, .. } => here(&ticket.chat_id).then(|| pausing(mode, elapsed)),
        VoiceState::Paused { chat_id, draft, .. } => {
            here(chat_id).then(|| paused(mode, draft, state.playback_of(VOICE_DRAFT_ID)))
        }
        VoiceState::Encoding { chat_id } => here(chat_id).then(|| encoding(mode)),
    }
}

fn elapsed_label(secs: u64) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

fn capture(action: CaptureAction) -> Message {
    Message::Capture(action)
}

fn recording<'a>(mode: ThemeMode, elapsed_secs: u64) -> Element<'a, Message> {
    let p = palette(mode);
    let dot = container(space())
        .width(Length::Fixed(DOT_SIZE))
        .height(Length::Fixed(DOT_SIZE))
        .style(move |_theme| container::Style {
            background: Some(Background::Color(p.danger)),
            border: border::rounded(radius::PILL),
            ..Default::default()
        });
    bar(
        mode,
        row![
            space::horizontal(),
            dot,
            time(mode, elapsed_secs),
            space::horizontal()
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center)
        .into(),
        pause_resume(mode, true, Some(capture(CaptureAction::PauseVoice))),
        Some(capture(CaptureAction::SendVoice)),
    )
}

fn pausing<'a>(mode: ThemeMode, elapsed_secs: u64) -> Element<'a, Message> {
    bar(
        mode,
        row![
            space::horizontal(),
            time(mode, elapsed_secs),
            space::horizontal()
        ]
        .into(),
        pause_resume(mode, false, None),
        None,
    )
}

fn paused<'a>(
    mode: ThemeMode,
    draft: &'a VoiceClip,
    playback: Option<&'a PlaybackState>,
) -> Element<'a, Message> {
    let p = palette(mode);
    let playing = playback.is_some_and(|playback| playback.playing);
    let shown_secs = match playback {
        Some(playback) if playback.position_ms > 0 => playback.position_ms / 1_000,
        _ => u64::from(draft.duration_secs),
    };
    let (glyph, tip) = if playing {
        (Icon::Pause, "Pause")
    } else {
        (Icon::Play, "Play")
    };
    let play = with_tip(
        mode,
        button(
            container(icon(glyph, 20.0, p.text_secondary))
                .center_x(Length::Fill)
                .center_y(Length::Fill),
        )
        .width(Length::Fixed(BUTTON_SIZE))
        .height(Length::Fixed(BUTTON_SIZE))
        .padding(0)
        .style(styles::icon_button(mode))
        .on_press(capture(CaptureAction::ToggleDraftPlayback)),
        tip,
    );
    let player = row![
        play,
        draft_waveform(mode, &draft.waveform, playback),
        time(mode, shown_secs),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center);
    bar(
        mode,
        container(player).center_x(Length::Fill).into(),
        pause_resume(mode, false, Some(capture(CaptureAction::ResumeVoice))),
        Some(capture(CaptureAction::SendVoice)),
    )
}

/// WA Web's recorder: delete, the recording or its preview, pause or resume, send.
fn bar<'a>(
    mode: ThemeMode,
    middle: Element<'a, Message>,
    pause_resume: Element<'a, Message>,
    send: Option<Message>,
) -> Element<'a, Message> {
    row![
        with_tip(
            mode,
            composer_button(
                mode,
                Icon::Trash,
                false,
                capture(CaptureAction::CancelVoice)
            ),
            "Delete",
        ),
        container(middle).width(Length::Fill),
        pause_resume,
        with_tip(mode, round_action(mode, Icon::Send, send), "Send"),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center)
    .height(Length::Fixed(BUTTON_SIZE))
    .into()
}

fn pause_resume<'a>(
    mode: ThemeMode,
    recording: bool,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let p = palette(mode);
    let (glyph, tip) = if recording {
        (Icon::Pause, "Pause recording")
    } else {
        (Icon::Mic, "Resume recording")
    };
    let tint = if on_press.is_some() {
        p.danger
    } else {
        p.text_disabled
    };
    with_tip(
        mode,
        button(
            container(icon(glyph, 24.0, tint))
                .center_x(Length::Fill)
                .center_y(Length::Fill),
        )
        .width(Length::Fixed(BUTTON_SIZE))
        .height(Length::Fixed(BUTTON_SIZE))
        .padding(0)
        .style(styles::icon_button(mode))
        .on_press_maybe(on_press),
        tip,
    )
}

fn time<'a>(mode: ThemeMode, secs: u64) -> Element<'a, Message> {
    text(elapsed_label(secs))
        .size(typography::CONV_HEADER_TITLE)
        .color(palette(mode).text_primary)
        .into()
}

fn with_tip<'a>(
    mode: ThemeMode,
    content: impl Into<Element<'a, Message>>,
    tip: &'a str,
) -> Element<'a, Message> {
    let p = palette(mode);
    tooltip(
        content,
        container(text(tip).size(typography::CHAT_TIME).color(p.text_primary))
            .padding(Padding::from([spacing::XS, spacing::SM]))
            .style(styles::context_menu(mode)),
        tooltip::Position::Top,
    )
    .gap(8.0)
    .into()
}

fn encoding<'a>(mode: ThemeMode) -> Element<'a, Message> {
    let p = palette(mode);
    row![
        space::horizontal(),
        icon(Icon::Clock, 16.0, p.text_secondary),
        text("Preparing voice message...")
            .size(typography::CHAT_PREVIEW)
            .color(p.text_secondary),
        space::horizontal(),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center)
    .height(Length::Fixed(BUTTON_SIZE))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_time_reads_as_minutes_and_padded_seconds() {
        assert_eq!(elapsed_label(7), "0:07");
        assert_eq!(elapsed_label(125), "2:05");
    }
}
