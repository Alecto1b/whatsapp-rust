//! The lock screen, its settings page and the password prompts, with WhatsApp Web's texts.

use super::avatar::{AvatarSubject, avatar};
use super::overlays::{check_indicator, pill_button};
use super::{FONT_BOLD, FONT_MEDIUM, dialogs, header_button, spinner};
use crate::backend::app_lock::{AutoLock, Secret};
use crate::model::{AuthState, ThemeMode};
use crate::state::app_lock::{
    AppLockAction, CONFIRM_ID, LockDialog, PASSWORD_ID, PasswordEntry, SetupForm,
};
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, palette, spacing, styles, typography};
use iced::widget::{button, column, container, row, scrollable, space, text, text_input, tooltip};
use iced::{Alignment, Element, Length, Padding};

const LEARN_MORE_URL: &str = "https://faq.whatsapp.com/1726618467788240?lang=en";
const CARD_WIDTH: f32 = 440.0;
const FIELD_WIDTH: f32 = 320.0;
const LOCK_AVATAR: f32 = 82.0;
const ERROR_HEIGHT: f32 = 36.0;

fn act(action: AppLockAction) -> Message {
    Message::AppLock(action)
}

struct Field<'a> {
    id: &'static str,
    placeholder: &'static str,
    value: &'a Secret,
    shown: bool,
    on_input: fn(Secret) -> AppLockAction,
    on_submit: AppLockAction,
}

fn password_field<'a>(mode: ThemeMode, field: Field<'a>) -> Element<'a, Message> {
    let on_input = field.on_input;
    text_input(field.placeholder, field.value.as_str())
        .id(field.id)
        .secure(!field.shown)
        .on_input(move |typed| act(on_input(Secret::new(typed))))
        .on_submit(act(field.on_submit))
        .size(typography::CHAT_PREVIEW)
        .padding(Padding::from([9.0, spacing::MD]))
        .style(styles::outlined_search_input(mode))
        .into()
}

/// The single password field of the lock screen and the removal prompt.
fn existing_password<'a>(mode: ThemeMode, entry: &'a PasswordEntry) -> Element<'a, Message> {
    let p = palette(mode);
    let (kind, tip) = if entry.shown {
        (Icon::VisibilityOff, "Hide")
    } else {
        (Icon::Visibility, "Show")
    };
    let toggle = tooltip(
        header_button(kind, p.text_secondary)
            .style(styles::icon_button(mode))
            .on_press(act(AppLockAction::ToggleShown)),
        container(text(tip).size(typography::CHAT_TIME).color(p.text_primary))
            .padding(Padding::from([spacing::XS, spacing::SM]))
            .style(styles::context_menu(mode)),
        tooltip::Position::Top,
    );
    row![
        password_field(
            mode,
            Field {
                id: PASSWORD_ID,
                placeholder: "Enter password",
                value: &entry.input,
                shown: entry.shown,
                on_input: AppLockAction::TypePassword,
                on_submit: AppLockAction::Submit,
            }
        ),
        toggle,
    ]
    .spacing(spacing::XS)
    .align_y(Alignment::Center)
    .into()
}

fn error_line<'a>(mode: ThemeMode, message: Option<&'static str>) -> Element<'a, Message> {
    let line = message.map(|message| {
        text(message)
            .size(typography::FILTER_CHIP)
            .color(palette(mode).danger)
    });
    container(line.map_or_else(|| Element::from(space()), Element::from))
        .width(Length::Fill)
        .height(Length::Fixed(ERROR_HEIGHT))
        .into()
}

/// Covers the whole window: nothing of the account is built underneath it.
pub(super) fn lock_screen<'a>(
    state: &'a AppState,
    entry: &'a PasswordEntry,
) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let lock = &state.app_lock;
    let busy = lock.is_busy();

    let header = row![
        icon(Icon::WhatsAppLogo, 28.0, p.brand_wordmark),
        text("WhatsApp")
            .size(20.0)
            .font(FONT_BOLD)
            .color(p.brand_wordmark),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center);

    let name = match &state.auth {
        AuthState::Connected { self_name, .. } => Some(
            text(self_name)
                .size(typography::PANEL_HEADER)
                .color(p.text_primary)
                .shaping(text::Shaping::Advanced),
        ),
        _ => None,
    };

    let unlock = if busy {
        button(
            container(spinner::ring(p.on_accent, 18.0, state.spinner_frame)).center_x(Length::Fill),
        )
        .padding(Padding::from([9.0, spacing::XL]))
    } else {
        button(
            text("Unlock")
                .size(typography::CHAT_PREVIEW)
                .font(FONT_MEDIUM)
                .center()
                .width(Length::Fill),
        )
        .padding(Padding::from([9.0, spacing::XL]))
        .on_press_maybe((!lock.exhausted()).then(|| act(AppLockAction::Submit)))
    };

    let muted = |content: &'static str| {
        text(content)
            .size(typography::FILTER_CHIP)
            .color(p.text_secondary)
    };

    let card = column![avatar(
        mode,
        AvatarSubject::Person,
        state.account.profile_photo.as_deref(),
        LOCK_AVATAR
    ),]
    .push(name)
    .push(
        text("App lock is on. Enter your password to use WhatsApp Web.")
            .size(typography::SECTION_TITLE)
            .color(p.text_primary)
            .center(),
    )
    .push(
        column![
            existing_password(mode, entry),
            error_line(mode, lock.error_message(entry.entry)),
        ]
        .spacing(spacing::XS)
        .width(Length::Fixed(FIELD_WIDTH)),
    )
    .push(
        unlock
            .width(Length::Fixed(FIELD_WIDTH))
            .style(styles::primary_pill_button(mode)),
    )
    .push(space().height(Length::Fixed(spacing::XL)))
    .push(muted("Forgot password?"))
    .push(muted("Log out and link again from your phone."))
    .push(
        pill_button("Log out")
            .style(styles::secondary_pill_button(mode))
            .on_press(act(AppLockAction::ForgotPassword)),
    )
    .spacing(spacing::MD)
    .align_x(Alignment::Center);

    let body = scrollable(
        container(
            container(card)
                .max_width(CARD_WIDTH)
                .width(Length::Fill)
                .center_x(Length::Fill)
                .padding(spacing::XL)
                .style(styles::context_menu(mode)),
        )
        .width(Length::Fill)
        .center_x(Length::Fill)
        .padding(spacing::LG),
    )
    .width(Length::Fill)
    .direction(styles::thin_scrollbar())
    .style(styles::scrollbar(mode));

    container(column![
        container(header).padding(Padding::from([spacing::XL, spacing::XXXL])),
        container(body).center_y(Length::Fill),
    ])
    .width(Length::Fill)
    .height(Length::Fill)
    .style(styles::surface_panel(mode))
    .into()
}

pub(super) fn settings_page(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let current = state.app_lock.auto_lock();

    let label = |content: &'static str| {
        text(content)
            .size(typography::SECTION_TITLE)
            .color(p.text_primary)
            .width(Length::Fill)
    };
    let row_button = |content: iced::widget::Row<'static, Message>, action: AppLockAction| {
        button(content.spacing(spacing::LG).align_y(Alignment::Center))
            .width(Length::Fill)
            .padding(Padding::from([12.0, spacing::XS]))
            .style(styles::menu_item_button(mode))
            .on_press(act(action))
    };

    let enabled = state.app_lock.is_enabled();
    let toggle = row_button(
        row![label("App lock"), check_indicator(mode, enabled, false)],
        AppLockAction::Toggle,
    );
    let timings = AutoLock::ALL.into_iter().filter(|_| enabled).map(|choice| {
        row_button(
            row![
                check_indicator(mode, current == Some(choice), true),
                label(choice.label()),
            ],
            AppLockAction::SetAutoLock(choice),
        )
        .into()
    });

    column![
        text("Use App lock for privacy")
            .size(typography::FILTER_CHIP)
            .font(FONT_MEDIUM)
            .color(p.accent),
        column![
            text(
                "When enabled, you'll need to enter your password to unlock WhatsApp Web. \
                 Notifications will not appear when your app is locked. App lock will be turned \
                 off when you log out."
            )
            .size(typography::FILTER_CHIP)
            .color(p.text_secondary),
            button(text("Learn more").size(typography::FILTER_CHIP))
                .padding(0)
                .style(styles::text_link_button(mode))
                .on_press(Message::OpenLink(LEARN_MORE_URL.to_string())),
        ]
        .spacing(spacing::XS),
        toggle,
        column(timings).spacing(spacing::XS),
    ]
    .spacing(spacing::LG)
    .padding(Padding::from([spacing::MD, spacing::XL]))
    .width(Length::Fill)
    .into()
}

fn buttons<'a>(mode: ThemeMode, ok: Option<Message>) -> iced::widget::Row<'a, Message> {
    row![
        space::horizontal(),
        dialogs::secondary(mode, "Cancel", act(AppLockAction::Cancel)),
        dialogs::primary(mode, "OK", ok),
    ]
    .spacing(spacing::SM)
}

fn setup<'a>(state: &'a AppState, form: &'a SetupForm) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let error = form.error().map(|rule| rule.message());
    let hint = text(
        "Password must be 6-128 characters and can only contain letters, numbers and common \
         punctuation",
    )
    .size(typography::FILTER_CHIP)
    .color(palette(mode).text_secondary);
    let below: Element<'a, Message> = match error {
        Some(message) => error_line(mode, Some(message)),
        None => container(hint).height(Length::Fixed(ERROR_HEIGHT)).into(),
    };
    let ready = form.can_submit() && error.is_none() && !state.app_lock.is_busy();

    dialogs::modal(
        mode,
        "Set device password",
        column![
            password_field(
                mode,
                Field {
                    id: PASSWORD_ID,
                    placeholder: "Enter password",
                    value: &form.password,
                    shown: false,
                    on_input: AppLockAction::TypePassword,
                    on_submit: AppLockAction::NextField,
                }
            ),
            password_field(
                mode,
                Field {
                    id: CONFIRM_ID,
                    placeholder: "Re-enter password",
                    value: &form.confirm,
                    shown: false,
                    on_input: AppLockAction::TypeConfirm,
                    on_submit: AppLockAction::Submit,
                }
            ),
            below,
            buttons(mode, ready.then(|| act(AppLockAction::Submit))),
        ]
        .spacing(spacing::MD),
    )
}

fn removal<'a>(state: &'a AppState, entry: &'a PasswordEntry) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let lock = &state.app_lock;
    let ready = !lock.is_busy() && !lock.exhausted();

    dialogs::modal(
        mode,
        "Enter existing password",
        column![
            text("To turn off App lock, enter your existing password.")
                .size(typography::CHAT_PREVIEW)
                .color(palette(mode).text_secondary),
            existing_password(mode, entry),
            error_line(mode, lock.error_message(entry.entry)),
            buttons(mode, ready.then(|| act(AppLockAction::Submit))),
        ]
        .spacing(spacing::MD),
    )
}

pub(super) fn dialog(state: &AppState) -> Option<Element<'_, Message>> {
    let mode = state.theme_mode;
    Some(match state.app_lock.dialog()? {
        LockDialog::Setup(form) => setup(state, form),
        LockDialog::Removal(entry) => removal(state, entry),
        LockDialog::ActiveCall => dialogs::modal(
            mode,
            "You can't lock the app during a call",
            column![
                text("End your call before locking the app.")
                    .size(typography::CHAT_PREVIEW)
                    .color(palette(mode).text_secondary),
                row![
                    space::horizontal(),
                    dialogs::primary(mode, "OK", Some(act(AppLockAction::Cancel))),
                ],
            ]
            .spacing(spacing::LG),
        ),
    })
}
