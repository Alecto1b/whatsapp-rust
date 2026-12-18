use crate::model::ThemeMode;
use crate::state::mini_voice::MiniVoiceAction;
use crate::state::{AppState, Message};
use crate::theme::{palette, spacing, styles, typography};
use iced::widget::{button, column, container, row, text};
use iced::{Alignment, Element, Length, Padding};

const FOOTER_WIDTH: f32 = 320.0;

pub(super) fn view(state: &AppState) -> Option<Element<'_, Message>> {
    let player = state.mini_voice_player()?;
    let mode = state.theme_mode;
    let session = player.session;
    let label = if player.playing { "Pause" } else { "Resume" };
    let controls = row![
        control(
            mode,
            label,
            (player.playing || player.can_return).then_some(MiniVoiceAction::Toggle(session))
        ),
        control(
            mode,
            "Return to chat",
            player
                .can_return
                .then_some(MiniVoiceAction::Return(session))
        ),
        control(mode, "Close player", Some(MiniVoiceAction::Close(session))),
    ]
    .align_y(Alignment::Center)
    .spacing(spacing::XS);
    let body = column![
        text("Voice message")
            .size(typography::CHAT_PREVIEW)
            .color(palette(mode).text_primary),
        controls,
    ]
    .spacing(spacing::XS);
    Some(
        container(body)
            .width(Length::Fill)
            .max_width(FOOTER_WIDTH)
            .padding(Padding::from([spacing::XS, spacing::SM]))
            .style(styles::surface_header(mode))
            .into(),
    )
}

fn control(
    mode: ThemeMode,
    label: &'static str,
    action: Option<MiniVoiceAction>,
) -> Element<'static, Message> {
    button(text(label).size(typography::BUBBLE_TIME))
        .height(Length::Fixed(30.0))
        .padding(Padding::from([0.0, spacing::XS]))
        .style(styles::icon_button(mode))
        .on_press_maybe(action.map(Message::MiniVoice))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::playback::fake::{FakeDecoder, engine, wait_until};
    use crate::model::{
        AuthState, BackendEvent, ChatId, MediaDownloadState, MessageContent, Withheld,
    };
    use crate::state::demo_seed::{CHAT_MAYA, CHAT_RUST_CORE};
    use crate::state::floating_date::{TimelineAction, TimelineRow};
    use crate::views::test_support::demo_state_with;
    use iced_test::Simulator;
    use std::path::PathBuf;
    use std::sync::Arc;

    const VOICE: &str = "rc-t-04";

    fn playing(mode: ThemeMode, label: &str) -> (AppState, FakeDecoder) {
        let decoder = FakeDecoder::default();
        let mut state = demo_state_with(label, mode, false);
        state.set_playback_engine(engine(&decoder));
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_RUST_CORE)));
        let msg = state
            .messages
            .iter_mut()
            .find(|msg| msg.id.as_ref() == VOICE)
            .unwrap();
        let MessageContent::Media { attachment, .. } = &mut msg.content else {
            panic!("voice note fixture");
        };
        attachment.local_path = Some(PathBuf::from("fake-voice.ogg"));
        attachment.download_state = MediaDownloadState::Ready;
        let _ = state.update(Message::TogglePlayback(Arc::from(VOICE)));
        assert!(wait_until(|| decoder.opened().len() == 1));
        (state, decoder)
    }

    fn click(state: &mut AppState, size: (f32, f32), label: &str) {
        let actions: Vec<_> = {
            let mut ui =
                Simulator::with_size(iced::Settings::default(), size, crate::views::root(state));
            let target = ui.click(label).expect("visible footer control");
            let bounds = target.bounds();
            let visible = target.visible_bounds().expect("visible control");
            assert!(
                (bounds.width - visible.width).abs() < 0.1
                    && (bounds.height - visible.height).abs() < 0.1,
                "control clipped"
            );
            assert!(
                bounds.x >= 0.0 && bounds.x + bounds.width <= size.0.min(FOOTER_WIDTH),
                "control must remain in the lower-left strip"
            );
            assert!(
                bounds.y >= size.1 - 64.0 && bounds.y + bounds.height <= size.1,
                "control must remain in the lower-left strip"
            );
            ui.into_messages()
                .filter(|msg| matches!(msg, Message::MiniVoice(_)))
                .collect()
        };
        assert_eq!(actions.len(), 1, "{label} at {size:?}");
        for msg in actions {
            let _ = state.update(msg);
        }
    }

    #[test]
    fn voice_footer_pause_resume_return_and_close_across_widths_and_themes() {
        for (mode, light) in [(ThemeMode::Dark, false), (ThemeMode::Light, true)] {
            for (width, height) in [(480.0, 680.0), (1440.0, 900.0)] {
                let (mut state, decoder) = playing(mode, &format!("mini-voice-{width}-{light}"));
                let size = (width, height);
                let _ = state.update(Message::WindowResized(width, height));
                let inline = TimelineRow::Message(Arc::from(VOICE));
                let _ = state.update(Message::Timeline(TimelineAction::Shown(inline.clone())));
                assert!(
                    view(&state).is_none(),
                    "source bubble controls already visible"
                );
                let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
                assert!(state.mini_voice_player().unwrap().playing);

                click(&mut state, size, "Pause");
                assert!(!state.mini_voice_player().unwrap().playing);
                click(&mut state, size, "Resume");
                assert!(state.mini_voice_player().unwrap().playing);
                assert!(wait_until(|| decoder.opened().len() == 2));
                click(&mut state, size, "Return to chat");
                assert_eq!(state.active_chat_id, Some(ChatId::from(CHAT_RUST_CORE)));
                let _ = state.update(Message::Timeline(TimelineAction::Shown(inline)));
                assert!(view(&state).is_none());

                let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
                click(&mut state, size, "Close player");
                assert!(view(&state).is_none());
                assert!(state.playback.is_none());
                assert!(wait_until(|| decoder.live_paths().is_empty()));
            }
        }
    }

    #[test]
    fn manual_replay_after_finish_or_failure_restores_scoped_controls() {
        for fail in [false, true] {
            let (mut state, decoder) =
                playing(ThemeMode::Dark, &format!("mini-voice-replay-{fail}"));
            let session = state.mini_voice_player().unwrap().session;
            let _ = state.update(if fail {
                Message::PlaybackFailed {
                    session,
                    error: crate::backend::playback::PlaybackError::Unavailable,
                }
            } else {
                Message::PlaybackFinished { session }
            });
            assert!(state.mini_voice_player().is_none());
            assert!(
                state.playback_of(VOICE).is_some(),
                "manual replay slot remains"
            );

            let _ = state.update(Message::TogglePlayback(Arc::from(VOICE)));
            let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
            assert!(state.mini_voice_player().unwrap().playing);
            assert!(wait_until(|| decoder.opened().len() == 2));

            let event = if fail {
                BackendEvent::AuthChanged(AuthState::LoggedOut {
                    reason: String::new(),
                })
            } else {
                let source = ChatId::from(CHAT_RUST_CORE);
                let mut locked = state
                    .chats
                    .iter()
                    .find(|chat| chat.id == source)
                    .unwrap()
                    .clone();
                locked.is_locked = true;
                BackendEvent::ChatUpserted(Box::new(locked))
            };
            let _ = state.update(Message::BackendEvent(Box::new(event)));
            assert!(state.mini_voice_player().is_none());
            assert!(state.playback.is_none());
            assert!(wait_until(|| decoder.live_paths().is_empty()));
        }
    }

    #[test]
    fn clearing_or_deleting_the_source_chat_closes_the_footer_and_audio() {
        for delete in [false, true] {
            let (mut state, decoder) =
                playing(ThemeMode::Dark, &format!("mini-voice-remove-{delete}"));
            let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
            let original = ChatId::from(CHAT_RUST_CORE);
            assert!(state.mini_voice_player().is_some());
            let _ = state.update(if delete {
                Message::DeleteChat(original)
            } else {
                Message::ClearChat(original)
            });
            assert_eq!(state.active_chat_id, Some(ChatId::from(CHAT_MAYA)));
            assert!(state.mini_voice_player().is_none());
            assert!(state.playback.is_none());
            assert!(wait_until(|| decoder.live_paths().is_empty()));
        }
    }

    #[test]
    fn locked_replaced_and_signed_out_sources_cannot_be_reopened_by_saved_controls() {
        for reason in 0..5 {
            let (mut state, _) = playing(ThemeMode::Dark, &format!("mini-voice-private-{reason}"));
            let chat = ChatId::from(CHAT_RUST_CORE);
            let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
            let session = state.mini_voice_player().unwrap().session;
            let event = match reason {
                0 => {
                    let mut locked = state.chats.iter().find(|x| x.id == chat).unwrap().clone();
                    locked.is_locked = true;
                    BackendEvent::ChatUpserted(Box::new(locked))
                }
                1 => BackendEvent::AuthChanged(AuthState::LoggedOut {
                    reason: String::new(),
                }),
                2 => BackendEvent::AuthChanged(AuthState::Connected {
                    self_jid: Arc::from("other-test-account"),
                    self_name: String::new(),
                    self_about: String::new(),
                }),
                3 => BackendEvent::AccountRemoved,
                _ => BackendEvent::Feature(Box::new(
                    crate::backend::api::FeatureEvent::MessageContentChanged {
                        chat_id: chat.clone(),
                        message_id: Arc::from(VOICE),
                        content: MessageContent::Withheld(Withheld::ViewOnce),
                    },
                )),
            };
            let _ = state.update(Message::BackendEvent(Box::new(event)));
            let _ = state.update(Message::MiniVoice(MiniVoiceAction::Return(session)));
            let _ = state.update(Message::MiniVoice(MiniVoiceAction::Toggle(session)));
            assert_ne!(state.active_chat_id, Some(chat));
            assert!(view(&state).is_none());
            assert!(state.playback.is_none());
        }
    }
}
