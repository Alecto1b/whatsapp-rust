//! Media, docs and links of one chat, shown in the left pane or the info drawer.

use super::avatar::{AvatarSubject, avatar};
use super::ellipsis::ellipsis;
use super::secondary::{empty_pane, panel_header};
use super::{FONT_MEDIUM, format_chat_timestamp};
use crate::backend::api::{ChatMediaIndex, LinkItem};
use crate::model::{
    ChatId, ChatSummary, MediaAttachment, MediaDownloadState, MediaKind, MessageContent, NavTab,
    RightDrawerMode, ThemeMode, UiMessage,
};
use crate::state::chats::{ChatsAction, MediaTab};
use crate::state::media_viewer::{ViewerAction, ViewerSource};
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, spacing, styles, typography};
use iced::widget::{button, column, container, image, row, scrollable, space, stack, text};
use iced::{Alignment, ContentFit, Element, Length, Padding};
use std::path::Path;

const TILE_HEIGHT: f32 = 96.0;
const TILES_PER_ROW: usize = 3;

pub(super) fn pane(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let back = Some(Message::SelectNavTab(NavTab::Chats));
    let Some(chat) = state.active_chat() else {
        return column![panel_header(mode, "Media", back, None), chat_chooser(state)]
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
    };

    let change = button(text("Change chat").size(typography::FILTER_CHIP))
        .style(styles::secondary_pill_button(mode))
        .on_press(Message::CloseActiveChat);
    column![
        panel_header(mode, "Media", back, Some(change.into())),
        container(ellipsis(
            &chat.title,
            typography::SECTION_TITLE,
            palette(mode).text_secondary,
        ))
        .padding(Padding::from([spacing::XS, spacing::LG])),
        body(state, &chat.id),
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

pub(super) fn drawer(state: &AppState) -> Element<'_, Message> {
    let back = Some(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));
    let content: Element<'_, Message> = match state.active_chat() {
        Some(chat) => body(state, &chat.id),
        None => space().into(),
    };
    column![
        panel_header(state.theme_mode, "Media, links and docs", back, None),
        content
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn chat_chooser(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let hint = container(
        text("Choose a chat to see its media, links and docs")
            .size(typography::CHAT_PREVIEW)
            .color(p.text_secondary),
    )
    .padding(Padding::from([spacing::MD, spacing::LG]));
    let rows = state.chats.iter().map(|chat| chooser_row(mode, chat));
    scrollable(
        column(std::iter::once(hint.into()).chain(rows))
            .padding(Padding::from([0.0, spacing::SM]))
            .width(Length::Fill),
    )
    .height(Length::Fill)
    .direction(styles::thin_scrollbar())
    .style(styles::scrollbar(mode))
    .into()
}

fn chooser_row(mode: ThemeMode, chat: &ChatSummary) -> Element<'_, Message> {
    button(
        row![
            avatar(
                mode,
                AvatarSubject::of_summary(chat),
                chat.avatar_path.as_deref(),
                layout::AVATAR_HEADER,
            ),
            ellipsis(
                &chat.title,
                typography::CHAT_TITLE,
                palette(mode).text_primary,
            ),
        ]
        .spacing(spacing::MD)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([spacing::SM, spacing::MD]))
    .style(styles::chat_row(mode, false))
    .on_press(Message::Chats(ChatsAction::ShowChatMedia(chat.id.clone())))
    .into()
}

fn tab_row<'a>(mode: ThemeMode, active: MediaTab) -> Element<'a, Message> {
    let tabs = [
        (MediaTab::Media, "Media"),
        (MediaTab::Docs, "Docs"),
        (MediaTab::Links, "Links"),
    ]
    .into_iter()
    .map(|(tab, label)| {
        button(text(label).size(typography::FILTER_CHIP).font(FONT_MEDIUM))
            .padding(Padding::from([6.0, spacing::MD]))
            .style(styles::filter_chip(mode, tab == active))
            .on_press(Message::Chats(ChatsAction::SelectMediaTab(tab)))
            .into()
    });
    container(row(tabs).spacing(spacing::SM))
        .padding(Padding::from([spacing::SM, spacing::LG]))
        .into()
}

fn body<'a>(state: &'a AppState, chat_id: &ChatId) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let tab = state.library.media_tab;
    let index = state
        .library
        .media_index
        .as_ref()
        .filter(|index| &index.chat_id == chat_id);
    let content = match index {
        Some(index) => tab_content(state, index, tab),
        None => empty_pane(mode, Icon::Clock, "Loading", "Reading this chat's history."),
    };
    column![tab_row(mode, tab), content]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn tab_content<'a>(
    state: &'a AppState,
    index: &'a ChatMediaIndex,
    tab: MediaTab,
) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let can_download = !state.is_demo_mode();
    let rows: Vec<Element<'a, Message>> = match tab {
        MediaTab::Media => index
            .media
            .chunks(TILES_PER_ROW)
            .map(|chunk| tile_row(mode, chunk, can_download))
            .collect(),
        MediaTab::Docs => index
            .docs
            .iter()
            .filter_map(|message| document_row(mode, message, can_download))
            .collect(),
        MediaTab::Links => index
            .links
            .iter()
            .map(|link| link_row(mode, link))
            .collect(),
    };
    if rows.is_empty() {
        let (kind, title) = match tab {
            MediaTab::Media => (Icon::Image, "No media"),
            MediaTab::Docs => (Icon::Document, "No documents"),
            MediaTab::Links => (Icon::Info, "No links"),
        };
        return empty_pane(mode, kind, title, "Nothing has been shared in this chat.");
    }
    scrollable(
        column(rows)
            .spacing(spacing::XS)
            .padding(Padding::from([spacing::XS, spacing::MD]))
            .width(Length::Fill),
    )
    .height(Length::Fill)
    .direction(styles::thin_scrollbar())
    .style(styles::scrollbar(mode))
    .into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileState<'a> {
    Local(&'a Path),
    Downloading,
    Remote,
}

impl<'a> FileState<'a> {
    fn of(attachment: &'a MediaAttachment) -> Self {
        if let Some(path) = attachment.local_path.as_deref() {
            return Self::Local(path);
        }
        match attachment.download_state {
            MediaDownloadState::Downloading => Self::Downloading,
            MediaDownloadState::RemoteAvailable
            | MediaDownloadState::Ready
            | MediaDownloadState::Failed(_) => Self::Remote,
        }
    }

    fn label(self, can_download: bool) -> &'static str {
        match self {
            Self::Local(_) => "Show in folder",
            Self::Downloading => "Downloading",
            Self::Remote if can_download => "Download",
            Self::Remote => "Not downloaded",
        }
    }
}

/// Received files are never launched directly, only their folder is opened.
fn reveal(path: &Path) -> Option<Message> {
    path.parent()
        .map(|folder| Message::OpenLink(folder.to_string_lossy().into_owned()))
}

fn file_action(file: FileState<'_>, message: &UiMessage, can_download: bool) -> Option<Message> {
    match file {
        FileState::Local(path) => reveal(path),
        FileState::Remote => can_download.then(|| Message::DownloadMedia(message.id.clone())),
        FileState::Downloading => None,
    }
}

fn tile_row<'a>(
    mode: ThemeMode,
    chunk: &'a [UiMessage],
    can_download: bool,
) -> Element<'a, Message> {
    let tiles = chunk
        .iter()
        .map(|message| media_tile(mode, message, can_download));
    let fillers = (chunk.len()..TILES_PER_ROW).map(|_| space().width(Length::Fill).into());
    row(tiles.chain(fillers)).spacing(spacing::XS).into()
}

fn media_tile<'a>(
    mode: ThemeMode,
    message: &'a UiMessage,
    can_download: bool,
) -> Element<'a, Message> {
    let p = palette(mode);
    let MessageContent::Media { attachment, .. } = &message.content else {
        return space().width(Length::Fill).into();
    };
    let file = FileState::of(attachment);
    let preview = match attachment.kind {
        MediaKind::Image => attachment
            .thumb_path
            .as_deref()
            .or(attachment.local_path.as_deref()),
        _ => attachment.thumb_path.as_deref(),
    }
    .filter(|path| path.is_file());
    let action = match (file, attachment.kind) {
        (FileState::Local(_), MediaKind::Image) => Some(Message::MediaViewer(ViewerAction::Open {
            message_id: message.id.clone(),
            source: ViewerSource::Library,
        })),
        _ => file_action(file, message, can_download),
    };

    let caption = match file {
        FileState::Local(_) => attachment.kind.label(),
        FileState::Downloading | FileState::Remote => file.label(can_download),
    };
    let label = container(
        column![
            icon(
                match attachment.kind {
                    MediaKind::Video => Icon::Video,
                    _ => Icon::Image,
                },
                22.0,
                p.text_secondary,
            ),
            text(caption).size(typography::CHAT_TIME),
        ]
        .spacing(spacing::XS)
        .align_x(Alignment::Center),
    )
    .center(Length::Fill);

    let face: Element<'a, Message> = match preview {
        Some(path) => {
            let picture = image(image::Handle::from_path(path))
                .width(Length::Fill)
                .height(Length::Fill)
                .content_fit(ContentFit::Cover);
            match file {
                FileState::Local(_) => picture.into(),
                FileState::Downloading | FileState::Remote => stack![picture, label].into(),
            }
        }
        None => label.into(),
    };

    button(
        container(face)
            .width(Length::Fill)
            .height(Length::Fixed(TILE_HEIGHT))
            .style(styles::surface_elevated(mode)),
    )
    .width(Length::Fill)
    .padding(0)
    .style(styles::menu_item_button(mode))
    .on_press_maybe(action)
    .into()
}

fn size_label(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} kB", bytes.div_ceil(1024))
    }
}

fn document_row<'a>(
    mode: ThemeMode,
    message: &'a UiMessage,
    can_download: bool,
) -> Option<Element<'a, Message>> {
    let p = palette(mode);
    let MessageContent::Media { attachment, .. } = &message.content else {
        return None;
    };
    let file = FileState::of(attachment);
    let date = format_chat_timestamp(message.timestamp, wacore::time::now_secs());
    let details = match attachment.file_size_bytes {
        Some(bytes) => format!("{} · {date}", size_label(bytes)),
        None => date,
    };
    let content = row![
        icon(Icon::Document, 24.0, p.text_secondary),
        column![
            ellipsis(
                attachment.file_name.as_deref().unwrap_or("Document"),
                typography::CHAT_PREVIEW,
                p.text_primary,
            ),
            text(details)
                .size(typography::CHAT_TIME)
                .color(p.text_secondary),
        ]
        .spacing(spacing::XXS)
        .width(Length::Fill),
        text(file.label(can_download))
            .size(typography::CHAT_TIME)
            .color(p.accent),
    ]
    .spacing(spacing::MD)
    .align_y(Alignment::Center);

    Some(
        button(content)
            .width(Length::Fill)
            .padding(spacing::MD)
            .style(styles::chat_row(mode, false))
            .on_press_maybe(file_action(file, message, can_download))
            .into(),
    )
}

/// A bare `www.` address would otherwise be opened as a file path.
fn openable_url(url: &str) -> String {
    if url.starts_with("www.") {
        format!("https://{url}")
    } else {
        url.to_string()
    }
}

fn link_row<'a>(mode: ThemeMode, link: &'a LinkItem) -> Element<'a, Message> {
    let p = palette(mode);
    let date = format_chat_timestamp(link.timestamp, wacore::time::now_secs());
    button(
        column![
            ellipsis(&link.url, typography::CHAT_PREVIEW, p.accent),
            ellipsis(&link.text, typography::CHAT_PREVIEW, p.text_primary),
            ellipsis(
                &format!("{} · {date}", link.sender_name),
                typography::CHAT_TIME,
                p.text_secondary,
            ),
        ]
        .spacing(spacing::XXS),
    )
    .width(Length::Fill)
    .padding(spacing::MD)
    .style(styles::chat_row(mode, false))
    .on_press(Message::OpenLink(openable_url(&link.url)))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::{root, test_state};

    fn press(state: &mut AppState, label: &str) {
        let messages: Vec<_> = {
            let mut ui = iced_test::simulator(root(state));
            ui.click(label).expect(label);
            ui.into_messages().collect()
        };
        for message in messages {
            let _ = state.update(message);
        }
    }

    #[test]
    fn contact_info_opens_the_media_panel_and_its_tabs_show_shared_links() {
        let (mut state, _) = test_state("media_panel");
        state.window_width = 1440.0;
        let chat_id = state.active_chat_id.clone().expect("demo chat");
        state.type_draft("see www.example.com/notes");
        let _ = state.update(Message::SendComposerMessage);
        let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));

        press(&mut state, "Media, links and docs");
        assert_eq!(state.right_drawer, RightDrawerMode::Media);
        assert_eq!(
            state.library.media_index.as_ref().map(|i| &i.chat_id),
            Some(&chat_id)
        );

        press(&mut state, "Links");
        let mut ui = iced_test::simulator(drawer(&state));
        ui.click("www.example.com/notes").expect("the shared link");
        assert!(matches!(
            ui.into_messages().next(),
            Some(Message::OpenLink(url)) if url == "https://www.example.com/notes"
        ));
    }

    #[test]
    fn the_rail_media_tab_asks_for_a_chat_when_none_is_open() {
        let (mut state, _) = test_state("media_pick");
        let chat = state.chats[0].clone();
        let _ = state.update(Message::CloseActiveChat);
        let _ = state.update(Message::SelectNavTab(NavTab::Media));

        let mut ui = iced_test::simulator(pane(&state));
        ui.click(chat.title.as_ref()).expect("a chat to choose");
        for message in ui.into_messages().collect::<Vec<_>>() {
            let _ = state.update(message);
        }

        assert_eq!(state.nav_tab, NavTab::Media);
        assert_eq!(
            state.library.media_index.map(|index| index.chat_id),
            Some(chat.id)
        );
    }
}
