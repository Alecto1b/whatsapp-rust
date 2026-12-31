//! The Media hub modal, after WA Web's `WAWebMediaHubModal`: a 80% window card with
//! Media, Docs and Links tabs over every chat, searched by sender or caption.

use super::avatar::{AvatarSubject, avatar};
use super::ellipsis::ellipsis;
use super::media_panel::{FileState, openable_url, reveal, size_label};
use super::menus::{self, MenuEntry};
use super::popover::{Anchor, popover};
use super::secondary::sender_photo;
use super::{FONT_BOLD, FONT_MEDIUM, horizontal_divider};
use crate::model::{
    HubItem, HubSection, HubSort, HubTab, MediaAttachment, MediaKind, MessageContent, Popup,
    SentBy, ThemeMode, message_links,
};
use crate::state::media_hub::{HUB_LIST_ID, HUB_SEARCH_ID, HubAction, MediaHub};
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, palette, radius, spacing, styles, typography};
use crate::timefmt;
use chrono::{Datelike, Days, NaiveDate};
use iced::widget::{
    button, column, container, image, mouse_area, opaque, row, scrollable, space, stack, text,
    text_input,
};
use iced::{Alignment, Background, Border, Color, ContentFit, Element, Length, Padding};

const SIZE_SHARE: f32 = 0.8;
const MIN_WIDTH: f32 = 700.0;
const MAX_WIDTH: f32 = 1280.0;
const MIN_HEIGHT: f32 = 480.0;
const MAX_HEIGHT: f32 = 1200.0;
const CARD_RADIUS: f32 = 16.0;
const PAD: f32 = 24.0;
const TOP_BAR_HEIGHT: f32 = 72.0;
const GRID_COLUMNS: usize = 5;
const GRID_GAP: f32 = 2.0;
const ROW_HEIGHT: f32 = 72.0;
const ROW_AVATAR: f32 = 28.0;
const LINK_THUMB: f32 = 48.0;
const BUTTON: f32 = 40.0;
const COLUMNS: [u16; 3] = [5, 4, 4];
const ACTIONS_WIDTH: f32 = 168.0;

#[derive(Clone, Copy)]
struct Hub<'a> {
    state: &'a AppState,
    hub: &'a MediaHub,
    mode: ThemeMode,
    cell: f32,
    now: i64,
}

fn action(action: HubAction) -> Message {
    Message::MediaHub(action)
}

fn side(window: f32, min: f32, max: f32) -> f32 {
    (window * SIZE_SHARE).clamp(min, max).min(window)
}

pub fn view<'a>(state: &'a AppState, hub: &'a MediaHub) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let width = side(state.window_width, MIN_WIDTH, MAX_WIDTH);
    let height = side(state.window_height, MIN_HEIGHT, MAX_HEIGHT);
    let gaps = GRID_GAP * (GRID_COLUMNS - 1) as f32;
    let context = Hub {
        state,
        hub,
        mode,
        cell: ((width - 2.0 * PAD - gaps) / GRID_COLUMNS as f32).floor(),
        now: wacore::time::now_secs(),
    };
    let card = container(column![
        top_bar(context),
        horizontal_divider(mode),
        body(context),
    ])
    .width(Length::Fixed(width))
    .height(Length::Fixed(height))
    .clip(true)
    .style(move |_theme| {
        let p = palette(mode);
        container::Style {
            background: Some(Background::Color(p.surface_default)),
            text_color: Some(p.text_primary),
            border: Border {
                color: p.border_divider,
                width: 1.0,
                radius: CARD_RADIUS.into(),
            },
            ..Default::default()
        }
    });

    opaque(
        mouse_area(container(opaque(card)).center(Length::Fill)).on_press(action(HubAction::Close)),
    )
}

fn tool<'a>(mode: ThemeMode, kind: Icon, press: Message) -> button::Button<'a, Message> {
    button(container(icon(kind, 22.0, palette(mode).text_secondary)).center(Length::Fill))
        .width(Length::Fixed(BUTTON))
        .height(Length::Fixed(BUTTON))
        .padding(0)
        .style(styles::icon_button(mode))
        .on_press(press)
}

fn top_bar(context: Hub<'_>) -> Element<'_, Message> {
    let Hub { hub, mode, .. } = context;
    let p = palette(mode);
    let close = tool(mode, Icon::Close, action(HubAction::Close));
    let bar = match &hub.search {
        Some(query) => {
            let hint = match hub.tab {
                HubTab::Docs => "Search by sender, caption or filename",
                HubTab::Media | HubTab::Links => "Search by sender or caption",
            };
            row![
                tool(mode, Icon::Back, action(HubAction::CloseSearch)),
                text_input(hint, query)
                    .id(HUB_SEARCH_ID)
                    .on_input(|query| action(HubAction::SearchInput(query)))
                    .padding(Padding::from([spacing::SM, spacing::MD]))
                    .size(typography::MESSAGE_BODY)
                    .style(styles::outlined_search_input(mode)),
                sort_button(context),
                close,
            ]
        }
        None => {
            let subtitle = match hub.tab {
                HubTab::Media => "Media from all chats",
                HubTab::Docs => "Docs from all chats",
                HubTab::Links => "Links from all chats",
            };
            row![
                column![
                    text("Media")
                        .size(typography::PANEL_HEADER)
                        .font(FONT_BOLD)
                        .color(p.text_primary),
                    text(subtitle)
                        .size(typography::CONV_SUBTITLE)
                        .color(p.text_secondary),
                ]
                .width(Length::Fill),
                tabs(mode, hub.tab),
                container(
                    row![
                        tool(mode, Icon::Search, action(HubAction::OpenSearch)),
                        sort_button(context),
                        close,
                    ]
                    .spacing(spacing::XS),
                )
                .align_right(Length::Fill),
            ]
        }
    };
    container(bar.spacing(spacing::MD).align_y(Alignment::Center))
        .width(Length::Fill)
        .height(Length::Fixed(TOP_BAR_HEIGHT))
        .padding(Padding::from([0.0, PAD]))
        .center_y(Length::Fixed(TOP_BAR_HEIGHT))
        .into()
}

fn tabs<'a>(mode: ThemeMode, active: HubTab) -> Element<'a, Message> {
    let chips = [
        (HubTab::Media, "Media"),
        (HubTab::Docs, "Docs"),
        (HubTab::Links, "Links"),
    ]
    .into_iter()
    .map(|(tab, label)| {
        button(text(label).size(typography::FILTER_CHIP).font(FONT_MEDIUM))
            .padding(Padding::from([6.0, spacing::LG]))
            .style(styles::filter_chip(mode, tab == active))
            .on_press(action(HubAction::SelectTab(tab)))
            .into()
    });
    row(chips).spacing(spacing::SM).into()
}

fn sort_button(context: Hub<'_>) -> Element<'_, Message> {
    let Hub {
        state, hub, mode, ..
    } = context;
    let open = state.popup == Popup::MediaHubSort;
    popover(
        tool(mode, Icon::Sort, Message::TogglePopup(Popup::MediaHubSort)),
        open.then(|| sort_menu(mode, hub, state.motion.menu())),
        Anchor::BelowRight,
        menus::MENU_WIDTH,
    )
    .reveal(state.motion.menu())
    .into()
}

fn sort_menu<'a>(mode: ThemeMode, hub: &MediaHub, reveal: f32) -> Element<'a, Message> {
    let p = palette(mode);
    let option = |label: &'static str, selected: bool, press: HubAction| {
        let tint = if selected {
            p.text_primary
        } else {
            Color::TRANSPARENT
        };
        MenuEntry::new(Icon::CheckSingle, label, action(press)).tint(tint)
    };
    let senders = [
        ("All", SentBy::All),
        ("You", SentBy::You),
        ("Others", SentBy::Others),
    ]
    .map(|(label, sent_by)| option(label, hub.sent_by == sent_by, HubAction::SentBy(sent_by)));
    let orders = [
        ("Newest", HubSort::Newest),
        ("Oldest", HubSort::Oldest),
        ("Largest", HubSort::Largest),
    ]
    .into_iter()
    .filter(|(_, sort)| hub.tab != HubTab::Links || *sort != HubSort::Largest)
    .map(|(label, sort)| option(label, hub.sort == sort, HubAction::Sort(sort)));

    let heading = |label: &'static str| -> Element<'a, Message> {
        container(
            text(label)
                .size(typography::CHAT_TIME)
                .color(p.text_secondary),
        )
        .padding(Padding::from([spacing::SM, spacing::MD]))
        .into()
    };
    let items = std::iter::once(heading("Sent by"))
        .chain(senders.map(|entry| menus::menu_item(mode, entry, reveal)))
        .chain([horizontal_divider(mode), heading("Sort by")])
        .chain(orders.map(|entry| menus::menu_item(mode, entry, reveal)));
    container(column(items))
        .width(Length::Fixed(200.0))
        .padding(5.0)
        .style(styles::menu_panel(mode))
        .into()
}

fn visible<'a>(context: Hub<'a>, section: HubSection) -> Vec<&'a HubItem> {
    context
        .hub
        .list(section)
        .items
        .iter()
        .filter(|item| item.expires_at.is_none_or(|at| at > context.now))
        .collect()
}

fn body(context: Hub<'_>) -> Element<'_, Message> {
    let Hub { hub, mode, .. } = context;
    let searching = hub.needle().is_some();
    let found: Vec<(HubSection, Vec<&HubItem>)> = hub
        .sections()
        .iter()
        .map(|section| (*section, visible(context, *section)))
        .filter(|(_, items)| !items.is_empty())
        .collect();
    let listed = hub.list(HubSection::Listing);
    // Scrolling asks for the next page, but a listing that fits cannot be scrolled.
    let view_more = (!searching && listed.next.is_some() && !listed.loading)
        .then(|| more_button(mode, "View more", HubSection::Listing));
    if found.is_empty() && view_more.is_none() {
        return if hub.loading() {
            container(
                text("Loading")
                    .size(typography::CHAT_PREVIEW)
                    .color(palette(mode).text_secondary),
            )
            .center(Length::Fill)
            .into()
        } else {
            no_results(mode, hub.tab)
        };
    }

    let sections = found.into_iter().map(|(section, items)| match section {
        HubSection::Listing => listing(context, &items),
        HubSection::Names => results(context, section, "Contact or group names", &items),
        HubSection::Text => results(context, section, "Caption", &items),
    });
    let header = (!searching).then(|| column_header(mode, hub.tab)).flatten();
    let more = hub
        .sections()
        .iter()
        .any(|section| hub.list(*section).next.is_some());
    let footer = (searching || !more).then(|| footer(mode, hub.tab));
    let content = column![]
        .push(header)
        .extend(sections)
        .push(view_more)
        .push(footer)
        .padding(Padding::from([spacing::MD, PAD]))
        .width(Length::Fill);

    let list = scrollable(content)
        .id(HUB_LIST_ID)
        .height(Length::Fill)
        .direction(styles::thin_scrollbar())
        .style(styles::scrollbar(mode));
    if searching {
        return list.into();
    }
    list.on_scroll(|viewport| {
        let from_end = viewport.content_bounds().height
            - viewport.bounds().height
            - viewport.absolute_offset().y;
        action(HubAction::Scrolled(from_end))
    })
    .into()
}

// Web's help describes a recent window; our query walks eligible locally
// cached message history, with no message-age cutoff or completeness proof.
// Do not tell users that an older cached result cannot appear here.
// https://faq.whatsapp.com/842274731791640/?cms_platform=web
fn cached_history_detail(tab: HubTab) -> &'static str {
    match tab {
        HubTab::Media => {
            "Uses locally cached message history. More photos and videos may be in your chats or on your phone."
        }
        HubTab::Docs => {
            "Uses locally cached message history. More documents may be in your chats or on your phone."
        }
        HubTab::Links => {
            "Uses locally cached message history. More links may be in your chats or on your phone."
        }
    }
}

fn no_results<'a>(mode: ThemeMode, tab: HubTab) -> Element<'a, Message> {
    let p = palette(mode);
    container(
        column![
            icon(Icon::MediaLibrary, 64.0, p.text_muted),
            text("No results to show")
                .size(typography::SECTION_TITLE)
                .font(FONT_BOLD)
                .color(p.text_primary),
            text(cached_history_detail(tab))
                .size(typography::CHAT_PREVIEW)
                .color(p.text_secondary),
        ]
        .spacing(spacing::MD)
        .align_x(Alignment::Center),
    )
    .center(Length::Fill)
    .into()
}

fn footer<'a>(mode: ThemeMode, tab: HubTab) -> Element<'a, Message> {
    let p = palette(mode);
    container(
        column![
            text("Results from cached history")
                .size(typography::CHAT_PREVIEW)
                .font(FONT_MEDIUM)
                .color(p.text_primary),
            text(cached_history_detail(tab))
                .size(typography::FILTER_CHIP)
                .color(p.text_secondary),
        ]
        .spacing(spacing::XS)
        .align_x(Alignment::Center),
    )
    .width(Length::Fill)
    .center_x(Length::Fill)
    .padding(spacing::XXL)
    .into()
}

/// WA Web's headings for a list in date order: nothing over today's, then
/// yesterday, the week before and one heading per month.
fn period(at: NaiveDate, today: NaiveDate) -> Option<(String, String)> {
    let full = |date: NaiveDate| date.format("%B %-d, %Y").to_string();
    let range = |from: NaiveDate, to: NaiveDate| {
        if (from.year(), from.month()) == (to.year(), to.month()) {
            format!("{} – {}, {}", from.format("%B %-d"), to.day(), to.year())
        } else {
            format!("{} – {}", from.format("%B %-d"), full(to))
        }
    };
    let back = |days| today.checked_sub_days(Days::new(days)).unwrap_or(today);
    match today.signed_duration_since(at).num_days() {
        ..=0 => None,
        1 => Some(("Yesterday".to_string(), full(at))),
        2..=7 => Some(("Last week".to_string(), range(back(7), back(2)))),
        _ => {
            let first = at.with_day(1).unwrap_or(at);
            let last = first
                .checked_add_months(chrono::Months::new(1))
                .and_then(|next| next.pred_opt())
                .unwrap_or(at);
            let month = if at.year() == today.year() {
                at.format("%B")
            } else {
                at.format("%B %Y")
            };
            Some((month.to_string(), range(first, last)))
        }
    }
}

fn listing<'a>(context: Hub<'a>, items: &[&'a HubItem]) -> Element<'a, Message> {
    if context.hub.sort == HubSort::Largest {
        return entries(context, HubSection::Listing, items);
    }
    let p = palette(context.mode);
    let today = timefmt::wall_clock(context.now).date();
    let period_of =
        |item: &&HubItem| period(timefmt::wall_clock(item.message.timestamp).date(), today);
    let groups = items
        .chunk_by(|a, b| period_of(a) == period_of(b))
        .map(|group| {
            let heading = group.first().and_then(period_of).map(|(title, dates)| {
                container(
                    row![
                        text(title)
                            .size(typography::SECTION_TITLE)
                            .font(FONT_MEDIUM)
                            .color(p.text_primary),
                        text(dates)
                            .size(typography::CHAT_TIME)
                            .color(p.text_secondary),
                    ]
                    .spacing(spacing::SM)
                    .align_y(Alignment::Center),
                )
                .padding(Padding::from([spacing::MD, 0.0]))
            });
            column![]
                .push(heading)
                .push(entries(context, HubSection::Listing, group))
                .into()
        });
    column(groups).spacing(spacing::SM).into()
}

fn more_button<'a>(
    mode: ThemeMode,
    label: &'static str,
    section: HubSection,
) -> Element<'a, Message> {
    container(
        button(text(label).size(typography::FILTER_CHIP))
            .style(styles::secondary_pill_button(mode))
            .on_press(action(HubAction::LoadMore(section))),
    )
    .padding(Padding::from([spacing::SM, 0.0]))
    .into()
}

fn results<'a>(
    context: Hub<'a>,
    section: HubSection,
    title: &'static str,
    items: &[&'a HubItem],
) -> Element<'a, Message> {
    let p = palette(context.mode);
    let more = context
        .hub
        .list(section)
        .next
        .is_some()
        .then(|| more_button(context.mode, "View more results", section));
    column![
        container(
            text(title)
                .size(typography::SECTION_TITLE)
                .font(FONT_MEDIUM)
                .color(p.text_secondary),
        )
        .padding(Padding::from([spacing::MD, 0.0])),
        entries(context, section, items),
    ]
    .push(more)
    .into()
}

fn entries<'a>(
    context: Hub<'a>,
    section: HubSection,
    items: &[&'a HubItem],
) -> Element<'a, Message> {
    match context.hub.tab {
        HubTab::Media => {
            let rows = items.chunks(GRID_COLUMNS).map(|chunk| {
                row(chunk.iter().map(|item| tile(context, section, item)))
                    .spacing(GRID_GAP)
                    .into()
            });
            column(rows).spacing(GRID_GAP).into()
        }
        HubTab::Docs => column(items.iter().filter_map(|item| document_row(context, item))).into(),
        HubTab::Links => column(items.iter().flat_map(|item| link_rows(context, item))).into(),
    }
}

fn item_ids(item: &HubItem) -> Popup {
    Popup::MediaHubItem(item.message.chat_id.clone(), item.message.id.clone())
}

fn go_to(item: &HubItem) -> Message {
    action(HubAction::GoToMessage {
        chat_id: item.message.chat_id.clone(),
        message_id: item.message.id.clone(),
    })
}

fn download(item: &HubItem) -> Message {
    action(HubAction::Download {
        chat_id: item.message.chat_id.clone(),
        message_id: item.message.id.clone(),
    })
}

fn can_download(context: Hub<'_>) -> bool {
    !context.state.is_demo_mode()
}

fn file_press(context: Hub<'_>, item: &HubItem, file: FileState<'_>) -> Option<Message> {
    match file {
        FileState::Local(path) => reveal(path),
        FileState::Remote => can_download(context).then(|| download(item)),
        FileState::Downloading => None,
    }
}

/// The row or tile with its menu, opened by a right click or its chevron.
fn with_menu<'a>(
    context: Hub<'a>,
    item: &'a HubItem,
    content: impl Into<Element<'a, Message>>,
    link: Option<String>,
) -> Element<'a, Message> {
    let Hub { state, mode, .. } = context;
    let open = state.popup == item_ids(item);
    let menu = open.then(|| {
        let go = MenuEntry::new(Icon::Chats, "Go to message", go_to(item));
        let open_link = link.map(|url| {
            MenuEntry::new(Icon::Search, "Open link in browser", Message::OpenLink(url))
        });
        let file = match &item.message.content {
            MessageContent::Media { attachment, .. } => {
                let file = FileState::of(attachment);
                file_press(context, item, file)
                    .map(|press| MenuEntry::new(Icon::Download, file.label(true), press))
            }
            _ => None,
        };
        let entries = std::iter::once(go).chain(open_link).chain(file).collect();
        menus::menu_panel(mode, entries, state.motion.menu())
    });
    popover(content, menu, Anchor::Cursor, menus::MENU_WIDTH)
        .reveal(state.motion.menu())
        .on_right_click(Message::TogglePopup(item_ids(item)))
        .into()
}

fn preview(attachment: &MediaAttachment) -> Option<image::Handle> {
    let local = (attachment.kind == MediaKind::Image)
        .then_some(attachment.local_path.as_deref())
        .flatten();
    attachment
        .thumb_path
        .as_deref()
        .into_iter()
        .chain(local)
        .find(|path| path.is_file())
        .map(image::Handle::from_path)
        .or_else(|| {
            attachment
                .thumbnail
                .as_ref()
                .map(|thumbnail| thumbnail.blurred().clone())
        })
}

fn clock(seconds: u32) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn tile<'a>(context: Hub<'a>, section: HubSection, item: &'a HubItem) -> Element<'a, Message> {
    let Hub {
        hub, mode, cell, ..
    } = context;
    let p = palette(mode);
    let MessageContent::Media { attachment, .. } = &item.message.content else {
        return space().into();
    };
    let video = attachment.kind == MediaKind::Video;
    let face: Element<'a, Message> = match preview(attachment) {
        Some(handle) => image(handle)
            .width(Length::Fill)
            .height(Length::Fill)
            .content_fit(ContentFit::Cover)
            .into(),
        None => container(icon(
            if video { Icon::Video } else { Icon::Image },
            28.0,
            p.text_secondary,
        ))
        .center(Length::Fill)
        .into(),
    };
    let file = FileState::of(attachment);
    let status = match file {
        FileState::Local(_) => None,
        FileState::Downloading | FileState::Remote => Some(file.label(can_download(context))),
    };
    let duration = video.then(|| {
        attachment
            .duration_secs
            .map_or_else(|| "Video".to_string(), clock)
    });
    let size = (hub.sort == HubSort::Largest)
        .then_some(attachment.file_size_bytes)
        .flatten()
        .map(size_label);
    let notes: Vec<String> = status
        .map(ToOwned::to_owned)
        .into_iter()
        .chain(duration)
        .chain(size)
        .collect();
    let badge = (!notes.is_empty()).then(|| {
        container(
            container(text(notes.join(" · ")).size(typography::CHAT_TIME))
                .padding(Padding::from([spacing::XXS, spacing::SM]))
                .style(|_theme| container::Style {
                    background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.6))),
                    text_color: Some(Color::WHITE),
                    border: iced::border::rounded(radius::QUOTE),
                    ..Default::default()
                }),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_bottom(Length::Fill)
        .padding(spacing::XS)
    });
    let surface = container(space())
        .width(Length::Fixed(cell))
        .height(Length::Fixed(cell))
        .style(styles::surface_elevated(mode));
    // Iced clips the stack's upper layers to the base tile. Put the
    // cover-scaled thumbnail on one of those layers for the software renderer.
    let content = button(stack![surface, face].push(badge).clip(true))
        .padding(0)
        .style(styles::menu_item_button(mode))
        .on_press_maybe(context.hub.tile_action(section, item).map(action));
    with_menu(context, item, content, None)
}

/// Exercise the same button/stack as the live UI, without opening an account or a window.
#[cfg(test)]
pub(crate) fn click_hub_tile_for_test(
    state: &AppState,
    section: HubSection,
    index: usize,
) -> Option<HubAction> {
    let hub = state.library.media_hub.as_ref()?;
    let item = hub.list(section).items.get(index)?;
    let context = Hub {
        state,
        hub,
        mode: state.theme_mode,
        cell: 100.0,
        now: wacore::time::now_secs(),
    };
    let mut ui = iced_test::simulator(tile(context, section, item));
    ui.point_at(iced::Point::new(40.0, 40.0));
    let _ = ui.simulate(iced_test::simulator::click());
    let mut actions = ui.into_messages().filter_map(|m| match m {
        Message::MediaHub(action) => Some(action),
        _ => None,
    });
    let picked = actions.next();
    assert!(
        actions.next().is_none(),
        "one tile click emitted multiple hub actions"
    );
    picked
}

fn column_header<'a>(mode: ThemeMode, tab: HubTab) -> Option<Element<'a, Message>> {
    let p = palette(mode);
    let names = match tab {
        HubTab::Media => return None,
        HubTab::Docs => ["Doc", "Caption", "Sent by"],
        HubTab::Links => ["Link", "Message", "Sent by"],
    };
    let cells = names.into_iter().zip(COLUMNS).map(|(name, portion)| {
        text(name)
            .size(typography::CHAT_TIME)
            .font(FONT_MEDIUM)
            .color(p.text_secondary)
            .width(Length::FillPortion(portion))
            .into()
    });
    Some(
        column![
            row(cells.chain([space().width(Length::Fixed(ACTIONS_WIDTH)).into()]))
                .spacing(spacing::MD)
                .padding(Padding::from([spacing::SM, spacing::MD])),
            horizontal_divider(mode),
        ]
        .into(),
    )
}

fn sent_by<'a>(context: Hub<'a>, item: &'a HubItem) -> Element<'a, Message> {
    let Hub {
        state, mode, now, ..
    } = context;
    let p = palette(mode);
    let message = &item.message;
    let sender = if message.from_me {
        "You"
    } else if item.is_group {
        message.sender_name.as_ref()
    } else {
        item.chat_title.as_ref()
    };
    let name = if item.is_group {
        format!("{sender} • {}", item.chat_title)
    } else {
        sender.to_string()
    };
    let at = timefmt::wall_clock(message.timestamp);
    let when = format!(
        "{} at {}",
        timefmt::date_separator(at, timefmt::wall_clock(now)),
        timefmt::hour_minute(at)
    );
    row![
        avatar(
            mode,
            AvatarSubject::Initial {
                letter: sender.chars().find(|c| c.is_alphabetic()).unwrap_or('?'),
                color_idx: message.sender_color_idx,
            },
            sender_photo(state, message),
            ROW_AVATAR,
        ),
        column![
            ellipsis(&name, typography::CHAT_PREVIEW, p.text_primary),
            ellipsis(&when, typography::CHAT_TIME, p.text_secondary),
        ]
        .spacing(spacing::XXS),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center)
    .width(Length::FillPortion(COLUMNS[2]))
    .into()
}

/// A click on the row goes to the message, like every cell without its own.
fn row_frame<'a>(
    context: Hub<'a>,
    item: &'a HubItem,
    lead: Element<'a, Message>,
    middle: Element<'a, Message>,
    trailing: Element<'a, Message>,
    link: Option<String>,
) -> Element<'a, Message> {
    let mode = context.mode;
    let menu = tool(
        mode,
        Icon::ChevronDown,
        Message::TogglePopup(item_ids(item)),
    );
    let actions = row![container(trailing).align_right(Length::Fill), menu]
        .spacing(spacing::SM)
        .align_y(Alignment::Center)
        .width(Length::Fixed(ACTIONS_WIDTH));
    let content = button(
        row![
            lead,
            container(middle).width(Length::FillPortion(COLUMNS[1])),
            sent_by(context, item),
            actions,
        ]
        .spacing(spacing::MD)
        .align_y(Alignment::Center)
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fixed(ROW_HEIGHT))
    .padding(Padding::from([0.0, spacing::MD]))
    .style(styles::chat_row(mode, false))
    .on_press(go_to(item));
    with_menu(context, item, content, link)
}

fn text_button<'a>(
    mode: ThemeMode,
    label: &'a str,
    press: Option<Message>,
) -> Element<'a, Message> {
    button(
        text(label)
            .size(typography::CHAT_TIME)
            .color(palette(mode).accent),
    )
    .padding(spacing::XS)
    .style(styles::icon_button(mode))
    .on_press_maybe(press)
    .into()
}

fn cell_button<'a>(content: impl Into<Element<'a, Message>>) -> button::Button<'a, Message> {
    button(content)
        .padding(0)
        .style(|_, _| button::Style::default())
}

fn file_type(attachment: &MediaAttachment) -> String {
    attachment
        .file_name
        .as_deref()
        .and_then(|name| name.rsplit_once('.'))
        .map(|(_, extension)| extension)
        .or_else(|| attachment.mime_type.rsplit('/').next())
        .unwrap_or_default()
        .to_uppercase()
}

fn document_row<'a>(context: Hub<'a>, item: &'a HubItem) -> Option<Element<'a, Message>> {
    let mode = context.mode;
    let p = palette(mode);
    let MessageContent::Media {
        attachment,
        caption,
    } = &item.message.content
    else {
        return None;
    };
    let file = FileState::of(attachment);
    let name = attachment.file_name.as_deref().unwrap_or("Untitled");
    let details = attachment.file_size_bytes.map_or_else(
        || file_type(attachment),
        |bytes| format!("{} • {}", size_label(bytes), file_type(attachment)),
    );
    let lead = cell_button(
        row![
            icon(Icon::Document, 32.0, p.text_secondary),
            column![
                ellipsis(name, typography::CHAT_PREVIEW, p.text_primary),
                text(details)
                    .size(typography::CHAT_TIME)
                    .color(p.text_secondary),
            ]
            .spacing(spacing::XXS),
        ]
        .spacing(spacing::MD)
        .align_y(Alignment::Center),
    )
    .width(Length::FillPortion(COLUMNS[0]))
    .on_press_maybe(file_press(context, item, file));
    let caption = caption
        .as_deref()
        .filter(|caption| !caption.trim().is_empty() && *caption != name)
        .map_or_else(
            || "No caption".to_string(),
            |caption| format!("“{caption}”"),
        );
    let middle = ellipsis(&caption, typography::CHAT_PREVIEW, p.text_secondary);
    let trailing = text_button(
        mode,
        file.label(can_download(context)),
        file_press(context, item, file),
    );
    Some(row_frame(
        context,
        item,
        lead.into(),
        middle.into(),
        trailing,
        None,
    ))
}

fn domain(url: &str) -> Option<String> {
    let parsed = url::Url::parse(&openable_url(url)).ok()?;
    let host = parsed.host_str()?;
    Some(host.strip_prefix("www.").unwrap_or(host).to_string())
}

fn link_rows<'a>(
    context: Hub<'a>,
    item: &'a HubItem,
) -> impl Iterator<Item = Element<'a, Message>> {
    message_links(&item.message.content)
        .into_iter()
        .enumerate()
        .map(move |(index, url)| link_row(context, item, index, url))
}

fn link_row<'a>(
    context: Hub<'a>,
    item: &'a HubItem,
    index: usize,
    url: String,
) -> Element<'a, Message> {
    let mode = context.mode;
    let p = palette(mode);
    let (body, shown) = match &item.message.content {
        MessageContent::Link { text, preview } => {
            (text.as_str(), (index == 0).then_some(preview.as_ref()))
        }
        MessageContent::Text(text) => (text.as_str(), None),
        MessageContent::Media { caption, .. } => (caption.as_deref().unwrap_or_default(), None),
        _ => ("", None),
    };
    let target = openable_url(&url);
    let thumbnail: Element<'a, Message> = match shown.and_then(|preview| preview.thumbnail.as_ref())
    {
        Some(thumbnail) => image(thumbnail.picture().clone())
            .width(Length::Fixed(LINK_THUMB))
            .height(Length::Fixed(LINK_THUMB))
            .content_fit(ContentFit::Cover)
            .border_radius(radius::QUOTE)
            .into(),
        None => container(icon(Icon::Link, 22.0, p.text_secondary))
            .center_x(Length::Fixed(LINK_THUMB))
            .center_y(Length::Fixed(LINK_THUMB))
            .style(styles::surface_elevated(mode))
            .into(),
    };
    let title = shown
        .and_then(|preview| preview.title.as_deref())
        .unwrap_or(&url);
    let site =
        domain(&url).map(|domain| ellipsis(&domain, typography::CHAT_TIME, p.text_secondary));
    let lead = cell_button(
        row![
            thumbnail,
            column![ellipsis(title, typography::CHAT_PREVIEW, p.accent)]
                .push(site)
                .spacing(spacing::XXS),
        ]
        .spacing(spacing::MD)
        .align_y(Alignment::Center),
    )
    .width(Length::FillPortion(COLUMNS[0]))
    .on_press(Message::OpenLink(target.clone()));
    let middle = ellipsis(body, typography::CHAT_PREVIEW, p.text_secondary);
    let trailing = text_button(
        mode,
        "Open in browser",
        Some(Message::OpenLink(target.clone())),
    );
    row_frame(
        context,
        item,
        lead.into(),
        middle.into(),
        trailing,
        Some(target),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_scope_copy_is_truthful_for_each_media_hub_tab() {
        for (tab, detail, old_title, old_find) in [
            (
                HubTab::Media,
                "Uses locally cached message history. More photos and videos may be in your chats or on your phone.",
                "Recent media only",
                "media",
            ),
            (
                HubTab::Docs,
                "Uses locally cached message history. More documents may be in your chats or on your phone.",
                "Recent docs only",
                "docs",
            ),
            (
                HubTab::Links,
                "Uses locally cached message history. More links may be in your chats or on your phone.",
                "Recent links only",
                "links",
            ),
        ] {
            let mut empty = iced_test::Simulator::with_size(
                iced::Settings::default(),
                (1000.0, 500.0),
                no_results(ThemeMode::Dark, tab),
            );
            assert!(empty.find("No results to show").is_ok());
            assert!(empty.find(detail).is_ok());
            assert!(empty.find("No recent results").is_err());
            let old_hint =
                format!("To find {old_find} from more than 14 days ago, try searching your chats.");
            assert!(empty.find(old_hint.as_str()).is_err());

            let mut listed = iced_test::Simulator::with_size(
                iced::Settings::default(),
                (1000.0, 500.0),
                footer(ThemeMode::Dark, tab),
            );
            assert!(listed.find("Results from cached history").is_ok());
            assert!(listed.find(detail).is_ok());
            assert!(listed.find(old_title).is_err());
        }
    }

    #[test]
    fn dates_group_as_today_yesterday_last_week_then_month() {
        let day = |year, month, day| NaiveDate::from_ymd_opt(year, month, day).expect("date");
        let today = day(2026, 12, 10);
        let heading = |at| period(at, today).map(|(title, dates)| format!("{title}|{dates}"));

        assert_eq!(heading(today), None);
        assert_eq!(
            heading(day(2026, 12, 9)).as_deref(),
            Some("Yesterday|December 9, 2026")
        );
        assert_eq!(
            heading(day(2026, 12, 3)).as_deref(),
            Some("Last week|December 3 – 8, 2026")
        );
        assert_eq!(
            heading(day(2026, 6, 20)).as_deref(),
            Some("June|June 1 – 30, 2026")
        );
        assert_eq!(
            heading(day(2025, 2, 20)).as_deref(),
            Some("February 2025|February 1 – 28, 2025")
        );
    }
}
