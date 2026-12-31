//! Account, privacy, blocked contacts and shortcut settings.

use super::avatar::{AvatarSubject, avatar};
use super::ellipsis::ellipsis;
use super::{FONT_MEDIUM, horizontal_divider};
use crate::backend::api::{
    BlockedContact, DisappearingTimer, PrivacyCategory, PrivacyValue, privacy_options,
};
use crate::model::ThemeMode;
use crate::state::account::{AccountAction, BlockedPhase};
use crate::state::desktop::WindowShortcut;
use crate::state::shortcuts::Shortcut;
use crate::state::{AppState, Message};
use crate::theme::{layout, palette, spacing, styles, typography};
use iced::keyboard::Modifiers;
use iced::keyboard::key::Named;
use iced::widget::{button, column, row, text};
use iced::{Alignment, Element, Length, Padding};

const PRIVACY_CATEGORIES: [(PrivacyCategory, &str); 6] = [
    (PrivacyCategory::Last, "Last seen"),
    (PrivacyCategory::Online, "Online"),
    (PrivacyCategory::Profile, "Profile photo"),
    (PrivacyCategory::Status, "About"),
    (PrivacyCategory::ReadReceipts, "Read receipts"),
    (PrivacyCategory::GroupAdd, "Who can add me to groups"),
];

#[derive(Debug, Clone, Copy)]
enum Press {
    Letter(char),
    Named(Named),
}

const CTRL_ALT: Modifiers = Modifiers::CTRL.union(Modifiers::ALT);
const CTRL_ALT_SHIFT: Modifiers = CTRL_ALT.union(Modifiers::SHIFT);
const CTRL_SHIFT: Modifiers = Modifiers::CTRL.union(Modifiers::SHIFT);

const BINDINGS: [(Modifiers, Press, Shortcut); 36] = [
    (CTRL_ALT, Press::Letter('n'), Shortcut::NewChat),
    (CTRL_ALT_SHIFT, Press::Letter('n'), Shortcut::NewGroup),
    (CTRL_ALT, Press::Letter('/'), Shortcut::SearchChats),
    (CTRL_ALT_SHIFT, Press::Letter('f'), Shortcut::SearchInChat),
    (Modifiers::CTRL, Press::Letter(']'), Shortcut::NextChat),
    (CTRL_ALT, Press::Named(Named::Tab), Shortcut::NextChat),
    (Modifiers::CTRL, Press::Letter('['), Shortcut::PreviousChat),
    (
        CTRL_ALT_SHIFT,
        Press::Named(Named::Tab),
        Shortcut::PreviousChat,
    ),
    (CTRL_ALT_SHIFT, Press::Letter('e'), Shortcut::ArchiveChat),
    (CTRL_ALT_SHIFT, Press::Letter('m'), Shortcut::MuteChat),
    (CTRL_ALT_SHIFT, Press::Letter('p'), Shortcut::PinChat),
    (CTRL_ALT_SHIFT, Press::Letter('u'), Shortcut::MarkUnread),
    (Modifiers::ALT, Press::Letter('i'), Shortcut::ChatInfo),
    (CTRL_SHIFT, Press::Letter('b'), Shortcut::BlockContact),
    (Modifiers::ALT, Press::Letter('a'), Shortcut::Attach),
    (CTRL_ALT, Press::Letter('e'), Shortcut::EmojiPanel),
    (CTRL_ALT, Press::Letter('s'), Shortcut::StickerPanel),
    (
        Modifiers::empty(),
        Press::Named(Named::ArrowUp),
        Shortcut::EditLastIfComposerEmpty,
    ),
    (
        Modifiers::CTRL,
        Press::Named(Named::ArrowUp),
        Shortcut::EditLastMessage,
    ),
    (CTRL_ALT_SHIFT, Press::Letter('r'), Shortcut::StartVoice),
    (
        Modifiers::CTRL,
        Press::Named(Named::Enter),
        Shortcut::PauseVoice,
    ),
    (CTRL_ALT, Press::Letter('d'), Shortcut::ForwardSelection),
    (Modifiers::ALT, Press::Letter('8'), Shortcut::StarSelection),
    (Modifiers::ALT, Press::Letter('s'), Shortcut::Settings),
    (CTRL_ALT, Press::Letter(','), Shortcut::Settings),
    (CTRL_ALT, Press::Letter('p'), Shortcut::Profile),
    (CTRL_ALT, Press::Letter('t'), Shortcut::ToggleTheme),
    (
        Modifiers::empty(),
        Press::Named(Named::Escape),
        Shortcut::Escape,
    ),
    (
        Modifiers::empty(),
        Press::Named(Named::ArrowLeft),
        Shortcut::MediaPrevious,
    ),
    (
        Modifiers::empty(),
        Press::Named(Named::ArrowRight),
        Shortcut::MediaNext,
    ),
    (Modifiers::CTRL, Press::Letter('v'), Shortcut::Paste),
    (
        Modifiers::CTRL,
        Press::Letter('+'),
        Shortcut::Window(WindowShortcut::ZoomIn),
    ),
    (
        Modifiers::CTRL,
        Press::Letter('-'),
        Shortcut::Window(WindowShortcut::ZoomOut),
    ),
    (
        Modifiers::CTRL,
        Press::Letter('0'),
        Shortcut::Window(WindowShortcut::ZoomReset),
    ),
    (
        Modifiers::CTRL,
        Press::Letter('w'),
        Shortcut::Window(WindowShortcut::Close),
    ),
    (
        Modifiers::CTRL,
        Press::Letter('q'),
        Shortcut::Window(WindowShortcut::Quit),
    ),
];

fn describe(shortcut: Shortcut) -> &'static str {
    match shortcut {
        Shortcut::NewChat => "New chat",
        Shortcut::NewGroup => "New group",
        Shortcut::SearchChats => "Search chats",
        Shortcut::SearchInChat => "Search in chat",
        Shortcut::ArchiveChat => "Archive chat",
        Shortcut::MuteChat => "Mute chat",
        Shortcut::PinChat => "Pin chat",
        Shortcut::MarkUnread => "Mark as read or unread",
        Shortcut::NextChat => "Next chat",
        Shortcut::PreviousChat => "Previous chat",
        Shortcut::Settings => "Settings",
        Shortcut::Profile => "Profile",
        Shortcut::EmojiPanel => "Emoji panel",
        Shortcut::StickerPanel => "Sticker panel",
        Shortcut::ChatInfo => "Chat info",
        Shortcut::BlockContact => "Block contact",
        Shortcut::Attach => "Attach",
        Shortcut::ToggleTheme => "Switch theme",
        Shortcut::EditLastMessage => "Edit last message",
        Shortcut::EditLastIfComposerEmpty => "Edit last message when nothing is typed",
        Shortcut::StartVoice => "Record voice message",
        Shortcut::PauseVoice => "Pause voice recording",
        Shortcut::ForwardSelection => "Forward selected messages",
        Shortcut::StarSelection => "Star selected messages",
        Shortcut::Escape => "Close or go back",
        Shortcut::MediaPrevious => "Previous photo in the viewer",
        Shortcut::MediaNext => "Next photo in the viewer",
        Shortcut::Paste => "Paste a copied image to send",
        Shortcut::Window(WindowShortcut::ZoomIn) => "Zoom in",
        Shortcut::Window(WindowShortcut::ZoomOut) => "Zoom out",
        Shortcut::Window(WindowShortcut::ZoomReset) => "Reset zoom",
        Shortcut::Window(WindowShortcut::Close) => "Close window to the tray",
        Shortcut::Window(WindowShortcut::Quit) => "Quit",
    }
}

fn chord_label(modifiers: Modifiers, press: Press) -> String {
    let held = [
        (Modifiers::CTRL, "Ctrl"),
        (Modifiers::ALT, "Alt"),
        (Modifiers::SHIFT, "Shift"),
    ]
    .into_iter()
    .filter(|(modifier, _)| modifiers.contains(*modifier))
    .map(|(_, name)| name.to_string());
    let key = match press {
        Press::Letter(letter) => letter.to_ascii_uppercase().to_string(),
        Press::Named(Named::ArrowUp) => "Up".to_string(),
        Press::Named(Named::ArrowLeft) => "Left".to_string(),
        Press::Named(Named::ArrowRight) => "Right".to_string(),
        Press::Named(Named::Escape) => "Esc".to_string(),
        Press::Named(named) => format!("{named:?}"),
    };
    held.chain([key]).collect::<Vec<_>>().join(" + ")
}

fn page<'a>(items: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    column(items)
        .spacing(spacing::LG)
        .padding(Padding::from([spacing::MD, spacing::XL]))
        .width(Length::Fill)
        .into()
}

fn title<'a>(mode: ThemeMode, label: &'a str) -> Element<'a, Message> {
    text(label)
        .size(typography::SECTION_TITLE)
        .font(FONT_MEDIUM)
        .color(palette(mode).text_primary)
        .into()
}

fn note<'a>(mode: ThemeMode, content: impl text::IntoFragment<'a>) -> Element<'a, Message> {
    text(content)
        .size(typography::FILTER_CHIP)
        .color(palette(mode).text_secondary)
        .into()
}

fn choice<'a>(
    mode: ThemeMode,
    label: &'a str,
    selected: bool,
    action: AccountAction,
) -> Element<'a, Message> {
    button(text(label).size(typography::FILTER_CHIP).font(FONT_MEDIUM))
        .padding(Padding::from([5.0, 12.0]))
        .style(styles::filter_chip(mode, selected))
        .on_press(Message::Account(action))
        .into()
}

fn fact<'a>(
    mode: ThemeMode,
    label: &'a str,
    value: impl text::IntoFragment<'a>,
) -> Element<'a, Message> {
    column![
        note(mode, label),
        text(value)
            .size(typography::SECTION_TITLE)
            .color(palette(mode).text_primary)
            .shaping(text::Shaping::Advanced),
    ]
    .spacing(spacing::XS)
    .into()
}

pub(super) fn account_page<'a>(
    mode: ThemeMode,
    name: &'a str,
    phone: String,
    actions: [Element<'a, Message>; 2],
) -> Element<'a, Message> {
    let facts = [fact(mode, "Name", name), fact(mode, "Phone", phone)];
    page(facts.into_iter().chain(actions).collect())
}

fn privacy_label(category: &PrivacyCategory, value: &PrivacyValue) -> &'static str {
    let receipts = *category == PrivacyCategory::ReadReceipts;
    match value {
        PrivacyValue::All if receipts => "On",
        PrivacyValue::None if receipts => "Off",
        PrivacyValue::All => "Everyone",
        PrivacyValue::Contacts => "My contacts",
        PrivacyValue::None => "Nobody",
        PrivacyValue::MatchLastSeen => "Same as last seen",
        PrivacyValue::ContactBlacklist => "My contacts except some",
        _ => "Custom",
    }
}

fn privacy_section<'a>(
    state: &'a AppState,
    category: PrivacyCategory,
    label: &'a str,
) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let current = state.account.privacy_value(&category);
    let current_label = current.map_or("Not loaded", |value| privacy_label(&category, value));
    let choices = privacy_options(&category).iter().map(|value| {
        choice(
            mode,
            privacy_label(&category, value),
            current == Some(value),
            AccountAction::SetPrivacy(category.clone(), value.clone()),
        )
    });

    column![
        title(mode, label),
        note(mode, current_label),
        row(choices).spacing(spacing::XS).wrap(),
    ]
    .spacing(spacing::XS)
    .into()
}

pub(super) fn privacy_page<'a>(
    state: &'a AppState,
    blocked_row: Element<'a, Message>,
) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let timers = DisappearingTimer::ALL.into_iter().map(|timer| {
        choice(
            mode,
            timer.label(),
            state.account.default_timer == timer,
            AccountAction::SetDefaultTimer(timer),
        )
    });
    let default_timer = column![
        title(mode, "Default message timer"),
        note(
            mode,
            "New chats start with disappearing messages set to this"
        ),
        row(timers).spacing(spacing::XS).wrap(),
    ]
    .spacing(spacing::XS);

    let sections = PRIVACY_CATEGORIES
        .into_iter()
        .map(|(category, label)| privacy_section(state, category, label));

    page(
        sections
            .chain([
                horizontal_divider(mode),
                default_timer.into(),
                horizontal_divider(mode),
                blocked_row,
            ])
            .collect(),
    )
}

fn blocked_contact(
    mode: ThemeMode,
    contact: &BlockedContact,
    ticket: Option<u64>,
) -> Element<'_, Message> {
    let unblock = button(
        text("Unblock")
            .size(typography::FILTER_CHIP)
            .font(FONT_MEDIUM),
    )
    .padding(Padding::from([5.0, 12.0]))
    .style(styles::secondary_pill_button(mode));
    let unblock = if let Some(ticket) = ticket {
        unblock.on_press(Message::Account(AccountAction::Unblock {
            ticket,
            chat_id: contact.jid.clone(),
        }))
    } else {
        unblock
    };
    row![
        avatar(mode, AvatarSubject::Person, None, layout::AVATAR_HEADER),
        ellipsis(
            &contact.name,
            typography::CHAT_TITLE,
            palette(mode).text_primary
        ),
        unblock,
    ]
    .spacing(spacing::MD)
    .align_y(Alignment::Center)
    .into()
}

pub(super) fn blocked_page(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let blocked = &state.account.blocked;
    let phase = state.blocked_display_phase();
    let mut items = Vec::new();
    let retry_action = || AccountAction::RetryBlocked(blocked.request_ticket());
    let status = match (phase, blocked.contacts().is_empty()) {
        (BlockedPhase::NotRequested, _) => Some((
            "Blocked contacts have not loaded",
            "Load blocked contacts",
            AccountAction::LoadBlocked,
        )),
        (BlockedPhase::Loading, true) => {
            Some(("Loading blocked contacts…", "Retry", retry_action()))
        }
        (BlockedPhase::Loading, false) => {
            Some(("Refreshing blocked contacts…", "Retry", retry_action()))
        }
        (BlockedPhase::Failed, true) => {
            Some(("Couldn’t load blocked contacts", "Retry", retry_action()))
        }
        (BlockedPhase::Failed, false) => Some((
            "Couldn’t refresh blocked contacts. Showing last loaded list.",
            "Retry",
            retry_action(),
        )),
        (BlockedPhase::Ready, _) => None,
    };
    if let Some((description, label, action)) = status {
        let retry = button(text(label).size(typography::FILTER_CHIP).font(FONT_MEDIUM))
            .padding(Padding::from([5.0, 12.0]))
            .style(styles::secondary_pill_button(mode))
            .on_press(Message::Account(action));
        items.push(
            row![note(mode, description), retry]
                .spacing(spacing::MD)
                .align_y(Alignment::Center)
                .into(),
        );
    } else if blocked.contacts().is_empty() {
        items.push(note(mode, "No blocked contacts"));
    }

    let ticket = state.blocked_action_ticket();
    items.extend(
        blocked
            .contacts()
            .iter()
            .map(|contact| blocked_contact(mode, contact, ticket)),
    );
    page(items)
}

pub(super) fn shortcuts_page<'a>(mode: ThemeMode) -> Element<'a, Message> {
    let p = palette(mode);
    page(
        BINDINGS
            .into_iter()
            .map(|(modifiers, press, shortcut)| {
                row![
                    text(describe(shortcut))
                        .size(typography::CHAT_PREVIEW)
                        .color(p.text_primary)
                        .width(Length::Fill),
                    text(chord_label(modifiers, press))
                        .size(typography::FILTER_CHIP)
                        .font(FONT_MEDIUM)
                        .color(p.text_secondary),
                ]
                .spacing(spacing::SM)
                .align_y(Alignment::Center)
                .into()
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::shortcuts::shortcut_for;
    use iced::keyboard::Key;
    use iced::keyboard::key::{Code, Physical};

    #[test]
    fn every_listed_shortcut_triggers_what_it_says() {
        for (modifiers, press, shortcut) in BINDINGS {
            let key = match press {
                Press::Letter(letter) => Key::Character(letter.to_string().into()),
                Press::Named(named) => Key::Named(named),
            };
            assert_eq!(
                shortcut_for(&key, Physical::Code(Code::KeyQ), modifiers),
                Some(shortcut),
                "{}",
                describe(shortcut),
            );
        }
    }

    #[test]
    fn settings_help_lists_both_settings_chords_and_keeps_the_sticker_chord() {
        let settings: Vec<_> = BINDINGS
            .iter()
            .filter(|(_, _, shortcut)| *shortcut == Shortcut::Settings)
            .map(|(modifiers, press, _)| chord_label(*modifiers, *press))
            .collect();
        assert_eq!(settings, ["Alt + S", "Ctrl + Alt + ,"]);
        let stickers: Vec<_> = BINDINGS
            .iter()
            .filter(|(_, _, shortcut)| *shortcut == Shortcut::StickerPanel)
            .map(|(modifiers, press, _)| chord_label(*modifiers, *press))
            .collect();
        assert_eq!(stickers, ["Ctrl + Alt + S"]);
    }
}
