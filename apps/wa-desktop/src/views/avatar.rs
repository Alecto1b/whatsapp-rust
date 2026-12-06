use super::FONT_MEDIUM;
use crate::model::{ChatSummary, ThemeMode};
use crate::phone::is_phone_number;
use crate::theme::{Icon, avatar_colors, icon, radius, silhouette_colors, styles};
use iced::widget::{container, image, text};
use iced::{ContentFit, Element, Length};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AvatarSubject {
    Person,
    ColoredPerson { color_idx: usize },
    Group,
    Initial { letter: char, color_idx: usize },
}

impl AvatarSubject {
    pub(super) const fn of_chat(is_group: bool) -> Self {
        if is_group { Self::Group } else { Self::Person }
    }

    /// A contact without a photo shows the first letter of whatever name is
    /// known for them, and a colored silhouette when only the number is.
    pub(super) fn of_summary(chat: &ChatSummary) -> Self {
        if chat.is_group {
            return Self::Group;
        }
        let color_idx = chat.id.avatar_color_index();
        let name = chat
            .identity
            .tilde_name()
            .or_else(|| (!is_phone_number(&chat.title)).then_some(chat.title.as_ref()));
        name.and_then(|name| name.chars().find(|c| c.is_alphabetic()))
            .map_or(Self::ColoredPerson { color_idx }, |letter| Self::Initial {
                letter: letter.to_uppercase().next().unwrap_or(letter),
                color_idx,
            })
    }

    const fn silhouette(self) -> Icon {
        match self {
            Self::Person | Self::ColoredPerson { .. } | Self::Initial { .. } => {
                Icon::PersonSilhouette
            }
            Self::Group => Icon::GroupSilhouette,
        }
    }
}

pub(super) fn avatar<'a, Message: 'a>(
    mode: ThemeMode,
    subject: AvatarSubject,
    photo: Option<&Path>,
    size: f32,
) -> Element<'a, Message> {
    if let Some(path) = photo
        && path.is_file()
    {
        return image(image::Handle::from_path(path))
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .content_fit(ContentFit::Cover)
            .border_radius(radius::PILL)
            .into();
    }

    if let AvatarSubject::Initial { letter, color_idx } = subject {
        return container(
            text(letter.to_string())
                .size(size * 20.0 / 48.0)
                .font(FONT_MEDIUM),
        )
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .center_x(Length::Fixed(size))
        .center_y(Length::Fixed(size))
        .style(styles::avatar_initial(mode, color_idx))
        .into();
    }

    if let AvatarSubject::ColoredPerson { color_idx } = subject {
        let (_, figure) = avatar_colors(mode, color_idx);
        return container(icon(Icon::PersonSilhouette, size * 0.56, figure))
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .center_x(Length::Fixed(size))
            .center_y(Length::Fixed(size))
            .style(styles::avatar_initial(mode, color_idx))
            .into();
    }

    let (_, figure) = silhouette_colors(mode);
    container(icon(subject.silhouette(), size * 0.62, figure))
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .center_x(Length::Fixed(size))
        .center_y(Length::Fixed(size))
        .style(styles::avatar_silhouette(mode))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ChatId, PeerIdentity};
    use crate::state::demo_seed::{CHAT_MAYA, build_demo_dataset};
    use std::sync::Arc;

    fn subject(title: &str, identity: PeerIdentity) -> AvatarSubject {
        let seeded = build_demo_dataset()
            .chats
            .into_iter()
            .find(|chat| chat.id == ChatId::new(CHAT_MAYA))
            .expect("seeded chat");
        AvatarSubject::of_summary(&ChatSummary {
            title: Arc::from(title),
            identity,
            ..seeded
        })
    }

    #[test]
    fn unsaved_number_shows_the_initial_of_its_profile_name() {
        let identity = PeerIdentity::Unsaved {
            push_name: Some(Arc::from("kiki")),
        };

        assert!(matches!(
            subject("+62 812-3456-7890", identity),
            AvatarSubject::Initial { letter: 'K', .. }
        ));
    }

    #[test]
    fn a_bare_number_shows_a_colored_silhouette() {
        let identity = PeerIdentity::Unsaved { push_name: None };

        assert!(matches!(
            subject("+62 812-3456-7890", identity),
            AvatarSubject::ColoredPerson { .. }
        ));
    }
}
