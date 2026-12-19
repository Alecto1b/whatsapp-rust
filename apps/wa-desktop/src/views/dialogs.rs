//! Contact, chat list and chat picker dialogs.

use super::avatar::{AvatarSubject, avatar};
use super::ellipsis::ellipsis;
use super::overlays::check_indicator;
use super::{FONT_BOLD, FONT_MEDIUM};
use crate::model::{ChatId, ChatSummary, Confirmation, ThemeMode};
use crate::state::chat_settings::ChatSettingsAction;
use crate::state::chats::{
    CONTACT_FIRST_ID, CONTACT_LAST_ID, CONTACT_PHONE_ID, ChatsAction, ContactForm, LibraryDialog,
    PickPurpose,
};
use crate::state::mute::{MuteAction, MuteDialog, MuteDuration};
use crate::state::preferences::ThemeChoice;
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, spacing, styles, typography};
use iced::widget::{
    button, column, container, opaque, row, scrollable, space, text, text_input, toggler,
};
use iced::{Alignment, Element, Length, Padding};
use std::sync::Arc;

const DIALOG_WIDTH: f32 = 400.0;
const LIST_HEIGHT: f32 = 280.0;

pub(super) fn view(state: &AppState) -> Option<Element<'_, Message>> {
    let mode = state.theme_mode;
    if let Some(form) = &state.drafts.contact_form {
        return Some(contact_form(state, form));
    }
    state.library.dialog.as_ref().map(|dialog| match dialog {
        LibraryDialog::AssignLists(chat_id) => assign_lists(state, chat_id),
        LibraryDialog::NewList => new_list(mode, &state.library.new_list_name),
        LibraryDialog::EditList(list_id) => edit_list(mode, list_id, &state.library.new_list_name),
        LibraryDialog::PickChat { purpose, query } => chat_picker(state, *purpose, query),
        LibraryDialog::Mute(dialog) => mute_dialog(mode, dialog),
        LibraryDialog::FavoritePicker {
            ticket,
            rows,
            failed,
        } => {
            let mut choices = column![].spacing(spacing::XS);
            if !state.favorite_picker_current(*ticket) {
                choices = choices.push(text("Favorites unavailable"));
            } else if let Some(rows) = rows {
                if rows.is_empty() {
                    choices = choices.push(text("No eligible chats"));
                }
                for (id, title) in rows {
                    choices = choices.push(
                        button(text(title.as_str()))
                            .width(Length::Fill)
                            .style(styles::chat_row(mode, false))
                            .on_press(Message::Chats(ChatsAction::AddPickedFavorite(
                                *ticket,
                                id.clone(),
                            ))),
                    );
                }
            } else {
                choices = choices.push(text(if *failed {
                    "Favorites unavailable"
                } else {
                    "Loading chats…"
                }));
            }
            modal(
                mode,
                "Choose a favorite",
                column![
                    scrollable(choices).height(Length::Fixed(LIST_HEIGHT)),
                    close_row(mode, "Cancel")
                ]
                .spacing(spacing::MD),
            )
        }
        LibraryDialog::MessageAdmin => admin_picker(state),
        LibraryDialog::Theme(choice) => theme_dialog(mode, *choice),
    })
}

pub(super) fn modal<'a>(
    mode: ThemeMode,
    title: &'a str,
    body: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let card = container(
        column![
            text(title)
                .size(typography::PANEL_HEADER)
                .font(FONT_BOLD)
                .color(palette(mode).text_primary),
            body.into(),
        ]
        .spacing(spacing::LG),
    )
    .width(Length::Fixed(DIALOG_WIDTH))
    .padding(spacing::XL)
    .style(styles::context_menu(mode));

    opaque(container(card).center(Length::Fill))
}

pub(super) fn field<'a>(
    mode: ThemeMode,
    placeholder: &'a str,
    value: &'a str,
    on_input: impl Fn(String) -> Message + 'a,
    on_submit: Message,
) -> Element<'a, Message> {
    styled_field(mode, placeholder, value, on_input, on_submit).into()
}

fn styled_field<'a>(
    mode: ThemeMode,
    placeholder: &'a str,
    value: &'a str,
    on_input: impl Fn(String) -> Message + 'a,
    on_submit: Message,
) -> iced::widget::TextInput<'a, Message> {
    text_input(placeholder, value)
        .on_input(on_input)
        .on_submit(on_submit)
        .size(typography::CHAT_PREVIEW)
        .padding(Padding::from([9.0, spacing::MD]))
        .style(styles::outlined_search_input(mode))
}

fn pill<'a>(label: &'a str) -> iced::widget::Button<'a, Message> {
    button(text(label).size(typography::CHAT_PREVIEW).font(FONT_MEDIUM))
        .padding(Padding::from([9.0, spacing::LG]))
}

pub(super) fn primary<'a>(
    mode: ThemeMode,
    label: &'a str,
    action: Option<Message>,
) -> Element<'a, Message> {
    pill(label)
        .style(styles::primary_pill_button(mode))
        .on_press_maybe(action)
        .into()
}

pub(super) fn secondary<'a>(
    mode: ThemeMode,
    label: &'a str,
    action: Message,
) -> Element<'a, Message> {
    pill(label)
        .style(styles::secondary_pill_button(mode))
        .on_press(action)
        .into()
}

fn contact_form<'a>(state: &'a AppState, form: &'a ContactForm) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let saved = form
        .jid
        .as_ref()
        .filter(|jid| state.contact_saved(jid) == Some(true));
    let submit = Message::Chats(ChatsAction::SubmitContactForm);

    let phone: Element<'a, Message> = if form.jid.is_none() {
        styled_field(
            mode,
            "Phone number with country code",
            &form.phone,
            |value| Message::Chats(ChatsAction::ContactPhoneChanged(value)),
            submit.clone(),
        )
        .id(CONTACT_PHONE_ID)
        .into()
    } else {
        text(&form.phone)
            .size(typography::CHAT_PREVIEW)
            .color(p.text_secondary)
            .into()
    };

    let sync = row![
        text("Sync contact to phone")
            .size(typography::CHAT_PREVIEW)
            .color(p.text_primary)
            .width(Length::Fill),
        toggler(form.sync_to_phone)
            .size(20.0)
            .style(styles::toggler(mode))
            .on_toggle(|_| Message::Chats(ChatsAction::ToggleContactSync)),
    ]
    .align_y(Alignment::Center);

    let remove = saved.map(|jid| {
        pill("Remove contact")
            .style(styles::danger_row_button(mode))
            .on_press(Message::Chats(ChatsAction::RemoveContact(jid.clone())))
    });
    let buttons = row![]
        .push(remove)
        .push(space::horizontal())
        .push(secondary(
            mode,
            "Cancel",
            Message::Chats(ChatsAction::CancelContactForm),
        ))
        .push(primary(
            mode,
            "Save",
            form.can_submit().then(|| submit.clone()),
        ))
        .spacing(spacing::SM);

    let title = if saved.is_some() {
        "Edit contact"
    } else {
        "New contact"
    };
    modal(
        mode,
        title,
        column![
            styled_field(
                mode,
                "First name",
                &form.first_name,
                |value| Message::Chats(ChatsAction::ContactFirstNameChanged(value)),
                submit.clone(),
            )
            .id(CONTACT_FIRST_ID),
            styled_field(
                mode,
                "Last name",
                &form.last_name,
                |value| Message::Chats(ChatsAction::ContactLastNameChanged(value)),
                submit,
            )
            .id(CONTACT_LAST_ID),
            phone,
            sync,
            buttons,
        ]
        .spacing(spacing::MD),
    )
}

fn new_list_row<'a>(mode: ThemeMode, name: &'a str) -> Element<'a, Message> {
    let create = Message::Chats(ChatsAction::CreateList);
    row![
        field(
            mode,
            "New list name",
            name,
            |value| Message::Chats(ChatsAction::ListNameChanged(value)),
            create.clone(),
        ),
        primary(mode, "Create", (!name.trim().is_empty()).then_some(create)),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center)
    .into()
}

fn close_row<'a>(mode: ThemeMode, label: &'a str) -> Element<'a, Message> {
    row![
        space::horizontal(),
        secondary(mode, label, Message::Chats(ChatsAction::CloseDialog)),
    ]
    .into()
}

fn new_list<'a>(mode: ThemeMode, name: &'a str) -> Element<'a, Message> {
    modal(
        mode,
        "New list",
        column![new_list_row(mode, name), close_row(mode, "Cancel")].spacing(spacing::MD),
    )
}

fn edit_list<'a>(mode: ThemeMode, list_id: &'a Arc<str>, name: &'a str) -> Element<'a, Message> {
    let save = Message::Chats(ChatsAction::SaveList);
    let buttons = row![
        pill("Delete list")
            .style(styles::danger_row_button(mode))
            .on_press(Message::RequestConfirm(Confirmation::DeleteList(
                Arc::clone(list_id)
            ))),
        space::horizontal(),
        secondary(mode, "Cancel", Message::Chats(ChatsAction::CloseDialog)),
        primary(
            mode,
            "Save",
            (!name.trim().is_empty()).then(|| save.clone())
        ),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center);
    modal(
        mode,
        "Edit list",
        column![
            field(
                mode,
                "List name",
                name,
                |value| Message::Chats(ChatsAction::ListNameChanged(value)),
                save,
            ),
            buttons,
        ]
        .spacing(spacing::MD),
    )
}

fn assign_lists<'a>(state: &'a AppState, chat_id: &'a ChatId) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let choices: Element<'a, Message> = if state.library.lists.is_empty() {
        text("You have no lists yet")
            .size(typography::CHAT_PREVIEW)
            .color(p.text_secondary)
            .into()
    } else {
        let rows = state.library.lists.iter().map(|list| {
            let member = list.chats.contains(chat_id);
            let mark: Element<'a, Message> = if member {
                icon(Icon::CheckSingle, 18.0, p.accent).into()
            } else {
                space().width(18.0).into()
            };
            button(
                row![
                    mark,
                    ellipsis(&list.name, typography::CHAT_PREVIEW, p.text_primary),
                ]
                .spacing(spacing::MD)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(spacing::SM)
            .style(styles::menu_item_button(mode))
            .on_press(Message::Chats(ChatsAction::SetListMembership {
                list_id: list.id.clone(),
                chat_id: chat_id.clone(),
                member: !member,
            }))
            .into()
        });
        container(scrollable(column(rows)).style(styles::scrollbar(mode)))
            .max_height(LIST_HEIGHT)
            .into()
    };

    modal(
        mode,
        "Add to list",
        column![
            choices,
            new_list_row(mode, &state.library.new_list_name),
            close_row(mode, "Done"),
        ]
        .spacing(spacing::MD),
    )
}

/// Radio rows of a choose-one dialog, the picked one ticked.
fn choices<'a>(
    mode: ThemeMode,
    options: impl IntoIterator<Item = (&'static str, bool, Message)>,
) -> Element<'a, Message> {
    let p = palette(mode);
    column(options.into_iter().map(|(label, picked, choose)| {
        button(
            row![
                check_indicator(mode, picked, true),
                text(label)
                    .size(typography::MESSAGE_BODY)
                    .color(p.text_primary),
            ]
            .spacing(spacing::LG)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding(Padding::from([spacing::SM, 0.0]))
        .style(styles::menu_item_button(mode))
        .on_press(choose)
        .into()
    }))
    .into()
}

fn mute_dialog(mode: ThemeMode, dialog: &MuteDialog) -> Element<'_, Message> {
    let options = MuteDuration::ALL.into_iter().map(|duration| {
        (
            duration.label(),
            duration == dialog.duration,
            Message::Mute(MuteAction::Choose(duration)),
        )
    });
    let buttons = row![
        space::horizontal(),
        secondary(mode, "Cancel", Message::Chats(ChatsAction::CloseDialog)),
        primary(mode, "Mute", Some(Message::Mute(MuteAction::Confirm))),
    ]
    .spacing(spacing::SM);
    modal(
        mode,
        "Mute notifications",
        column![choices(mode, options), buttons].spacing(spacing::MD),
    )
}

/// WA Web's `WAWebThemePopup`: Light, Dark and System, applied on OK.
fn theme_dialog<'a>(mode: ThemeMode, picked: ThemeChoice) -> Element<'a, Message> {
    let options = ThemeChoice::ALL.into_iter().map(|choice| {
        (
            choice.label(),
            choice == picked,
            Message::ChatSettings(ChatSettingsAction::ChooseTheme(choice)),
        )
    });
    let buttons = row![
        space::horizontal(),
        secondary(mode, "Cancel", Message::Chats(ChatsAction::CloseDialog)),
        primary(
            mode,
            "OK",
            Some(Message::ChatSettings(ChatSettingsAction::ConfirmTheme)),
        ),
    ]
    .spacing(spacing::SM);
    modal(
        mode,
        "Theme",
        column![choices(mode, options), buttons].spacing(spacing::MD),
    )
}

fn picker_row(mode: ThemeMode, chat: &ChatSummary) -> Element<'_, Message> {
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
    .padding(spacing::SM)
    .style(styles::chat_row(mode, false))
    .on_press(Message::Chats(ChatsAction::PickChat(chat.id.clone())))
    .into()
}

/// WA Web's "Message admin" contacts modal, offered when a group has several admins.
fn admin_picker(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let rows = state.group_admins().into_iter().map(|(admin, name)| {
        let photo = state
            .photo_of(admin.as_str())
            .map(std::path::Path::to_path_buf);
        button(
            row![
                avatar(
                    mode,
                    AvatarSubject::Person,
                    photo.as_deref(),
                    layout::AVATAR_HEADER,
                ),
                ellipsis(&name, typography::CHAT_TITLE, palette(mode).text_primary),
            ]
            .spacing(spacing::MD)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding(spacing::SM)
        .style(styles::chat_row(mode, false))
        .on_press(Message::MessageAdminPicked(admin, Arc::clone(&name)))
        .into()
    });
    modal(
        mode,
        "Message admin",
        column![
            scrollable(column(rows))
                .height(Length::Shrink)
                .style(styles::scrollbar(mode)),
            close_row(mode, "Cancel"),
        ]
        .spacing(spacing::MD),
    )
}

fn chat_picker<'a>(
    state: &'a AppState,
    purpose: PickPurpose,
    query: &'a str,
) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let title = match purpose {
        PickPurpose::SendDocument => "Send document to",
        PickPurpose::Call => "New voice call",
    };
    let rows = state
        .pickable_chats()
        .into_iter()
        .map(|chat| picker_row(mode, chat));
    let search = text_input("Search name", query)
        .on_input(|value| Message::Chats(ChatsAction::PickerQueryChanged(value)))
        .size(typography::CHAT_PREVIEW)
        .padding(Padding::from([9.0, spacing::MD]))
        .style(styles::outlined_search_input(mode));

    modal(
        mode,
        title,
        column![
            search,
            scrollable(column(rows))
                .height(Length::Fixed(LIST_HEIGHT))
                .style(styles::scrollbar(mode)),
            close_row(mode, "Cancel"),
        ]
        .spacing(spacing::MD),
    )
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

    fn type_name(state: &mut AppState, name: &str) {
        let _ = state.update(Message::Chats(ChatsAction::ContactFirstNameChanged(
            name.into(),
        )));
    }

    #[test]
    fn favorites_empty_search_enter_can_open_the_add_picker() {
        let (mut state, _) = test_state("favorite_first_key");
        for chat in &mut state.chats {
            chat.is_favorite = false;
        }
        let _ = state.update(Message::SelectChatFilter(
            crate::model::ChatFilter::Favorites,
        ));
        let msgs: Vec<_> = {
            let mut ui = iced_test::simulator(root(&state));
            ui.click(iced::widget::Id::new(crate::state::CHAT_SEARCH_ID))
                .unwrap();
            let _ = ui.tap_key(iced::keyboard::key::Named::Enter);
            ui.into_messages().collect()
        };
        for msg in msgs {
            let _ = state.update(msg);
        }
        assert!(
            iced_test::simulator(root(&state))
                .find("Choose a favorite")
                .is_ok()
        );
    }

    #[test]
    fn empty_favorites_add_opens_and_cancel_does_not_change_the_active_chat() {
        use crate::model::ChatFilter;
        let (mut state, _) = test_state("favorite_empty_add");
        state.chats = vec![
            crate::views::test_chat("15550100081@s.whatsapp.net", "Cedar fixture"),
            crate::views::test_chat("15550100082@s.whatsapp.net", "Hazel fixture"),
        ];
        let _ = state.update(Message::SelectChat(ChatId::from(
            "15550100081@s.whatsapp.net",
        )));
        let active = state.active_chat_id.clone();
        let _ = state.update(Message::SelectChatFilter(ChatFilter::Favorites));
        press(&mut state, "Add to Favorites");
        press(&mut state, "Cancel");
        assert!(state.visible_chats().is_empty());
        assert_eq!(state.active_chat_id, active);
        press(&mut state, "Add to Favorites");
        press(&mut state, "Hazel fixture");
        assert_eq!(state.visible_chats().len(), 1);
        assert_eq!(state.visible_chats()[0].title.as_ref(), "Hazel fixture");
        assert_eq!(state.active_chat_id, active);
        let _ = state.update(Message::SearchChatsChanged("missing-fictional".to_owned()));
        assert!(
            iced_test::simulator(root(&state))
                .find("Add to Favorites")
                .is_err()
        );
    }

    #[test]
    fn saving_the_contact_form_renames_the_chat() {
        let (mut state, _) = test_state("contact_dialog");
        let chat_id = state.active_chat_id.clone().expect("demo chat");
        let _ = state.update(Message::Chats(ChatsAction::OpenContactForm(Some(
            chat_id.clone(),
        ))));
        type_name(&mut state, "Quinn");
        let _ = state.update(Message::Chats(ChatsAction::ContactLastNameChanged(
            "Vale".into(),
        )));

        press(&mut state, "Save");

        assert!(view(&state).is_none());
        assert_eq!(
            state.active_chat().map(|chat| chat.title.as_ref()),
            Some("Quinn Vale")
        );
    }

    #[test]
    fn a_list_made_from_the_dialog_can_take_the_chat() {
        let (mut state, _) = test_state("list_dialog");
        let chat_id = state.active_chat_id.clone().expect("demo chat");
        let _ = state.update(Message::Chats(ChatsAction::OpenListDialog(chat_id.clone())));
        let _ = state.update(Message::Chats(ChatsAction::ListNameChanged("Crew".into())));

        press(&mut state, "Create");
        press(&mut state, "Crew");
        press(&mut state, "Done");

        assert!(view(&state).is_none());
        assert_eq!(state.library.lists[0].chats, [chat_id]);
    }

    fn selected_demo_list(label: &str) -> AppState {
        let (mut state, _) = test_state(label);
        let _ = state.update(Message::Chats(ChatsAction::ListNameChanged("Crew".into())));
        let _ = state.update(Message::Chats(ChatsAction::CreateList));
        let list_id = state.library.lists[0].id.clone();
        let _ = state.update(Message::Chats(ChatsAction::SelectList(Some(
            list_id.clone(),
        ))));
        let _ = state.update(Message::TogglePopup(crate::model::Popup::ListChipMenu(
            list_id,
        )));
        state
    }

    #[test]
    fn editing_a_list_renames_its_chip() {
        let mut state = selected_demo_list("edit_list");

        press(&mut state, "Edit list");
        let _ = state.update(Message::Chats(ChatsAction::ListNameChanged(
            " Family ".into(),
        )));
        press(&mut state, "Save");

        assert!(view(&state).is_none());
        assert_eq!(
            state.selected_list().map(|l| l.name.as_str()),
            Some("Family")
        );
        let mut ui = iced_test::simulator(root(&state));
        assert!(ui.find("Family").is_ok());
    }

    #[test]
    fn deleting_a_list_asks_first_then_clears_the_filter() {
        let mut state = selected_demo_list("delete_list");

        press(&mut state, "Delete list");
        assert_eq!(state.library.lists.len(), 1);
        press(&mut state, "Cancel");
        assert_eq!(state.library.lists.len(), 1);

        let _ = state.update(Message::Chats(ChatsAction::OpenEditList(
            state.library.lists[0].id.clone(),
        )));
        press(&mut state, "Delete list");
        press(&mut state, "Delete");

        assert!(state.library.lists.is_empty());
        assert!(state.selected_list().is_none() && view(&state).is_none());
    }

    #[test]
    fn the_call_picker_places_a_call_to_the_chosen_person_and_hides_groups() {
        let (mut state, _) = test_state("call_picker");
        let _ = state.update(Message::CloseActiveChat);
        let _ = state.update(Message::Chats(ChatsAction::OpenChatPicker(
            PickPurpose::Call,
        )));
        assert!(state.pickable_chats().iter().all(|chat| !chat.is_group));
        let target = state.pickable_chats()[0].id.clone();

        let _ = state.update(Message::Chats(ChatsAction::PickChat(target.clone())));

        assert!(view(&state).is_none());
        assert_eq!(state.active_chat_id.as_ref(), Some(&target));
        assert_eq!(
            state.calls.state().info().map(|info| &info.peer),
            Some(&target)
        );
    }

    #[test]
    fn clicking_an_admin_in_the_message_admin_picker_picks_that_admin() {
        let (mut state, _) = test_state("admin_picker");
        let _ = state.update(Message::SelectChat(ChatId::from(
            crate::state::demo_seed::CHAT_CYCLING,
        )));
        state.library.dialog = Some(LibraryDialog::MessageAdmin);
        let picker = view(&state).expect("message admin picker");
        let mut ui = iced_test::simulator(picker);
        assert!(ui.find("Message admin").is_ok());

        ui.click("Clara Reyes").expect("Clara Reyes");

        let picked: Vec<_> = ui.into_messages().collect();
        assert!(matches!(
            picked.as_slice(),
            [Message::MessageAdminPicked(admin, _)]
                if admin.as_str() == crate::state::demo_seed::CHAT_CLARA
        ));
    }
}
