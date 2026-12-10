use super::FONT_MEDIUM;
use crate::backend::api::StickerItem;
use crate::model::ThemeMode;
use crate::state::attach_preview::PreviewAction;
use crate::state::compose::{ComposeAction, ExpressionTab};
use crate::state::{AppState, Message};
use crate::theme::{EMOJI_FONT, Icon, icon, palette, spacing, styles, typography};
use emojis::Group;
use iced::widget::{
    button, column, container, image, row, scrollable, space, stack, text, text_input,
};
use iced::{Alignment, ContentFit, Element, Length, Padding, Size};
use std::path::Path;
use std::sync::Arc;

const PANEL_WIDTH: f32 = 560.0;
const PANEL_HEIGHT: f32 = 549.0;
const WINDOW_MARGIN: f32 = 16.0;
const COMPOSER_CLEARANCE: f32 = 72.0;
const MAX_COLUMNS: usize = 12;
const CELL: f32 = 44.0;
const STICKER_CELL: f32 = 104.0;
const GRID_INSET: f32 = 12.0;
const SCROLLBAR_GUTTER: f32 = 6.0;
const EMOJI_SIZE: f32 = 26.0;
const TAB_ICON_SIZE: f32 = 22.0;
const SEARCH_HEIGHT: f32 = 44.0;
const SEGMENT_WIDTH: f32 = 70.0;
const SEGMENT_HEIGHT: f32 = 32.0;
const MAX_SEARCH_RESULTS: usize = 160;
pub const REACTION_PICKER_WIDTH: f32 = 380.0;
const REACTION_PICKER_HEIGHT: f32 = 420.0;

struct Category {
    icon: Icon,
    title: &'static str,
    groups: &'static [Group],
}

const CATEGORIES: [Category; 8] = [
    Category {
        icon: Icon::Emoji,
        title: "Smileys & People",
        groups: &[Group::SmileysAndEmotion, Group::PeopleAndBody],
    },
    Category {
        icon: Icon::EmojiNature,
        title: "Animals & Nature",
        groups: &[Group::AnimalsAndNature],
    },
    Category {
        icon: Icon::EmojiFood,
        title: "Food & Drink",
        groups: &[Group::FoodAndDrink],
    },
    Category {
        icon: Icon::EmojiActivity,
        title: "Activity",
        groups: &[Group::Activities],
    },
    Category {
        icon: Icon::EmojiTravel,
        title: "Travel & Places",
        groups: &[Group::TravelAndPlaces],
    },
    Category {
        icon: Icon::EmojiObjects,
        title: "Objects",
        groups: &[Group::Objects],
    },
    Category {
        icon: Icon::EmojiSymbols,
        title: "Symbols",
        groups: &[Group::Symbols],
    },
    Category {
        icon: Icon::EmojiFlags,
        title: "Flags",
        groups: &[Group::Flags],
    },
];

/// One entry of the bottom mode switch. The selected segment takes no press.
struct Segment {
    icon: Icon,
    selected: bool,
    on_press: Option<Message>,
}

pub fn panel_size(window: Size) -> Size {
    Size::new(
        PANEL_WIDTH.min(window.width - WINDOW_MARGIN).max(0.0),
        PANEL_HEIGHT
            .min(window.height - COMPOSER_CLEARANCE)
            .max(0.0),
    )
}

fn columns_for(width: f32) -> usize {
    let fitting = (width - 2.0 * GRID_INSET - SCROLLBAR_GUTTER) / CELL;
    (fitting.max(1.0) as usize).min(MAX_COLUMNS)
}

fn sticker_columns_for(width: f32) -> usize {
    let fitting = (width - 2.0 * GRID_INSET - SCROLLBAR_GUTTER) / STICKER_CELL;
    fitting.max(1.0) as usize
}

fn visible_emojis(category: usize, query: &str) -> Vec<&'static str> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return CATEGORIES
            .get(category)
            .into_iter()
            .flat_map(|category| category.groups)
            .flat_map(|group| group.emojis())
            .map(emojis::Emoji::as_str)
            .collect();
    }
    emojis::iter()
        .filter(|emoji| {
            emoji.name().contains(&query) || emoji.shortcodes().any(|code| code.contains(&query))
        })
        .map(emojis::Emoji::as_str)
        .take(MAX_SEARCH_RESULTS)
        .collect()
}

fn category_tabs<'a>(mode: ThemeMode, selected: Option<usize>) -> Element<'a, Message> {
    let p = palette(mode);
    row(CATEGORIES.iter().enumerate().map(|(index, category)| {
        let active = selected == Some(index);
        let tint = if active {
            p.text_primary
        } else {
            p.text_secondary
        };
        let underline = container(space())
            .width(Length::Fixed(24.0))
            .height(Length::Fixed(3.0))
            .style(styles::tab_underline(mode, active));
        button(
            column![
                container(icon(category.icon, TAB_ICON_SIZE, tint))
                    .height(Length::Fixed(41.0))
                    .center_y(Length::Fixed(41.0)),
                underline,
            ]
            .width(Length::Fill)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .padding(0)
        .style(styles::icon_button(mode))
        .on_press(Message::SelectEmojiGroup(index))
        .into()
    }))
    .into()
}

fn search_field<'a>(mode: ThemeMode, query: &'a str) -> Element<'a, Message> {
    let p = palette(mode);
    let input = text_input("Search emoji", query)
        .size(typography::MENU_ITEM)
        .padding(
            Padding::from([(SEARCH_HEIGHT - typography::MENU_ITEM * 1.3) / 2.0, 16.0]).left(48.0),
        )
        .style(styles::outlined_search_input(mode))
        .on_input(Message::EmojiQueryChanged);
    let glass = container(icon(Icon::Search, 18.0, p.text_secondary))
        .height(Length::Fixed(SEARCH_HEIGHT))
        .center_y(Length::Fixed(SEARCH_HEIGHT))
        .padding(Padding::ZERO.left(18.0));
    container(stack![input, glass])
        .padding(Padding::from([8.0, 15.0]))
        .into()
}

fn empty_note<'a>(mode: ThemeMode, note: &'static str) -> Element<'a, Message> {
    container(
        text(note)
            .size(typography::CHAT_PREVIEW)
            .color(palette(mode).text_secondary),
    )
    .padding(Padding::from([spacing::SM, 4.0]))
    .into()
}

fn emoji_grid<'a>(
    mode: ThemeMode,
    emojis: &[&'static str],
    columns: usize,
    on_pick: &dyn Fn(&'static str) -> Message,
) -> Element<'a, Message> {
    if emojis.is_empty() {
        return empty_note(mode, "No emoji found");
    }
    column(emojis.chunks(columns).map(|chunk| {
        row(chunk.iter().map(|emoji| {
            button(
                container(
                    text(*emoji)
                        .size(EMOJI_SIZE)
                        .font(EMOJI_FONT)
                        .shaping(text::Shaping::Advanced),
                )
                .center_x(Length::Fill)
                .center_y(Length::Fill),
            )
            .width(Length::Fixed(CELL))
            .height(Length::Fixed(CELL))
            .padding(0)
            .style(styles::icon_button(mode))
            .on_press(on_pick(emoji))
            .into()
        }))
        .into()
    }))
    .into()
}

fn sticker_cell<'a>(mode: ThemeMode, sticker: &'a StickerItem) -> Element<'a, Message> {
    let preview = [
        &sticker.attachment.local_path,
        &sticker.attachment.thumb_path,
    ]
    .into_iter()
    .filter_map(|path| path.as_deref())
    .find(|path: &&Path| path.is_file());
    let face: Element<'a, Message> = match preview {
        Some(path) => image(image::Handle::from_path(path))
            .content_fit(ContentFit::Contain)
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
        None => container(
            column![
                icon(Icon::Sticker, 28.0, palette(mode).text_secondary),
                text("Sticker")
                    .size(typography::CHAT_TIME)
                    .color(palette(mode).text_secondary),
            ]
            .align_x(Alignment::Center),
        )
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into(),
    };
    button(face)
        .width(Length::Fixed(STICKER_CELL))
        .height(Length::Fixed(STICKER_CELL))
        .padding(spacing::SM)
        .style(styles::menu_item_button(mode))
        .on_press(Message::Compose(ComposeAction::SendSticker(Arc::clone(
            &sticker.id,
        ))))
        .into()
}

fn sticker_grid<'a>(
    mode: ThemeMode,
    stickers: &'a [StickerItem],
    columns: usize,
) -> Element<'a, Message> {
    if stickers.is_empty() {
        return empty_note(mode, "No stickers yet");
    }
    column(
        stickers
            .chunks(columns)
            .map(|chunk| row(chunk.iter().map(|sticker| sticker_cell(mode, sticker))).into()),
    )
    .into()
}

fn segmented_control<'a>(mode: ThemeMode, selected: ExpressionTab) -> Element<'a, Message> {
    let p = palette(mode);
    let segment = |icon, tab| Segment {
        icon,
        selected: selected == tab,
        on_press: (selected != tab)
            .then_some(Message::Compose(ComposeAction::ShowExpressions(tab))),
    };
    let segments = [
        segment(Icon::Emoji, ExpressionTab::Emoji),
        segment(Icon::Sticker, ExpressionTab::Sticker),
    ];
    let items = row(segments.into_iter().map(|segment| {
        let tint = if segment.selected {
            p.text_primary
        } else {
            p.text_secondary
        };
        let face = container(icon(segment.icon, 18.0, tint))
            .center_x(Length::Fixed(SEGMENT_WIDTH))
            .center_y(Length::Fixed(SEGMENT_HEIGHT));
        match segment.on_press {
            Some(message) => button(face)
                .padding(0)
                .style(styles::icon_button(mode))
                .on_press(message)
                .into(),
            None if segment.selected => face.style(styles::segment_selected(mode)).into(),
            None => face.into(),
        }
    }));
    container(container(items).style(styles::segmented_track(mode)))
        .width(Length::Fill)
        .center_x(Length::Fill)
        .padding(spacing::SM)
        .into()
}

fn heading<'a>(mode: ThemeMode, title: &'static str) -> Element<'a, Message> {
    container(
        text(title)
            .size(typography::MENU_ITEM)
            .font(FONT_MEDIUM)
            .color(palette(mode).text_secondary),
    )
    .padding(Padding::from([8.0, 4.0]))
    .into()
}

fn results_area<'a>(mode: ThemeMode, results: Element<'a, Message>) -> Element<'a, Message> {
    scrollable(
        container(results)
            .width(Length::Fill)
            .padding(Padding::ZERO.left(GRID_INSET)),
    )
    .direction(styles::thin_scrollbar())
    .style(styles::scrollbar(mode))
    .height(Length::Fill)
    .into()
}

/// The send preview's picker only offers emoji, and every pick lands in the caption.
pub fn caption_view(state: &AppState, window: Size) -> Element<'_, Message> {
    let size = panel_size(window);
    let content = emoji_browser(state, columns_for(size.width), &|emoji| {
        Message::AttachPreview(PreviewAction::AppendToCaption(emoji))
    });
    container(content.height(Length::Fill))
        .width(Length::Fill)
        .height(Length::Fixed(size.height))
        .style(styles::menu_panel(state.theme_mode))
        .into()
}

pub fn view(state: &AppState, window: Size) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let size = panel_size(window);

    let content = match state.expression_tab {
        ExpressionTab::Emoji => emoji_browser(state, columns_for(size.width), &|emoji| {
            Message::InsertEmoji(emoji.to_string())
        }),
        ExpressionTab::Sticker => {
            let grid = sticker_grid(
                mode,
                &state.library.stickers,
                sticker_columns_for(size.width),
            );
            column![results_area(
                mode,
                column![heading(mode, "Stickers"), grid].into()
            )]
        }
    };

    container(column![
        content.height(Length::Fill),
        segmented_control(mode, state.expression_tab),
    ])
    .width(Length::Fill)
    .height(Length::Fixed(size.height))
    .style(styles::menu_panel(mode))
    .into()
}

/// The full picker behind the "+" after a message's quick reactions; a pick reacts with it.
pub fn reaction_picker<'a>(state: &'a AppState, message_id: &'a Arc<str>) -> Element<'a, Message> {
    let react = |emoji: &'static str| {
        Message::PopupAction(Box::new(Message::SendReaction {
            message_id: Arc::clone(message_id),
            emoji: emoji.to_string(),
        }))
    };
    container(emoji_browser(state, columns_for(REACTION_PICKER_WIDTH), &react).height(Length::Fill))
        .width(Length::Fixed(REACTION_PICKER_WIDTH))
        .height(Length::Fixed(REACTION_PICKER_HEIGHT))
        .style(styles::menu_panel(state.theme_mode))
        .into()
}

fn emoji_browser<'a>(
    state: &'a AppState,
    columns: usize,
    on_pick: &dyn Fn(&'static str) -> Message,
) -> iced::widget::Column<'a, Message> {
    let mode = state.theme_mode;
    let query = state.emoji_query.as_str();
    let category = state.emoji_group;
    let searching = !query.trim().is_empty();
    let title = if searching {
        "Search results"
    } else {
        CATEGORIES.get(category).map_or("", |found| found.title)
    };
    let grid = emoji_grid(mode, &visible_emojis(category, query), columns, on_pick);
    column![
        container(category_tabs(mode, (!searching).then_some(category)))
            .padding(Padding::ZERO.top(4.0)),
        search_field(mode, query),
        results_area(mode, column![heading(mode, title), grid].into()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_category_tab_lists_emojis() {
        for category in 0..CATEGORIES.len() {
            assert!(
                !visible_emojis(category, "").is_empty(),
                "category {category}"
            );
        }
    }

    #[test]
    fn every_emoji_group_is_reachable_from_a_tab() {
        let listed: usize = (0..CATEGORIES.len())
            .map(|category| visible_emojis(category, "").len())
            .sum();
        assert_eq!(listed, emojis::iter().count());
    }

    #[test]
    fn search_matches_across_categories_and_reports_no_results() {
        assert!(visible_emojis(0, "Rocket").contains(&"🚀"));
        assert!(visible_emojis(0, "zzzz-nothing").is_empty());
    }

    #[test]
    fn panel_shrinks_with_the_window_and_drops_columns_to_fit() {
        let roomy = panel_size(Size::new(1440.0, 900.0));
        assert_eq!(roomy, Size::new(PANEL_WIDTH, PANEL_HEIGHT));
        assert_eq!(columns_for(roomy.width), MAX_COLUMNS);

        let small = panel_size(Size::new(420.0, 400.0));
        assert!(small.width <= 420.0 && small.height <= 400.0);
        assert!(columns_for(small.width) as f32 * CELL <= small.width);
        assert!(sticker_columns_for(small.width) as f32 * STICKER_CELL <= small.width);
    }
}
