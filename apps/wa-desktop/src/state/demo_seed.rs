use crate::backend::inline_thumbnail::InlineThumbnail;
use crate::model::{
    AuthState, ChannelSummary, ChatDetails, ChatId, ChatSummary, CommunitySummary,
    GroupParticipantInfo, MediaAttachment, MediaBadge, MediaDownloadState, MediaKind,
    MediaThumbItem, MessageContent, MessagePageCursor, PollOptionView, PresenceState,
    QuotedMessage, ReactionSummary, ReceiptStatus, ReceivedEventCard, ReceivedEventSchedule,
    StarredMessageItem, StatusItem, UiMessage, avatar_color_index_for,
};
use chrono::Timelike;
use std::collections::{HashMap, HashSet};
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
    pub(super) offchat_unstar_seed: Option<Arc<()>>,
    /// Armed only by the complete populated demo, retired on lost authority.
    pub(super) archived_banner_authoritative: bool,
    pub multi_select_polls: HashSet<Arc<str>>,
    /// Local demo invite resets stay scoped to the group for this fixture.
    pub(super) invite_revisions: HashMap<ChatId, u32>,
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
    /// Decorate only the populated --demo chat store, not the shared pairing dataset.
    pub(super) fn add_received_event_preview_examples(&mut self) {
        let chat_id = ChatId::from(CHAT_OWEN);
        let Some(messages) = self.messages_by_chat.get_mut(&chat_id) else {
            return;
        };
        let Some(voice_index) = messages
            .iter()
            .position(|message| message.id.as_ref() == "ow-2")
        else {
            return;
        };
        let voice_ts = messages[voice_index].timestamp;
        let start_ts = voice_ts + SECONDS_PER_HOUR;
        let meetup = "Offline demo meetup (sample)";
        let event_row = |id: &str, name: &str, timestamp, schedule| UiMessage {
            content: MessageContent::ReceivedEvent(Box::new(ReceivedEventCard {
                label: crate::backend::outbound::event_label(name),
                schedule,
            })),
            ..text_msg(
                &chat_id,
                id,
                CHAT_OWEN,
                "Owen Brooks",
                false,
                timestamp,
                "",
                ReceiptStatus::Delivered,
            )
        };
        // The preview refresh reads the raw tail; keep the latest voice note there.
        drop(messages.splice(
            voice_index..voice_index,
            [
                event_row(
                    "ow-demo-event-no-start",
                    "Schedule not provided (sample)",
                    voice_ts - 120,
                    None,
                ),
                event_row(
                    "ow-demo-event-scheduled",
                    meetup,
                    voice_ts - 60,
                    Some(ReceivedEventSchedule {
                        name: meetup.to_string(),
                        start_ts,
                        end_ts: Some(start_ts + SECONDS_PER_HOUR),
                    }),
                ),
            ],
        ));
    }

    pub fn initial_page(&self, chat_id: &ChatId) -> (Vec<UiMessage>, bool) {
        let Some(all) = self.messages_by_chat.get(chat_id) else {
            return (Vec::new(), false);
        };
        Self::newest_page(all.iter(), DEMO_INITIAL_PAGE_SIZE)
    }

    pub fn older_page(
        &self,
        chat_id: &ChatId,
        before: &MessagePageCursor,
        limit: usize,
    ) -> (Vec<UiMessage>, bool) {
        let Some(all) = self.messages_by_chat.get(chat_id) else {
            return (Vec::new(), false);
        };
        let eligible = all.iter().filter(|message| {
            (message.timestamp, message.id.as_ref())
                < (before.timestamp, before.message_id.as_ref())
        });
        Self::newest_page(eligible, limit)
    }

    fn newest_page<'a>(
        rows: impl Iterator<Item = &'a UiMessage>,
        limit: usize,
    ) -> (Vec<UiMessage>, bool) {
        let mut ordered: Vec<_> = rows.collect();
        // Cut pages in the same order as the cursor, not the seed/append order.
        ordered.sort_by(|a, b| a.timestamp.cmp(&b.timestamp).then_with(|| a.id.cmp(&b.id)));
        let start = ordered.len().saturating_sub(limit);
        (
            ordered.into_iter().skip(start).cloned().collect(),
            start > 0,
        )
    }

    pub fn search_in_chat(&self, chat_id: &ChatId, query: &str, limit: usize) -> Vec<UiMessage> {
        self.search_in_chat_capped(chat_id, query, limit).0
    }

    /// Newest matching rows and whether more eligible matches are present in
    /// this local synthetic store. This is not a server/history count or
    /// authority to display a chat. A zero limit still reports local overflow.
    pub(super) fn search_in_chat_capped(
        &self,
        chat_id: &ChatId,
        query: &str,
        limit: usize,
    ) -> (Vec<UiMessage>, bool) {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return (Vec::new(), false);
        }
        let Some(all) = self.messages_by_chat.get(chat_id) else {
            return (Vec::new(), false);
        };
        // A misplaced row must not become a result for another chat. Within
        // this bucket, conflicting copies of one ID cannot identify a unique
        // result, even if only one copy matches the query.
        let mut seen = HashSet::new();
        let mut ambiguous = HashSet::new();
        for msg in all.iter().filter(|msg| &msg.chat_id == chat_id) {
            if !seen.insert(msg.id.as_ref()) {
                ambiguous.insert(msg.id.as_ref());
            }
        }
        let mut ordered: Vec<_> = all
            .iter()
            .filter(|msg| {
                &msg.chat_id == chat_id
                    && !msg.id.is_empty()
                    && !ambiguous.contains(msg.id.as_ref())
                    && message_matches_query(msg, &needle)
            })
            .collect();
        // Search follows SQL's descending timestamp/ID order, independent
        // of seed/append order and the transcript's paging implementation.
        ordered.sort_by(|a, b| b.timestamp.cmp(&a.timestamp).then_with(|| b.id.cmp(&a.id)));
        let more_local = ordered.len() > limit;
        (
            ordered.into_iter().take(limit).cloned().collect(),
            more_local,
        )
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
        offchat_unstar_seed: None,
        archived_banner_authoritative: false,
        multi_select_polls: HashSet::new(),
        invite_revisions: HashMap::new(),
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
        MessageContent::ReceivedEvent(card) => card.label.to_lowercase().contains(needle_lower),
        MessageContent::Revoked | MessageContent::Withheld(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn demo_event_preview_config(
        label: &str,
        mode: crate::model::DemoMode,
    ) -> crate::model::AppConfig {
        let dir = crate::backend::test_support::temp_dir(label);
        crate::model::AppConfig {
            data_dir: dir.join("data"),
            cache_dir: dir.join("cache"),
            demo_mode: mode,
            initial_theme: crate::model::ThemeMode::Dark,
            phone_pair: None,
        }
    }

    #[test]
    fn demo_received_event_examples_render_and_replay_without_changing_latest_voice() {
        use crate::model::DemoMode;
        use crate::state::{AppState, Message};
        use crate::views::{conversation, test_support};

        let config = demo_event_preview_config("demo-received-event-examples", DemoMode::DemoChats);
        let (mut state, _) = AppState::boot(config);
        assert!(state.backend.is_none());
        assert_eq!(state.active_chat_id, Some(ChatId::from(CHAT_RUST_CORE)));
        assert!(
            !state
                .messages
                .iter()
                .any(|message| matches!(message.content, MessageContent::ReceivedEvent(_)))
        );
        let owen = ChatId::from(CHAT_OWEN);
        let summary = state.chats.iter().find(|chat| chat.id == owen).unwrap();
        assert_eq!(summary.last_message_preview, "Voice message (0:37)");
        assert_eq!(summary.last_message_media_tag, Some(MediaBadge::VoiceNote));
        let voice_ts = summary.last_message_ts;

        for _ in 0..2 {
            let _ = state.update(Message::SelectChat(owen.clone()));
            let ids: Vec<_> = state
                .messages
                .iter()
                .map(|message| message.id.as_ref())
                .collect();
            assert_eq!(
                ids,
                [
                    "ow-1",
                    "ow-demo-event-no-start",
                    "ow-demo-event-scheduled",
                    "ow-2"
                ]
            );
            let voice = state.messages.last().unwrap();
            assert_eq!(voice.timestamp, voice_ts);
            assert!(
                matches!(&voice.content, MessageContent::Media { attachment, .. } if attachment.kind == MediaKind::VoiceNote)
            );
            let mut samples = state
                .messages
                .iter()
                .filter_map(|message| match &message.content {
                    MessageContent::ReceivedEvent(card) => {
                        assert!(!message.from_me);
                        assert!(!crate::backend::outbound::can_forward(&message.content));
                        Some(card)
                    }
                    _ => None,
                });
            assert!(samples.next().unwrap().schedule.is_none());
            let sample = samples
                .next()
                .unwrap()
                .schedule
                .as_ref()
                .expect("valid example");
            assert_eq!(sample.start_ts, voice_ts + SECONDS_PER_HOUR);
            assert_eq!(sample.end_ts, Some(voice_ts + 2 * SECONDS_PER_HOUR));
            assert!(samples.next().is_none());

            let local_start = crate::timefmt::wall_clock(sample.start_ts);
            let start_label = format!("Starts: {}", local_start.format("%b %-d, %Y at %H:%M"));
            let local_end = crate::timefmt::wall_clock(sample.end_ts.unwrap());
            let end_label = format!("Ends: {}", local_end.format("%b %-d, %Y at %H:%M"));
            test_support::interact(&mut state, conversation::view, |ui| {
                ui.find("Event: Offline demo meetup (sample)")
                    .expect("demo schedule title");
                ui.find("Event: Schedule not provided (sample)")
                    .expect("demo fallback title");
                ui.find(start_label.as_str()).expect("local demo start");
                ui.find(end_label.as_str()).expect("local demo end");
            });
            let _ = state.update(Message::SelectChat(ChatId::from(CHAT_RUST_CORE)));
        }
        assert!(state.backend.is_none());
    }

    #[test]
    fn demo_received_event_raw_tail_stays_voice_after_editing_an_older_message() {
        use crate::model::DemoMode;
        use crate::state::{AppState, Message};

        let config = demo_event_preview_config("demo-event-raw-tail", DemoMode::DemoChats);
        let (mut state, _) = AppState::boot(config);
        assert!(state.backend.is_none());
        let owen = ChatId::from(CHAT_OWEN);
        let _ = state.update(Message::SelectChat(owen.clone()));
        let voice_ts = state
            .messages
            .iter()
            .find(|message| message.id.as_ref() == "ow-2")
            .expect("original voice note")
            .timestamp;

        // Force the offline edit of a deliberately old fake row; the public
        // editor's age window is unrelated to this raw storage-tail regression.
        state.apply_edit(
            owen.clone(),
            Arc::from("ow-1"),
            "Edited demo history".into(),
        );

        let summary = state.chats.iter().find(|chat| chat.id == owen).unwrap();
        assert_eq!(
            summary.last_message_preview, "Voice message (0:37)",
            "local raw-tail summary must still use Owen's newest voice note"
        );
        assert_eq!(summary.last_message_ts, voice_ts);
        assert_eq!(summary.last_message_media_tag, Some(MediaBadge::VoiceNote));

        let store = state.demo_store.as_ref().expect("offline demo data");
        let raw = store.messages_by_chat.get(&owen).expect("raw Owen history");
        let ids: Vec<_> = raw.iter().map(|message| message.id.as_ref()).collect();
        assert_eq!(
            ids,
            [
                "ow-1",
                "ow-demo-event-no-start",
                "ow-demo-event-scheduled",
                "ow-2"
            ],
        );
        assert_eq!(raw.last().unwrap().id.as_ref(), "ow-2");
        assert_eq!(raw.last().unwrap().timestamp, voice_ts);
        assert!(raw[0].is_edited);
        assert_eq!(
            raw[0].content,
            MessageContent::Text("Edited demo history".into())
        );
        assert!(state.backend.is_none());
    }

    #[test]
    fn demo_received_event_examples_are_absent_from_shared_and_pairing_datasets() {
        use crate::model::DemoMode;
        use crate::state::AppState;

        let owen = ChatId::from(CHAT_OWEN);
        let shared = build_demo_dataset();
        let (pairing, _) = AppState::boot(demo_event_preview_config(
            "pairing-no-received-event-examples",
            DemoMode::DemoPairing,
        ));
        assert!(pairing.backend.is_none());
        for store in [
            &shared.store,
            pairing.demo_store.as_ref().expect("offline pairing store"),
        ] {
            let (messages, _) = store.initial_page(&owen);
            let ids: Vec<_> = messages.iter().map(|message| message.id.as_ref()).collect();
            assert_eq!(ids, ["ow-1", "ow-2"]);
            assert!(
                !messages
                    .iter()
                    .any(|message| matches!(message.content, MessageContent::ReceivedEvent(_)))
            );
        }
    }

    fn shuffled_history() -> (DemoStore, ChatId) {
        let chat_id = ChatId::from(CHAT_RUST_CORE);
        let message = |id: &str, timestamp| {
            text_msg(
                &chat_id,
                id,
                DEMO_SELF_JID,
                DEMO_SELF_NAME,
                true,
                timestamp,
                id,
                ReceiptStatus::Read,
            )
        };
        let mut history = vec![message("same-b", 100), message("same-c", 100)];
        history.extend((0..18).map(|offset| message(&format!("later-{offset:02}"), 101 + offset)));
        history.push(message("same-a", 100));
        (
            DemoStore {
                messages_by_chat: HashMap::from([(chat_id.clone(), history)]),
                details_by_chat: HashMap::new(),
                next_msg_seq: 0,
                qr_refresh_nonce: 0,
                offchat_unstar_seed: None,
                archived_banner_authoritative: false,
                multi_select_polls: HashSet::new(),
                invite_revisions: HashMap::new(),
            },
            chat_id,
        )
    }

    #[test]
    fn shuffled_demo_history_cuts_the_initial_page_in_cursor_order() {
        let (store, chat_id) = shuffled_history();
        let (page, has_more) = store.initial_page(&chat_id);
        assert!(has_more);
        assert_eq!(page.len(), DEMO_INITIAL_PAGE_SIZE);
        assert_eq!(page.first().unwrap().id.as_ref(), "later-00");
        assert_eq!(page.last().unwrap().id.as_ref(), "later-17");
    }

    #[test]
    fn shuffled_demo_history_paginates_every_tied_message_without_gaps() {
        let (store, chat_id) = shuffled_history();
        let mut before = MessagePageCursor {
            timestamp: 101,
            message_id: "later-00".into(),
        };
        for expected in ["same-c", "same-b", "same-a"] {
            let (page, has_more) = store.older_page(&chat_id, &before, 1);
            assert_eq!(page.len(), 1);
            assert_eq!(page[0].id.as_ref(), expected);
            assert_eq!(has_more, expected != "same-a");
            before = MessagePageCursor::from(&page[0]);
        }
        assert_eq!(store.older_page(&chat_id, &before, 1).0.len(), 0);
    }

    fn assert_search_ids(rows: &[UiMessage], expected: &[&str]) {
        assert_eq!(
            rows.iter().map(|row| row.id.as_ref()).collect::<Vec<_>>(),
            expected,
        );
    }

    #[test]
    fn demo_search_matches_newest_tuple_order_before_applying_its_cap() {
        let (mut store, chat) = shuffled_history();
        let before = store.messages_by_chat[&chat].clone();
        assert_search_ids(
            &store.search_in_chat(&chat, " SaME ", 2),
            &["same-c", "same-b"],
        );
        assert_eq!(store.messages_by_chat[&chat], before);
        assert_search_ids(
            &store.search_in_chat(&chat, "later", 2),
            &["later-17", "later-16"],
        );
        store.messages_by_chat.get_mut(&chat).unwrap().reverse();
        assert_search_ids(
            &store.search_in_chat(&chat, "same", 3),
            &["same-c", "same-b", "same-a"],
        );
    }

    fn malformed_search_history() -> (DemoStore, ChatId) {
        let (mut store, chat) = shuffled_history();
        let history = store.messages_by_chat.get_mut(&chat).unwrap();
        let mut misplaced = history
            .iter()
            .find(|row| row.id.as_ref() == "same-c")
            .unwrap()
            .clone();
        misplaced.chat_id = ChatId::from(CHAT_MAYA);
        misplaced.timestamp = 999;
        history.push(misplaced);
        let mut conflict = history
            .iter()
            .find(|row| row.id.as_ref() == "same-b")
            .unwrap()
            .clone();
        conflict.content = MessageContent::Text("not a matching body".into());
        conflict.timestamp = 1_000;
        history.push(conflict);
        let mut empty_id = history
            .iter()
            .find(|row| row.id.as_ref() == "same-a")
            .unwrap()
            .clone();
        empty_id.id = Arc::from("");
        empty_id.timestamp = 1_001;
        history.push(empty_id);
        (store, chat)
    }

    #[test]
    fn demo_search_never_exposes_misplaced_or_ambiguous_message_keys() {
        let (store, chat) = malformed_search_history();
        // The foreign copy does not disqualify the distinct correct-chat key.
        // The same-chat conflicting ID must stay unavailable even though only
        // one of its copies matches the text. An empty key is not a target.
        let matches = store.search_in_chat(&chat, "same", 10);
        assert_search_ids(&matches, &["same-c", "same-a"]);
        assert!(matches.iter().all(|row| row.chat_id == chat));
        assert!(
            store
                .search_in_chat(&ChatId::from(CHAT_MAYA), "same", 10)
                .is_empty()
        );
    }

    #[test]
    fn demo_search_more_reports_only_eligible_local_matches_at_the_cap() {
        let (store, chat) = shuffled_history();
        for (limit, expected, more) in [
            (0usize, &[][..], true),
            (1, &["same-c"][..], true),
            (2, &["same-c", "same-b"][..], true),
            (3, &["same-c", "same-b", "same-a"][..], false),
            (4, &["same-c", "same-b", "same-a"][..], false),
        ] {
            let (rows, more_local) = store.search_in_chat_capped(&chat, " SaMe ", limit);
            assert_search_ids(&rows, expected);
            assert_eq!(more_local, more);
            assert_eq!(store.search_in_chat(&chat, "same", limit), rows);
        }
        for query in ["", "   ", "nonexistent fictional phrase"] {
            let (rows, more) = store.search_in_chat_capped(&chat, query, 0);
            assert!(rows.is_empty() && !more);
        }
        let (rows, more) = store.search_in_chat_capped(&ChatId::from(CHAT_MAYA), "same", 0);
        assert!(rows.is_empty() && !more);
        let (malformed, chat) = malformed_search_history();
        let (rows, more) = malformed.search_in_chat_capped(&chat, "same", 2);
        assert_search_ids(&rows, &["same-c", "same-a"]);
        assert!(!more, "foreign and ambiguous keys are not eligible matches");
    }
}
