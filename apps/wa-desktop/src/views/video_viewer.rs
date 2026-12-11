use super::avatar::{AvatarSubject, avatar};
use super::conversation::format_duration;
use super::overlays::{progress_bar, viewer_button};
use super::{FONT_MEDIUM, format_chat_timestamp};
use crate::backend::video::fit_within;
use crate::model::ThemeMode;
use crate::state::video::{VideoAction, VideoViewer};
use crate::state::{AppState, Message};
use crate::theme::{Icon, layout, spacing, typography, video};
use iced::alignment::Vertical;
use iced::widget::{column, container, image, mouse_area, opaque, row, space, stack, text};
use iced::{Alignment, Background, ContentFit, Element, Length};
use std::path::Path;

fn clock(position_ms: u64) -> String {
    format_duration(u32::try_from(position_ms / 1_000).unwrap_or(u32::MAX))
}

/// Group senders have no avatar data here, so they get the placeholder the timeline shows them.
fn sender_avatar<'a>(
    state: &'a AppState,
    viewer: &VideoViewer,
) -> (AvatarSubject, Option<&'a Path>) {
    if viewer.from_me {
        return (
            AvatarSubject::Person,
            state.account.profile_photo.as_deref(),
        );
    }
    state
        .chat(&viewer.chat_id)
        .filter(|chat| !chat.is_group)
        .map_or((AvatarSubject::Person, None), |chat| {
            (AvatarSubject::of_summary(chat), chat.avatar_path.as_deref())
        })
}

fn header<'a>(state: &'a AppState, viewer: &'a VideoViewer) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let now_ts = wacore::time::now_secs();
    let (subject, photo) = sender_avatar(state, viewer);
    row![
        avatar(mode, subject, photo, layout::AVATAR_HEADER),
        column![
            text(viewer.title.as_ref())
                .size(typography::SECTION_TITLE)
                .font(FONT_MEDIUM)
                .color(video::PRIMARY)
                .shaping(text::Shaping::Advanced),
            text(format_chat_timestamp(viewer.timestamp, now_ts))
                .size(typography::CHAT_TIME)
                .color(video::PRIMARY.scale_alpha(0.7)),
        ]
        .spacing(spacing::XXS)
        .width(Length::Fill),
        viewer_button(mode, Icon::Close, Some(Message::Video(VideoAction::Close))),
    ]
    .spacing(spacing::MD)
    .align_y(Alignment::Center)
    .height(Length::Fixed(layout::HEADER_HEIGHT))
    .into()
}

fn controls<'a>(mode: ThemeMode, viewer: &VideoViewer) -> Element<'a, Message> {
    let play = if viewer.playing {
        Icon::Pause
    } else {
        Icon::Play
    };
    let sound = if viewer.muted {
        Icon::Mute
    } else {
        Icon::Volume
    };
    let time = |ms| {
        text(clock(ms))
            .size(typography::CHAT_TIME)
            .color(video::PRIMARY)
    };
    container(
        row![
            viewer_button(mode, play, Some(Message::Video(VideoAction::TogglePlay))),
            time(viewer.position_ms),
            progress_bar(viewer.progress()),
            time(viewer.duration_ms),
            viewer_button(mode, sound, Some(Message::Video(VideoAction::ToggleMute))),
        ]
        .spacing(spacing::MD)
        .align_y(Alignment::Center),
    )
    .padding([spacing::XS, spacing::MD])
    .width(Length::Fill)
    .style(|_theme| container::Style {
        background: Some(Background::Color(video::CONTROLS_SCRIM)),
        ..Default::default()
    })
    .into()
}

pub fn video_viewer<'a>(state: &'a AppState, viewer: &'a VideoViewer) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let bounds = state.video_bounds();
    let (width, height) = viewer.picture.as_ref().map_or(bounds, |picture| {
        fit_within((picture.width, picture.height), bounds)
    });
    let picture: Element<'a, Message> = match &viewer.picture {
        Some(picture) => image(picture.handle.clone())
            .content_fit(ContentFit::Fill)
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
        None => space().width(Length::Fill).height(Length::Fill).into(),
    };
    let stage = stack![
        mouse_area(picture).on_press(Message::Video(VideoAction::TogglePlay)),
        container(controls(mode, viewer))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_y(Vertical::Bottom),
    ]
    .width(Length::Fixed(width as f32))
    .height(Length::Fixed(height as f32));

    opaque(
        container(
            column![
                header(state, viewer),
                container(stage)
                    .center_x(Length::Fill)
                    .center_y(Length::Fill),
            ]
            .spacing(spacing::LG),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(spacing::LG)
        .style(|_theme| container::Style {
            background: Some(Background::Color(video::PLAYER_BACKGROUND)),
            ..Default::default()
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::super::avatar::AvatarSubject;
    use super::super::root;
    use super::super::test_support::{demo_state, interact};
    use super::sender_avatar;
    use crate::backend::playback::fake::{FakeDecoder, engine};
    use crate::backend::video::VideoFrame;
    use crate::model::{ChatId, MediaDownloadState, MessageContent};
    use crate::state::Message;
    use crate::state::demo_seed::CHAT_CLARA;
    use crate::state::video::{VideoAction, VideoPicture, VideoViewer};
    use std::path::PathBuf;

    #[test]
    fn clicking_a_downloaded_video_opens_it_in_the_viewer() {
        let mut state = demo_state("video_view_open");
        state.set_playback_engine(engine(&FakeDecoder::default()));
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_CLARA)));
        let video = state
            .messages
            .iter_mut()
            .find(|m| m.id.as_ref() == "cl-2")
            .expect("video message");
        let MessageContent::Media { attachment, .. } = &mut video.content else {
            panic!("expected media");
        };
        attachment.local_path = Some(PathBuf::from("/tmp/wa-video-view-open.mp4"));
        attachment.download_state = MediaDownloadState::Ready;

        interact(&mut state, root, |ui| {
            ui.click("0:29").expect("video card");
        });

        let viewer = state.video.as_ref().expect("viewer");
        assert_eq!(viewer.message_id.as_ref(), "cl-2");
        let _ = state.update(Message::Video(VideoAction::Close));
    }

    #[test]
    fn a_video_from_a_locked_chat_keeps_its_senders_photo() {
        use crate::backend::chat_lock::ChatLockSnapshot;
        use crate::model::{BackendEvent, ChatSummary};

        let mut state = demo_state("video_view_locked_avatar");
        let photo = PathBuf::from("/tmp/wa-video-view-clara.jpg");
        let chats: Vec<ChatSummary> = state
            .chats
            .iter()
            .filter(|chat| chat.id.as_str() == CHAT_CLARA)
            .map(|chat| ChatSummary {
                is_locked: true,
                avatar_path: Some(photo.clone()),
                ..chat.clone()
            })
            .collect();
        let jids = chats.iter().map(|chat| chat.id.clone()).collect();
        let _ = state.update(Message::BackendEvent(Box::new(
            BackendEvent::ChatLockChanged(Box::new(ChatLockSnapshot {
                check: crate::backend::chat_lock::LockCheck::Verified,
                chats,
                jids,
                settings: Default::default(),
            })),
        )));
        let frame = VideoFrame {
            width: 2,
            height: 2,
            rgba: vec![0; 16].into(),
            position_ms: 0,
        };
        let from_clara = VideoViewer::preview("Clara", VideoPicture::from(frame), 0, 1_000);

        let (_, shown) = sender_avatar(&state, &from_clara);

        assert_eq!(shown, Some(photo.as_path()));
    }

    #[test]
    fn the_header_shows_the_avatar_of_whoever_sent_the_video() {
        let mut state = demo_state("video_view_avatar");
        let photo = PathBuf::from("/tmp/wa-video-view-me.jpg");
        state.account.profile_photo = Some(photo.clone());
        let frame = || VideoFrame {
            width: 2,
            height: 2,
            rgba: vec![0; 16].into(),
            position_ms: 0,
        };
        let from_contact = VideoViewer::preview("Clara", VideoPicture::from(frame()), 0, 1_000);
        let from_me =
            VideoViewer::preview("You", VideoPicture::from(frame()), 0, 1_000).sent_by_me();

        assert!(matches!(
            sender_avatar(&state, &from_contact),
            (AvatarSubject::Initial { letter: 'C', .. }, None)
        ));
        assert_eq!(
            sender_avatar(&state, &from_me),
            (AvatarSubject::Person, Some(photo.as_path()))
        );
    }

    #[test]
    fn the_viewer_shows_the_sender_and_elapsed_and_total_time() {
        let mut state = demo_state("video_view_controls");
        let frame = VideoFrame {
            width: 2,
            height: 2,
            rgba: vec![0; 16].into(),
            position_ms: 0,
        };
        state.video = Some(VideoViewer::preview(
            "Viewer Sender",
            VideoPicture::from(frame),
            65_000,
            125_000,
        ));

        interact(&mut state, root, |ui| {
            assert!(ui.find("Viewer Sender").is_ok());
            assert!(ui.find("1:05").is_ok());
            assert!(ui.find("2:05").is_ok());
        });
    }
}
