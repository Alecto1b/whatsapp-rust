mod scoped_speed;

use super::super::avatar::{AvatarSubject, avatar};
use super::seek_area::SeekArea;
use super::{format_duration, medium_font};
use crate::model::{MediaAttachment, MediaDownloadState, MediaKind, ThemeMode, UiMessage};
use crate::state::Message;
use crate::state::playback::{NotePlayback, PlaybackRateClaim, PlaybackState, played_bars};
use crate::state::recording::{CaptureAction, VOICE_DRAFT_ID};
use crate::theme::{Icon, WaPalette, icon, layout, palette, styles, typography};
use iced::widget::{button, column, container, row, space, stack, text};
use iced::{Alignment, Color, Element, Length, Padding};
use std::sync::Arc;

pub(super) const BAR_STRIDE: f32 = layout::PTT_BAR_WIDTH + layout::PTT_BAR_GAP;
pub(super) const BAR_COUNT: usize =
    ((layout::PTT_WAVEFORM_WIDTH - layout::PTT_THUMB) / BAR_STRIDE) as usize;
pub(super) const FIRST_BAR_CENTER: f32 =
    (layout::PTT_WAVEFORM_WIDTH - BAR_STRIDE * (BAR_COUNT as f32 - 1.0)) / 2.0;

pub(super) fn note_accent(p: &WaPalette, from_me: bool, note: NotePlayback<'_>) -> Color {
    match (note.played, from_me) {
        (true, _) => p.tick_read,
        (false, false) => p.accent,
        (false, true) => p.text_secondary,
    }
}

pub(super) fn voice_audio_card<'a>(
    mode: ThemeMode,
    msg: &'a UiMessage,
    attachment: &'a MediaAttachment,
    note: NotePlayback<'a>,
) -> Element<'a, Message> {
    let p = palette(mode);
    let playback = note.active;
    let playing = playback.is_some_and(|playback| playback.playing);
    let accent = note_accent(p, msg.from_me, note);
    let total = format_duration(attachment.duration_secs.unwrap_or(0));
    let label = match playback {
        Some(playback) if playback.playing => {
            format_duration(u32::try_from(playback.position_ms / 1_000).unwrap_or(u32::MAX))
        }
        _ => total,
    };
    let (position_ms, duration_ms) = playback.map_or_else(
        || {
            let duration_secs = attachment.duration_secs.unwrap_or(0);
            (note.resume_ms, u64::from(duration_secs) * 1_000)
        },
        |playback| (playback.position_ms, playback.duration_ms),
    );
    let played = played_bars(position_ms, duration_ms, BAR_COUNT);

    let player = row![
        play_button(mode, msg, attachment, playing),
        column![
            note_waveform(mode, msg, attachment, played, accent),
            text(label)
                .size(typography::BUBBLE_TIME)
                .color(p.text_secondary),
        ]
        .padding(
            Padding::ZERO
                .left(layout::PTT_WAVEFORM_MARGIN_START)
                .right(layout::PTT_WAVEFORM_MARGIN_END)
        ),
    ]
    .spacing(layout::PTT_PLAY_MARGIN)
    .align_y(Alignment::Center);

    let slot = match (playback, note.rate_claim) {
        (Some(playback), Some(claim)) if playback.playing => speed_pill(mode, playback, claim),
        _ => avatar_with_badge(mode, msg.from_me, attachment.kind, accent),
    };
    let body = if msg.from_me {
        row![slot, player]
    } else {
        row![player, slot]
    };

    container(
        body.spacing(layout::PTT_AVATAR_GAP)
            .align_y(Alignment::Center),
    )
    .into()
}

fn play_button<'a>(
    mode: ThemeMode,
    msg: &'a UiMessage,
    attachment: &'a MediaAttachment,
    playing: bool,
) -> Element<'a, Message> {
    let p = palette(mode);
    let is_ready = matches!(attachment.download_state, MediaDownloadState::Ready)
        || attachment.local_path.is_some();
    let (glyph, action) = match (playing, is_ready) {
        (true, _) => (Icon::Pause, Message::TogglePlayback(msg.id.clone())),
        (false, true) => (Icon::Play, Message::TogglePlayback(msg.id.clone())),
        (false, false) => (Icon::Download, Message::DownloadMedia(msg.id.clone())),
    };
    let color = if msg.from_me {
        p.text_primary
    } else {
        p.accent
    };
    button(
        container(icon(glyph, 16.0, color))
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::Fixed(layout::PTT_PLAY_BUTTON))
    .height(Length::Fixed(layout::PTT_PLAY_BUTTON))
    .padding(0)
    .style(styles::icon_button(mode))
    .on_press(action)
    .into()
}

/// Seekable only once downloaded, so the cursor never offers a seek that would be ignored.
fn note_waveform<'a>(
    mode: ThemeMode,
    msg: &'a UiMessage,
    attachment: &'a MediaAttachment,
    played: usize,
    thumb_color: Color,
) -> Element<'a, Message> {
    let wave = waveform(
        mode,
        &attachment.waveform,
        msg.id.as_ref(),
        played,
        thumb_color,
    );
    if attachment.local_path.is_none() {
        return wave;
    }
    SeekArea::new(wave, |x| {
        Message::SeekVoiceNote(msg.id.clone(), seek_fraction(x))
    })
    .into()
}

/// The waveform of a paused recording, filled as far as its preview has played.
/// Pressing or dragging on it moves the playhead.
pub(in crate::views) fn draft_waveform<'a>(
    mode: ThemeMode,
    raw: &[u8],
    playback: Option<&PlaybackState>,
) -> Element<'a, Message> {
    let played = playback.map_or(0, |playback| {
        played_bars(playback.position_ms, playback.duration_ms, BAR_COUNT)
    });
    let wave = waveform(
        mode,
        raw,
        VOICE_DRAFT_ID,
        played,
        palette(mode).text_secondary,
    );
    SeekArea::new(wave, |x| {
        Message::Capture(CaptureAction::SeekDraft(seek_fraction(x)))
    })
    .into()
}

/// The fraction whose played bars put the thumb on the bar under `x`.
pub(super) fn seek_fraction(x: f32) -> f32 {
    ((x - FIRST_BAR_CENTER + BAR_STRIDE / 2.0) / (BAR_STRIDE * BAR_COUNT as f32)).clamp(0.0, 1.0)
}

fn waveform<'a>(
    mode: ThemeMode,
    raw: &[u8],
    seed_key: &str,
    played: usize,
    thumb_color: Color,
) -> Element<'a, Message> {
    let p = palette(mode);
    let bars = waveform_samples(raw, seed_key)
        .into_iter()
        .enumerate()
        .fold(row![].spacing(layout::PTT_BAR_GAP), |bars, (idx, level)| {
            let height = layout::PTT_BAR_WIDTH
                + f32::from(level) / 100.0 * (layout::PTT_WAVEFORM_HEIGHT - layout::PTT_BAR_WIDTH);
            let color = if idx < played {
                p.ptt_wave_played
            } else {
                p.ptt_wave_unplayed
            };
            bars.push(dot(layout::PTT_BAR_WIDTH, height, color))
        })
        .align_y(Alignment::Center)
        .padding(Padding::ZERO.left(FIRST_BAR_CENTER - layout::PTT_BAR_WIDTH / 2.0));
    let thumb_center = FIRST_BAR_CENTER + BAR_STRIDE * played.min(BAR_COUNT - 1) as f32;
    let thumb = row![
        space().width(Length::Fixed(thumb_center - layout::PTT_THUMB / 2.0)),
        dot(layout::PTT_THUMB, layout::PTT_THUMB, thumb_color),
    ];
    stack![
        container(bars).center_y(Length::Fill),
        container(thumb).center_y(Length::Fill),
    ]
    .width(Length::Fixed(layout::PTT_WAVEFORM_WIDTH))
    .height(Length::Fixed(layout::PTT_WAVEFORM_HEIGHT))
    .into()
}

fn dot<'a>(width: f32, height: f32, color: Color) -> Element<'a, Message> {
    container(space())
        .width(Length::Fixed(width))
        .height(Length::Fixed(height))
        .style(styles::ptt_dot(color))
        .into()
}

fn speed_pill<'a>(
    mode: ThemeMode,
    playback: &PlaybackState,
    claim: &Arc<PlaybackRateClaim>,
) -> Element<'a, Message> {
    let pill = button(
        text(playback.speed.label())
            .size(layout::PTT_SPEED_PILL_TEXT)
            .font(medium_font())
            .center(),
    )
    .width(Length::Fixed(layout::PTT_SPEED_PILL_MIN_WIDTH))
    .padding(Padding::from([2.0, 5.0]))
    .style(styles::ptt_speed_pill(mode))
    .on_press(Message::CyclePlaybackSpeed(Arc::clone(claim)));
    container(scoped_speed::scope(claim, pill.into()))
        .center_x(Length::Fixed(layout::PTT_AVATAR))
        .center_y(Length::Fixed(layout::PTT_AVATAR))
        .into()
}

fn avatar_with_badge<'a>(
    mode: ThemeMode,
    from_me: bool,
    kind: MediaKind,
    color: Color,
) -> Element<'a, Message> {
    let p = palette(mode);
    let glyph = if kind == MediaKind::VoiceNote {
        Icon::Mic
    } else {
        Icon::Audio
    };
    let surface = if from_me {
        p.bubble_outgoing
    } else {
        p.bubble_incoming
    };
    let badge = container(icon(glyph, layout::PTT_BADGE_ICON, color))
        .center_x(Length::Fixed(layout::PTT_BADGE))
        .center_y(Length::Fixed(layout::PTT_BADGE))
        .style(styles::ptt_dot(surface));
    let anchor = if from_me {
        Alignment::End
    } else {
        Alignment::Start
    };
    stack![
        avatar(mode, AvatarSubject::Person, None, layout::PTT_AVATAR),
        container(badge)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(anchor)
            .align_y(Alignment::End),
    ]
    .width(Length::Fixed(layout::PTT_AVATAR))
    .height(Length::Fixed(layout::PTT_AVATAR))
    .into()
}

fn waveform_samples(raw: &[u8], seed_key: &str) -> Vec<u8> {
    if !raw.is_empty() {
        return (0..BAR_COUNT)
            .map(|i| raw[(i * raw.len()) / BAR_COUNT].min(100))
            .collect();
    }
    let hash = seed_key
        .as_bytes()
        .iter()
        .fold(2_166_136_261_u32, |hash, byte| {
            (hash ^ u32::from(*byte)).wrapping_mul(16_777_619)
        });
    (0..BAR_COUNT)
        .map(|i| {
            let mixed = hash.wrapping_add((i as u32).wrapping_mul(265_443_576));
            16 + ((mixed ^ (mixed >> 13)) % 82) as u8
        })
        .collect()
}
