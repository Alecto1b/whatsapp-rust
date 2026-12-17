//! The group photo at the top of group info, with WhatsApp Web's photo menu.

use super::FONT_MEDIUM;
use super::avatar::{AvatarSubject, avatar};
use super::menus::{self, MenuEntry};
use super::popover::{Anchor, popover};
use super::spinner::ring;
use crate::model::{ChatDetails, ChatSummary, Popup};
use crate::state::group_icon::can_change_icon;
use crate::state::groups::GroupAction;
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, spacing, styles, typography};
use iced::widget::{button, container, row, stack, text};
use iced::{Alignment, Element, Length};

const SPINNER: f32 = 40.0;

pub(super) fn hero_photo<'a>(
    state: &'a AppState,
    chat: &'a ChatSummary,
    details: &'a ChatDetails,
) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let photo = avatar(
        mode,
        AvatarSubject::of_summary(chat),
        chat.avatar_path.as_deref(),
        layout::AVATAR_HERO,
    );
    let view = chat.avatar_path.clone().map(Message::OpenLightbox);
    let pressable = |content: Element<'a, Message>, action: Option<Message>| {
        button(content)
            .padding(0)
            .style(button::text)
            .on_press_maybe(action)
    };

    if state.group_icon_pending(&chat.id) {
        return stack![
            photo,
            container(ring(p.accent, SPINNER, state.spinner_frame))
                .center(Length::Fixed(layout::AVATAR_HERO)),
        ]
        .into();
    }
    if !can_change_icon(&state.group_controls(details)) {
        return pressable(photo, view).into();
    }

    let affordance = container(
        container(
            row![
                icon(Icon::Camera, 14.0, p.on_accent),
                text("Edit")
                    .size(typography::CONV_SUBTITLE)
                    .font(FONT_MEDIUM)
                    .color(p.on_accent),
            ]
            .spacing(spacing::XS)
            .align_y(Alignment::Center),
        )
        .padding([spacing::XS, spacing::MD])
        .style(styles::unread_badge(mode)),
    )
    .center_x(Length::Fixed(layout::AVATAR_HERO))
    .align_bottom(Length::Fixed(layout::AVATAR_HERO));
    let open = state.popup == Popup::GroupIconMenu;
    let entries = || {
        let has_photo = chat.avatar_path.is_some();
        let view = view
            .clone()
            .map(|action| MenuEntry::new(Icon::Image, "View photo", action));
        let upload = MenuEntry::new(
            Icon::Camera,
            "Upload photo",
            Message::Groups(GroupAction::PickIcon),
        );
        let remove = has_photo.then(|| {
            MenuEntry::new(
                Icon::Trash,
                "Remove photo",
                Message::Groups(GroupAction::RemoveIcon),
            )
            .danger()
            .divided()
        });
        view.into_iter()
            .chain([upload])
            .chain(remove)
            .collect::<Vec<_>>()
    };
    popover(
        pressable(
            stack![photo, affordance].into(),
            Some(Message::TogglePopup(Popup::GroupIconMenu)),
        ),
        open.then(|| menus::menu_panel(mode, entries(), state.motion.menu())),
        Anchor::Cursor,
        menus::MENU_WIDTH,
    )
    .reveal(state.motion.menu())
    .into()
}
