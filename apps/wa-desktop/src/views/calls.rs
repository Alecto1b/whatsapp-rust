//! Voice call card, header call button and call history.

use super::avatar::{AvatarSubject, avatar};
use super::{FONT_BOLD, FONT_MEDIUM};
use crate::backend::calls::{CallDirection, CallLogEntry, CallOutcome};
use crate::model::{ChatId, ChatSummary, ThemeMode};
use crate::state::Message;
use crate::state::calls::{CallInfo, CallState, CallsMessage, CallsMode, CallsModel, can_call};
use crate::theme::{Icon, icon, layout, palette, radius, spacing, styles, typography};
use crate::timefmt;
use iced::alignment::{Horizontal, Vertical};
use iced::widget::{button, column, container, opaque, row, scrollable, space, text};
use iced::{Alignment, Background, Color, Element, Length, Theme, border};
use std::path::Path;

const CARD_WIDTH: f32 = 340.0;
const ACTION_WIDTH: f32 = 96.0;

#[derive(Debug, Clone, Copy)]
pub(super) enum ActionTone {
    Accept,
    Danger,
    Neutral,
}

struct Peer<'a> {
    name: String,
    photo: Option<&'a Path>,
    subject: AvatarSubject,
}

fn peer<'a>(chats: &'a [ChatSummary], id: &ChatId, name_hint: Option<&str>) -> Peer<'a> {
    let chat = chats.iter().find(|chat| &chat.id == id);
    let phone = || {
        id.as_str()
            .strip_suffix("@s.whatsapp.net")
            .map(|digits| format!("+{digits}"))
    };
    Peer {
        name: chat
            .map(|chat| chat.title.to_string())
            .or_else(|| name_hint.map(str::to_string))
            .or_else(phone)
            .unwrap_or_else(|| "Unknown caller".to_string()),
        photo: chat.and_then(|chat| chat.avatar_path.as_deref()),
        subject: AvatarSubject::of_chat(id.is_group()),
    }
}

pub fn duration_label(secs: u32) -> String {
    let (hours, minutes, seconds) = (secs / 3_600, secs / 60 % 60, secs % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

fn outcome_label(direction: CallDirection, outcome: CallOutcome) -> &'static str {
    match outcome {
        CallOutcome::Answered => match direction {
            CallDirection::Incoming => "Incoming",
            CallDirection::Outgoing => "Outgoing",
        },
        CallOutcome::Missed => "Missed",
        CallOutcome::Declined => "Declined",
        CallOutcome::Cancelled => "Cancelled",
        CallOutcome::NoAnswer => "No answer",
        CallOutcome::Failed => "Call failed",
        CallOutcome::AnsweredElsewhere => "Answered on another device",
        CallOutcome::DeclinedElsewhere => "Declined on another device",
    }
}

fn status_line(model: &CallsModel) -> String {
    match model.state() {
        CallState::Idle => String::new(),
        CallState::Incoming(info) => match (info.group, info.video) {
            (true, _) => "Incoming group call".to_string(),
            (false, true) => "Incoming video call".to_string(),
            (false, false) => "Incoming voice call".to_string(),
        },
        CallState::Dialing { peer_ringing, .. } => if *peer_ringing {
            "Ringing..."
        } else {
            "Calling..."
        }
        .to_string(),
        CallState::Answering { .. } => "Connecting...".to_string(),
        CallState::Active { muted, .. } => {
            let time = duration_label(model.active_duration_secs().unwrap_or(0));
            if *muted {
                format!("{time} - muted")
            } else {
                time
            }
        }
        CallState::Ended {
            info,
            outcome,
            failure,
            duration_secs,
            ..
        } => match (failure, outcome) {
            (Some(failure), _) => format!("Call failed: {failure}"),
            (None, CallOutcome::Answered) => {
                format!("Call ended - {}", duration_label(*duration_secs))
            }
            (None, outcome) => outcome_label(info.direction, *outcome).to_string(),
        },
    }
}

fn limitation(info: &CallInfo) -> Option<&'static str> {
    if info.group {
        Some("Group calls aren't supported here yet. Join from your phone.")
    } else if info.video {
        Some("Video isn't supported here yet. You'll join with voice only.")
    } else {
        None
    }
}

pub(super) fn action_style(
    mode: ThemeMode,
    tone: ActionTone,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let p = palette(mode);
        let (background, foreground) = match tone {
            ActionTone::Accept => (p.accent, p.on_accent),
            ActionTone::Danger => (p.danger, Color::WHITE),
            ActionTone::Neutral => (p.row_active, p.text_primary),
        };
        let alpha = match status {
            button::Status::Hovered => 0.85,
            button::Status::Pressed => 0.7,
            button::Status::Active | button::Status::Disabled => 1.0,
        };
        button::Style {
            background: Some(Background::Color(background.scale_alpha(alpha))),
            text_color: foreground,
            border: border::rounded(radius::CARD),
            ..Default::default()
        }
    }
}

fn action<'a>(
    mode: ThemeMode,
    tone: ActionTone,
    kind: Icon,
    label: &'static str,
    message: CallsMessage,
) -> Element<'a, CallsMessage> {
    let p = palette(mode);
    let tint = match tone {
        ActionTone::Accept => p.on_accent,
        ActionTone::Danger => Color::WHITE,
        ActionTone::Neutral => p.text_primary,
    };
    button(
        column![
            icon(kind, layout::HEADER_ICON, tint),
            text(label).size(typography::CHAT_TIME),
        ]
        .width(Length::Fill)
        .align_x(Alignment::Center)
        .spacing(spacing::XS),
    )
    .width(Length::Fixed(ACTION_WIDTH))
    .padding(spacing::SM)
    .style(action_style(mode, tone))
    .on_press(message)
    .into()
}

fn actions<'a>(mode: ThemeMode, state: &CallState) -> Vec<Element<'a, CallsMessage>> {
    let decline = || {
        action(
            mode,
            ActionTone::Danger,
            Icon::Close,
            "Decline",
            CallsMessage::Decline,
        )
    };
    let end = || {
        action(
            mode,
            ActionTone::Danger,
            Icon::Close,
            "End call",
            CallsMessage::HangUp,
        )
    };
    let mute = |muted: bool| {
        let (tone, label) = if muted {
            (ActionTone::Accept, "Unmute")
        } else {
            (ActionTone::Neutral, "Mute")
        };
        action(mode, tone, Icon::Mic, label, CallsMessage::ToggleMute)
    };
    let close = |label| {
        action(
            mode,
            ActionTone::Neutral,
            Icon::Close,
            label,
            CallsMessage::Dismiss,
        )
    };
    match state {
        CallState::Idle => Vec::new(),
        CallState::Incoming(info) if info.group => vec![close("Ignore"), decline()],
        CallState::Incoming(_) => vec![
            decline(),
            action(
                mode,
                ActionTone::Accept,
                Icon::Phone,
                "Accept",
                CallsMessage::Accept,
            ),
        ],
        CallState::Dialing { muted, .. }
        | CallState::Answering { muted, .. }
        | CallState::Active { muted, .. } => vec![mute(*muted), end()],
        CallState::Ended { .. } => vec![close("Close")],
    }
}

fn action_bar<'a>(
    mode: ThemeMode,
    state: &CallState,
    device_button: impl FnOnce() -> Element<'a, Message>,
) -> Element<'a, Message> {
    let mut buttons = actions(mode, state)
        .into_iter()
        .map(|button| button.map(Message::Calls));
    // The device menu hangs off the mute button, like WhatsApp Web's split button.
    let split = matches!(
        state,
        CallState::Dialing { .. } | CallState::Answering { .. } | CallState::Active { .. }
    )
    .then(|| buttons.next())
    .flatten()
    .map(|mute| {
        row![mute, device_button()]
            .spacing(spacing::XXS)
            .height(Length::Shrink)
            .into()
    });
    row(split.into_iter().chain(buttons))
        .spacing(spacing::LG)
        .into()
}

/// The floating call card, or `None` when there is no call. `device_button` is
/// drawn beside Mute.
pub fn overlay<'a>(
    model: &'a CallsModel,
    mode: ThemeMode,
    chats: &'a [ChatSummary],
    device_button: impl FnOnce() -> Element<'a, Message>,
) -> Option<Element<'a, Message>> {
    let info = model.state().info()?;
    let p = palette(mode);
    let who = peer(chats, &info.peer, info.name_hint.as_deref());
    let note = matches!(model.state(), CallState::Incoming(_))
        .then(|| limitation(info))
        .flatten()
        .map(str::to_string)
        .or_else(|| model.warning().map(ToString::to_string));

    let card = column![
        avatar(mode, who.subject, who.photo, layout::AVATAR_HERO),
        text(who.name)
            .size(typography::HERO_NAME)
            .font(FONT_BOLD)
            .color(p.text_primary)
            .shaping(text::Shaping::Advanced),
        text(status_line(model))
            .size(typography::CHAT_PREVIEW)
            .color(p.text_secondary),
    ]
    .push(note.map(|note| {
        text(note)
            .size(typography::CHAT_TIME)
            .color(p.text_muted)
            .align_x(Horizontal::Center)
    }))
    .push(action_bar(mode, model.state(), device_button))
    .spacing(spacing::MD)
    .align_x(Alignment::Center);

    let framed = container(card)
        .width(Length::Fixed(CARD_WIDTH))
        .padding(spacing::XXL)
        .center_x(Length::Fixed(CARD_WIDTH))
        .style(styles::context_menu(mode));

    Some(
        container(opaque(framed))
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(spacing::XXL)
            .align_x(Horizontal::Right)
            .align_y(Vertical::Top)
            .into(),
    )
}

/// The voice call button for a conversation header; `None` where calling is unsupported.
pub fn call_button<'a>(mode: ThemeMode, chat: &ChatId) -> Option<Element<'a, CallsMessage>> {
    can_call(chat).then(|| {
        button(icon(
            Icon::Phone,
            layout::HEADER_ICON,
            palette(mode).text_secondary,
        ))
        .padding(spacing::SM)
        .style(styles::icon_button(mode))
        .on_press(CallsMessage::Place(chat.clone()))
        .into()
    })
}

fn history_row<'a>(
    mode: ThemeMode,
    chats: &'a [ChatSummary],
    entry: &'a CallLogEntry,
    now_secs: i64,
) -> Element<'a, CallsMessage> {
    let p = palette(mode);
    let who = peer(chats, &entry.peer, entry.name_hint.as_deref());
    let missed = entry.outcome == CallOutcome::Missed;
    let direction = match entry.direction {
        CallDirection::Incoming => "Incoming",
        CallDirection::Outgoing => "Outgoing",
    };
    let kind = if entry.video { "video" } else { "voice" };
    let outcome = match entry.outcome {
        CallOutcome::Answered => duration_label(entry.duration_secs),
        other => outcome_label(entry.direction, other).to_string(),
    };
    let when = timefmt::compact_label(
        timefmt::wall_clock(entry.started_at),
        timefmt::wall_clock(now_secs),
    );

    row![
        avatar(mode, who.subject, who.photo, layout::AVATAR_ROW),
        column![
            text(who.name)
                .size(typography::CHAT_TITLE)
                .font(FONT_MEDIUM)
                .color(if missed { p.danger } else { p.text_primary })
                .shaping(text::Shaping::Advanced),
            text(format!("{direction} {kind} - {outcome} - {when}"))
                .size(typography::CHAT_PREVIEW)
                .color(p.text_secondary),
        ]
        .spacing(spacing::XXS)
        .width(Length::Fill),
    ]
    .push(call_button(mode, &entry.peer))
    .spacing(spacing::MD)
    .padding([spacing::SM, spacing::LG])
    .align_y(Alignment::Center)
    .into()
}

/// The call history list.
pub fn history<'a>(
    model: &'a CallsModel,
    mode: ThemeMode,
    chats: &'a [ChatSummary],
) -> Element<'a, CallsMessage> {
    let p = palette(mode);
    let now_secs = wacore::time::now_secs();
    let demo_caller = (model.mode() == CallsMode::Demo)
        .then(|| chats.iter().find(|chat| can_call(&chat.id)))
        .flatten();
    let header = row![
        text("Calls")
            .size(typography::PANEL_HEADER)
            .font(FONT_BOLD)
            .color(p.text_primary),
        space().width(Length::Fill),
    ]
    .push(demo_caller.map(|chat| {
        button(text("Simulate incoming call").size(typography::FILTER_CHIP))
            .style(styles::secondary_pill_button(mode))
            .on_press(CallsMessage::SimulateIncoming(chat.id.clone()))
    }))
    .padding(spacing::LG)
    .align_y(Alignment::Center);

    let list: Element<'a, CallsMessage> = if model.log().is_empty() {
        container(
            text("No calls yet")
                .size(typography::CHAT_PREVIEW)
                .color(p.text_secondary),
        )
        .width(Length::Fill)
        .padding(spacing::XXL)
        .center_x(Length::Fill)
        .into()
    } else {
        scrollable(column(
            model
                .log()
                .iter()
                .map(|entry| history_row(mode, chats, entry, now_secs)),
        ))
        .direction(styles::thin_scrollbar())
        .style(styles::scrollbar(mode))
        .height(Length::Fill)
        .into()
    };

    column![header, list]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AppConfig, DemoMode};
    use crate::state::AppState;
    use crate::views::root;
    use std::path::PathBuf;

    const PEER: &str = "15550100101@s.whatsapp.net";

    fn no_button<'a>() -> Element<'a, Message> {
        space().into()
    }

    fn click(model: &CallsModel, label: &str) -> Vec<CallsMessage> {
        let card = overlay(model, ThemeMode::Dark, &[], no_button).expect("a call card");
        let mut ui = iced_test::simulator(card);
        ui.click(label).expect("visible control");
        ui.into_messages()
            .map(|message| match message {
                Message::Calls(action) => action,
                other => panic!("unexpected message: {other:?}"),
            })
            .collect()
    }

    #[test]
    fn the_card_offers_the_controls_that_fit_each_stage() {
        let mut model = CallsModel::new(CallsMode::Demo);
        assert!(overlay(&model, ThemeMode::Dark, &[], no_button).is_none());

        model.update(CallsMessage::SimulateIncoming(ChatId::new(PEER)), 0);
        assert_eq!(click(&model, "Accept"), [CallsMessage::Accept]);
        assert_eq!(click(&model, "Decline"), [CallsMessage::Decline]);

        model.update(CallsMessage::Accept, 0);
        model.update(CallsMessage::Tick, 5_000);
        assert_eq!(click(&model, "Mute"), [CallsMessage::ToggleMute]);
        assert_eq!(click(&model, "End call"), [CallsMessage::HangUp]);

        model.update(CallsMessage::ToggleMute, 5_000);
        assert_eq!(click(&model, "Unmute"), [CallsMessage::ToggleMute]);

        model.update(CallsMessage::HangUp, 6_000);
        assert_eq!(click(&model, "Close"), [CallsMessage::Dismiss]);
    }

    #[test]
    fn a_ringing_call_is_answered_through_the_app_shell() {
        let (mut state, _) = AppState::boot(AppConfig {
            data_dir: PathBuf::from("/tmp/wa-desktop-test"),
            cache_dir: PathBuf::from("/tmp/wa-desktop-cache"),
            demo_mode: DemoMode::DemoChats,
            initial_theme: ThemeMode::Dark,
            phone_pair: None,
        });
        let _ = state.update(Message::Calls(CallsMessage::SimulateIncoming(ChatId::new(
            PEER,
        ))));

        let mut ui = iced_test::simulator(root(&state));
        ui.click("Accept")
            .expect("the shell shows the incoming call");
        let answered: Vec<_> = ui.into_messages().collect();
        for message in answered {
            let _ = state.update(message);
        }

        let mut ui = iced_test::simulator(root(&state));
        ui.click("End call").expect("the call was answered");
    }

    #[test]
    fn durations_read_like_a_call_timer() {
        assert_eq!(duration_label(5), "0:05");
        assert_eq!(duration_label(754), "12:34");
        assert_eq!(duration_label(3_723), "1:02:03");
    }
}
