//! The small link preview card from WA Web's `WAWebMediaLinkPreview`.

use super::medium_font;
use crate::model::{LinkPreview, ThemeMode};
use crate::state::Message;
use crate::theme::{palette, radius, styles};
use crate::views::ellipsis::ellipsis;
use iced::widget::{button, column, container, image, row, text};
use iced::{Alignment, ContentFit, Element, Length, Padding, border};

const THUMB_SIDE: f32 = 90.0;
const TEXT_PADDING: Padding = Padding {
    top: 6.0,
    right: 10.0,
    bottom: 6.0,
    left: 10.0,
};
const TITLE_SIZE: f32 = 13.6;
const DETAIL_SIZE: f32 = 12.0;
const LINE_HEIGHT: f32 = 20.0;
const TITLE_LINES: f32 = 2.0;
pub(super) const CARD_WIDTH: f32 = 330.0;

pub(super) fn card<'a>(
    mode: ThemeMode,
    from_me: bool,
    preview: &'a LinkPreview,
) -> Element<'a, Message> {
    let p = palette(mode);
    let mut details = column![].width(Length::Fill).padding(TEXT_PADDING);
    if let Some(title) = preview.title.as_deref() {
        details = details.push(
            container(
                text(title)
                    .size(TITLE_SIZE)
                    .line_height(text::LineHeight::Absolute(LINE_HEIGHT.into()))
                    .font(medium_font())
                    .color(p.text_primary)
                    .shaping(text::Shaping::Advanced)
                    .wrapping(text::Wrapping::WordOrGlyph),
            )
            .max_height(LINE_HEIGHT * TITLE_LINES)
            .clip(true),
        );
    }
    if let Some(description) = preview.description.as_deref() {
        details = details.push(ellipsis(description, DETAIL_SIZE, p.text_secondary));
    }
    if let Some(site) = preview.site() {
        details = details.push(ellipsis(&site, DETAIL_SIZE, p.text_secondary));
    }

    let left = border::Radius {
        top_left: radius::QUOTE,
        bottom_left: radius::QUOTE,
        top_right: 0.0,
        bottom_right: 0.0,
    };
    let thumb = preview.thumbnail.as_ref().map(|thumbnail| {
        image(thumbnail.picture().clone())
            .width(Length::Fixed(THUMB_SIDE))
            .height(Length::Fixed(THUMB_SIDE))
            .content_fit(ContentFit::Cover)
            .border_radius(left)
    });

    let body = container(row![thumb, details].align_y(Alignment::Center))
        .width(Length::Fill)
        .style(styles::quoted_reply_box(mode, from_me));
    let card = button(body)
        .padding(0)
        .width(Length::Fill)
        .style(|_, _| button::Style::default());
    match preview.open_url() {
        Some(url) => card.on_press(Message::OpenLink(url)).into(),
        None => card.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview(url: &str) -> LinkPreview {
        LinkPreview {
            url: url.to_string(),
            title: Some("Example post".to_string()),
            description: Some("A short post".to_string()),
            thumbnail: None,
        }
    }

    fn click(preview: &LinkPreview) -> Vec<Message> {
        let mut ui = iced_test::simulator(card(ThemeMode::Dark, false, preview));
        let _ = ui.click("Example post");
        ui.into_messages().collect()
    }

    #[test]
    fn clicking_a_card_opens_its_web_link() {
        let opened = click(&preview("www.example.com/post"));
        assert!(
            matches!(opened.as_slice(), [Message::OpenLink(url)] if url == "https://www.example.com/post"),
            "{opened:?}"
        );
    }

    #[test]
    fn a_card_never_opens_a_link_that_is_not_a_web_page() {
        for url in ["file:///etc/passwd", "javascript:alert(1)", "not a link"] {
            assert!(click(&preview(url)).is_empty(), "{url} opened");
            assert_eq!(preview(url).site(), None, "{url} shows a site");
        }
    }
}
