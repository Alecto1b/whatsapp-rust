//! The send preview that replaces the timeline after files are picked,
//! measured against WA Web at 1440 x 900.

use super::{document_extension, file_badge, format_file_size, medium_font};
use crate::model::{MediaQuality, Popup, ThemeMode};
use crate::state::attach_preview::{AttachPreview, PreviewAction, PreviewItem, PreviewPrompt};
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, palette, radius, spacing, styles, typography};
use crate::views::emoji_panel;
use crate::views::popover::{Anchor, popover};
use iced::border::{self, Border};
use iced::widget::{
    button, column, container, hover, image, opaque, row, scrollable, space, stack, svg, text,
    text_input, tooltip,
};
use iced::{Alignment, Background, Color, ContentFit, Element, Length, Padding, Size, color};

/// WA Web's emoji icon sits 16 px inside the caption field's right edge.
const CAPTION_EMOJI_ICON: f32 = 24.0;
const CAPTION_EMOJI_INSET: f32 = 16.0;
const CAPTION_EMOJI_CLEARANCE: f32 = CAPTION_EMOJI_INSET + CAPTION_EMOJI_ICON + 8.0;

const PHOTO_TOOLBAR_HEIGHT: f32 = 70.0;
const DOCUMENT_TOOLBAR_HEIGHT: f32 = 60.0;
const TOOLBAR_INSET: f32 = 16.0;
const TOOL_SIZE: f32 = 40.0;
const PHOTO_INSET: Padding = Padding {
    top: 32.0,
    right: 80.0,
    bottom: 32.0,
    left: 80.0,
};
const PHOTO_CAPTION_WIDTH: f32 = 602.0;
const DOCUMENT_CAPTION_WIDTH: f32 = 650.0;
const SCHEDULE_SLOT: f32 = 56.0;
const CAPTION_ROW_PADDING: f32 = 14.0;
const CAPTION_RADIUS: f32 = 8.0;
const CAPTION_TEXT: f32 = 17.0;
const FOOTER_HEIGHT: f32 = 98.0;
const THUMB: f32 = 54.0;
const THUMB_SELECTED: f32 = 58.0;
const THUMB_GAP: f32 = 10.0;
const THUMB_RADIUS: f32 = 5.0;
const THUMB_BADGE: f32 = 26.0;
const ADD_FILE: f32 = 52.0;
const SEND_SIZE: f32 = 60.0;
const SEND_BADGE: f32 = 20.0;
const CARD_PADDING: Padding = Padding {
    top: 50.0,
    right: 100.0,
    bottom: 50.0,
    left: 100.0,
};
const CARD_RADIUS: f32 = 10.0;
const PAGE_WIDTH: f32 = 88.0;
const PAGE_HEIGHT: f32 = 110.0;
const BLANK_PAGE_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 88 110"><path d="M4 0h58l26 26v80a4 4 0 0 1-4 4H4a4 4 0 0 1-4-4V4a4 4 0 0 1 4-4z" fill="#FFFFFF"/><path d="M62 0v21a5 5 0 0 0 5 5h21" fill="#FFFFFF" stroke="#D1D7DB" stroke-width="1.5"/></svg>"##;
const NO_PREVIEW_TEXT: f32 = 24.0;
const DETAIL_TEXT: f32 = 14.0;
const QUALITY_MENU_WIDTH: f32 = 320.0;
const PROMPT_WIDTH: f32 = 285.0;
const PROMPT_RADIUS: f32 = 28.0;
const PROMPT_BUTTON_HEIGHT: f32 = 38.0;
const NO_PREVIEW_COLOR: Color = color!(0xaebac1);

struct Colors {
    pane: Color,
    caption: Color,
    divider: Color,
    card: Color,
    thumb_border: Color,
    add_border: Color,
    prompt: Color,
    discard: Color,
}

fn colors(mode: ThemeMode) -> Colors {
    match mode {
        ThemeMode::Dark => Colors {
            pane: color!(0x1c1d1d),
            caption: color!(0x292a2a),
            divider: color!(0x333434),
            card: color!(0x182126),
            thumb_border: Color::from_rgba8(241, 241, 242, 0.1),
            add_border: color!(0x757778),
            prompt: color!(0x1d1f1f),
            discard: color!(0xfa99a4),
        },
        ThemeMode::Light => Colors {
            pane: Color::WHITE,
            caption: color!(0xf7f5f3),
            divider: color!(0xe5e5e5),
            card: color!(0xeff2f5),
            thumb_border: Color::from_rgba8(0, 0, 0, 0.1),
            add_border: color!(0x757778),
            prompt: Color::WHITE,
            discard: color!(0xd42a66),
        },
    }
}

pub(in crate::views) fn view<'a>(
    state: &'a AppState,
    preview: &'a AttachPreview,
) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let c = colors(mode);
    let Some(item) = preview.current() else {
        return space().into();
    };
    let divider = container(space())
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .style(move |_| container::Style::default().background(c.divider));

    container(column![
        toolbar(mode, preview, item),
        body(mode, item),
        caption_row(state, item),
        divider,
        footer(mode, preview),
    ])
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| container::Style::default().background(c.pane))
    .into()
}

fn act(action: PreviewAction) -> Message {
    Message::AttachPreview(action)
}

fn toolbar<'a>(
    mode: ThemeMode,
    preview: &'a AttachPreview,
    item: &'a PreviewItem,
) -> Element<'a, Message> {
    let p = palette(mode);
    let shows_photo = item.image.is_some();
    let close = tool_button(mode, Icon::Close, 24.0, act(PreviewAction::Close));
    let center: Element<'a, Message> = if shows_photo {
        quality_button(mode, preview, item)
    } else {
        text(item.file_name.as_str())
            .size(DETAIL_TEXT)
            .color(p.text_primary)
            .shaping(text::Shaping::Advanced)
            .into()
    };
    let (height, top) = if shows_photo {
        (PHOTO_TOOLBAR_HEIGHT, TOOLBAR_INSET)
    } else {
        (
            DOCUMENT_TOOLBAR_HEIGHT,
            (DOCUMENT_TOOLBAR_HEIGHT - TOOL_SIZE) / 2.0,
        )
    };
    let bar = stack![
        container(center).center(Length::Fill),
        container(close)
            .height(Length::Fill)
            .align_y(Alignment::Center)
            .padding(Padding::ZERO.left(TOOLBAR_INSET)),
    ];
    container(bar)
        .width(Length::Fill)
        .height(Length::Fixed(height))
        .padding(Padding::ZERO.top(top).bottom(height - top - TOOL_SIZE))
        .into()
}

fn tool_button<'a>(
    mode: ThemeMode,
    glyph: Icon,
    size: f32,
    action: Message,
) -> Element<'a, Message> {
    button(
        container(icon(glyph, size, palette(mode).text_secondary)).center(Length::Fixed(TOOL_SIZE)),
    )
    .padding(0)
    .style(styles::icon_button(mode))
    .on_press(action)
    .into()
}

fn quality_button<'a>(
    mode: ThemeMode,
    preview: &'a AttachPreview,
    item: &'a PreviewItem,
) -> Element<'a, Message> {
    let p = palette(mode);
    let label = match item.quality {
        MediaQuality::Standard => "SD",
        MediaQuality::Hd => "HD",
    };
    let tint = if item.hd_capable() {
        p.text_secondary
    } else {
        p.text_disabled
    };
    let badge = container(text(label).size(11.0).font(medium_font()).color(tint))
        .padding(Padding::from([1.0, 3.0]))
        .style(move |_| container::Style {
            border: Border {
                color: tint,
                width: 1.5,
                radius: 3.0.into(),
            },
            ..Default::default()
        });
    let trigger = button(container(badge).center(Length::Fixed(TOOL_SIZE)))
        .padding(0)
        .style(styles::icon_button(mode))
        .on_press(act(PreviewAction::QualityButton));
    let menu = (preview.prompt == Some(PreviewPrompt::Quality)).then(|| quality_menu(mode, item));
    popover(trigger, menu, Anchor::BelowRight, QUALITY_MENU_WIDTH).into()
}

fn quality_menu<'a>(mode: ThemeMode, item: &'a PreviewItem) -> Element<'a, Message> {
    let p = palette(mode);
    let standard_detail = item.dimensions.map(|(w, h)| {
        let scale =
            (crate::backend::media_prep::STANDARD_PHOTO_SIDE as f32 / w.max(h) as f32).min(1.0);
        let side = |v: u32| (v as f32 * scale).round() as u32;
        format!("{} x {}", side(w), side(h))
    });
    let choice = |label: &'a str, detail: Option<String>, quality: MediaQuality| {
        let check: Element<'a, Message> = if item.quality == quality {
            icon(Icon::CheckSingle, 20.0, p.accent).into()
        } else {
            space().width(Length::Fixed(20.0)).into()
        };
        let lines = column![text(label).size(16.0).color(p.text_primary)]
            .push(detail.map(|d| text(d).size(DETAIL_TEXT).color(p.text_secondary)))
            .spacing(2.0)
            .width(Length::Fill);
        button(row![lines, check].align_y(Alignment::Center).spacing(12.0))
            .width(Length::Fill)
            .padding(Padding::from([10.0, 20.0]))
            .style(styles::menu_item_button(mode))
            .on_press(act(PreviewAction::SetQuality(quality)))
    };
    container(
        column![
            choice("Standard quality", standard_detail, MediaQuality::Standard),
            choice("HD quality", None, MediaQuality::Hd),
            container(
                text(
                    "HD photos are clearer. Standard photos use less storage space and are faster to send."
                )
                .size(DETAIL_TEXT)
                .color(p.text_secondary)
            )
            .padding(Padding::from([8.0, 20.0])),
        ]
        .padding(Padding::from([8.0, 0.0])),
    )
    .width(Length::Fixed(QUALITY_MENU_WIDTH))
    .style(styles::menu_panel(mode))
    .into()
}

fn body<'a>(mode: ThemeMode, item: &'a PreviewItem) -> Element<'a, Message> {
    let content: Element<'a, Message> = match &item.image {
        Some(handle) => container(
            image(handle.clone())
                .content_fit(ContentFit::Contain)
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .padding(PHOTO_INSET)
        .into(),
        None => container(no_preview_card(mode, item))
            .center(Length::Fill)
            .into(),
    };
    container(content)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn no_preview_card<'a>(mode: ThemeMode, item: &'a PreviewItem) -> Element<'a, Message> {
    let c = colors(mode);
    let ext = document_extension(&item.file_name, &item.mime_type);
    let detail = match item.size_bytes {
        Some(bytes) => format!("{} - {ext}", format_file_size(bytes)),
        None => ext,
    };
    container(
        column![
            svg(svg::Handle::from_memory(BLANK_PAGE_SVG))
                .width(Length::Fixed(PAGE_WIDTH))
                .height(Length::Fixed(PAGE_HEIGHT)),
            space().height(Length::Fixed(24.0)),
            text("No preview available")
                .size(NO_PREVIEW_TEXT)
                .color(NO_PREVIEW_COLOR),
            space().height(Length::Fixed(4.0)),
            text(detail).size(DETAIL_TEXT).color(NO_PREVIEW_COLOR),
        ]
        .align_x(Alignment::Center),
    )
    .padding(CARD_PADDING)
    .style(move |_| container::Style {
        background: Some(Background::Color(c.card)),
        border: border::rounded(CARD_RADIUS),
        ..Default::default()
    })
    .into()
}

fn caption_row<'a>(state: &'a AppState, item: &'a PreviewItem) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let c = colors(mode);
    let input = text_input("Add a caption", &item.caption)
        .on_input(|value| act(PreviewAction::CaptionChanged(value)))
        .on_submit(act(PreviewAction::Send))
        .size(CAPTION_TEXT)
        .padding(Padding::from([11.0, 16.0]).right(CAPTION_EMOJI_CLEARANCE))
        .style(move |_theme, _status| text_input::Style {
            background: Background::Color(c.caption),
            border: border::rounded(CAPTION_RADIUS),
            icon: p.text_secondary,
            placeholder: p.text_secondary,
            value: p.text_primary,
            selection: Color { a: 0.3, ..p.accent },
        });
    let width = if item.image.is_some() || item.can_view_once() {
        PHOTO_CAPTION_WIDTH
    } else {
        DOCUMENT_CAPTION_WIDTH
    };
    let field = container(stack![
        input,
        container(caption_emoji(state))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::End)
            .align_y(Alignment::Center)
            .padding(Padding::ZERO.right(CAPTION_EMOJI_INSET)),
    ])
    .width(Length::Fixed(width));
    let content: Element<'a, Message> = if item.can_view_once() {
        row![
            field,
            space::horizontal(),
            view_once_button(mode, item.view_once)
        ]
        .align_y(Alignment::Center)
        .into()
    } else {
        field.into()
    };
    container(container(content).width(Length::Fixed(DOCUMENT_CAPTION_WIDTH)))
        .width(Length::Fill)
        .center_x(Length::Fill)
        .padding(Padding::from([CAPTION_ROW_PADDING, 0.0]))
        .into()
}

fn view_once_button<'a>(mode: ThemeMode, on: bool) -> Element<'a, Message> {
    let p = palette(mode);
    let (glyph, color, tip) = if on {
        (Icon::ViewOnceFilled, p.accent, "Turn off view once")
    } else {
        (Icon::ViewOnce, p.text_secondary, "Turn on view once")
    };
    let toggle = button(container(icon(glyph, 24.0, color)).center(Length::Fixed(TOOL_SIZE)))
        .padding(0)
        .style(styles::icon_button(mode))
        .on_press(act(PreviewAction::ToggleViewOnce));
    tooltip(
        toggle,
        container(text(tip).size(typography::CHAT_TIME).color(p.text_primary))
            .padding(Padding::from([spacing::XS, spacing::SM]))
            .style(styles::context_menu(mode)),
        tooltip::Position::Top,
    )
    .gap(8.0)
    .into()
}

fn caption_emoji(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let open = state.popup == Popup::CaptionEmoji;
    let glyph = button(icon(
        Icon::Emoji,
        CAPTION_EMOJI_ICON,
        palette(mode).text_secondary,
    ))
    .padding(0)
    .style(styles::icon_button(mode))
    .on_press(Message::TogglePopup(Popup::CaptionEmoji));
    let window = Size::new(state.window_width, state.window_height);
    popover(
        glyph,
        open.then(|| emoji_panel::caption_view(state, window)),
        Anchor::Above,
        emoji_panel::panel_size(window).width,
    )
    .reveal(state.motion.menu())
    .into()
}

fn footer<'a>(mode: ThemeMode, preview: &'a AttachPreview) -> Element<'a, Message> {
    let c = colors(mode);
    let thumbs = preview
        .items
        .iter()
        .enumerate()
        .map(|(index, item)| thumb(mode, item, index, index == preview.selected));
    let add =
        button(container(icon(Icon::Plus, 24.0, palette(mode).text_primary)).center(Length::Fill))
            .width(Length::Fixed(ADD_FILE))
            .height(Length::Fixed(ADD_FILE))
            .padding(0)
            .style(move |_theme, status| button::Style {
                background: matches!(status, button::Status::Hovered)
                    .then(|| Background::Color(palette(mode).row_hover)),
                border: Border {
                    color: c.add_border,
                    width: 1.0,
                    radius: THUMB_RADIUS.into(),
                },
                ..Default::default()
            })
            .on_press(act(PreviewAction::AddMore));
    let strip = scrollable(
        row(thumbs)
            .push(add)
            .spacing(THUMB_GAP)
            .align_y(Alignment::Center),
    )
    .direction(scrollable::Direction::Horizontal(
        scrollable::Scrollbar::new().width(4.0).scroller_width(4.0),
    ));

    container(
        row![
            container(strip).center_x(Length::Fill),
            space().width(Length::Fixed(SCHEDULE_SLOT)),
            send_button(mode, preview.items.len()),
        ]
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(FOOTER_HEIGHT))
    .padding(Padding::from([0.0, TOOLBAR_INSET]))
    .align_y(Alignment::Center)
    .into()
}

fn thumb<'a>(
    mode: ThemeMode,
    item: &'a PreviewItem,
    index: usize,
    selected: bool,
) -> Element<'a, Message> {
    let p = palette(mode);
    let c = colors(mode);
    let (size, border) = if selected {
        (
            THUMB_SELECTED,
            Border {
                color: p.accent,
                width: 3.0,
                radius: THUMB_RADIUS.into(),
            },
        )
    } else {
        (
            THUMB,
            Border {
                color: c.thumb_border,
                width: 1.0,
                radius: THUMB_RADIUS.into(),
            },
        )
    };
    let art: Element<'a, Message> = match &item.thumb {
        Some(handle) => image(handle.clone())
            .content_fit(ContentFit::Cover)
            .width(Length::Fill)
            .height(Length::Fill)
            .border_radius(THUMB_RADIUS - border.width)
            .into(),
        None => container(file_badge(
            p,
            &document_extension(&item.file_name, &item.mime_type),
            THUMB_BADGE,
        ))
        .center(Length::Fill)
        .into(),
    };
    let tile = button(art)
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .padding(border.width)
        .style(move |_theme, _status| button::Style {
            border,
            ..Default::default()
        })
        .on_press(act(PreviewAction::Select(index)));
    let remove = container(
        button(icon(Icon::Close, 14.0, Color::WHITE))
            .padding(3.0)
            .style(|_theme, _status| button::Style {
                background: Some(Background::Color(Color::from_rgba8(0, 0, 0, 0.5))),
                border: border::rounded(radius::PILL),
                ..Default::default()
            })
            .on_press(act(PreviewAction::Remove(index))),
    )
    .width(Length::Fixed(size))
    .align_right(Length::Fixed(size))
    .padding(4.0);
    hover(tile, remove)
}

fn send_button<'a>(mode: ThemeMode, count: usize) -> Element<'a, Message> {
    let p = palette(mode);
    let send = button(container(icon(Icon::Send, 24.0, p.on_accent)).center(Length::Fill))
        .width(Length::Fixed(SEND_SIZE))
        .height(Length::Fixed(SEND_SIZE))
        .padding(0)
        .style(styles::send_button(mode))
        .on_press(act(PreviewAction::Send));
    let badge = container(
        text(count.to_string())
            .size(13.0)
            .font(medium_font())
            .color(color!(0x0a0a0a)),
    )
    .center(Length::Fixed(SEND_BADGE))
    .style(|_| container::Style {
        background: Some(Background::Color(Color::WHITE)),
        border: border::rounded(radius::PILL),
        ..Default::default()
    });
    stack![
        send,
        container(badge)
            .width(Length::Fixed(SEND_SIZE))
            .align_right(Length::Fixed(SEND_SIZE))
    ]
    .into()
}

/// The prompts WA Web centres on the window rather than on the preview.
pub(in crate::views) fn prompt(state: &AppState) -> Option<Element<'_, Message>> {
    let preview = state.active_attach_preview()?;
    let mode = state.theme_mode;
    let p = palette(mode);
    let c = colors(mode);
    let (title, body, buttons): (&str, Option<&str>, Vec<Element<'_, Message>>) =
        match preview.prompt? {
            PreviewPrompt::Discard => (
                "Discard selection?",
                None,
                vec![
                    prompt_button(mode, "Discard", c.discard, false, PreviewAction::Discard),
                    prompt_button(mode, "Cancel", p.accent, true, PreviewAction::KeepEditing),
                ],
            ),
            PreviewPrompt::NotHd => (
                "Can't set to HD",
                Some("This media isn't HD resolution."),
                vec![prompt_ok(mode)],
            ),
            PreviewPrompt::ViewOnceIntro => (
                "View once messages give you more privacy",
                Some(
                    "When you send a photo, video or voice message, it disappears from the chat \
                     after it is opened.\n\nFor added privacy, the recipient can't share, \
                     forward, copy, save, or take a screenshot of it.",
                ),
                vec![prompt_ok(mode)],
            ),
            PreviewPrompt::Quality => return None,
        };
    let card = container(
        column![
            text(title)
                .size(22.0)
                .color(p.text_primary)
                .width(Length::Fill)
                .align_x(Alignment::Center),
        ]
        .push(body.map(|b| {
            text(b)
                .size(DETAIL_TEXT)
                .color(p.text_secondary)
                .width(Length::Fill)
                .align_x(Alignment::Center)
        }))
        .push(space().height(Length::Fixed(8.0)))
        .push(column(buttons).spacing(7.0))
        .spacing(8.0),
    )
    .width(Length::Fixed(PROMPT_WIDTH))
    .padding(Padding {
        top: 24.0,
        right: 16.0,
        bottom: 16.0,
        left: 16.0,
    })
    .style(move |_| container::Style {
        background: Some(Background::Color(c.prompt)),
        border: Border {
            color: p.border_divider,
            width: 1.0,
            radius: PROMPT_RADIUS.into(),
        },
        ..Default::default()
    });
    Some(opaque(container(card).center(Length::Fill)))
}

fn prompt_button<'a>(
    mode: ThemeMode,
    label: &'a str,
    tint: Color,
    emphasized: bool,
    action: PreviewAction,
) -> Element<'a, Message> {
    let p = palette(mode);
    let (border_color, width) = if emphasized {
        (tint, 2.0)
    } else {
        (p.border_divider, 1.0)
    };
    button(container(text(label).size(13.5).font(medium_font()).color(tint)).center(Length::Fill))
        .width(Length::Fill)
        .height(Length::Fixed(PROMPT_BUTTON_HEIGHT))
        .padding(0)
        .style(move |_theme, status| button::Style {
            background: matches!(status, button::Status::Hovered)
                .then(|| Background::Color(p.row_hover)),
            border: Border {
                color: border_color,
                width,
                radius: radius::PILL.into(),
            },
            ..Default::default()
        })
        .on_press(act(action))
        .into()
}

fn prompt_ok<'a>(mode: ThemeMode) -> Element<'a, Message> {
    let p = palette(mode);
    button(
        container(text("OK").size(13.5).font(medium_font()).color(p.on_accent))
            .center(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fixed(PROMPT_BUTTON_HEIGHT))
    .padding(0)
    .style(styles::send_button(mode))
    .on_press(act(PreviewAction::KeepEditing))
    .into()
}
