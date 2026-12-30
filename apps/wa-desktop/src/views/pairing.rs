use super::{FONT_BOLD, FONT_MEDIUM};
use crate::model::{AuthState, PairingTab, ThemeMode};
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, palette, radius, spacing, styles, typography};
use iced::advanced::layout;
use iced::advanced::mouse;
use iced::advanced::renderer;
use iced::advanced::widget::tree::{self, Tree};
use iced::advanced::{Layout, Widget};
use iced::alignment::Horizontal;
use iced::border;
use iced::widget::{
    button, checkbox, column, container, qr_code, row, space, stack, text, text_input,
};
use iced::{
    Alignment, Background, Color, Element, Font, Length, Padding, Rectangle, Renderer, Size, Theme,
};

const QR_DISPLAY_SIZE: f32 = 232.0;

pub fn view(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);

    let top_bar = row![
        row![
            icon(Icon::WhatsAppLogo, 28.0, p.brand_wordmark),
            text("WhatsApp")
                .size(20.0)
                .font(FONT_BOLD)
                .color(p.brand_wordmark),
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center),
        space::horizontal(),
        button(icon(
            match mode {
                ThemeMode::Dark => Icon::Sun,
                ThemeMode::Light => Icon::Moon,
            },
            18.0,
            p.text_secondary,
        ))
        .padding(spacing::SM)
        .style(styles::icon_button(mode))
        .on_press(Message::ToggleTheme),
    ]
    .width(Length::Fill)
    .align_y(Alignment::Center)
    .padding(Padding::from([spacing::XL, spacing::XXXL]));

    let card_body: Element<'_, Message> = match &state.auth {
        AuthState::NeedsPairing {
            qr_code: qr_str,
            qr_expires_in_secs,
            qr_exhausted,
            pairing_code,
            pairing_code_expires_in_secs,
            phone_error,
            stay_logged_in,
        } => match state.pairing_tab {
            PairingTab::QrCode => qr_pairing_content(
                mode,
                qr_str.as_deref(),
                *qr_expires_in_secs,
                *qr_exhausted,
                *stay_logged_in,
            ),
            PairingTab::PhoneNumber => phone_pairing_content(
                mode,
                &state.country_code,
                &state.phone_input,
                pairing_code.as_deref(),
                *pairing_code_expires_in_secs,
                phone_error.as_deref(),
            ),
        },
        AuthState::Initializing => status_card_content(
            mode,
            "Starting WhatsApp",
            "Initializing local encrypted storage and session state...",
            None,
            None,
        ),
        AuthState::Connecting => status_card_content(
            mode,
            "Connecting to WhatsApp",
            "Establishing Noise encrypted transport...",
            None,
            None,
        ),
        AuthState::Syncing { progress, label } => {
            status_card_content(mode, "Syncing your chats", label, Some(*progress), None)
        }
        AuthState::Disconnected { reason } => status_card_content(
            mode,
            "Disconnected",
            if reason.is_empty() {
                "Connection to WhatsApp was interrupted."
            } else {
                reason.as_str()
            },
            None,
            Some(("Reconnect", Message::ReconnectSession)),
        ),
        AuthState::LoggedOut { reason } => status_card_content(
            mode,
            "Logged out",
            if reason.is_empty() {
                "Your device was unlinked from WhatsApp."
            } else {
                reason.as_str()
            },
            None,
            Some(("Link again", Message::RefreshQrCode)),
        ),
        AuthState::Connected { .. } => {
            status_card_content(mode, "Connected", "Opening your workspace...", None, None)
        }
    };

    let card_max_width = match (&state.auth, state.pairing_tab) {
        (AuthState::NeedsPairing { .. }, PairingTab::QrCode) => 860.0,
        _ => 640.0,
    };

    let card = container(card_body)
        .max_width(card_max_width)
        .width(Length::Fill)
        .padding(Padding::from([spacing::HUGE, spacing::HUGE]))
        .style(styles::pairing_card(mode));

    let footer = row![
        icon(Icon::Lock, 14.0, p.text_secondary),
        text("Your personal messages are end-to-end encrypted")
            .size(typography::CONV_SUBTITLE)
            .color(p.text_secondary),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center);

    let center_stage = container(
        column![card, footer]
            .spacing(spacing::XXL)
            .align_x(Alignment::Center)
            .width(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(Padding::from([0.0, spacing::XXL]))
    .center_x(Length::Fill)
    .center_y(Length::Fill);

    container(
        column![top_bar, center_stage]
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(styles::pairing_backdrop(mode))
    .into()
}

fn qr_pairing_content<'a>(
    mode: ThemeMode,
    qr_payload: Option<&'a str>,
    expires_in_secs: Option<u64>,
    qr_exhausted: bool,
    stay_logged_in: bool,
) -> Element<'a, Message> {
    let p = palette(mode);

    let steps = column![
        pairing_step_row(mode, "1", "Open WhatsApp on your phone", true),
        pairing_step_row(
            mode,
            "2",
            "Tap Menu or Settings and select Linked Devices",
            true,
        ),
        pairing_step_row(
            mode,
            "3",
            "Point your phone to this screen to capture the QR code",
            false,
        ),
    ]
    .spacing(0.0);

    let stay_box = checkbox(stay_logged_in)
        .label("Stay logged in")
        .on_toggle(Message::ToggleStayLoggedIn)
        .size(18.0)
        .text_size(typography::CHAT_PREVIEW)
        .style(styles::checkbox(mode));

    let left_col = column![
        text("Scan to log in")
            .size(typography::PAIRING_HEADING)
            .font(FONT_MEDIUM)
            .color(p.text_primary),
        space().height(Length::Fixed(spacing::XL)),
        steps,
        space().height(Length::Fixed(spacing::XXL)),
        stay_box,
    ]
    .width(Length::FillPortion(6));

    let qr_inner: Element<'a, Message> = if qr_exhausted {
        column![
            icon(Icon::Refresh, 28.0, Color::from_rgb8(0x11, 0x1B, 0x21)),
            text("QR code expired")
                .size(typography::CHAT_PREVIEW)
                .font(FONT_MEDIUM)
                .color(Color::from_rgb8(0x11, 0x1B, 0x21)),
            button(
                text("Reload QR")
                    .size(typography::FILTER_CHIP)
                    .font(FONT_MEDIUM)
                    .color(p.on_accent),
            )
            .padding(Padding::from([spacing::SM, spacing::LG]))
            .style(styles::primary_pill_button(mode))
            .on_press(Message::RefreshQrCode),
        ]
        .spacing(spacing::MD)
        .align_x(Alignment::Center)
        .into()
    } else if let Some(payload) = qr_payload
        && !payload.is_empty()
    {
        let qr_widget: Element<'a, Message> = OwnedQrCode::new(
            payload.to_string(),
            QR_DISPLAY_SIZE,
            Color::from_rgb8(0x11, 0x1B, 0x21),
            Color::WHITE,
        )
        .into();

        let center_emblem = container(
            container(icon(
                Icon::WhatsAppLogo,
                20.0,
                Color::from_rgb8(0x11, 0x1B, 0x21),
            ))
            .width(Length::Fixed(34.0))
            .height(Length::Fixed(34.0))
            .center_x(Length::Fixed(34.0))
            .center_y(Length::Fixed(34.0))
            .style(|_theme| container::Style {
                background: Some(Background::Color(Color::WHITE)),
                border: border::Border {
                    color: Color::WHITE,
                    width: 2.0,
                    radius: radius::PILL.into(),
                },
                ..Default::default()
            }),
        )
        .width(Length::Fixed(QR_DISPLAY_SIZE))
        .height(Length::Fixed(QR_DISPLAY_SIZE))
        .center_x(Length::Fixed(QR_DISPLAY_SIZE))
        .center_y(Length::Fixed(QR_DISPLAY_SIZE));

        stack![qr_widget, center_emblem].into()
    } else {
        column![
            icon(Icon::Refresh, 28.0, Color::from_rgb8(0x54, 0x65, 0x6F)),
            text("Generating QR code...")
                .size(typography::FILTER_CHIP)
                .color(Color::from_rgb8(0x54, 0x65, 0x6F)),
        ]
        .spacing(spacing::SM)
        .align_x(Alignment::Center)
        .into()
    };

    let qr_quiet_box = container(qr_inner)
        .width(Length::Fixed(256.0))
        .height(Length::Fixed(256.0))
        .center_x(Length::Fixed(256.0))
        .center_y(Length::Fixed(256.0))
        .style(|_theme| container::Style {
            background: Some(Background::Color(Color::WHITE)),
            border: border::Border {
                color: Color::from_rgba(0.0, 0.0, 0.0, 0.08),
                width: 1.0,
                radius: radius::CHAT_ROW.into(),
            },
            ..Default::default()
        });

    let mut right_items: Vec<Element<'a, Message>> = vec![qr_quiet_box.into()];

    if let Some(secs) = expires_in_secs
        && !qr_exhausted
    {
        right_items.push(
            text(format!("Refreshing in {secs}s"))
                .size(typography::CHAT_TIME)
                .color(p.text_secondary)
                .into(),
        );
    }

    right_items.push(
        button(
            row![
                text("Log in with phone number")
                    .size(typography::CHAT_PREVIEW)
                    .font(FONT_MEDIUM),
                icon(Icon::ChevronRight, 16.0, p.accent),
            ]
            .spacing(spacing::XS)
            .align_y(Alignment::Center),
        )
        .padding(Padding::from([spacing::XS, spacing::SM]))
        .style(styles::text_link_button(mode))
        .on_press(Message::SelectPairingTab(PairingTab::PhoneNumber))
        .into(),
    );

    let right_col = column(right_items)
        .spacing(spacing::MD)
        .align_x(Alignment::Center)
        .width(Length::FillPortion(5));

    row![left_col, right_col]
        .spacing(spacing::XXXL)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .into()
}

fn pairing_step_row<'a>(
    mode: ThemeMode,
    number: &'a str,
    label: &'a str,
    show_connector: bool,
) -> Element<'a, Message> {
    let p = palette(mode);

    let badge = container(
        text(number)
            .size(typography::CHAT_TIME)
            .font(FONT_MEDIUM)
            .color(p.text_primary),
    )
    .width(Length::Fixed(24.0))
    .height(Length::Fixed(24.0))
    .center_x(Length::Fixed(24.0))
    .center_y(Length::Fixed(24.0))
    .style(styles::pairing_step_circle(mode));

    let indicator: Element<'a, Message> = if show_connector {
        column![
            badge,
            container(space())
                .width(Length::Fixed(1.0))
                .height(Length::Fixed(22.0))
                .style(styles::divider(mode)),
        ]
        .align_x(Alignment::Center)
        .into()
    } else {
        badge.into()
    };

    row![
        indicator,
        container(
            text(label)
                .size(typography::SECTION_TITLE)
                .color(p.text_primary)
        )
        .padding(Padding {
            top: 2.0,
            right: 0.0,
            bottom: if show_connector { spacing::MD } else { 0.0 },
            left: 0.0,
        }),
    ]
    .spacing(spacing::MD)
    .align_y(Alignment::Start)
    .into()
}

fn phone_pairing_content<'a>(
    mode: ThemeMode,
    country_code: &'a str,
    phone_input: &'a str,
    pairing_code: Option<&'a str>,
    expires_in_secs: Option<u64>,
    phone_error: Option<&'a str>,
) -> Element<'a, Message> {
    let p = palette(mode);

    let mut items: Vec<Element<'a, Message>> = vec![
        text("Enter phone number")
            .size(typography::PAIRING_HEADING)
            .font(FONT_MEDIUM)
            .color(p.text_primary)
            .align_x(Horizontal::Center)
            .into(),
    ];

    if let Some(code) = pairing_code {
        items.push(
            text("Open WhatsApp on your phone -> Linked Devices -> Link with phone number instead")
                .size(typography::CHAT_PREVIEW)
                .color(p.text_secondary)
                .align_x(Horizontal::Center)
                .into(),
        );
        items.push(space().height(Length::Fixed(spacing::SM)).into());
        items.push(pairing_code_cells(mode, code));

        if let Some(secs) = expires_in_secs {
            items.push(
                text(format!("Code expires in {secs}s"))
                    .size(typography::CHAT_TIME)
                    .color(p.text_secondary)
                    .into(),
            );
        }

        items.push(
            row![
                button(
                    text("Request new code")
                        .size(typography::FILTER_CHIP)
                        .font(FONT_MEDIUM)
                )
                .padding(Padding::from([spacing::SM, spacing::LG]))
                .style(styles::secondary_pill_button(mode))
                .on_press(Message::SubmitPhonePair),
            ]
            .spacing(spacing::MD)
            .into(),
        );
    } else {
        items.push(
            text("Enter your country code and WhatsApp phone number.")
                .size(typography::CHAT_PREVIEW)
                .color(p.text_secondary)
                .align_x(Horizontal::Center)
                .into(),
        );
        items.push(space().height(Length::Fixed(spacing::SM)).into());

        let inputs = container(
            row![
                text_input("+1", country_code)
                    .on_input(Message::CountryCodeChanged)
                    .padding(Padding::from([12.0, 14.0]))
                    .size(typography::SECTION_TITLE)
                    .width(Length::Fixed(84.0))
                    .style(styles::pairing_input(mode)),
                text_input("Phone number", phone_input)
                    .on_input(Message::PhoneNumberChanged)
                    .on_submit(Message::SubmitPhonePair)
                    .padding(Padding::from([12.0, 16.0]))
                    .size(typography::SECTION_TITLE)
                    .width(Length::Fill)
                    .style(styles::pairing_input(mode)),
            ]
            .spacing(spacing::SM),
        )
        .max_width(360.0)
        .width(Length::Fill);

        items.push(inputs.into());

        if let Some(err) = phone_error {
            items.push(
                text(err)
                    .size(typography::FILTER_CHIP)
                    .color(p.danger)
                    .align_x(Horizontal::Center)
                    .into(),
            );
        }

        let can_submit = !phone_input.trim().is_empty();
        let next_btn = button(
            text("Next")
                .size(typography::SECTION_TITLE)
                .font(FONT_MEDIUM),
        )
        .padding(Padding::from([10.0, 32.0]))
        .style(styles::primary_pill_button(mode))
        .on_press_maybe(can_submit.then_some(Message::SubmitPhonePair));

        items.push(space().height(Length::Fixed(spacing::XS)).into());
        items.push(next_btn.into());
    }

    items.push(space().height(Length::Fixed(spacing::SM)).into());
    items.push(
        button(
            row![
                text("Log in with QR code")
                    .size(typography::CHAT_PREVIEW)
                    .font(FONT_MEDIUM),
                icon(Icon::ChevronRight, 16.0, p.accent),
            ]
            .spacing(spacing::XS)
            .align_y(Alignment::Center),
        )
        .padding(Padding::from([spacing::XS, spacing::SM]))
        .style(styles::text_link_button(mode))
        .on_press(Message::SelectPairingTab(PairingTab::QrCode))
        .into(),
    );

    column(items)
        .spacing(spacing::MD)
        .align_x(Alignment::Center)
        .width(Length::Fill)
        .into()
}

pub(super) fn split_pairing_code(raw: &str) -> (Vec<char>, Vec<char>) {
    let chars: Vec<char> = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .take(8)
        .collect();
    let split_at = chars.len().min(4);
    (chars[..split_at].to_vec(), chars[split_at..].to_vec())
}

fn pairing_code_cells<'a>(mode: ThemeMode, raw_code: &str) -> Element<'a, Message> {
    let p = palette(mode);
    let (left, right) = split_pairing_code(raw_code);

    let make_cell = |ch: char| -> Element<'a, Message> {
        container(
            text(ch.to_string())
                .size(22.0)
                .font(Font {
                    weight: iced::font::Weight::Bold,
                    ..Font::MONOSPACE
                })
                .color(p.text_primary),
        )
        .width(Length::Fixed(40.0))
        .height(Length::Fixed(48.0))
        .center_x(Length::Fixed(40.0))
        .center_y(Length::Fixed(48.0))
        .style(styles::pairing_code_cell(mode))
        .into()
    };

    let mut cells: Vec<Element<'a, Message>> = left.into_iter().map(make_cell).collect();
    if !right.is_empty() {
        cells.push(
            container(text("-").size(22.0).font(FONT_BOLD).color(p.text_secondary))
                .padding(Padding::from([0.0, spacing::XS]))
                .into(),
        );
        cells.extend(right.into_iter().map(make_cell));
    }

    row(cells)
        .spacing(spacing::SM)
        .align_y(Alignment::Center)
        .into()
}

fn status_card_content<'a>(
    mode: ThemeMode,
    title: &'a str,
    subtitle: &'a str,
    progress: Option<u8>,
    action: Option<(&'a str, Message)>,
) -> Element<'a, Message> {
    let p = palette(mode);
    let mut items: Vec<Element<'a, Message>> = vec![
        icon(Icon::WhatsAppLogo, 44.0, p.brand_wordmark).into(),
        text(title)
            .size(typography::PAIRING_HEADING)
            .font(FONT_MEDIUM)
            .color(p.text_primary)
            .align_x(Horizontal::Center)
            .into(),
        text(subtitle)
            .size(typography::SECTION_TITLE)
            .color(p.text_secondary)
            .align_x(Horizontal::Center)
            .into(),
    ];

    if let Some(pct) = progress {
        let clamped = pct.min(100);
        let fill_width = 280.0 * (f32::from(clamped) / 100.0);
        let track = container(
            container(space())
                .width(Length::Fixed(fill_width))
                .height(Length::Fixed(6.0))
                .style(move |_theme| container::Style {
                    background: Some(Background::Color(p.accent)),
                    border: border::rounded(radius::PILL),
                    ..Default::default()
                }),
        )
        .width(Length::Fixed(280.0))
        .height(Length::Fixed(6.0))
        .style(move |_theme| container::Style {
            background: Some(Background::Color(p.surface_elevated)),
            border: border::rounded(radius::PILL),
            ..Default::default()
        });

        items.push(
            column![
                track,
                text(format!("{clamped}%"))
                    .size(typography::CHAT_TIME)
                    .color(p.text_secondary),
            ]
            .spacing(spacing::XS)
            .align_x(Alignment::Center)
            .into(),
        );
    }

    if let Some((label, message)) = action {
        items.push(space().height(Length::Fixed(spacing::SM)).into());
        items.push(
            button(
                text(label)
                    .size(typography::SECTION_TITLE)
                    .font(FONT_MEDIUM),
            )
            .padding(Padding::from([10.0, 28.0]))
            .style(styles::primary_pill_button(mode))
            .on_press(message)
            .into(),
        );
    }

    column(items)
        .spacing(spacing::MD)
        .align_x(Alignment::Center)
        .width(Length::Fill)
        .into()
}

/// A local QR widget, without the pairing view or any pairing state.
pub(super) fn local_inert_qr(payload: &str, total_size: f32) -> Element<'static, Message> {
    OwnedQrCode::new(payload.to_owned(), total_size, Color::BLACK, Color::WHITE).into()
}

struct OwnedQrCode {
    payload: String,
    total_size: f32,
    cell_color: Color,
    background_color: Color,
}

struct OwnedQrState {
    last_payload: String,
    data: Option<qr_code::Data>,
    inner_tree: Tree,
}

impl Default for OwnedQrState {
    fn default() -> Self {
        Self {
            last_payload: String::new(),
            data: None,
            inner_tree: Tree::empty(),
        }
    }
}

impl OwnedQrCode {
    fn new(payload: String, total_size: f32, cell_color: Color, background_color: Color) -> Self {
        Self {
            payload,
            total_size,
            cell_color,
            background_color,
        }
    }

    fn sync_state(&self, state: &mut OwnedQrState) {
        if state.last_payload != self.payload {
            state.data = qr_code::Data::new(&self.payload).ok();
            state.last_payload.clone_from(&self.payload);
            state.inner_tree = Tree::empty();
        }
        if let Some(data) = state.data.as_ref() {
            let qr = self.build_inner(data);
            state
                .inner_tree
                .diff(&qr as &dyn Widget<Message, Theme, Renderer>);
        }
    }

    fn build_inner<'a>(&self, data: &'a qr_code::Data) -> qr_code::QRCode<'a, Theme> {
        let cell = self.cell_color;
        let background = self.background_color;
        qr_code(data)
            .total_size(self.total_size)
            .style(move |_theme| qr_code::Style { cell, background })
    }
}

impl Widget<Message, Theme, Renderer> for OwnedQrCode {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<OwnedQrState>()
    }

    fn state(&self) -> tree::State {
        let mut s = OwnedQrState::default();
        self.sync_state(&mut s);
        tree::State::new(s)
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<OwnedQrState>();
        self.sync_state(state);
    }

    fn size(&self) -> Size<Length> {
        Size::new(
            Length::Fixed(self.total_size),
            Length::Fixed(self.total_size),
        )
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree.state.downcast_mut::<OwnedQrState>();
        self.sync_state(state);
        if let Some(data) = state.data.as_ref() {
            let mut qr = self.build_inner(data);
            return Widget::<Message, Theme, Renderer>::layout(
                &mut qr,
                &mut state.inner_tree,
                renderer,
                limits,
            );
        }
        layout::Node::new(Size::new(self.total_size, self.total_size))
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<OwnedQrState>();
        if let Some(data) = state.data.as_ref() {
            let qr = self.build_inner(data);
            Widget::<Message, Theme, Renderer>::draw(
                &qr,
                &state.inner_tree,
                renderer,
                theme,
                style,
                layout,
                cursor,
                viewport,
            );
        }
    }
}

impl<'a> From<OwnedQrCode> for Element<'a, Message> {
    fn from(widget: OwnedQrCode) -> Self {
        Element::new(widget)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_code_splits_into_four_and_four_alphanumerics() {
        let (left, right) = split_pairing_code("ab12-cd34");
        assert_eq!(left, vec!['A', 'B', '1', '2']);
        assert_eq!(right, vec!['C', 'D', '3', '4']);

        let (left_plain, right_plain) = split_pairing_code("9K2M7P4Q");
        assert_eq!(left_plain, vec!['9', 'K', '2', 'M']);
        assert_eq!(right_plain, vec!['7', 'P', '4', 'Q']);
    }

    #[test]
    fn owned_qr_widget_encodes_valid_payload() {
        let widget = OwnedQrCode::new(
            "2@demo-qr-payload-test".to_string(),
            QR_DISPLAY_SIZE,
            Color::BLACK,
            Color::WHITE,
        );
        let mut state = OwnedQrState::default();
        widget.sync_state(&mut state);
        assert!(state.data.is_some());
        assert_eq!(state.last_payload, "2@demo-qr-payload-test");
    }
}
