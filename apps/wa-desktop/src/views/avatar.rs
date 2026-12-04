use crate::model::ThemeMode;
use crate::theme::{Icon, icon, radius, silhouette_colors, styles};
use iced::widget::{container, image};
use iced::{ContentFit, Element, Length};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AvatarSubject {
    Person,
    Group,
}

impl AvatarSubject {
    pub(super) const fn of_chat(is_group: bool) -> Self {
        if is_group { Self::Group } else { Self::Person }
    }

    const fn silhouette(self) -> Icon {
        match self {
            Self::Person => Icon::PersonSilhouette,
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

    let (_, figure) = silhouette_colors(mode);
    container(icon(subject.silhouette(), size * 0.62, figure))
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .center_x(Length::Fixed(size))
        .center_y(Length::Fixed(size))
        .style(styles::avatar_silhouette(mode))
        .into()
}
