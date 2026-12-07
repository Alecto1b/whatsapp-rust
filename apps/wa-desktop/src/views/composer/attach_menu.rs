use super::super::menus::{self, MenuEntry};
use crate::model::{AttachKind, ThemeMode};
use crate::state::Message;
use crate::state::compose::ComposeAction;
use crate::state::recording::CaptureAction;
use crate::theme::Icon;
use iced::{Color, Element, color};

const DOCUMENT_TINT: Color = color!(0x7f66ff);
const MEDIA_TINT: Color = color!(0x007bfc);
const CAMERA_TINT: Color = color!(0xff2e74);
const AUDIO_TINT: Color = color!(0xfa6533);
const CONTACT_TINT: Color = color!(0x009de2);
const POLL_TINT: Color = color!(0xffbc38);
const EVENT_TINT: Color = color!(0xf0397a);
const STICKER_TINT: Color = color!(0x06cf9c);

pub fn view<'a>(mode: ThemeMode, reveal: f32) -> Element<'a, Message> {
    let entry = |icon, label, tint, action| MenuEntry::new(icon, label, action).tint(tint);
    menus::menu_panel(
        mode,
        vec![
            entry(
                Icon::Document,
                "Document",
                DOCUMENT_TINT,
                Message::PickAttachment(AttachKind::Document),
            ),
            entry(
                Icon::Image,
                "Photos & videos",
                MEDIA_TINT,
                Message::PickAttachment(AttachKind::Media),
            ),
            entry(
                Icon::Camera,
                "Camera",
                CAMERA_TINT,
                Message::Capture(CaptureAction::TakePhoto),
            ),
            entry(
                Icon::Audio,
                "Audio",
                AUDIO_TINT,
                Message::Compose(ComposeAction::PickAudio),
            ),
            entry(
                Icon::PersonSilhouette,
                "Contact",
                CONTACT_TINT,
                Message::Compose(ComposeAction::OpenContactPicker),
            ),
            entry(
                Icon::Poll,
                "Poll",
                POLL_TINT,
                Message::Compose(ComposeAction::OpenPoll),
            ),
            entry(
                Icon::Event,
                "Event",
                EVENT_TINT,
                Message::Compose(ComposeAction::OpenEvent),
            ),
            entry(
                Icon::Sticker,
                "New sticker",
                STICKER_TINT,
                Message::Compose(ComposeAction::PickSticker),
            ),
        ],
        reveal,
    )
}
