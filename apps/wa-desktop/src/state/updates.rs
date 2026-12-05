use super::{AppState, Message};
use crate::backend::api::{ChannelPage, ChannelPreview, FeatureCommand, StatusDraft};
use crate::model::{
    ChannelSummary, ChatId, MessageContent, ReceiptStatus, StatusItem, UiMessage,
    avatar_color_index_for,
};
use iced::Task;
use std::path::PathBuf;
use std::sync::Arc;

pub const STATUS_BACKGROUNDS: [u32; 6] = [
    0xFF00_5C4B,
    0xFF1F_2C34,
    0xFF53_6DFE,
    0xFF8E_44AD,
    0xFFC0_392B,
    0xFFD3_5400,
];

const DEMO_CHANNEL_JID: &str = "120363999999999999@newsletter";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusCompose {
    /// The status text, or the caption when an image is attached.
    pub text: String,
    pub background_argb: u32,
    pub image: Option<PathBuf>,
}

impl StatusCompose {
    pub fn draft(&self) -> Option<StatusDraft> {
        let text = self.text.trim();
        match &self.image {
            Some(path) => Some(StatusDraft::Image {
                path: path.clone(),
                caption: (!text.is_empty()).then(|| text.to_string()),
            }),
            None => (!text.is_empty()).then(|| StatusDraft::Text {
                text: text.to_string(),
                background_argb: self.background_argb,
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelFeed {
    pub channel_id: ChatId,
    pub messages: Vec<UiMessage>,
    pub next_before: Option<u64>,
    pub loading: bool,
}

#[derive(Debug, Clone)]
pub enum UpdatesAction {
    OpenStatusCompose,
    PickStatusImage,
    StatusImagePicked(Option<PathBuf>),
    StatusTextChanged(String),
    StatusBackgroundChanged(u32),
    PostStatus,
    CancelStatus,
    ChannelInviteChanged(String),
    PreviewChannel,
    CloseChannelPreview,
    FollowChannel(ChatId),
    UnfollowChannel(ChatId),
    OpenChannel(ChatId),
    LoadOlderChannelMessages,
    CloseChannel,
}

/// Accepts a bare invite code or a `whatsapp.com/channel/...` link.
fn invite_code(input: &str) -> Option<&str> {
    let trimmed = input.trim().trim_end_matches('/');
    let code = trimmed.rsplit('/').next()?.split('?').next()?;
    (!code.is_empty() && code.chars().all(|c| c.is_ascii_alphanumeric())).then_some(code)
}

async fn pick_status_image() -> Option<PathBuf> {
    rfd::AsyncFileDialog::new()
        .set_title("Photo status")
        .add_filter("Photos", &["png", "jpg", "jpeg", "webp"])
        .pick_file()
        .await
        .map(|file| file.path().to_path_buf())
}

fn demo_channel(code: &str) -> ChannelSummary {
    ChannelSummary {
        id: ChatId::from(DEMO_CHANNEL_JID),
        name: Arc::from(format!("Demo channel {code}")),
        description: "A sample channel available in demo mode".to_string(),
        subscribers: 1_280,
        verified: false,
        unread_count: 0,
        last_post_preview: String::new(),
        last_post_ts: wacore::time::now_secs(),
        avatar_color_idx: avatar_color_index_for(DEMO_CHANNEL_JID),
    }
}

fn demo_posts(channel: &ChannelSummary) -> Vec<UiMessage> {
    let now = wacore::time::now_secs();
    [
        "Welcome to the channel",
        "A new release is out",
        "Thanks for following",
    ]
    .iter()
    .zip([7_200, 3_600, 60])
    .enumerate()
    .map(|(index, (text, age))| UiMessage {
        id: Arc::from(format!("demo-post-{index}")),
        chat_id: channel.id.clone(),
        sender_jid: Arc::from(channel.id.as_str()),
        sender_name: Arc::clone(&channel.name),
        sender_color_idx: channel.avatar_color_idx,
        from_me: false,
        timestamp: now - age,
        content: MessageContent::Text((*text).to_string()),
        receipt: ReceiptStatus::Delivered,
        is_edited: false,
        is_starred: false,
        is_forwarded: false,
        quoted: None,
        reactions: Vec::new(),
    })
    .collect()
}

impl AppState {
    pub(super) fn handle_updates(&mut self, action: UpdatesAction) -> Task<Message> {
        match action {
            UpdatesAction::OpenStatusCompose => {
                self.status_compose = Some(StatusCompose {
                    text: String::new(),
                    background_argb: STATUS_BACKGROUNDS[0],
                    image: None,
                });
            }
            UpdatesAction::PickStatusImage => {
                return Task::perform(pick_status_image(), |path| {
                    Message::Updates(UpdatesAction::StatusImagePicked(path))
                });
            }
            UpdatesAction::StatusImagePicked(path) => {
                if let Some(path) = path {
                    let (text, background_argb) = self
                        .status_compose
                        .take()
                        .map_or((String::new(), STATUS_BACKGROUNDS[0]), |c| {
                            (c.text, c.background_argb)
                        });
                    self.status_compose = Some(StatusCompose {
                        text,
                        background_argb,
                        image: Some(path),
                    });
                }
            }
            UpdatesAction::StatusTextChanged(text) => {
                if let Some(compose) = &mut self.status_compose {
                    compose.text = text;
                }
            }
            UpdatesAction::StatusBackgroundChanged(argb) => {
                if let Some(compose) = &mut self.status_compose {
                    compose.background_argb = argb;
                }
            }
            UpdatesAction::PostStatus => self.post_status(),
            UpdatesAction::CancelStatus => self.status_compose = None,
            UpdatesAction::ChannelInviteChanged(value) => self.library.channel_invite = value,
            UpdatesAction::PreviewChannel => self.preview_channel(),
            UpdatesAction::CloseChannelPreview => self.library.channel_preview = None,
            UpdatesAction::FollowChannel(channel_id) => self.set_followed(channel_id, true),
            UpdatesAction::UnfollowChannel(channel_id) => self.set_followed(channel_id, false),
            UpdatesAction::OpenChannel(channel_id) => self.open_channel(channel_id),
            UpdatesAction::LoadOlderChannelMessages => self.load_older_channel_messages(),
            UpdatesAction::CloseChannel => self.library.channel_feed = None,
        }
        Task::none()
    }

    fn post_status(&mut self) {
        let Some(draft) = self.status_compose.as_ref().and_then(StatusCompose::draft) else {
            return;
        };
        self.status_compose = None;
        if !self.is_demo_mode() {
            self.send_feature(FeatureCommand::PostStatus(draft));
            return;
        }
        let (text_preview, bg_color_hex) = match draft {
            StatusDraft::Text {
                text,
                background_argb,
            } => (text, background_argb),
            StatusDraft::Image { caption, .. } => (
                caption.unwrap_or_else(|| "Photo status".to_string()),
                STATUS_BACKGROUNDS[1],
            ),
        };
        let (author_jid, author_name) = self.self_sender();
        let status = StatusItem {
            id: Arc::from(format!("demo-status-{}", self.statuses.len() + 1)),
            avatar_color_idx: avatar_color_index_for(&author_jid),
            author_jid,
            author_name,
            timestamp: wacore::time::now_secs(),
            text_preview,
            bg_color_hex,
            seen: true,
            has_media: false,
        };
        self.statuses.insert(0, status);
    }

    fn preview_channel(&mut self) {
        let Some(code) = invite_code(&self.library.channel_invite).map(str::to_string) else {
            self.toast_error = Some("Enter a channel link".to_string());
            return;
        };
        if !self.is_demo_mode() {
            self.send_feature(FeatureCommand::PreviewChannel { invite_code: code });
            return;
        }
        let summary = demo_channel(&code);
        let is_followed = self.channels.iter().any(|c| c.id == summary.id);
        self.library.channel_preview = Some(ChannelPreview {
            summary,
            is_followed,
        });
    }

    fn set_followed(&mut self, channel_id: ChatId, followed: bool) {
        if !self.is_demo_mode() {
            self.send_feature(if followed {
                FeatureCommand::FollowChannel { channel_id }
            } else {
                FeatureCommand::UnfollowChannel { channel_id }
            });
            return;
        }
        if !followed {
            self.channels.retain(|c| c.id != channel_id);
        } else if !self.channels.iter().any(|c| c.id == channel_id)
            && let Some(preview) = &self.library.channel_preview
            && preview.summary.id == channel_id
        {
            self.channels.insert(0, preview.summary.clone());
        }
        self.apply_follow_change(&channel_id, followed);
    }

    pub(super) fn apply_follow_change(&mut self, channel_id: &ChatId, followed: bool) {
        if let Some(preview) = &mut self.library.channel_preview
            && &preview.summary.id == channel_id
        {
            preview.is_followed = followed;
        }
        if !followed {
            self.channels.retain(|c| &c.id != channel_id);
            if self
                .library
                .channel_feed
                .as_ref()
                .is_some_and(|feed| &feed.channel_id == channel_id)
            {
                self.library.channel_feed = None;
            }
        }
    }

    fn open_channel(&mut self, channel_id: ChatId) {
        if let Some(channel) = self.channels.iter_mut().find(|c| c.id == channel_id) {
            channel.unread_count = 0;
        }
        self.library.channel_feed = Some(ChannelFeed {
            channel_id: channel_id.clone(),
            messages: Vec::new(),
            next_before: None,
            loading: true,
        });
        if !self.is_demo_mode() {
            self.send_feature(FeatureCommand::LoadChannelMessages {
                channel_id,
                before: None,
            });
            return;
        }
        let messages = self
            .channels
            .iter()
            .find(|c| c.id == channel_id)
            .map(demo_posts)
            .unwrap_or_default();
        self.apply_channel_page(ChannelPage {
            channel_id,
            messages,
            next_before: None,
            is_older: false,
        });
    }

    fn load_older_channel_messages(&mut self) {
        let Some(feed) = &mut self.library.channel_feed else {
            return;
        };
        let (Some(before), false) = (feed.next_before, feed.loading) else {
            return;
        };
        feed.loading = true;
        let channel_id = feed.channel_id.clone();
        self.send_feature(FeatureCommand::LoadChannelMessages {
            channel_id,
            before: Some(before),
        });
    }

    pub(super) fn apply_channel_page(&mut self, page: ChannelPage) {
        let Some(feed) = &mut self.library.channel_feed else {
            return;
        };
        if feed.channel_id != page.channel_id {
            return;
        }
        feed.messages = if page.is_older {
            page.messages
                .into_iter()
                .chain(std::mem::take(&mut feed.messages))
                .collect()
        } else {
            page.messages
        };
        feed.next_before = page.next_before;
        feed.loading = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_links_and_bare_codes_yield_the_code() {
        assert_eq!(
            invite_code("https://whatsapp.com/channel/0029VaExample/"),
            Some("0029VaExample")
        );
        assert_eq!(invite_code(" 0029VaExample "), Some("0029VaExample"));
        assert_eq!(invite_code("not a code"), None);
        assert_eq!(invite_code(""), None);
    }
}
