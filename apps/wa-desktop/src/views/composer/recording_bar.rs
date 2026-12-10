use super::super::overlays::round_action;
use super::{BUTTON_SIZE, composer_button};
use crate::model::ThemeMode;
use crate::state::recording::{CaptureAction, VoiceState};
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, palette, radius, spacing, typography};
use iced::border;
use iced::widget::{container, row, space, text};
use iced::{Alignment, Background, Element, Length};

const DOT_SIZE: f32 = 10.0;

/// Replaces the input while the open chat has a voice note in progress.
pub fn view(state: &AppState) -> Option<Element<'_, Message>> {
    let mode = state.theme_mode;
    match &state.voice {
        VoiceState::Idle | VoiceState::Starting { .. } => None,
        VoiceState::Recording { chat_id, .. } => (state.active_chat_id.as_ref() == Some(chat_id))
            .then(|| recording(mode, state.voice_elapsed_secs().unwrap_or_default())),
        VoiceState::Encoding { chat_id } => {
            (state.active_chat_id.as_ref() == Some(chat_id)).then(|| encoding(mode))
        }
    }
}

fn elapsed_label(secs: u64) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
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
    row![
        composer_button(
            mode,
            Icon::Trash,
            false,
            Message::Capture(CaptureAction::CancelVoice),
        ),
        space::horizontal(),
        dot,
        text(elapsed_label(elapsed_secs))
            .size(typography::CONV_HEADER_TITLE)
            .color(p.text_primary),
        space::horizontal(),
        round_action(
            mode,
            Icon::Send,
            Some(Message::Capture(CaptureAction::SendVoice)),
        ),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center)
    .height(Length::Fixed(BUTTON_SIZE))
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
