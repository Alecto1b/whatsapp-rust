use super::ellipsis::ellipsis;
use crate::model::{ChatSummary, Confirmation, NavTab, RightDrawerMode, ThemeMode};
use crate::phone::is_phone_number;
use crate::state::Message;
use crate::state::chat_selection::ChatSelectionAction;
use crate::state::chats::ChatsAction;
use crate::state::selection::SelectionAction;
use crate::theme::{Icon, icon, layout, motion, palette, styles, typography};
use iced::widget::{button, column, container, row, space};
use iced::{Alignment, Color, Element, Length, Padding};
use std::borrow::Cow;

/// The widest a menu grows before long labels are cut with an ellipsis.
pub const MENU_WIDTH: f32 = 320.0;

/// WhatsApp Web menu insets, measured on the live page: a 4 px pad inside a 1 px border,
/// and items with the icon 11 px in, 11 px before the label and 12 px after it.
const PANEL_INSET: f32 = 5.0;
const ITEM_LEADING: f32 = 11.0;
const ITEM_ICON: f32 = 18.0;
const ITEM_GAP: f32 = 11.0;
const ITEM_TRAILING: f32 = 12.0;

#[derive(Debug, Clone)]
pub struct MenuEntry {
    icon: Icon,
    label: Cow<'static, str>,
    action: Message,
    danger: bool,
    divided: bool,
    tint: Option<Color>,
}

impl MenuEntry {
    pub fn new(icon: Icon, label: impl Into<Cow<'static, str>>, action: Message) -> Self {
        Self {
            icon,
            label: label.into(),
            action,
            danger: false,
            divided: false,
            tint: None,
        }
    }

    pub fn tint(self, color: Color) -> Self {
        Self {
            tint: Some(color),
            ..self
        }
    }

    pub fn danger(self) -> Self {
        Self {
            danger: true,
            ..self
        }
    }

    /// Draws a separator above this entry.
    pub fn divided(self) -> Self {
        Self {
            divided: true,
            ..self
        }
    }

    #[cfg(test)]
    pub fn label(&self) -> &str {
        &self.label
    }
}

pub fn menu_item<'a>(mode: ThemeMode, entry: MenuEntry, opacity: f32) -> Element<'a, Message> {
    let p = palette(mode);
    let (tint, label_color) = if entry.danger {
        (p.danger, p.danger)
    } else {
        (entry.tint.unwrap_or(p.text_primary), p.text_primary)
    };
    button(
        container(
            row![
                icon(entry.icon, ITEM_ICON, tint.scale_alpha(opacity)),
                ellipsis(
                    &entry.label,
                    typography::MENU_ITEM,
                    label_color.scale_alpha(opacity)
                ),
            ]
            .spacing(ITEM_GAP)
            .align_y(Alignment::Center),
        )
        .center_y(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fixed(layout::MENU_ROW_HEIGHT))
    .padding(Padding::from([0.0, ITEM_TRAILING]).left(ITEM_LEADING))
    .style(styles::faded_button(
        styles::menu_item_button(mode),
        opacity,
    ))
    .on_press(Message::PopupAction(Box::new(entry.action)))
    .into()
}

/// Menus are as wide as their longest label, like WhatsApp Web's.
pub fn menu_width(entries: &[MenuEntry]) -> f32 {
    let label = entries
        .iter()
        .map(|entry| ellipsis(&entry.label, typography::MENU_ITEM, Color::BLACK).natural_width())
        .fold(0.0, f32::max);
    let width = 2.0 * PANEL_INSET + ITEM_LEADING + ITEM_ICON + ITEM_GAP + label + ITEM_TRAILING;
    width.ceil().min(MENU_WIDTH)
}

/// `reveal` is the popover's opening progress, which the panel fades with.
pub fn menu_panel<'a>(
    mode: ThemeMode,
    entries: Vec<MenuEntry>,
    reveal: f32,
) -> Element<'a, Message> {
    let opacity = motion::dropdown(reveal).opacity;
    let width = menu_width(&entries);
    let items = entries.into_iter().flat_map(|entry| {
        let divider = entry.divided.then(|| {
            container(space())
                .width(Length::Fill)
                .height(Length::Fixed(1.0))
                .style(styles::faded(styles::divider(mode), opacity))
                .into()
        });
        divider.into_iter().chain([menu_item(mode, entry, opacity)])
    });
    container(column(items).width(Length::Fill))
        .width(Length::Fixed(width))
        .padding(PANEL_INSET)
        .style(styles::faded(styles::menu_panel(mode), opacity))
        .into()
}

/// `saved` is `None` while the contact list is not loaded.
fn contact_entry(chat: &ChatSummary, saved: Option<bool>) -> Option<MenuEntry> {
    if chat.is_group || chat.id.is_newsletter() {
        return None;
    }
    let saved = saved.unwrap_or_else(|| !is_phone_number(&chat.title));
    Some(MenuEntry::new(
        Icon::PersonSilhouette,
        if saved {
            "Edit contact"
        } else {
            "Add to contacts"
        },
        Message::Chats(ChatsAction::OpenContactForm(Some(chat.id.clone()))),
    ))
}

fn toggle_label(on: bool, undo: &'static str, apply: &'static str) -> &'static str {
    if on { undo } else { apply }
}

fn chat_entries(chat: &ChatSummary, saved: Option<bool>) -> impl Iterator<Item = MenuEntry> {
    let id = &chat.id;
    let shared = [
        MenuEntry::new(
            Icon::Archived,
            toggle_label(chat.is_archived, "Unarchive chat", "Archive chat"),
            Message::ToggleArchiveChat(id.clone()),
        ),
        MenuEntry::new(
            Icon::Mute,
            toggle_label(
                chat.is_muted_at(wacore::time::now_secs()),
                "Unmute notifications",
                "Mute notifications",
            ),
            Message::ToggleMuteChat(id.clone()),
        ),
        MenuEntry::new(
            Icon::Pin,
            toggle_label(chat.is_pinned, "Unpin chat", "Pin chat"),
            Message::TogglePinChat(id.clone()),
        ),
        MenuEntry::new(
            Icon::Unread,
            toggle_label(chat.unread_count > 0, "Mark as read", "Mark as unread"),
            Message::ToggleMarkUnread(id.clone()),
        ),
        MenuEntry::new(
            Icon::Heart,
            toggle_label(
                chat.is_favorite,
                "Remove from favourites",
                "Add to favourites",
            ),
            Message::ToggleFavoriteChat(id.clone()),
        ),
        MenuEntry::new(
            Icon::Plus,
            "Add to list",
            Message::Chats(ChatsAction::OpenListDialog(id.clone())),
        ),
    ];
    let clear = MenuEntry::new(
        Icon::Block,
        "Clear chat",
        Message::RequestConfirm(Confirmation::ClearChat(id.clone())),
    );
    let destructive = if chat.is_group {
        MenuEntry::new(
            Icon::Logout,
            "Exit group",
            Message::RequestConfirm(Confirmation::LeaveGroup(id.clone())),
        )
    } else {
        MenuEntry::new(
            Icon::Trash,
            "Delete chat",
            Message::RequestConfirm(Confirmation::DeleteChat(id.clone())),
        )
    };
    contact_entry(chat, saved)
        .into_iter()
        .chain(shared)
        .chain([clear.divided(), destructive.danger()])
}

pub fn header_entries(chat: &ChatSummary, saved: Option<bool>) -> Vec<MenuEntry> {
    let info = MenuEntry::new(
        Icon::Info,
        if chat.is_group {
            "Group info"
        } else {
            "Contact info"
        },
        Message::ToggleRightDrawer(RightDrawerMode::ChatInfo),
    );
    let search = MenuEntry::new(
        Icon::Search,
        "Search",
        Message::ToggleRightDrawer(RightDrawerMode::SearchInChat),
    );
    let select = MenuEntry::new(
        Icon::CheckSingle,
        "Select messages",
        Message::Selection(SelectionAction::Start(None)),
    );
    let close = MenuEntry::new(Icon::Close, "Close chat", Message::CloseActiveChat);
    [info, search, select, close]
        .into_iter()
        .chain(chat_entries(chat, saved))
        .collect()
}

pub fn row_entries(chat: &ChatSummary, saved: Option<bool>) -> Vec<MenuEntry> {
    chat_entries(chat, saved).collect()
}

pub fn list_entries(selecting_chats: bool) -> Vec<MenuEntry> {
    let select = (!selecting_chats).then(|| {
        MenuEntry::new(
            Icon::CheckSingle,
            "Select chats",
            Message::ChatSelection(ChatSelectionAction::Start),
        )
    });
    let navigation = [
        MenuEntry::new(
            Icon::NewChat,
            "New chat",
            Message::SelectNavTab(NavTab::NewChat),
        ),
        MenuEntry::new(
            Icon::Starred,
            "Starred messages",
            Message::SelectNavTab(NavTab::Starred),
        ),
    ];
    let rest = [
        MenuEntry::new(Icon::CheckDouble, "Mark all as read", Message::MarkAllRead),
        MenuEntry::new(
            Icon::Settings,
            "Settings",
            Message::SelectNavTab(NavTab::Settings),
        ),
        MenuEntry::new(
            Icon::Logout,
            "Log out",
            Message::RequestConfirm(Confirmation::Logout),
        ),
    ];
    navigation.into_iter().chain(select).chain(rest).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ChatId;
    use crate::views::test_chat;

    fn labels(entries: &[MenuEntry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.label.as_ref()).collect()
    }

    fn panel_pixel(mode: ThemeMode, reveal: f32) -> [u8; 4] {
        let entries = vec![MenuEntry::new(Icon::Poll, "Poll", Message::ClosePopup)];
        let mut ui = iced_test::Simulator::with_size(
            iced::Settings::default(),
            (160.0, 60.0),
            container(menu_panel(mode, entries, reveal))
                .width(Length::Fill)
                .height(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(iced::Background::Color(Color::BLACK)),
                    ..Default::default()
                }),
        );
        let snapshot = ui
            .snapshot(&crate::theme::iced_theme(mode))
            .expect("snapshot");
        let scratch = crate::backend::test_support::temp_dir("menu_fade");
        snapshot
            .matches_image(scratch.join("frame"))
            .expect("write snapshot");
        let frame = std::fs::read_dir(&scratch)
            .expect("scratch")
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|path| path.extension().is_some_and(|ext| ext == "png"))
            .expect("png");
        let pixels = image::open(&frame).expect("decode").to_rgba8();
        let _ = std::fs::remove_dir_all(&scratch);
        let scale = pixels.width() / 160;
        pixels.get_pixel(3 * scale, 30 * scale).0
    }

    #[test]
    fn a_menu_fades_in_while_it_opens() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let panel = palette(mode).surface_elevated.into_rgba8();
            assert_eq!(panel_pixel(mode, 0.0)[..3], [0, 0, 0]);
            let opened = panel_pixel(mode, 1.0);
            assert!(
                opened[..3]
                    .iter()
                    .zip(&panel[..3])
                    .all(|(a, b)| a.abs_diff(*b) <= 1),
                "{opened:?} vs {panel:?}"
            );
            let early = panel_pixel(mode, 0.05);
            assert!(
                early[..3].iter().zip(&opened[..3]).any(|(a, b)| a < b),
                "{early:?} is already as bright as {opened:?}"
            );
        }
    }

    #[test]
    fn a_menu_is_as_wide_as_its_longest_label_up_to_a_limit() {
        let entry = |label: &'static str| MenuEntry::new(Icon::Poll, label, Message::ClosePopup);
        let short = menu_width(&[entry("Poll")]);
        let long = menu_width(&[entry("Poll"), entry("Photos & videos")]);
        assert!(short < long, "{short} {long}");
        assert!(long < 200.0, "{long}");
        let endless = menu_width(&[entry("Mute notifications for a very long while indeed")]);
        assert_eq!(endless, MENU_WIDTH);
    }

    #[test]
    fn chat_menu_follows_the_web_order_with_one_separator() {
        let chat = test_chat("15550100301@s.whatsapp.net", "+1 555 010 0301");
        let entries = row_entries(&chat, None);
        assert_eq!(
            labels(&entries),
            [
                "Add to contacts",
                "Archive chat",
                "Mute notifications",
                "Pin chat",
                "Mark as unread",
                "Add to favourites",
                "Add to list",
                "Clear chat",
                "Delete chat",
            ]
        );
        let divided: Vec<_> = entries.iter().filter(|entry| entry.divided).collect();
        assert_eq!(divided.len(), 1);
        assert_eq!(divided[0].label, "Clear chat");
    }

    #[test]
    fn contact_entry_reflects_saved_state_and_skips_groups() {
        let chat = test_chat("15550100301@s.whatsapp.net", "Elena Lin");
        assert_eq!(labels(&row_entries(&chat, Some(true)))[0], "Edit contact");
        assert_eq!(
            labels(&row_entries(&chat, Some(false)))[0],
            "Add to contacts"
        );

        let group = ChatSummary {
            id: ChatId::new("120363000000000001@g.us"),
            is_group: true,
            unread_count: 2,
            ..chat
        };
        let entries = row_entries(&group, None);
        assert_eq!(labels(&entries)[0], "Archive chat");
        assert!(labels(&entries).contains(&"Mark as read"));
        assert_eq!(labels(&entries).last(), Some(&"Exit group"));
    }
}
