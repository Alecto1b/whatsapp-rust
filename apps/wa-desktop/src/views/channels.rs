//! Followed channels, following by invite link and reading a channel.

use super::avatar::{AvatarSubject, avatar};
use super::dialogs::{field, primary, secondary};
use super::ellipsis::ellipsis;
use super::secondary::{empty_pane, panel_header};
use super::{FONT_MEDIUM, format_chat_timestamp, format_compact_count, message_preview_text};
use crate::backend::api::ChannelPreview;
use crate::model::{ChannelSummary, ChatId, MessageContent, ThemeMode, UiMessage};
use crate::state::updates::{ChannelFeed, UpdatesAction};
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, spacing, styles, typography};
use iced::widget::{button, column, container, image, row, scrollable, space, text};
use iced::{Alignment, ContentFit, Element, Length, Padding};

const POST_WIDTH: f32 = 480.0;
const POST_IMAGE_HEIGHT: f32 = 240.0;

fn followers(channel: &ChannelSummary) -> String {
    format!("{} followers", format_compact_count(channel.subscribers))
}

fn follow(channel_id: &ChatId) -> Message {
    Message::Updates(UpdatesAction::FollowChannel(channel_id.clone()))
}

fn unfollow(channel_id: &ChatId) -> Message {
    Message::Updates(UpdatesAction::UnfollowChannel(channel_id.clone()))
}

fn open(channel_id: &ChatId) -> Message {
    Message::Updates(UpdatesAction::OpenChannel(channel_id.clone()))
}

pub(super) fn panel(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let now_ts = wacore::time::now_secs();
    let invite = &state.library.channel_invite;
    let find = Message::Updates(UpdatesAction::PreviewChannel);

    let search = container(
        row![
            field(
                mode,
                "Channel invite link",
                invite,
                |value| Message::Updates(UpdatesAction::ChannelInviteChanged(value)),
                find.clone(),
            ),
            primary(mode, "Find", (!invite.trim().is_empty()).then_some(find)),
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([spacing::SM, spacing::MD]));

    let preview = state
        .library
        .channel_preview
        .as_ref()
        .map(|preview| preview_card(mode, preview));

    let body: Element<'_, Message> = if state.channels.is_empty() {
        empty_pane(
            mode,
            Icon::Channels,
            "No followed channels",
            "Paste a channel link above to follow it.",
        )
    } else {
        let open_id = state.library.channel_feed.as_ref().map(|f| &f.channel_id);
        let rows = state
            .channels
            .iter()
            .map(|channel| channel_row(mode, channel, open_id == Some(&channel.id), now_ts));
        scrollable(
            column(rows)
                .spacing(spacing::XS)
                .padding(Padding::from([spacing::XS, spacing::SM]))
                .width(Length::Fill),
        )
        .height(Length::Fill)
        .direction(styles::thin_scrollbar())
        .style(styles::scrollbar(mode))
        .into()
    };

    column![panel_header(mode, "Channels", None, None), search]
        .push(preview)
        .push(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn preview_card<'a>(mode: ThemeMode, preview: &'a ChannelPreview) -> Element<'a, Message> {
    let p = palette(mode);
    let channel = &preview.summary;
    let close = button(icon(Icon::Close, 14.0, p.text_secondary))
        .padding(spacing::XS)
        .style(styles::icon_button(mode))
        .on_press(Message::Updates(UpdatesAction::CloseChannelPreview));
    let actions = if preview.is_followed {
        row![
            primary(mode, "Open", Some(open(&channel.id))),
            secondary(mode, "Unfollow", unfollow(&channel.id)),
        ]
    } else {
        row![primary(mode, "Follow", Some(follow(&channel.id)))]
    }
    .spacing(spacing::SM);

    container(
        container(
            column![
                row![
                    ellipsis(&channel.name, typography::CHAT_TITLE, p.text_primary)
                        .font(FONT_MEDIUM),
                    close,
                ]
                .align_y(Alignment::Center),
                text(followers(channel))
                    .size(typography::CHAT_TIME)
                    .color(p.text_muted),
                text(&channel.description)
                    .size(typography::CHAT_PREVIEW)
                    .color(p.text_secondary)
                    .shaping(text::Shaping::Advanced),
                actions,
            ]
            .spacing(spacing::SM),
        )
        .width(Length::Fill)
        .padding(spacing::MD)
        .style(styles::surface_elevated(mode)),
    )
    .padding(Padding::from([0.0, spacing::MD]).bottom(spacing::SM))
    .into()
}

fn channel_row<'a>(
    mode: ThemeMode,
    channel: &'a ChannelSummary,
    selected: bool,
    now_ts: i64,
) -> Element<'a, Message> {
    let p = palette(mode);

    let top_row =
        row![ellipsis(&channel.name, typography::CHAT_TITLE, p.text_primary).font(FONT_MEDIUM),]
            .push(
                channel
                    .verified
                    .then(|| icon(Icon::Verified, 15.0, p.verified)),
            )
            .push(
                text(format_chat_timestamp(channel.last_post_ts, now_ts))
                    .size(typography::CHAT_TIME)
                    .color(if channel.unread_count > 0 {
                        p.accent
                    } else {
                        p.text_secondary
                    }),
            )
            .spacing(spacing::SM)
            .align_y(Alignment::Center);

    let unread = (channel.unread_count > 0).then(|| {
        container(
            text(channel.unread_count.to_string())
                .size(typography::UNREAD_BADGE)
                .color(p.on_accent),
        )
        .padding(Padding::from([2.0, 6.0]))
        .style(styles::unread_badge(mode))
    });
    let bottom_row = row![ellipsis(
        &channel.last_post_preview,
        typography::CHAT_PREVIEW,
        p.text_secondary,
    )]
    .push(unread)
    .spacing(spacing::SM)
    .align_y(Alignment::Center);

    button(
        row![
            avatar(mode, AvatarSubject::Group, None, layout::AVATAR_ROW),
            column![
                top_row,
                bottom_row,
                text(followers(channel))
                    .size(typography::CHAT_TIME)
                    .color(p.text_muted),
            ]
            .spacing(spacing::XXS)
            .width(Length::Fill),
        ]
        .spacing(spacing::MD)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([10.0, spacing::MD]))
    .style(styles::chat_row(mode, selected))
    .on_press(open(&channel.id))
    .into()
}

/// The open channel, shown where a conversation would be.
pub(super) fn feed<'a>(state: &'a AppState, feed: &'a ChannelFeed) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let followed = state
        .channels
        .iter()
        .find(|channel| channel.id == feed.channel_id);
    let channel = followed.or_else(|| {
        state
            .library
            .channel_preview
            .as_ref()
            .map(|preview| &preview.summary)
            .filter(|summary| summary.id == feed.channel_id)
    });

    let back = button(icon(Icon::Back, layout::HEADER_ICON, p.text_primary))
        .padding(spacing::SM)
        .style(styles::icon_button(mode))
        .on_press(Message::Updates(UpdatesAction::CloseChannel));
    let identity = channel.map(|channel| {
        column![
            ellipsis(&channel.name, typography::CONV_HEADER_TITLE, p.text_primary)
                .font(FONT_MEDIUM),
            text(followers(channel))
                .size(typography::CONV_SUBTITLE)
                .color(p.text_secondary),
        ]
        .width(Length::Fill)
    });
    let membership = if followed.is_some() {
        secondary(mode, "Unfollow", unfollow(&feed.channel_id))
    } else {
        secondary(mode, "Follow", follow(&feed.channel_id))
    };
    let header = container(
        row![back, avatar(mode, AvatarSubject::Group, None, 40.0)]
            .push(identity)
            .push(membership)
            .spacing(spacing::MD)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(layout::HEADER_HEIGHT))
    .padding(Padding::from([0.0, spacing::MD]))
    .center_y(Length::Fixed(layout::HEADER_HEIGHT))
    .style(styles::surface_header(mode));

    column![header, posts(mode, feed)]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn posts<'a>(mode: ThemeMode, feed: &'a ChannelFeed) -> Element<'a, Message> {
    if feed.messages.is_empty() {
        let (title, body) = if feed.loading {
            ("Loading", "Fetching channel updates.")
        } else {
            ("No updates yet", "This channel has not posted anything.")
        };
        return empty_pane(mode, Icon::Channels, title, body);
    }
    let older = feed.next_before.map(|_| {
        let label = if feed.loading {
            "Loading"
        } else {
            "Load older updates"
        };
        container(
            button(text(label).size(typography::FILTER_CHIP))
                .style(styles::secondary_pill_button(mode))
                .on_press_maybe(
                    (!feed.loading)
                        .then_some(Message::Updates(UpdatesAction::LoadOlderChannelMessages)),
                ),
        )
        .center_x(Length::Fill)
        .into()
    });
    let bubbles = feed.messages.iter().map(|message| post(mode, message));

    scrollable(
        column(older.into_iter().chain(bubbles))
            .spacing(spacing::SM)
            .padding(spacing::LG)
            .width(Length::Fill),
    )
    .anchor_bottom()
    .height(Length::Fill)
    .style(styles::scrollbar(mode))
    .into()
}

fn post<'a>(mode: ThemeMode, message: &'a UiMessage) -> Element<'a, Message> {
    let p = palette(mode);
    let picture = match &message.content {
        MessageContent::Media { attachment, .. } => attachment
            .thumb_path
            .as_deref()
            .filter(|path| path.is_file())
            .map(|path| {
                image(image::Handle::from_path(path))
                    .width(Length::Fill)
                    .height(Length::Fixed(POST_IMAGE_HEIGHT))
                    .content_fit(ContentFit::Cover)
            }),
        _ => None,
    };
    let kind = match &message.content {
        MessageContent::Media { attachment, .. } => Some(
            text(attachment.kind.label())
                .size(typography::CHAT_TIME)
                .color(p.text_muted),
        ),
        _ => None,
    };

    container(
        column![]
            .push(picture)
            .push(kind)
            .push(
                text(message_preview_text(&message.content))
                    .size(typography::MESSAGE_BODY)
                    .color(p.text_primary)
                    .shaping(text::Shaping::Advanced)
                    .wrapping(text::Wrapping::WordOrGlyph),
            )
            .push(row![
                space::horizontal(),
                text(format_chat_timestamp(
                    message.timestamp,
                    wacore::time::now_secs()
                ))
                .size(typography::CHAT_TIME)
                .color(p.text_muted),
            ])
            .spacing(spacing::XS),
    )
    .max_width(POST_WIDTH)
    .padding(spacing::MD)
    .style(styles::surface_elevated(mode))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::NavTab;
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
    fn demo_membership_is_unique_per_invite_and_stable_across_link_forms() {
        fn find(state: &mut AppState, invite: &str) {
            let _ = state.update(Message::Updates(UpdatesAction::ChannelInviteChanged(
                invite.into(),
            )));
            press(state, "Find");
        }

        let (mut state, _) = test_state("channel-preview-identity");
        state.window_width = 1440.0;
        let _ = state.update(Message::SelectNavTab(NavTab::Channels));
        let before = state.channels.len();

        find(&mut state, "FixtureAlpha");
        let first = state
            .library
            .channel_preview
            .as_ref()
            .unwrap()
            .summary
            .id
            .clone();
        press(&mut state, "Follow");

        find(&mut state, "FixtureBeta");
        let second = state.library.channel_preview.as_ref().unwrap();
        assert_ne!(first, second.summary.id);
        assert!(!second.is_followed);

        find(&mut state, "https://whatsapp.com/channel/FixtureAlpha");
        let again = state.library.channel_preview.as_ref().unwrap();
        assert_eq!(first, again.summary.id);
        assert!(again.is_followed);
        assert_eq!(state.channels.len(), before + 1);
    }

    #[test]
    fn a_channel_is_followed_from_its_link_read_and_unfollowed() {
        let (mut state, _) = test_state("channels");
        state.window_width = 1440.0;
        let _ = state.update(Message::SelectNavTab(NavTab::Channels));
        let before = state.channels.len();
        let _ = state.update(Message::Updates(UpdatesAction::ChannelInviteChanged(
            "https://whatsapp.com/channel/0029VaExample".into(),
        )));

        press(&mut state, "Find");
        press(&mut state, "Follow");
        assert_eq!(state.channels.len(), before + 1);

        press(&mut state, "Open");
        iced_test::simulator(root(&state))
            .find("Welcome to the channel")
            .expect("the channel posts are readable");

        press(&mut state, "Unfollow");
        assert_eq!(state.channels.len(), before);
    }
}
