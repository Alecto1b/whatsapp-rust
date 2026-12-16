use crate::backend::inline_thumbnail::InlineThumbnail;
use crate::model::{
    AuthState, ChannelSummary, ChatDetails, ChatId, ChatSummary, CommunitySummary,
    GroupParticipantInfo, MediaAttachment, MediaBadge, MediaDownloadState, MediaKind,
    MediaThumbItem, MessageContent, PollOptionView, PresenceState, QuotedMessage, ReactionSummary,
    ReceiptStatus, StarredMessageItem, StatusItem, UiMessage, avatar_color_index_for,
};
use chrono::Timelike;
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

pub const DEMO_SELF_JID: &str = "15550100000@s.whatsapp.net";
pub const DEMO_SELF_NAME: &str = "Jordan Mercer";
pub const DEMO_SELF_ABOUT: &str = "Building RAM-efficient Rust desktop apps";

pub const CHAT_RUST_CORE: &str = "120363000000000101@g.us";
pub const CHAT_MAYA: &str = "15550100101@s.whatsapp.net";
pub const CHAT_CYCLING: &str = "120363000000000102@g.us";
pub const CHAT_OWEN: &str = "15550100102@s.whatsapp.net";
pub const CHAT_DESIGN_GUILD: &str = "120363000000000103@g.us";
pub const CHAT_PRIYA: &str = "15550100103@s.whatsapp.net";
pub const CHAT_NORA: &str = "15550100104@s.whatsapp.net";
pub const CHAT_HOMELAB: &str = "120363000000000104@g.us";
pub const CHAT_LIAM: &str = "15550100105@s.whatsapp.net";
pub const CHAT_CLARA: &str = "15550100106@s.whatsapp.net";
pub const CHAT_BOOK_CLUB: &str = "120363000000000105@g.us";
pub const CHAT_DEVON: &str = "15550100107@s.whatsapp.net";
pub const CHAT_OLD_APT: &str = "120363000000000106@g.us";
pub const CHAT_COURIER: &str = "15550100108@s.whatsapp.net";

const DEMO_INITIAL_PAGE_SIZE: usize = 18;
const SECONDS_PER_HOUR: i64 = 3_600;
const SECONDS_PER_DAY: i64 = 86_400;

#[derive(Debug, Clone)]
pub struct DemoStore {
    pub messages_by_chat: HashMap<ChatId, Vec<UiMessage>>,
    pub details_by_chat: HashMap<ChatId, ChatDetails>,
    pub next_msg_seq: u64,
    pub qr_refresh_nonce: u64,
    pub multi_select_polls: HashSet<Arc<str>>,
}

pub struct DemoDataset {
    pub auth: AuthState,
    pub chats: Vec<ChatSummary>,
    pub initial_active_chat: ChatId,
    pub initial_messages: Vec<UiMessage>,
    pub initial_has_more: bool,
    pub initial_details: Option<ChatDetails>,
    pub statuses: Vec<StatusItem>,
    pub channels: Vec<ChannelSummary>,
    pub communities: Vec<CommunitySummary>,
    pub starred_messages: Vec<StarredMessageItem>,
    pub store: DemoStore,
}

impl DemoStore {
    pub fn initial_page(&self, chat_id: &ChatId) -> (Vec<UiMessage>, bool) {
        self.newest_page(chat_id, DEMO_INITIAL_PAGE_SIZE)
    }

    pub(super) fn newest_page(&self, chat_id: &ChatId, limit: usize) -> (Vec<UiMessage>, bool) {
        let end = self.messages_by_chat.get(chat_id).map_or(0, Vec::len);
        let start = end.saturating_sub(limit);
        self.bounded_page(chat_id, start..end).unwrap_or_default()
    }

    /// Read exactly one window from the chronologically ordered demo store.
    /// Never silently clamp an invalid request or clone the whole transcript.
    pub(super) fn bounded_page(
        &self,
        chat_id: &ChatId,
        range: std::ops::Range<usize>,
    ) -> Option<(Vec<UiMessage>, bool)> {
        if range.len() > crate::model::ACTIVE_MESSAGE_WINDOW_LIMIT {
            return None;
        }
        let has_older = range.start > 0;
        let rows = self.messages_by_chat.get(chat_id)?.get(range)?;
        Some((rows.to_vec(), has_older))
    }

    pub(super) fn benchmark_adjacent_page(
        &self,
        chat_id: &ChatId,
        current: &[UiMessage],
        observed_edge: &str,
        toward_oldest: bool,
    ) -> Option<(Vec<UiMessage>, bool)> {
        const OVERLAP: usize = 40;
        let limit = crate::model::ACTIVE_MESSAGE_WINDOW_LIMIT;
        let rows = self.messages_by_chat.get(chat_id)?;
        let edge = if toward_oldest {
            current.first()?
        } else {
            current.last()?
        };
        if current.len() != limit || edge.id.as_ref() != observed_edge {
            return None;
        }
        let start = rows.iter().position(|row| row.id == current[0].id)?;
        let stored = rows.get(start..start + limit)?;
        if !current
            .iter()
            .zip(stored)
            .all(|(active, stored)| active.chat_id == *chat_id && active.id == stored.id)
        {
            return None;
        }

        let stride = limit - OVERLAP;
        let next = if toward_oldest {
            start.saturating_sub(stride)
        } else {
            (start + stride).min(rows.len() - limit)
        };
        if next == start {
            return None;
        }
        self.bounded_page(chat_id, next..next + limit)
    }

    pub fn older_page(
        &self,
        chat_id: &ChatId,
        before_ts: i64,
        limit: usize,
    ) -> (Vec<UiMessage>, bool) {
        let Some(all) = self.messages_by_chat.get(chat_id) else {
            return (Vec::new(), false);
        };
        let older: Vec<UiMessage> = all
            .iter()
            .filter(|m| m.timestamp < before_ts)
            .cloned()
            .collect();
        if older.len() <= limit {
            return (older, false);
        }
        let start = older.len() - limit;
        (older[start..].to_vec(), true)
    }

    pub fn search_in_chat(&self, chat_id: &ChatId, query: &str, limit: usize) -> Vec<UiMessage> {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
        let Some(all) = self.messages_by_chat.get(chat_id) else {
            return Vec::new();
        };
        all.iter()
            .rev()
            .filter(|msg| message_matches_query(msg, &needle))
            .take(limit)
            .cloned()
            .collect()
    }

    /// Find message bodies across the offline fixture, independent of the
    /// selected chat and its currently loaded page. Ranking is stable even if
    /// two chats share a timestamp. Only the requested top entries are kept.
    pub(super) fn benchmark_search_bodies(
        &self,
        query: &str,
        limit: usize,
    ) -> (usize, Vec<&UiMessage>) {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return (0, Vec::new());
        }

        let mut total = 0;
        let mut newest = BTreeMap::new();
        for msg in self.messages_by_chat.values().flatten() {
            let body = match &msg.content {
                MessageContent::Text(body) | MessageContent::Link { text: body, .. } => body,
                MessageContent::Media {
                    caption: Some(body),
                    ..
                } => body,
                _ => continue,
            };
            if !body.to_lowercase().contains(&needle) {
                continue;
            }
            total += 1;
            if limit == 0 {
                continue;
            }
            let key = (
                Reverse(msg.timestamp),
                msg.chat_id.as_str(),
                msg.id.as_ref(),
            );
            newest.insert(key, msg);
            if newest.len() > limit {
                let _ = newest.pop_last();
            }
        }
        (total, newest.into_values().collect())
    }

    pub fn next_message_id(&mut self) -> Arc<str> {
        self.next_msg_seq = self.next_msg_seq.saturating_add(1);
        Arc::from(format!("demo-msg-{:05}", self.next_msg_seq))
    }

    pub fn collect_starred(&self, chats: &[ChatSummary]) -> Vec<StarredMessageItem> {
        let titles: HashMap<&ChatId, Arc<str>> = chats
            .iter()
            .map(|chat| (&chat.id, Arc::clone(&chat.title)))
            .collect();
        let mut starred = Vec::new();
        for (chat_id, msgs) in &self.messages_by_chat {
            let title = titles
                .get(chat_id)
                .cloned()
                .unwrap_or_else(|| Arc::from(chat_id.as_str()));
            for msg in msgs {
                if msg.is_starred {
                    starred.push(StarredMessageItem {
                        chat_id: chat_id.clone(),
                        chat_title: Arc::clone(&title),
                        message: msg.clone(),
                    });
                }
            }
        }
        starred.sort_by_key(|item| std::cmp::Reverse(item.message.timestamp));
        starred
    }
}

pub fn demo_pairing_auth(nonce: u64) -> AuthState {
    AuthState::NeedsPairing {
        qr_code: Some(demo_qr_payload(nonce)),
        qr_expires_in_secs: Some(60),
        qr_exhausted: false,
        pairing_code: None,
        pairing_code_expires_in_secs: None,
        phone_error: None,
        stay_logged_in: true,
    }
}

pub fn demo_qr_payload(nonce: u64) -> String {
    format!(
        "2@DEMO{nonce:04}FICTITIOUSREFKEY,DEMOIDENTITYKEY000000000000000000000000000=,DEMOADVSECRETKEY00000000000000000000000000=,1"
    )
}

pub fn demo_pair_code_for_phone(raw_phone: &str) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in raw_phone.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let mut chars = String::with_capacity(9);
    for idx in 0..8 {
        if idx == 4 {
            chars.push('-');
        }
        let slot = ((hash >> (idx * 5)) as usize) % ALPHABET.len();
        chars.push(char::from(ALPHABET[slot]));
    }
    chars
}

/// A sender-side thumbnail like the 100 px JPEG a phone embeds: sky over hills.
fn demo_thumbnail(aspect_w: u32, aspect_h: u32) -> Option<InlineThumbnail> {
    use image::{ImageEncoder, Rgb, RgbImage};
    let scale = 100 / aspect_w.max(aspect_h);
    let (width, height) = (aspect_w * scale, aspect_h * scale);
    let pixels = RgbImage::from_fn(width, height, |x, y| {
        let ridge = height * 3 / 5 + (x * 7 % 23);
        if y > ridge {
            Rgb([46, 92, 58])
        } else {
            let t = u8::try_from(y * 120 / height).unwrap_or(120);
            Rgb([120 + t, 170 + t / 2, 230])
        }
    });
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 80)
        .write_image(
            pixels.as_raw(),
            width,
            height,
            image::ExtendedColorType::Rgb8,
        )
        .ok()?;
    InlineThumbnail::from_jpeg(&jpeg)
}

pub fn build_demo_dataset() -> DemoDataset {
    let now = wacore::time::now_secs();
    let since_local_midnight = crate::timefmt::wall_clock(now)
        .time()
        .num_seconds_from_midnight();
    let today_start = now - i64::from(since_local_midnight);
    let yesterday_base = today_start - 10 * SECONDS_PER_HOUR;
    let two_days_ago = today_start - SECONDS_PER_DAY - 8 * SECONDS_PER_HOUR;

    let mut messages_by_chat: HashMap<ChatId, Vec<UiMessage>> = HashMap::new();
    let mut details_by_chat: HashMap<ChatId, ChatDetails> = HashMap::new();

    let rust_core_id = ChatId::from(CHAT_RUST_CORE);
    let maya_id = ChatId::from(CHAT_MAYA);
    let cycling_id = ChatId::from(CHAT_CYCLING);
    let owen_id = ChatId::from(CHAT_OWEN);
    let design_id = ChatId::from(CHAT_DESIGN_GUILD);
    let priya_id = ChatId::from(CHAT_PRIYA);
    let nora_id = ChatId::from(CHAT_NORA);
    let homelab_id = ChatId::from(CHAT_HOMELAB);
    let liam_id = ChatId::from(CHAT_LIAM);
    let clara_id = ChatId::from(CHAT_CLARA);
    let book_club_id = ChatId::from(CHAT_BOOK_CLUB);
    let devon_id = ChatId::from(CHAT_DEVON);
    let old_apt_id = ChatId::from(CHAT_OLD_APT);
    let courier_id = ChatId::from(CHAT_COURIER);

    // 1. Rust Core Team (rich history: older page + Yesterday + Today, grouped bubbles, quotes, reactions,
    // edited tag, ticks, image, doc, voice note, poll, E2E banner).
    let rust_core_msgs = build_rust_core_messages(&rust_core_id, two_days_ago, yesterday_base, now);
    messages_by_chat.insert(rust_core_id.clone(), rust_core_msgs);

    // 2. Maya Lin (1:1 pinned favorite with unread + typing presence).
    let maya_msgs = build_maya_messages(&maya_id, yesterday_base, now);
    messages_by_chat.insert(maya_id.clone(), maya_msgs);

    // 3. Weekend Cycling (group with image + poll + unread).
    let cycling_msgs = build_cycling_messages(&cycling_id, yesterday_base, now);
    messages_by_chat.insert(cycling_id.clone(), cycling_msgs);

    // 4. Owen Brooks (1:1 voice note + online).
    let owen_msgs = build_owen_messages(&owen_id, yesterday_base, now);
    messages_by_chat.insert(owen_id.clone(), owen_msgs);

    // 5..14. Realistic short conversations for every remaining chat so switching chats always works cleanly.
    messages_by_chat.insert(
        design_id.clone(),
        vec![
            system_msg(
                &design_id,
                "dg-sys-1",
                yesterday_base - 3_600,
                "Sofia Alvarez changed the group description",
            ),
            text_msg(
                &design_id,
                "dg-1",
                "15550100110@s.whatsapp.net",
                "Sofia Alvarez",
                false,
                yesterday_base + 1_800,
                "Updated the WDS neutral-charcoal elevation ladder so nav rail and composer surfaces match 2026 production.",
                ReceiptStatus::Read,
            ),
            media_msg(
                &design_id,
                "dg-2",
                "15550100111@s.whatsapp.net",
                "Marcus Vance",
                false,
                now - 1_500,
                MediaAttachment {
                    kind: MediaKind::Document,
                    mime_type: "application/pdf".to_string(),
                    file_name: Some("WDS_tokens_2026_v3.pdf".to_string()),
                    file_size_bytes: Some(1_248_000),
                    duration_secs: None,
                    width: None,
                    height: None,
                    waveform: Vec::new(),
                    local_path: None,
                    thumb_path: None,
                    thumbnail: None,
                    download_state: MediaDownloadState::RemoteAvailable,
                    direct_path: None,
                    media_key: None,
                    file_sha256: None,
                    file_enc_sha256: None,
                },
                Some("Final palette spec + spacing sheet".to_string()),
                ReceiptStatus::Delivered,
            ),
        ],
    );

    messages_by_chat.insert(
        priya_id.clone(),
        vec![
            text_msg(
                &priya_id,
                "pr-1",
                "15550100103@s.whatsapp.net",
                "Priya Nair",
                false,
                now - 7_200,
                "Did the SQLite cache migration run cleanly on your laptop?",
                ReceiptStatus::Read,
            ),
            text_msg(
                &priya_id,
                "pr-2",
                DEMO_SELF_JID,
                DEMO_SELF_NAME,
                true,
                now - 6_900,
                "Yes, WAL mode + prepared statements kept cold start under 90ms.",
                ReceiptStatus::Read,
            ),
        ],
    );

    messages_by_chat.insert(
        nora_id.clone(),
        vec![
            text_msg(
                &nora_id,
                "no-1",
                "15550100104@s.whatsapp.net",
                "Nora Sato",
                false,
                now - 14_400,
                "Sending over the quarterly hardware inventory sheet whenever you have a moment.",
                ReceiptStatus::Read,
            ),
            media_msg(
                &nora_id,
                "no-2",
                DEMO_SELF_JID,
                DEMO_SELF_NAME,
                true,
                now - 13_900,
                MediaAttachment {
                    kind: MediaKind::Document,
                    mime_type: "text/csv".to_string(),
                    file_name: Some("lab_nodes_q4.csv".to_string()),
                    file_size_bytes: Some(42_600),
                    duration_secs: None,
                    width: None,
                    height: None,
                    waveform: Vec::new(),
                    local_path: None,
                    thumb_path: None,
                    thumbnail: None,
                    download_state: MediaDownloadState::Ready,
                    direct_path: None,
                    media_key: None,
                    file_sha256: None,
                    file_enc_sha256: None,
                },
                Some("Updated with the two new ARM dev kits".to_string()),
                ReceiptStatus::Delivered,
            ),
        ],
    );

    messages_by_chat.insert(
        homelab_id.clone(),
        vec![
            text_msg(
                &homelab_id,
                "hl-1",
                "15550100112@s.whatsapp.net",
                "Hannah Lindqvist",
                false,
                yesterday_base + 5_400,
                "Idle RSS on the native Wayland client is 58 MiB vs 740 MiB in Chromium.",
                ReceiptStatus::Read,
            ),
            UiMessage {
                id: Arc::from("hl-2"),
                chat_id: homelab_id.clone(),
                sender_jid: Arc::from("15550100113@s.whatsapp.net"),
                sender_name: Arc::from("Theo Mercer"),
                sender_color_idx: avatar_color_index_for("15550100113@s.whatsapp.net"),
                from_me: false,
                timestamp: now - 21_600,
                content: MessageContent::Poll {
                    question: "Best daily Wayland compositor?".to_string(),
                    options: vec![
                        PollOptionView {
                            name: "Sway / wlroots".to_string(),
                            votes: 6,
                            selected_by_me: false,
                        },
                        PollOptionView {
                            name: "Hyprland".to_string(),
                            votes: 8,
                            selected_by_me: true,
                        },
                        PollOptionView {
                            name: "Niri".to_string(),
                            votes: 5,
                            selected_by_me: false,
                        },
                    ],
                    total_votes: 19,
                },
                receipt: ReceiptStatus::Read,
                is_edited: false,
                is_starred: false,
                is_forwarded: false,
                quoted: None,
                reactions: vec![ReactionSummary {
                    emoji: "🐧".to_string(),
                    count: 3,
                    from_me: false,
                }],
            },
        ],
    );

    messages_by_chat.insert(
        liam_id.clone(),
        vec![text_msg(
            &liam_id,
            "lm-1",
            DEMO_SELF_JID,
            DEMO_SELF_NAME,
            true,
            now - 28_800,
            "Sent the benchmark numbers over, ping me once you compare tiny-skia vs wgpu.",
            ReceiptStatus::Sent,
        )],
    );

    messages_by_chat.insert(
        clara_id.clone(),
        vec![
            text_msg(
                &clara_id,
                "cl-1",
                "15550100106@s.whatsapp.net",
                "Clara Reyes",
                false,
                now - 36_000,
                "Dialed in the new washed Ethiopian beans this morning!",
                ReceiptStatus::Delivered,
            ),
            media_msg(
                &clara_id,
                "cl-2",
                "15550100106@s.whatsapp.net",
                "Clara Reyes",
                false,
                now - 35_400,
                MediaAttachment {
                    kind: MediaKind::Video,
                    mime_type: "video/mp4".to_string(),
                    file_name: Some("espresso_pull_9bar.mp4".to_string()),
                    file_size_bytes: Some(4_820_000),
                    duration_secs: Some(29),
                    width: Some(1080),
                    height: Some(1920),
                    waveform: Vec::new(),
                    local_path: None,
                    thumb_path: None,
                    thumbnail: demo_thumbnail(9, 16),
                    download_state: MediaDownloadState::RemoteAvailable,
                    direct_path: None,
                    media_key: None,
                    file_sha256: None,
                    file_enc_sha256: None,
                },
                Some("Coffee machine espresso pull".to_string()),
                ReceiptStatus::Delivered,
            ),
        ],
    );

    messages_by_chat.insert(
        book_club_id.clone(),
        vec![text_msg(
            &book_club_id,
            "bc-1",
            "15550100114@s.whatsapp.net",
            "Kenji Takahashi",
            false,
            yesterday_base + 10_200,
            "Chapter 7 discussion is Thursday at 7pm — bringing herbal tea and shortbread.",
            ReceiptStatus::Read,
        )],
    );

    messages_by_chat.insert(
        devon_id.clone(),
        vec![media_msg(
            &devon_id,
            "dv-1",
            "15550100107@s.whatsapp.net",
            "Devon Park",
            false,
            yesterday_base + 4_000,
            MediaAttachment {
                kind: MediaKind::Sticker,
                mime_type: "image/webp".to_string(),
                file_name: Some("ferris_wave.webp".to_string()),
                file_size_bytes: Some(28_400),
                duration_secs: None,
                width: Some(512),
                height: Some(512),
                waveform: Vec::new(),
                local_path: None,
                thumb_path: None,
                thumbnail: None,
                download_state: MediaDownloadState::Ready,
                direct_path: None,
                media_key: None,
                file_sha256: None,
                file_enc_sha256: None,
            },
            None,
            ReceiptStatus::Read,
        )],
    );

    messages_by_chat.insert(
        old_apt_id.clone(),
        vec![text_msg(
            &old_apt_id,
            "oa-1",
            "15550100115@s.whatsapp.net",
            "Elena Novak",
            false,
            two_days_ago - 3 * SECONDS_PER_DAY,
            "All utility deposits settled, thanks everyone!",
            ReceiptStatus::Read,
        )],
    );

    messages_by_chat.insert(
        courier_id.clone(),
        vec![text_msg(
            &courier_id,
            "cb-1",
            "15550100108@s.whatsapp.net",
            "Parcel Courier Bot",
            false,
            two_days_ago - 5 * SECONDS_PER_DAY,
            "Your package was left in locker #4B. Pickup code expires in 48 hours.",
            ReceiptStatus::Read,
        )],
    );

    // Populate ChatDetails for every chat.
    populate_demo_details(
        &mut details_by_chat,
        &messages_by_chat,
        &rust_core_id,
        &maya_id,
        &cycling_id,
        &owen_id,
        &design_id,
        &priya_id,
        &nora_id,
        &homelab_id,
        &liam_id,
        &clara_id,
        &book_club_id,
        &devon_id,
        &old_apt_id,
        &courier_id,
    );

    let chats = vec![
        ChatSummary {
            id: rust_core_id.clone(),
            title: Arc::from("Rust Core Team"),
            is_group: true,
            is_archived: false,
            is_pinned: true,
            is_muted: false,
            mute_until_ts: None,
            is_favorite: true,
            is_locked: false,
            unread_count: 0,
            last_message_preview:
                "You: Pushed the bounded 120-msg window — RSS stayed flat at 54 MiB!".to_string(),
            last_message_ts: now - 120,
            last_message_from_me: true,
            last_message_receipt: Some(ReceiptStatus::Read),
            last_message_media_tag: None,
            presence: PresenceState::Online,
            avatar_path: None,
            avatar_id: None,
            identity: Default::default(),
        },
        ChatSummary {
            id: maya_id.clone(),
            title: Arc::from("Maya Lin"),
            is_group: false,
            is_archived: false,
            is_pinned: true,
            is_muted: false,
            mute_until_ts: None,
            is_favorite: true,
            is_locked: false,
            unread_count: 2,
            last_message_preview:
                "Are we still testing the light theme contrast pass after standup?".to_string(),
            last_message_ts: now - 240,
            last_message_from_me: false,
            last_message_receipt: None,
            last_message_media_tag: None,
            presence: PresenceState::Typing { sender: None },
            avatar_path: None,
            avatar_id: None,
            identity: Default::default(),
        },
        ChatSummary {
            id: cycling_id.clone(),
            title: Arc::from("Weekend Cycling"),
            is_group: true,
            is_archived: false,
            is_pinned: false,
            is_muted: false,
            mute_until_ts: None,
            is_favorite: true,
            is_locked: false,
            unread_count: 5,
            last_message_preview: "Owen: Shared ridge trail elevation preview for Saturday"
                .to_string(),
            last_message_ts: now - 680,
            last_message_from_me: false,
            last_message_receipt: None,
            last_message_media_tag: Some(MediaBadge::Image),
            presence: PresenceState::Unknown,
            avatar_path: None,
            avatar_id: None,
            identity: Default::default(),
        },
        ChatSummary {
            id: owen_id.clone(),
            title: Arc::from("Owen Brooks"),
            is_group: false,
            is_archived: false,
            is_pinned: false,
            is_muted: false,
            mute_until_ts: None,
            is_favorite: false,
            is_locked: false,
            unread_count: 1,
            last_message_preview: "Voice message (0:37)".to_string(),
            last_message_ts: now - 1_140,
            last_message_from_me: false,
            last_message_receipt: None,
            last_message_media_tag: Some(MediaBadge::VoiceNote),
            presence: PresenceState::Online,
            avatar_path: None,
            avatar_id: None,
            identity: Default::default(),
        },
        ChatSummary {
            id: design_id.clone(),
            title: Arc::from("Design Systems Guild"),
            is_group: true,
            is_archived: false,
            is_pinned: false,
            is_muted: true,
            mute_until_ts: None,
            is_favorite: false,
            is_locked: false,
            unread_count: 14,
            last_message_preview: "Marcus: WDS_tokens_2026_v3.pdf".to_string(),
            last_message_ts: now - 1_500,
            last_message_from_me: false,
            last_message_receipt: None,
            last_message_media_tag: Some(MediaBadge::Document),
            presence: PresenceState::Unknown,
            avatar_path: None,
            avatar_id: None,
            identity: Default::default(),
        },
        ChatSummary {
            id: priya_id.clone(),
            title: Arc::from("Priya Nair"),
            is_group: false,
            is_archived: false,
            is_pinned: false,
            is_muted: false,
            mute_until_ts: None,
            is_favorite: true,
            is_locked: false,
            unread_count: 0,
            last_message_preview: "Yes, WAL mode + prepared statements kept cold start under 90ms."
                .to_string(),
            last_message_ts: now - 6_900,
            last_message_from_me: true,
            last_message_receipt: Some(ReceiptStatus::Read),
            last_message_media_tag: None,
            presence: PresenceState::LastSeen(now - 900),
            avatar_path: None,
            avatar_id: None,
            identity: Default::default(),
        },
        ChatSummary {
            id: nora_id.clone(),
            title: Arc::from("Nora Sato"),
            is_group: false,
            is_archived: false,
            is_pinned: false,
            is_muted: false,
            mute_until_ts: None,
            is_favorite: false,
            is_locked: false,
            unread_count: 0,
            last_message_preview: "lab_nodes_q4.csv".to_string(),
            last_message_ts: now - 13_900,
            last_message_from_me: true,
            last_message_receipt: Some(ReceiptStatus::Delivered),
            last_message_media_tag: Some(MediaBadge::Document),
            presence: PresenceState::LastSeen(now - 5_400),
            avatar_path: None,
            avatar_id: None,
            identity: Default::default(),
        },
        ChatSummary {
            id: homelab_id.clone(),
            title: Arc::from("Home Lab & Linux"),
            is_group: true,
            is_archived: false,
            is_pinned: false,
            is_muted: true,
            mute_until_ts: None,
            is_favorite: false,
            is_locked: false,
            unread_count: 0,
            last_message_preview: "Theo: Best daily Wayland compositor?".to_string(),
            last_message_ts: now - 21_600,
            last_message_from_me: false,
            last_message_receipt: None,
            last_message_media_tag: Some(MediaBadge::Poll),
            presence: PresenceState::Unknown,
            avatar_path: None,
            avatar_id: None,
            identity: Default::default(),
        },
        ChatSummary {
            id: liam_id.clone(),
            title: Arc::from("Liam O'Connor"),
            is_group: false,
            is_archived: false,
            is_pinned: false,
            is_muted: false,
            mute_until_ts: None,
            is_favorite: false,
            is_locked: false,
            unread_count: 0,
            last_message_preview:
                "Sent the benchmark numbers over, ping me once you compare tiny-skia vs wgpu."
                    .to_string(),
            last_message_ts: now - 28_800,
            last_message_from_me: true,
            last_message_receipt: Some(ReceiptStatus::Sent),
            last_message_media_tag: None,
            presence: PresenceState::LastSeen(now - 24_000),
            avatar_path: None,
            avatar_id: None,
            identity: Default::default(),
        },
        ChatSummary {
            id: clara_id.clone(),
            title: Arc::from("Clara Reyes"),
            is_group: false,
            is_archived: false,
            is_pinned: false,
            is_muted: false,
            mute_until_ts: None,
            is_favorite: false,
            is_locked: false,
            unread_count: 3,
            last_message_preview: "Coffee machine espresso pull".to_string(),
            last_message_ts: now - 35_400,
            last_message_from_me: false,
            last_message_receipt: None,
            last_message_media_tag: Some(MediaBadge::Video),
            presence: PresenceState::LastSeen(now - 4_200),
            avatar_path: None,
            avatar_id: None,
            identity: Default::default(),
        },
        ChatSummary {
            id: book_club_id.clone(),
            title: Arc::from("Book Club North"),
            is_group: true,
            is_archived: false,
            is_pinned: false,
            is_muted: false,
            mute_until_ts: None,
            is_favorite: false,
            is_locked: false,
            unread_count: 0,
            last_message_preview: "Kenji: Chapter 7 discussion is Thursday at 7pm".to_string(),
            last_message_ts: yesterday_base + 10_200,
            last_message_from_me: false,
            last_message_receipt: None,
            last_message_media_tag: None,
            presence: PresenceState::Unknown,
            avatar_path: None,
            avatar_id: None,
            identity: Default::default(),
        },
        ChatSummary {
            id: devon_id.clone(),
            title: Arc::from("Devon Park"),
            is_group: false,
            is_archived: false,
            is_pinned: false,
            is_muted: false,
            mute_until_ts: None,
            is_favorite: false,
            is_locked: false,
            unread_count: 0,
            last_message_preview: "Sticker".to_string(),
            last_message_ts: yesterday_base + 4_000,
            last_message_from_me: false,
            last_message_receipt: None,
            last_message_media_tag: Some(MediaBadge::Sticker),
            presence: PresenceState::LastSeen(yesterday_base + 4_100),
            avatar_path: None,
            avatar_id: None,
            identity: Default::default(),
        },
        ChatSummary {
            id: old_apt_id.clone(),
            title: Arc::from("Old Apartment Group"),
            is_group: true,
            is_archived: true,
            is_pinned: false,
            is_muted: true,
            mute_until_ts: None,
            is_favorite: false,
            is_locked: false,
            unread_count: 0,
            last_message_preview: "Elena: All utility deposits settled, thanks everyone!"
                .to_string(),
            last_message_ts: two_days_ago - 3 * SECONDS_PER_DAY,
            last_message_from_me: false,
            last_message_receipt: None,
            last_message_media_tag: None,
            presence: PresenceState::Unknown,
            avatar_path: None,
            avatar_id: None,
            identity: Default::default(),
        },
        ChatSummary {
            id: courier_id.clone(),
            title: Arc::from("Parcel Courier Bot"),
            is_group: false,
            is_archived: true,
            is_pinned: false,
            is_muted: false,
            mute_until_ts: None,
            is_favorite: false,
            is_locked: false,
            unread_count: 0,
            last_message_preview: "Your package was left in locker #4B.".to_string(),
            last_message_ts: two_days_ago - 5 * SECONDS_PER_DAY,
            last_message_from_me: false,
            last_message_receipt: None,
            last_message_media_tag: None,
            presence: PresenceState::Unknown,
            avatar_path: None,
            avatar_id: None,
            identity: Default::default(),
        },
    ];

    let statuses = vec![
        StatusItem {
            id: Arc::from("status-1"),
            author_jid: Arc::from("15550100101@s.whatsapp.net"),
            author_name: Arc::from("Maya Lin"),
            timestamp: now - 1_800,
            text_preview: "Zero allocations on the hot message loop today!".to_string(),
            bg_color_hex: 0x103529,
            seen: false,
            avatar_color_idx: avatar_color_index_for("15550100101@s.whatsapp.net"),
            has_media: false,
        },
        StatusItem {
            id: Arc::from("status-2"),
            author_jid: Arc::from("15550100102@s.whatsapp.net"),
            author_name: Arc::from("Owen Brooks"),
            timestamp: now - 5_200,
            text_preview: "Golden hour gravel ride — 42 km before breakfast.".to_string(),
            bg_color_hex: 0x092C3D,
            seen: false,
            avatar_color_idx: avatar_color_index_for("15550100102@s.whatsapp.net"),
            has_media: false,
        },
        StatusItem {
            id: Arc::from("status-3"),
            author_jid: Arc::from("15550100106@s.whatsapp.net"),
            author_name: Arc::from("Clara Reyes"),
            timestamp: now - 9_600,
            text_preview: "Testing a 1:2.2 espresso ratio on the light roast.".to_string(),
            bg_color_hex: 0x35221E,
            seen: false,
            avatar_color_idx: avatar_color_index_for("15550100106@s.whatsapp.net"),
            has_media: false,
        },
        StatusItem {
            id: Arc::from("status-4"),
            author_jid: Arc::from("15550100103@s.whatsapp.net"),
            author_name: Arc::from("Priya Nair"),
            timestamp: now - 18_400,
            text_preview: "SQLite WAL + FTS5 benchmark charts are up!".to_string(),
            bg_color_hex: 0x242447,
            seen: true,
            avatar_color_idx: avatar_color_index_for("15550100103@s.whatsapp.net"),
            has_media: false,
        },
        StatusItem {
            id: Arc::from("status-5"),
            author_jid: Arc::from("15550100104@s.whatsapp.net"),
            author_name: Arc::from("Nora Sato"),
            timestamp: now - 31_000,
            text_preview: "New mechanical keycaps finally arrived at the lab.".to_string(),
            bg_color_hex: 0x36192A,
            seen: true,
            avatar_color_idx: avatar_color_index_for("15550100104@s.whatsapp.net"),
            has_media: false,
        },
    ];

    let channels = vec![
        ChannelSummary {
            id: ChatId::from("120363000000000901@newsletter"),
            name: Arc::from("Rust Weekly Digest"),
            description:
                "Curated releases, compiler improvements, and systems engineering deep dives."
                    .to_string(),
            subscribers: 148_200,
            verified: true,
            unread_count: 2,
            last_post_preview: "Edition 2024 ergonomics and cargo-nextest parallel profiles"
                .to_string(),
            last_post_ts: now - 4_500,
            avatar_color_idx: 7,
        },
        ChannelSummary {
            id: ChatId::from("120363000000000902@newsletter"),
            name: Arc::from("Linux Desktop Watch"),
            description: "Wayland protocols, Mesa updates, and native toolkit releases."
                .to_string(),
            subscribers: 84_600,
            verified: true,
            unread_count: 1,
            last_post_preview: "Software rasterizers on HiDPI Wayland surfaces: sub-60 MiB tips"
                .to_string(),
            last_post_ts: now - 11_200,
            avatar_color_idx: 2,
        },
        ChannelSummary {
            id: ChatId::from("120363000000000903@newsletter"),
            name: Arc::from("City Trail Alerts"),
            description: "Weekend cycling trail conditions, closures, and weather advisories."
                .to_string(),
            subscribers: 19_450,
            verified: false,
            unread_count: 0,
            last_post_preview: "Ridge Loop North is dry and clear through Sunday afternoon."
                .to_string(),
            last_post_ts: yesterday_base + 14_000,
            avatar_color_idx: 0,
        },
        ChannelSummary {
            id: ChatId::from("120363000000000904@newsletter"),
            name: Arc::from("Cryptography Notes"),
            description:
                "Signal Double Ratchet, Noise handshakes, and post-quantum research summaries."
                    .to_string(),
            subscribers: 62_100,
            verified: true,
            unread_count: 4,
            last_post_preview: "Streaming chunk decryption without inflating history blobs in RAM"
                .to_string(),
            last_post_ts: now - 22_000,
            avatar_color_idx: 4,
        },
    ];

    let systems_subgroups = chats
        .iter()
        .filter(|c| c.id == rust_core_id || c.id == homelab_id || c.id == design_id)
        .cloned()
        .collect::<Vec<_>>();
    let outdoors_subgroups = chats
        .iter()
        .filter(|c| c.id == cycling_id || c.id == book_club_id)
        .cloned()
        .collect::<Vec<_>>();

    let communities = vec![
        CommunitySummary {
            id: ChatId::from("120363000000000801@g.us"),
            name: Arc::from("Systems Engineering Hub"),
            description: "Announcements, Rust architecture reviews, WDS design sync, and Linux desktop tooling.".to_string(),
            subgroup_count: systems_subgroups.len() as u32,
            subgroups: systems_subgroups,
            avatar_color_idx: 1,
        },
        CommunitySummary {
            id: ChatId::from("120363000000000802@g.us"),
            name: Arc::from("Metro Outdoors & Culture"),
            description: "Weekend cycling routes, trail updates, and neighborhood reading groups.".to_string(),
            subgroup_count: outdoors_subgroups.len() as u32,
            subgroups: outdoors_subgroups,
            avatar_color_idx: 8,
        },
    ];

    let store = DemoStore {
        messages_by_chat,
        details_by_chat,
        next_msg_seq: 1_000,
        qr_refresh_nonce: 1,
        multi_select_polls: HashSet::new(),
    };

    let (initial_messages, initial_has_more) = store.initial_page(&rust_core_id);
    let initial_details = store.details_by_chat.get(&rust_core_id).cloned();
    let starred_messages = store.collect_starred(&chats);

    DemoDataset {
        auth: AuthState::Connected {
            self_jid: Arc::from(DEMO_SELF_JID),
            self_name: DEMO_SELF_NAME.to_string(),
            self_about: DEMO_SELF_ABOUT.to_string(),
        },
        chats,
        initial_active_chat: rust_core_id,
        initial_messages,
        initial_has_more,
        initial_details,
        statuses,
        channels,
        communities,
        starred_messages,
        store,
    }
}

// The generated friend JID at index zero is also the regular demo self JID.
const BENCHMARK_SELF_JID: &str = "15550001111@s.whatsapp.net";
const BENCHMARK_SELF_NAME: &str = "Benchmark self";

/// Build the generated portion of the offline benchmark, not the regular demo.
/// `cache` must name a fresh directory under a disposable benchmark profile.
/// The ten reference stock chats and the sticker shelves are not installed here.
pub fn build_core_benchmark_dataset(
    reference_demo: &std::path::Path,
    cache: &std::path::Path,
    now: i64,
) -> std::io::Result<DemoDataset> {
    crate::benchmark::fixture::materialize_core_media(reference_demo, cache)?;
    let thumbnails = prepare_benchmark_thumbnails(cache)?;
    Ok(core_benchmark_dataset(cache, now, &thumbnails))
}

fn benchmark_poster_name(index: usize) -> String {
    format!("bench-poster-{index:02}.jpg")
}

fn encode_benchmark_thumbnail(bytes: &[u8]) -> std::io::Result<Vec<u8>> {
    // The input is a bounded, hash-verified photo from the fixture builder.
    // Match the reference's 72px bound, resampling and JPEG quality.
    let source = image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg)
        .map_err(std::io::Error::other)?;
    let small = source.thumbnail(72, 72).to_rgb8();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 60)
        .encode_image(&small)
        .map_err(std::io::Error::other)?;
    Ok(jpeg)
}

fn prepare_benchmark_thumbnails(cache: &std::path::Path) -> std::io::Result<Vec<InlineThumbnail>> {
    use std::io::{Error, ErrorKind, Write};

    // photo-000 through photo-004 are the verified originals in stock order.
    (0..crate::benchmark::fixture::STOCK_PHOTOS.len())
        .map(|index| {
            let source = std::fs::read(cache.join(format!("photo-{index:03}.jpg")))?;
            let jpeg = encode_benchmark_thumbnail(&source)?;
            let thumbnail = InlineThumbnail::from_jpeg(&jpeg)
                .ok_or_else(|| Error::new(ErrorKind::InvalidData, "benchmark preview decode"))?;
            // Iced uses an unblurred disk poster for ready videos; retain
            // that rendering path without feeding it a full-size photo.
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(cache.join(benchmark_poster_name(index)))?
                .write_all(&jpeg)?;
            Ok(thumbnail)
        })
        .collect()
}

pub(super) fn core_benchmark_dataset(
    cache: &std::path::Path,
    now: i64,
    thumbnails: &[InlineThumbnail],
) -> DemoDataset {
    use crate::benchmark::fixture;

    let source = fixture::core_chats();
    let initial_active_chat = ChatId::from(source[0].id.as_str());
    let mut chats = Vec::with_capacity(source.len());
    let mut store = DemoStore {
        messages_by_chat: HashMap::with_capacity(source.len()),
        details_by_chat: HashMap::with_capacity(source.len()),
        next_msg_seq: 1_000,
        qr_refresh_nonce: 1,
        multi_select_polls: HashSet::new(),
    };

    for chat in source {
        let id = ChatId::from(chat.id);
        let title: Arc<str> = Arc::from(chat.title.as_ref());
        let last_activity = now.saturating_add(chat.last_activity_offset);
        let messages: Vec<_> = chat
            .rows
            .into_iter()
            .map(|row| benchmark_message(cache, &id, &title, last_activity, row, thumbnails))
            .collect();
        // The reference uses the inserted video for a friend's sidebar preview,
        // even though the final photo is newer in chronological pagination.
        let summary_message = if id == initial_active_chat {
            messages.last()
        } else {
            messages.iter().rev().find(|message| {
                matches!(
                    &message.content,
                    MessageContent::Media { attachment, .. } if attachment.kind == MediaKind::Video
                )
            })
        };
        let (last_message_preview, last_message_from_me, last_message_media_tag) =
            match summary_message {
                Some(message) => {
                    let (preview, badge) = match &message.content {
                        MessageContent::Media { attachment, .. } => {
                            let badge = match attachment.kind {
                                MediaKind::Image => Some(MediaBadge::Image),
                                MediaKind::Video => Some(MediaBadge::Video),
                                MediaKind::Sticker => Some(MediaBadge::Sticker),
                                _ => None,
                            };
                            (attachment.kind.label().to_owned(), badge)
                        }
                        MessageContent::Text(text) => (text.clone(), None),
                        _ => (String::new(), None),
                    };
                    (preview, message.from_me, badge)
                }
                None => (String::new(), false, None),
            };
        let shared_media_thumbs: Vec<_> = messages
            .iter()
            .rev()
            .filter_map(|message| match &message.content {
                MessageContent::Media { attachment, .. }
                    if matches!(attachment.kind, MediaKind::Image | MediaKind::Video) =>
                {
                    Some(MediaThumbItem {
                        message_id: Arc::clone(&message.id),
                        thumb_path: attachment
                            .thumb_path
                            .clone()
                            .or_else(|| attachment.local_path.clone()),
                        kind: attachment.kind,
                        label: attachment.kind.label().to_owned(),
                    })
                }
                _ => None,
            })
            .collect();
        store.details_by_chat.insert(
            id.clone(),
            ChatDetails {
                chat_id: id.clone(),
                title: Arc::clone(&title),
                subtitle: String::new(),
                about_or_description: None,
                is_group: false,
                is_blocked: false,
                is_muted: false,
                is_archived: false,
                is_pinned: chat.pinned,
                ephemeral_secs: None,
                starred_count: 0,
                participants: Vec::new(),
                shared_media_count: shared_media_thumbs.len() as u32,
                shared_media_thumbs,
                can_change_settings: true,
            },
        );
        chats.push(ChatSummary {
            id: id.clone(),
            title,
            is_group: false,
            is_archived: false,
            is_pinned: chat.pinned,
            is_muted: false,
            mute_until_ts: None,
            is_favorite: false,
            is_locked: false,
            unread_count: 0,
            last_message_preview,
            last_message_ts: last_activity,
            last_message_from_me,
            last_message_receipt: last_message_from_me.then_some(ReceiptStatus::Read),
            last_message_media_tag,
            presence: PresenceState::Unknown,
            avatar_path: None,
            avatar_id: None,
            identity: crate::model::PeerIdentity::Saved,
        });
        store.messages_by_chat.insert(id, messages);
    }

    let (initial_messages, initial_has_more) = store.initial_page(&initial_active_chat);
    let initial_details = store.details_by_chat.get(&initial_active_chat).cloned();
    DemoDataset {
        auth: AuthState::Connected {
            self_jid: Arc::from(BENCHMARK_SELF_JID),
            self_name: BENCHMARK_SELF_NAME.to_owned(),
            self_about: String::new(),
        },
        chats,
        initial_active_chat,
        initial_messages,
        initial_has_more,
        initial_details,
        statuses: Vec::new(),
        channels: Vec::new(),
        communities: Vec::new(),
        starred_messages: Vec::new(),
        store,
    }
}

fn benchmark_message(
    cache: &std::path::Path,
    id: &ChatId,
    title: &str,
    last_activity: i64,
    row: crate::benchmark::fixture::Row,
    thumbnails: &[InlineThumbnail],
) -> UiMessage {
    use crate::benchmark::fixture::{self, Content};

    let (sender, name) = if row.from_me {
        (BENCHMARK_SELF_JID, BENCHMARK_SELF_NAME)
    } else {
        (id.as_str(), title)
    };
    let timestamp = last_activity.saturating_add(row.offset);
    let (kind, mime, file, preview_index, pixels, caption) = match row.content {
        Content::Text(text) => {
            return text_msg(
                id,
                &row.id,
                sender,
                name,
                row.from_me,
                timestamp,
                text,
                ReceiptStatus::Read,
            );
        }
        Content::Photo {
            stock_index,
            file,
            caption,
        } => (
            MediaKind::Image,
            "image/jpeg",
            file,
            Some(stock_index),
            fixture::STOCK_PHOTOS[stock_index].pixels,
            caption,
        ),
        Content::Video {
            thumbnail_stock_index,
        } => (
            MediaKind::Video,
            "video/mp4",
            fixture::VIDEO_CACHE_FILE.to_owned(),
            Some(thumbnail_stock_index),
            fixture::VIDEO_MESSAGE_PIXELS,
            None,
        ),
        Content::AnimatedSticker { index } => (
            MediaKind::Sticker,
            "image/webp",
            format!("sticker-{index}.webp"),
            None,
            fixture::STOCK_ANIMATED.pixels,
            None,
        ),
    };
    media_msg(
        id,
        &row.id,
        sender,
        name,
        row.from_me,
        timestamp,
        MediaAttachment {
            kind,
            mime_type: mime.to_owned(),
            local_path: Some(cache.join(&file)),
            // Cached photos still render from their individual full source.
            thumb_path: preview_index
                .filter(|_| kind == MediaKind::Video)
                .map(|index| cache.join(benchmark_poster_name(index))),
            file_name: Some(file),
            file_size_bytes: None,
            duration_secs: (kind == MediaKind::Video).then_some(4),
            width: Some(pixels[0]),
            height: Some(pixels[1]),
            waveform: Vec::new(),
            thumbnail: preview_index
                .and_then(|index| thumbnails.get(index))
                .cloned(),
            download_state: MediaDownloadState::Ready,
            direct_path: None,
            media_key: None,
            file_sha256: None,
            file_enc_sha256: None,
        },
        caption,
        ReceiptStatus::Read,
    )
}

fn build_rust_core_messages(
    chat_id: &ChatId,
    two_days_ago: i64,
    yesterday_base: i64,
    now: i64,
) -> Vec<UiMessage> {
    let maya_jid = "15550100101@s.whatsapp.net";
    let priya_jid = "15550100103@s.whatsapp.net";
    let owen_jid = "15550100102@s.whatsapp.net";
    let liam_jid = "15550100105@s.whatsapp.net";

    let mut msgs = Vec::with_capacity(28);

    // Older history page (2 days ago) so LoadOlderMessages demonstrably prepends older records.
    msgs.push(system_msg(
        chat_id,
        "rc-sys-0",
        two_days_ago,
        "Priya Nair added Liam O'Connor",
    ));
    for idx in 1..=9 {
        let sender_jid = if idx % 2 == 0 { priya_jid } else { liam_jid };
        let sender_name = if idx % 2 == 0 {
            "Priya Nair"
        } else {
            "Liam O'Connor"
        };
        msgs.push(text_msg(
            chat_id,
            &format!("rc-old-{idx:02}"),
            sender_jid,
            sender_name,
            false,
            two_days_ago + i64::from(idx) * 240,
            match idx {
                1 => "Kicking off the memory-budget audit for the pure-Rust desktop shell.",
                2 => "Baseline Electron wrapper was sitting around 680 MiB idle on Wayland.",
                3 => "Goal is sub-100 MiB RSS with tiny-skia and a strict 120-message active window.",
                4 => "Streaming HistorySync directly into Diesel SQLite avoids inflating protobuf blobs.",
                5 => "Also capped media thumbnail LRU at 8 MiB so scrolling media chats stays bounded.",
                6 => "Good call — let's keep ui_cache.db completely separate from whatsapp.db.",
                7 => "Agreed. That isolates UI indexes and FTS queries from Signal session writes.",
                8 => "I drafted the 4-column WDS layout tokens and responsive breakpoints.",
                _ => "Awesome, let's review the live prototype tomorrow morning!",
            },
            ReceiptStatus::Read,
        ));
    }

    // Yesterday messages (demonstrates "Yesterday" date separator + grouped consecutive bubbles + doc + poll).
    msgs.push(text_msg(
        chat_id,
        "rc-y-01",
        maya_jid,
        "Maya Lin",
        false,
        yesterday_base + 600,
        "Morning team! Sharing the updated memory budget breakdown before we wire up the UI.",
        ReceiptStatus::Read,
    ));
    msgs.push(media_msg(
        chat_id,
        "rc-y-02",
        maya_jid,
        "Maya Lin",
        false,
        yesterday_base + 640,
        MediaAttachment {
            kind: MediaKind::Document,
            mime_type: "application/pdf".to_string(),
            file_name: Some("wa-desktop-ram-budget.pdf".to_string()),
            file_size_bytes: Some(428_032),
            duration_secs: None,
            width: None,
            height: None,
            waveform: Vec::new(),
            local_path: None,
            thumb_path: None,
            thumbnail: None,
            download_state: MediaDownloadState::Ready,
            direct_path: None,
            media_key: None,
            file_sha256: None,
            file_enc_sha256: None,
        },
        Some("Target budgets per subsystem (UI, SQLite cache, media LRU, SDK)".to_string()),
        ReceiptStatus::Read,
    ));
    let mut starred_doc_note = text_msg(
        chat_id,
        "rc-y-03",
        priya_jid,
        "Priya Nair",
        false,
        yesterday_base + 1_100,
        "Key rule: switching chats drops and shrinks the Vec<UiMessage> immediately so inactive chats cost 0 bytes in UI RAM.",
        ReceiptStatus::Read,
    );
    starred_doc_note.is_starred = true;
    starred_doc_note.reactions = vec![
        ReactionSummary {
            emoji: "🔥".to_string(),
            count: 3,
            from_me: true,
        },
        ReactionSummary {
            emoji: "🚀".to_string(),
            count: 2,
            from_me: false,
        },
    ];
    msgs.push(starred_doc_note);

    msgs.push(UiMessage {
        id: Arc::from("rc-y-04"),
        chat_id: chat_id.clone(),
        sender_jid: Arc::from(owen_jid),
        sender_name: Arc::from("Owen Brooks"),
        sender_color_idx: avatar_color_index_for(owen_jid),
        from_me: false,
        timestamp: yesterday_base + 2_200,
        content: MessageContent::Poll {
            question: "Default rendering backend for Linux desktop?".to_string(),
            options: vec![
                PollOptionView {
                    name: "tiny-skia (lowest RSS, no GPU ctx)".to_string(),
                    votes: 5,
                    selected_by_me: true,
                },
                PollOptionView {
                    name: "wgpu behind optional --features gpu".to_string(),
                    votes: 3,
                    selected_by_me: false,
                },
            ],
            total_votes: 8,
        },
        receipt: ReceiptStatus::Read,
        is_edited: false,
        is_starred: false,
        is_forwarded: false,
        quoted: None,
        reactions: Vec::new(),
    });

    // Today messages (demonstrates "Today" date separator, consecutive bubbles, reply quote,
    // image card, voice note, edited tag, reactions, read/delivered/sent ticks).
    let t_base = now - 3_600;
    msgs.push(text_msg(
        chat_id,
        "rc-t-01",
        maya_jid,
        "Maya Lin",
        false,
        t_base,
        "Just verified the WDS dark palette against live WhatsApp Web tokens.",
        ReceiptStatus::Read,
    ));
    msgs.push(text_msg(
        chat_id,
        "rc-t-02",
        maya_jid,
        "Maya Lin",
        false,
        t_base + 35,
        "Outgoing bubble `#144D37`, incoming `#242626`, canvas `#161717` look crisp on both 1080p and HiDPI.",
        ReceiptStatus::Read,
    ));
    msgs.push(media_msg(
        chat_id,
        "rc-t-03",
        maya_jid,
        "Maya Lin",
        false,
        t_base + 70,
        MediaAttachment {
            kind: MediaKind::Image,
            mime_type: "image/png".to_string(),
            file_name: Some("wds_four_pane_capture.png".to_string()),
            file_size_bytes: Some(286_400),
            duration_secs: None,
            width: Some(1360),
            height: Some(840),
            waveform: Vec::new(),
            local_path: None,
            thumb_path: None,
            thumbnail: None,
            download_state: MediaDownloadState::Ready,
            direct_path: None,
            media_key: None,
            file_sha256: None,
            file_enc_sha256: None,
        },
        Some("Side-by-side dark & light mode check".to_string()),
        ReceiptStatus::Read,
    ));

    let mut voice_note = media_msg(
        chat_id,
        "rc-t-04",
        owen_jid,
        "Owen Brooks",
        false,
        t_base + 620,
        MediaAttachment {
            kind: MediaKind::VoiceNote,
            mime_type: "audio/ogg; codecs=opus".to_string(),
            file_name: None,
            file_size_bytes: Some(74_200),
            duration_secs: Some(42),
            width: None,
            height: None,
            waveform: vec![
                12, 24, 48, 72, 60, 38, 84, 92, 66, 52, 30, 44, 78, 88, 95, 70, 46, 34, 62, 80, 58,
                40, 28, 54, 74, 64, 36, 18,
            ],
            local_path: None,
            thumb_path: None,
            thumbnail: None,
            download_state: MediaDownloadState::Ready,
            direct_path: None,
            media_key: None,
            file_sha256: None,
            file_enc_sha256: None,
        },
        None,
        ReceiptStatus::Played,
    );
    voice_note.reactions = vec![ReactionSummary {
        emoji: "👍".to_string(),
        count: 2,
        from_me: false,
    }];
    msgs.push(voice_note);

    let mut reply_msg = text_msg(
        chat_id,
        "rc-t-05",
        DEMO_SELF_JID,
        DEMO_SELF_NAME,
        true,
        t_base + 1_200,
        "Confirmed — optimistic send reconciliation also deduplicates if the server echo lands before the ACK.",
        ReceiptStatus::Read,
    );
    reply_msg.quoted = Some(QuotedMessage {
        message_id: Arc::from("rc-y-03"),
        sender_name: Arc::from("Priya Nair"),
        sender_color_idx: avatar_color_index_for(priya_jid),
        preview: "Key rule: switching chats drops and shrinks the Vec<UiMessage> immediately..."
            .to_string(),
        media_badge: None,
        sender_jid: Some(Arc::from(priya_jid)),
        origin_chat: None,
    });
    reply_msg.is_edited = true;
    reply_msg.is_starred = true;
    reply_msg.reactions = vec![
        ReactionSummary {
            emoji: "❤️".to_string(),
            count: 2,
            from_me: false,
        },
        ReactionSummary {
            emoji: "🎉".to_string(),
            count: 1,
            from_me: true,
        },
    ];
    msgs.push(reply_msg);

    msgs.push(text_msg(
        chat_id,
        "rc-t-06",
        DEMO_SELF_JID,
        DEMO_SELF_NAME,
        true,
        t_base + 1_240,
        "And live /proc/self/status RSS sampling updates every 5 seconds in the Settings diagnostics pane.",
        ReceiptStatus::Read,
    ));

    msgs.push(text_msg(
        chat_id,
        "rc-t-07",
        priya_jid,
        "Priya Nair",
        false,
        t_base + 2_100,
        "Love that we can verify VmRSS and RssAnon directly in the app without external tools.",
        ReceiptStatus::Read,
    ));

    msgs.push(text_msg(
        chat_id,
        "rc-t-08",
        liam_jid,
        "Liam O'Connor",
        false,
        t_base + 2_900,
        "Just ran clippy --all-targets with -D warnings on the state & theme crates — zero warnings.",
        ReceiptStatus::Read,
    ));

    let mut final_msg = text_msg(
        chat_id,
        "rc-t-09",
        DEMO_SELF_JID,
        DEMO_SELF_NAME,
        true,
        now - 120,
        "Pushed the bounded 120-msg window — RSS stayed flat at 54 MiB!",
        ReceiptStatus::Read,
    );
    final_msg.reactions = vec![ReactionSummary {
        emoji: "🚀".to_string(),
        count: 4,
        from_me: true,
    }];
    msgs.push(final_msg);

    msgs
}

fn build_maya_messages(chat_id: &ChatId, yesterday_base: i64, now: i64) -> Vec<UiMessage> {
    let maya_jid = "15550100101@s.whatsapp.net";
    let mut starred = text_msg(
        chat_id,
        "my-2",
        maya_jid,
        "Maya Lin",
        false,
        yesterday_base + 3_200,
        "Remember the 4 responsive breakpoints: >=1301px inline 4-col, 901..1300px overlay drawer, 749..900px compact 3-col, <=748px single-pane.",
        ReceiptStatus::Read,
    );
    starred.is_starred = true;

    let mut quoted_reply = text_msg(
        chat_id,
        "my-3",
        DEMO_SELF_JID,
        DEMO_SELF_NAME,
        true,
        now - 1_200,
        "Wired all four breakpoints into AppState via iced::window::resize_events().",
        ReceiptStatus::Read,
    );
    quoted_reply.quoted = Some(QuotedMessage {
        message_id: Arc::from("my-2"),
        sender_name: Arc::from("Maya Lin"),
        sender_color_idx: avatar_color_index_for(maya_jid),
        preview: "Remember the 4 responsive breakpoints: >=1301px inline 4-col...".to_string(),
        media_badge: None,
        sender_jid: Some(Arc::from(maya_jid)),
        origin_chat: None,
    });

    let earlier = [
        (false, "Morning! Did the nightly build finish?"),
        (true, "Yes, it went green a bit after midnight."),
        (false, "Great. I will pull it and try the new sidebar."),
        (
            true,
            "Tell me if the unread badge looks off on your screen.",
        ),
        (false, "It looks fine on both of my monitors."),
        (true, "Perfect, then I will move on to the layout work."),
    ];
    let history = earlier
        .into_iter()
        .zip(0_i64..)
        .map(|((from_me, body), index)| {
            let (jid, name) = if from_me {
                (DEMO_SELF_JID, DEMO_SELF_NAME)
            } else {
                (maya_jid, "Maya Lin")
            };
            text_msg(
                chat_id,
                &format!("my-early-{index}"),
                jid,
                name,
                from_me,
                yesterday_base + 2_700 + index * 60,
                body,
                ReceiptStatus::Read,
            )
        });

    let recent = vec![
        text_msg(
            chat_id,
            "my-1",
            maya_jid,
            "Maya Lin",
            false,
            yesterday_base + 3_150,
            "Quick note on the desktop layout geometry before you ship the state helpers:",
            ReceiptStatus::Read,
        ),
        starred,
        quoted_reply,
        text_msg(
            chat_id,
            "my-4",
            maya_jid,
            "Maya Lin",
            false,
            now - 300,
            "Nice! I also finished the light mode warm-stone wallpaper tint.",
            ReceiptStatus::Delivered,
        ),
        text_msg(
            chat_id,
            "my-5",
            maya_jid,
            "Maya Lin",
            false,
            now - 240,
            "Are we still testing the light theme contrast pass after standup?",
            ReceiptStatus::Delivered,
        ),
    ];

    history.chain(recent).collect()
}

fn build_cycling_messages(chat_id: &ChatId, yesterday_base: i64, now: i64) -> Vec<UiMessage> {
    let owen_jid = "15550100102@s.whatsapp.net";
    let clara_jid = "15550100106@s.whatsapp.net";
    let mut route_msg = media_msg(
        chat_id,
        "cy-3",
        owen_jid,
        "Owen Brooks",
        false,
        now - 680,
        MediaAttachment {
            kind: MediaKind::Image,
            mime_type: "image/jpeg".to_string(),
            file_name: Some("ridge_loop_elevation.jpg".to_string()),
            file_size_bytes: Some(512_800),
            duration_secs: None,
            width: Some(1280),
            height: Some(720),
            waveform: Vec::new(),
            local_path: None,
            thumb_path: None,
            thumbnail: demo_thumbnail(16, 9),
            download_state: MediaDownloadState::RemoteAvailable,
            direct_path: None,
            media_key: None,
            file_sha256: None,
            file_enc_sha256: None,
        },
        Some("Shared ridge trail elevation preview for Saturday (62 km, 840m climb)".to_string()),
        ReceiptStatus::Delivered,
    );
    route_msg.is_starred = true;
    route_msg.reactions = vec![ReactionSummary {
        emoji: "🚴".to_string(),
        count: 3,
        from_me: true,
    }];

    vec![
        text_msg(
            chat_id,
            "cy-1",
            clara_jid,
            "Clara Reyes",
            false,
            yesterday_base + 7_200,
            "Forecast says 16°C and light tailwinds Saturday morning!",
            ReceiptStatus::Read,
        ),
        UiMessage {
            id: Arc::from("cy-2"),
            chat_id: chat_id.clone(),
            sender_jid: Arc::from(DEMO_SELF_JID),
            sender_name: Arc::from(DEMO_SELF_NAME),
            sender_color_idx: avatar_color_index_for(DEMO_SELF_JID),
            from_me: true,
            timestamp: now - 2_400,
            content: MessageContent::Poll {
                question: "Saturday roll-out time from Cedar Park?".to_string(),
                options: vec![
                    PollOptionView {
                        name: "7:00 AM (beat traffic)".to_string(),
                        votes: 4,
                        selected_by_me: true,
                    },
                    PollOptionView {
                        name: "8:00 AM (coffee first)".to_string(),
                        votes: 3,
                        selected_by_me: false,
                    },
                ],
                total_votes: 7,
            },
            receipt: ReceiptStatus::Read,
            is_edited: false,
            is_starred: false,
            is_forwarded: false,
            quoted: None,
            reactions: Vec::new(),
        },
        route_msg,
    ]
}

fn build_owen_messages(chat_id: &ChatId, yesterday_base: i64, now: i64) -> Vec<UiMessage> {
    let owen_jid = "15550100102@s.whatsapp.net";
    vec![
        text_msg(
            chat_id,
            "ow-1",
            DEMO_SELF_JID,
            DEMO_SELF_NAME,
            true,
            yesterday_base + 9_000,
            "Did you end up swapping the rear cassette before Saturday's climb?",
            ReceiptStatus::Read,
        ),
        media_msg(
            chat_id,
            "ow-2",
            owen_jid,
            "Owen Brooks",
            false,
            now - 1_140,
            MediaAttachment {
                kind: MediaKind::VoiceNote,
                mime_type: "audio/ogg; codecs=opus".to_string(),
                file_name: None,
                file_size_bytes: Some(61_900),
                duration_secs: Some(37),
                width: None,
                height: None,
                waveform: vec![
                    18, 30, 56, 44, 70, 82, 68, 42, 26, 48, 76, 90, 64, 52, 34, 60, 74, 46, 32, 20,
                ],
                local_path: None,
                thumb_path: None,
                thumbnail: None,
                download_state: MediaDownloadState::Ready,
                direct_path: None,
                media_key: None,
                file_sha256: None,
                file_enc_sha256: None,
            },
            None,
            ReceiptStatus::Delivered,
        ),
    ]
}

#[allow(clippy::too_many_arguments)]
fn populate_demo_details(
    details: &mut HashMap<ChatId, ChatDetails>,
    messages_by_chat: &HashMap<ChatId, Vec<UiMessage>>,
    rust_core_id: &ChatId,
    maya_id: &ChatId,
    cycling_id: &ChatId,
    owen_id: &ChatId,
    design_id: &ChatId,
    priya_id: &ChatId,
    nora_id: &ChatId,
    homelab_id: &ChatId,
    liam_id: &ChatId,
    clara_id: &ChatId,
    book_club_id: &ChatId,
    devon_id: &ChatId,
    old_apt_id: &ChatId,
    courier_id: &ChatId,
) {
    let make_media_thumbs = |chat_id: &ChatId| -> (Vec<MediaThumbItem>, u32) {
        let Some(msgs) = messages_by_chat.get(chat_id) else {
            return (Vec::new(), 0);
        };
        let items: Vec<MediaThumbItem> = msgs
            .iter()
            .filter_map(|msg| match &msg.content {
                MessageContent::Media {
                    attachment,
                    caption,
                } => Some(MediaThumbItem {
                    message_id: Arc::clone(&msg.id),
                    thumb_path: attachment.thumb_path.clone(),
                    kind: attachment.kind,
                    label: attachment
                        .file_name
                        .clone()
                        .or_else(|| caption.clone())
                        .unwrap_or_else(|| attachment.kind.label().to_string()),
                }),
                _ => None,
            })
            .collect();
        let count = items.len() as u32;
        (items, count)
    };

    let count_starred = |chat_id: &ChatId| -> u32 {
        messages_by_chat.get(chat_id).map_or(0, |msgs| {
            msgs.iter().filter(|m| m.is_starred).count() as u32
        })
    };

    let (rc_thumbs, rc_media_count) = make_media_thumbs(rust_core_id);
    details.insert(
        rust_core_id.clone(),
        ChatDetails {
            chat_id: rust_core_id.clone(),
            title: Arc::from("Rust Core Team"),
            subtitle: "Group · 5 participants".to_string(),
            about_or_description: Some(
                "Pure-Rust WhatsApp Web client architecture, RAM profiling, and protocol sync."
                    .to_string(),
            ),
            is_group: true,
            is_blocked: false,
            is_muted: false,
            is_archived: false,
            is_pinned: true,
            ephemeral_secs: Some(604_800),
            starred_count: count_starred(rust_core_id),
            participants: vec![
                participant(
                    DEMO_SELF_JID,
                    "You (Jordan Mercer)",
                    Some("+1 555-010-0000"),
                    true,
                    true,
                ),
                participant(
                    "15550100101@s.whatsapp.net",
                    "Maya Lin",
                    Some("+1 555-010-0101"),
                    true,
                    false,
                ),
                participant(
                    "15550100103@s.whatsapp.net",
                    "Priya Nair",
                    Some("+1 555-010-0103"),
                    true,
                    false,
                ),
                participant(
                    "15550100102@s.whatsapp.net",
                    "Owen Brooks",
                    Some("+1 555-010-0102"),
                    false,
                    false,
                ),
                participant(
                    "15550100105@s.whatsapp.net",
                    "Liam O'Connor",
                    Some("+1 555-010-0105"),
                    false,
                    false,
                ),
            ],
            shared_media_thumbs: rc_thumbs,
            shared_media_count: rc_media_count,
            can_change_settings: true,
        },
    );

    let (cy_thumbs, cy_media_count) = make_media_thumbs(cycling_id);
    details.insert(
        cycling_id.clone(),
        ChatDetails {
            chat_id: cycling_id.clone(),
            title: Arc::from("Weekend Cycling"),
            subtitle: "Group · 4 participants".to_string(),
            about_or_description: Some(
                "Saturday gravel & road loops around Ridge Park. No-drop social pace.".to_string(),
            ),
            is_group: true,
            is_blocked: false,
            is_muted: false,
            is_archived: false,
            is_pinned: false,
            ephemeral_secs: None,
            starred_count: count_starred(cycling_id),
            participants: vec![
                participant(
                    "15550100102@s.whatsapp.net",
                    "Owen Brooks",
                    Some("+1 555-010-0102"),
                    true,
                    true,
                ),
                participant(
                    DEMO_SELF_JID,
                    "You (Jordan Mercer)",
                    Some("+1 555-010-0000"),
                    false,
                    false,
                ),
                participant(
                    "15550100106@s.whatsapp.net",
                    "Clara Reyes",
                    Some("+1 555-010-0106"),
                    true,
                    false,
                ),
                participant(
                    "15550100114@s.whatsapp.net",
                    "Kenji Takahashi",
                    Some("+1 555-010-0114"),
                    false,
                    false,
                ),
            ],
            shared_media_thumbs: cy_thumbs,
            shared_media_count: cy_media_count,
            can_change_settings: true,
        },
    );

    let (dg_thumbs, dg_media_count) = make_media_thumbs(design_id);
    details.insert(
        design_id.clone(),
        ChatDetails {
            chat_id: design_id.clone(),
            title: Arc::from("Design Systems Guild"),
            subtitle: "Group · 4 participants".to_string(),
            about_or_description: Some(
                "Typography, contrast ratios, and component token reviews.".to_string(),
            ),
            is_group: true,
            is_blocked: false,
            is_muted: true,
            is_archived: false,
            is_pinned: false,
            ephemeral_secs: Some(2_592_000),
            starred_count: count_starred(design_id),
            participants: vec![
                participant(
                    "15550100110@s.whatsapp.net",
                    "Sofia Alvarez",
                    Some("+1 555-010-0110"),
                    true,
                    true,
                ),
                participant(
                    "15550100111@s.whatsapp.net",
                    "Marcus Vance",
                    Some("+1 555-010-0111"),
                    true,
                    false,
                ),
                participant(
                    "15550100101@s.whatsapp.net",
                    "Maya Lin",
                    Some("+1 555-010-0101"),
                    false,
                    false,
                ),
                participant(
                    DEMO_SELF_JID,
                    "You (Jordan Mercer)",
                    Some("+1 555-010-0000"),
                    false,
                    false,
                ),
            ],
            shared_media_thumbs: dg_thumbs,
            shared_media_count: dg_media_count,
            can_change_settings: true,
        },
    );

    let (hl_thumbs, hl_media_count) = make_media_thumbs(homelab_id);
    details.insert(
        homelab_id.clone(),
        ChatDetails {
            chat_id: homelab_id.clone(),
            title: Arc::from("Home Lab & Linux"),
            subtitle: "Group · 3 participants".to_string(),
            about_or_description: Some(
                "Wayland desktops, Nix/Arch configs, and low-power mini PCs.".to_string(),
            ),
            is_group: true,
            is_blocked: false,
            is_muted: true,
            is_archived: false,
            is_pinned: false,
            ephemeral_secs: None,
            starred_count: count_starred(homelab_id),
            participants: vec![
                participant(
                    "15550100112@s.whatsapp.net",
                    "Hannah Lindqvist",
                    Some("+1 555-010-0112"),
                    true,
                    true,
                ),
                participant(
                    "15550100113@s.whatsapp.net",
                    "Theo Mercer",
                    Some("+1 555-010-0113"),
                    false,
                    false,
                ),
                participant(
                    DEMO_SELF_JID,
                    "You (Jordan Mercer)",
                    Some("+1 555-010-0000"),
                    false,
                    false,
                ),
            ],
            shared_media_thumbs: hl_thumbs,
            shared_media_count: hl_media_count,
            can_change_settings: true,
        },
    );

    let (bc_thumbs, bc_media_count) = make_media_thumbs(book_club_id);
    details.insert(
        book_club_id.clone(),
        ChatDetails {
            chat_id: book_club_id.clone(),
            title: Arc::from("Book Club North"),
            subtitle: "Group · 3 participants".to_string(),
            about_or_description: Some(
                "Monthly sci-fi & systems history reading circle.".to_string(),
            ),
            is_group: true,
            is_blocked: false,
            is_muted: false,
            is_archived: false,
            is_pinned: false,
            ephemeral_secs: None,
            starred_count: count_starred(book_club_id),
            participants: vec![
                participant(
                    "15550100114@s.whatsapp.net",
                    "Kenji Takahashi",
                    Some("+1 555-010-0114"),
                    true,
                    true,
                ),
                participant(
                    "15550100104@s.whatsapp.net",
                    "Nora Sato",
                    Some("+1 555-010-0104"),
                    false,
                    false,
                ),
                participant(
                    DEMO_SELF_JID,
                    "You (Jordan Mercer)",
                    Some("+1 555-010-0000"),
                    false,
                    false,
                ),
            ],
            shared_media_thumbs: bc_thumbs,
            shared_media_count: bc_media_count,
            can_change_settings: true,
        },
    );

    let (oa_thumbs, oa_media_count) = make_media_thumbs(old_apt_id);
    details.insert(
        old_apt_id.clone(),
        ChatDetails {
            chat_id: old_apt_id.clone(),
            title: Arc::from("Old Apartment Group"),
            subtitle: "Group · 2 participants".to_string(),
            about_or_description: Some("Former roommates & lease handoff.".to_string()),
            is_group: true,
            is_blocked: false,
            is_muted: true,
            is_archived: true,
            is_pinned: false,
            ephemeral_secs: None,
            starred_count: count_starred(old_apt_id),
            participants: vec![
                participant(
                    "15550100115@s.whatsapp.net",
                    "Elena Novak",
                    Some("+1 555-010-0115"),
                    true,
                    true,
                ),
                participant(
                    DEMO_SELF_JID,
                    "You (Jordan Mercer)",
                    Some("+1 555-010-0000"),
                    false,
                    false,
                ),
            ],
            shared_media_thumbs: oa_thumbs,
            shared_media_count: oa_media_count,
            can_change_settings: true,
        },
    );

    let contacts: [(&ChatId, &str, &str, &str, bool, bool); 8] = [
        (
            maya_id,
            "Maya Lin",
            "+1 555-010-0101",
            "Staff UI Engineer · Dark mode enthusiast",
            true,
            false,
        ),
        (
            owen_id,
            "Owen Brooks",
            "+1 555-010-0102",
            "Gravel trails & embedded audio",
            false,
            false,
        ),
        (
            priya_id,
            "Priya Nair",
            "+1 555-010-0103",
            "Storage engines & SQLite internals",
            false,
            false,
        ),
        (
            nora_id,
            "Nora Sato",
            "+1 555-010-0104",
            "Hardware bringup lab",
            false,
            false,
        ),
        (
            liam_id,
            "Liam O'Connor",
            "+1 555-010-0105",
            "Performance benchmarking & profiling",
            false,
            false,
        ),
        (
            clara_id,
            "Clara Reyes",
            "+1 555-010-0106",
            "Single-origin espresso & weekend rides",
            false,
            false,
        ),
        (
            devon_id,
            "Devon Park",
            "+1 555-010-0107",
            "Sticker collector",
            false,
            false,
        ),
        (
            courier_id,
            "Parcel Courier Bot",
            "+1 555-010-0108",
            "Automated parcel locker notifications",
            false,
            true,
        ),
    ];

    for (chat_id, name, phone, about, is_pinned, is_archived) in contacts {
        let (thumbs, media_count) = make_media_thumbs(chat_id);
        details.insert(
            chat_id.clone(),
            ChatDetails {
                chat_id: chat_id.clone(),
                title: Arc::from(name),
                subtitle: phone.to_string(),
                about_or_description: Some(about.to_string()),
                is_group: false,
                is_blocked: false,
                is_muted: false,
                is_archived,
                is_pinned,
                ephemeral_secs: None,
                starred_count: count_starred(chat_id),
                participants: Vec::new(),
                shared_media_thumbs: thumbs,
                shared_media_count: media_count,
                can_change_settings: true,
            },
        );
    }
}

fn participant(
    jid: &str,
    display_name: &str,
    phone_display: Option<&str>,
    is_admin: bool,
    is_super_admin: bool,
) -> GroupParticipantInfo {
    GroupParticipantInfo {
        jid: Arc::from(jid),
        display_name: Arc::from(display_name),
        phone_display: phone_display.map(ToString::to_string),
        is_admin,
        is_super_admin,
        avatar_color_idx: avatar_color_index_for(jid),
    }
}

fn system_msg(chat_id: &ChatId, id: &str, timestamp: i64, text: &str) -> UiMessage {
    UiMessage {
        id: Arc::from(id),
        chat_id: chat_id.clone(),
        sender_jid: Arc::from("system"),
        sender_name: Arc::from("System"),
        sender_color_idx: 10,
        from_me: false,
        timestamp,
        content: MessageContent::System(text.to_string()),
        receipt: ReceiptStatus::Read,
        is_edited: false,
        is_starred: false,
        is_forwarded: false,
        quoted: None,
        reactions: Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn text_msg(
    chat_id: &ChatId,
    id: &str,
    sender_jid: &str,
    sender_name: &str,
    from_me: bool,
    timestamp: i64,
    body: &str,
    receipt: ReceiptStatus,
) -> UiMessage {
    UiMessage {
        id: Arc::from(id),
        chat_id: chat_id.clone(),
        sender_jid: Arc::from(sender_jid),
        sender_name: Arc::from(sender_name),
        sender_color_idx: avatar_color_index_for(sender_jid),
        from_me,
        timestamp,
        content: MessageContent::Text(body.to_string()),
        receipt,
        is_edited: false,
        is_starred: false,
        is_forwarded: false,
        quoted: None,
        reactions: Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn media_msg(
    chat_id: &ChatId,
    id: &str,
    sender_jid: &str,
    sender_name: &str,
    from_me: bool,
    timestamp: i64,
    attachment: MediaAttachment,
    caption: Option<String>,
    receipt: ReceiptStatus,
) -> UiMessage {
    UiMessage {
        id: Arc::from(id),
        chat_id: chat_id.clone(),
        sender_jid: Arc::from(sender_jid),
        sender_name: Arc::from(sender_name),
        sender_color_idx: avatar_color_index_for(sender_jid),
        from_me,
        timestamp,
        content: MessageContent::Media {
            attachment: Box::new(attachment),
            caption,
        },
        receipt,
        is_edited: false,
        is_starred: false,
        is_forwarded: false,
        quoted: None,
        reactions: Vec::new(),
    }
}

pub fn message_matches_query(msg: &UiMessage, needle_lower: &str) -> bool {
    if msg.sender_name.to_lowercase().contains(needle_lower) {
        return true;
    }
    match &msg.content {
        MessageContent::Text(body) | MessageContent::Link { text: body, .. } => {
            body.to_lowercase().contains(needle_lower)
        }
        MessageContent::Media {
            attachment,
            caption,
        } => {
            caption
                .as_ref()
                .is_some_and(|c| c.to_lowercase().contains(needle_lower))
                || attachment
                    .file_name
                    .as_ref()
                    .is_some_and(|f| f.to_lowercase().contains(needle_lower))
        }
        MessageContent::Poll {
            question, options, ..
        } => {
            question.to_lowercase().contains(needle_lower)
                || options
                    .iter()
                    .any(|opt| opt.name.to_lowercase().contains(needle_lower))
        }
        MessageContent::System(text) | MessageContent::Unsupported(text) => {
            text.to_lowercase().contains(needle_lower)
        }
        MessageContent::Revoked | MessageContent::Withheld(_) => false,
    }
}

#[cfg(test)]
mod benchmark_dataset_tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn cross_chat_body_results_are_bounded_and_ranked_stably() {
        let mut dataset =
            core_benchmark_dataset(Path::new("offline-search-fixture"), 1_704_067_200_000, &[]);
        let store = &mut dataset.store;
        for query in crate::benchmark::Plan::ZEUS.search_queries {
            let (total, rows) = store.benchmark_search_bodies(query, 64);
            let upper = query.to_uppercase();
            let (limited_total, top) = store.benchmark_search_bodies(&upper, 5);
            assert_eq!(total, limited_total);
            assert!(total > 5);
            assert_eq!(rows.len(), total.min(64));
            assert_eq!(top.len(), 5);
            assert!(
                top.iter()
                    .zip(&rows)
                    .all(|(small, large)| small.id == large.id)
            );
            let chats: HashSet<_> = rows.iter().map(|row| &row.chat_id).collect();
            assert!(chats.len() > 1);
            assert!(rows.windows(2).all(|pair| {
                (
                    Reverse(pair[0].timestamp),
                    pair[0].chat_id.as_str(),
                    pair[0].id.as_ref(),
                ) <= (
                    Reverse(pair[1].timestamp),
                    pair[1].chat_id.as_str(),
                    pair[1].id.as_ref(),
                )
            }));
            assert_eq!(store.benchmark_search_bodies(query, 0).0, total);
        }
        let one = store
            .messages_by_chat
            .values_mut()
            .find_map(|chat| chat.first_mut())
            .unwrap();
        one.sender_name = Arc::from("benchmark-only-sender-not-a-body");
        assert_eq!(
            store
                .benchmark_search_bodies("benchmark-only-sender-not-a-body", 5)
                .0,
            0
        );
        assert!(store.benchmark_search_bodies("   ", 5).1.is_empty());
    }

    #[test]
    fn benchmark_previews_are_bounded_without_replacing_the_photo_source() {
        let image = image::RgbImage::from_pixel(180, 360, image::Rgb([12u8, 144, 84]));
        let mut full_jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut full_jpeg)
            .encode_image(&image)
            .unwrap();
        let jpeg = encode_benchmark_thumbnail(&full_jpeg).unwrap();
        let decoded = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (36, 72));
        assert!(encode_benchmark_thumbnail(b"invalid JPEG").is_err());

        let thumbnail = InlineThumbnail::from_jpeg(&jpeg).unwrap();
        let cache = Path::new("test-benchmark-cache");
        let previews: [_; 5] = std::array::from_fn(|_| thumbnail.clone());
        let dataset = core_benchmark_dataset(cache, 0, &previews);
        let rows = &dataset.store.messages_by_chat[&dataset.initial_active_chat];
        let photo = rows
            .iter()
            .find(|m| m.id.as_ref() == "bench-photo-000")
            .unwrap();
        let MessageContent::Media { attachment, .. } = &photo.content else {
            panic!("expected photo fixture");
        };
        assert!(attachment.thumbnail.is_some() && attachment.thumb_path.is_none());
        assert_eq!(attachment.local_path, Some(cache.join("photo-000.jpg")));
    }

    #[test]
    fn first_benchmark_redraw_loads_a_full_bounded_window_only_for_the_fixture() {
        use crate::model::ACTIVE_MESSAGE_WINDOW_LIMIT;
        use crate::state::AppState;

        let cache = Path::new("test-benchmark-cache");
        let dataset = core_benchmark_dataset(cache, 0, &[]);
        let chat_id = dataset.initial_active_chat.clone();
        let all = &dataset.store.messages_by_chat[&chat_id];
        assert!(all.len() > ACTIVE_MESSAGE_WINDOW_LIMIT);
        let expected_first = all[all.len() - ACTIVE_MESSAGE_WINDOW_LIMIT].id.clone();
        let mut state = AppState::boot_benchmark_dataset(cache, dataset, 0);

        assert!(state.messages.is_empty());
        state
            .complete_benchmark_first_redraw(Vec::new(), chat_id.clone())
            .unwrap();
        assert_eq!(state.messages.len(), ACTIVE_MESSAGE_WINDOW_LIMIT);
        assert_eq!(state.messages.first().unwrap().id, expected_first);
        assert_eq!(state.messages.last().unwrap().id.as_ref(), "bench-last");
        assert!(!state.benchmark_anchor_visible(&chat_id, &Arc::from("bench-last")));

        // An ordinary selection still uses the normal demo page size.
        state.handle_select_chat(chat_id);
        assert_eq!(state.messages.len(), DEMO_INITIAL_PAGE_SIZE);
    }

    #[test]
    fn benchmark_paging_uses_fresh_edge_events_in_both_directions() {
        use crate::model::ACTIVE_MESSAGE_WINDOW_LIMIT;
        use crate::state::floating_date::{TimelineAction, TimelineRow};
        use crate::state::{AppState, BenchmarkChurn};
        use std::time::Duration;
        use wacore::time::Instant;

        let cache = Path::new("test-benchmark-cache");
        let dataset = core_benchmark_dataset(cache, 0, &[]);
        let chat_id = dataset.initial_active_chat.clone();
        let all = &dataset.store.messages_by_chat[&chat_id];
        let newest_start = all.len() - ACTIVE_MESSAGE_WINDOW_LIMIT;
        let expected_first = all[newest_start].id.clone();
        let older_start = newest_start.saturating_sub(ACTIVE_MESSAGE_WINDOW_LIMIT - 40);
        let older_first = all[older_start].id.clone();
        let older_last = all[older_start + ACTIVE_MESSAGE_WINDOW_LIMIT - 1]
            .id
            .clone();
        let mut state = AppState::boot_benchmark_dataset(cache, dataset, 0);
        state
            .complete_benchmark_first_redraw(Vec::new(), chat_id.clone())
            .unwrap();
        let epoch = Instant::now();
        let oldest = TimelineRow::Message(expected_first.clone());
        let show = |state: &mut AppState, row: TimelineRow, ms| {
            state.observe_benchmark_scroll_edge(
                TimelineAction::Shown(row),
                epoch + Duration::from_millis(ms),
            );
        };
        show(&mut state, oldest.clone(), 10_000);
        assert_eq!(state.messages.first().unwrap().id, expected_first);

        state.benchmark_churn = Some(BenchmarkChurn {
            epoch,
            initial_chat: chat_id,
            initial_anchor: Arc::from("bench-last"),
            targets: Vec::new().into_iter(),
            completed: 0,
        });
        show(&mut state, oldest.clone(), 9_999);
        assert_eq!(state.messages.first().unwrap().id, expected_first);
        show(&mut state, oldest.clone(), 10_000);
        assert_eq!(state.messages.first().unwrap().id, expected_first);
        state.complete_benchmark_page_turn_for_test(epoch + Duration::from_millis(10_000));
        assert_eq!(state.messages.len(), ACTIVE_MESSAGE_WINDOW_LIMIT);
        assert_eq!(state.messages.first().unwrap().id, older_first);
        assert_eq!(state.messages.last().unwrap().id, older_last);

        show(&mut state, oldest, 10_001);
        assert_eq!(state.messages.first().unwrap().id, older_first);
        let newest = TimelineRow::Message(older_last);
        show(&mut state, newest.clone(), 18_001);
        assert_eq!(state.messages.first().unwrap().id, older_first);
        show(&mut state, newest, 18_500);
        assert_eq!(state.messages.first().unwrap().id, older_first);
        state.complete_benchmark_page_turn_for_test(epoch + Duration::from_millis(18_500));
        assert_eq!(state.messages.len(), ACTIVE_MESSAGE_WINDOW_LIMIT);
        assert_eq!(state.messages.first().unwrap().id, expected_first);
        assert_eq!(state.messages.last().unwrap().id.as_ref(), "bench-last");
    }

    #[test]
    fn bounded_benchmark_pages_preserve_message_ids_in_both_directions() {
        use crate::model::ACTIVE_MESSAGE_WINDOW_LIMIT;
        use crate::state::chat_window::ChatWindow;

        let dataset = core_benchmark_dataset(Path::new("test-benchmark-cache"), 0, &[]);
        let chat_id = &dataset.initial_active_chat;
        let all = &dataset.store.messages_by_chat[chat_id];
        let limit = ACTIVE_MESSAGE_WINDOW_LIMIT;
        let latest = all.len() - limit;
        let mut window = ChatWindow::new(limit);
        window.switch_chat(Some(chat_id.clone()));

        assert_eq!(dataset.initial_messages.len(), DEMO_INITIAL_PAGE_SIZE);
        assert!(dataset.store.bounded_page(chat_id, 0..limit + 1).is_none());
        assert!(
            dataset
                .store
                .bounded_page(chat_id, all.len()..all.len() + 1)
                .is_none()
        );

        let mut starts = vec![latest];
        while let Some(start) = starts.last().copied().filter(|&start| start != 0) {
            starts.push(start.saturating_sub(limit - 40));
        }
        for start in starts.iter().chain(starts.iter().rev().skip(1)).copied() {
            let (rows, has_older) = dataset
                .store
                .bounded_page(chat_id, start..start + limit)
                .unwrap();
            assert!(window.load_page(chat_id, rows, has_older, false));
            assert_eq!(window.len(), limit);
            assert_eq!(window.has_more_local(), start != 0);
            assert_eq!(window.oldest_message().unwrap().id, all[start].id);
            assert_eq!(
                window.newest_message().unwrap().id,
                all[start + limit - 1].id
            );
        }
    }

    #[test]
    fn generated_benchmark_core_keeps_reference_ids_and_local_media() {
        let cache = Path::new("test-benchmark-cache");
        let now = 1_800_000_000;
        let dataset = core_benchmark_dataset(cache, now, &[]);
        let plan = crate::benchmark::Plan::ZEUS.dataset;
        assert_eq!(dataset.chats.len(), 1 + plan.friend_chats as usize);
        assert_eq!(
            dataset
                .store
                .messages_by_chat
                .values()
                .map(Vec::len)
                .sum::<usize>(),
            (plan.photo_chat_rows + plan.friend_chats * plan.rows_per_friend_chat) as usize
        );
        let photo = &dataset.chats[0];
        assert_eq!(photo.id, dataset.initial_active_chat);
        assert_eq!(photo.last_message_ts, now - 30);
        assert!(photo.is_pinned && dataset.initial_has_more);
        assert_eq!(
            dataset.initial_messages.last().unwrap().id.as_ref(),
            "bench-last"
        );
        let friend = &dataset.chats[1];
        assert_eq!(friend.id.as_str(), DEMO_SELF_JID);
        let AuthState::Connected { self_jid, .. } = &dataset.auth else {
            panic!("expected a synthetic connected profile");
        };
        assert_ne!(friend.id.as_str(), self_jid.as_ref());
        let messages = &dataset.store.messages_by_chat[&friend.id];
        assert_eq!(messages.last().unwrap().id.as_ref(), "bench-0-photo-1");
        assert_eq!(friend.last_message_media_tag, Some(MediaBadge::Video));
        assert!(friend.last_message_from_me);
        let next_friend = &dataset.chats[2];
        assert_eq!(next_friend.last_message_media_tag, Some(MediaBadge::Video));
        assert!(!next_friend.last_message_from_me);
        assert!(
            messages
                .windows(2)
                .all(|pair| pair[0].timestamp < pair[1].timestamp)
        );
        for message in messages {
            assert_eq!(
                message.sender_jid.as_ref(),
                if message.from_me {
                    self_jid.as_ref()
                } else {
                    friend.id.as_str()
                }
            );
        }
        let video = messages
            .iter()
            .find(|m| m.id.as_ref() == "bench-0-video")
            .unwrap();
        let MessageContent::Media { attachment, .. } = &video.content else {
            panic!("expected video fixture");
        };
        assert_eq!(attachment.kind, MediaKind::Video);
        assert_eq!(attachment.duration_secs, Some(4));
        assert_eq!(attachment.local_path, Some(cache.join("bench-clip.mp4")));
        assert_eq!(
            attachment.thumb_path,
            Some(cache.join("bench-poster-02.jpg"))
        );
        assert_eq!(
            (attachment.width, attachment.height),
            (Some(1280), Some(720))
        );
        assert!(attachment.direct_path.is_none() && attachment.media_key.is_none());
    }
}
