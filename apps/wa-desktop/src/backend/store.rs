use crate::backend::inline_thumbnail::InlineThumbnail;
use crate::backend::outbound::{contacts_label, event_label};
use crate::model::{
    CHAT_PAGE_SIZE, ChannelSummary, ChatDetails, ChatFilter, ChatId, ChatSummary, CommunitySummary,
    GroupParticipantInfo, MediaAttachment, MediaBadge, MediaDownloadState, MediaKind,
    MediaThumbItem, MessageContent, MessagePageCursor, PeerIdentity, PollOptionView, PresenceState,
    QuotedMessage, ReactionSummary, ReceiptStatus, StarredMessageItem, StatusItem, UiMessage,
    avatar_color_index_for,
};
use diesel::connection::SimpleConnection;
use diesel::prelude::*;
use diesel::r2d2::{ConnectionManager, CustomizeConnection, Pool, PooledConnection};
use diesel::sql_query;
use diesel::sql_types::{BigInt, Integer, Nullable, Text};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use wacore::proto_helpers::MessageExt;
use wacore::types::events::LazyHistorySync;
use waproto::whatsapp as wa;

mod archive_setting;
mod business;
mod chat_settings;
mod extras;
mod identity;
mod link_preview;
mod media_hub;
mod message_limits;
mod reactions;
mod received_event_cache;
#[cfg(test)]
mod received_event_cache_tests;
mod voice_sequence;

pub use archive_setting::ArchiveRevision;

pub use extras::{
    MessageSender, favorite_sticker_item, received_sticker_item, recent_sticker_item, sticker_id,
};
use identity::{
    contact_rows_tx, peer_tx, resolve_contact_name_tx, retitle_all_tx, retitle_contact_chats_tx,
};

type SqlitePool = Pool<ConnectionManager<SqliteConnection>>;
type SqliteConn = PooledConnection<ConnectionManager<SqliteConnection>>;

#[derive(Debug, Clone, Copy)]
struct PragmaCustomizer;

impl CustomizeConnection<SqliteConnection, diesel::r2d2::Error> for PragmaCustomizer {
    fn on_acquire(&self, conn: &mut SqliteConnection) -> Result<(), diesel::r2d2::Error> {
        conn.batch_execute(
            "PRAGMA journal_mode = WAL;\
             PRAGMA synchronous = NORMAL;\
             PRAGMA cache_size = -1024;\
             PRAGMA mmap_size = 0;\
             PRAGMA temp_store = MEMORY;\
             PRAGMA busy_timeout = 5000;\
             PRAGMA foreign_keys = ON;",
        )
        .and_then(|()| media_hub::register_functions(conn))
        .map_err(diesel::r2d2::Error::QueryError)
    }
}

const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS chats (
    jid TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL,
    is_group INTEGER NOT NULL DEFAULT 0,
    is_archived INTEGER NOT NULL DEFAULT 0,
    is_pinned INTEGER NOT NULL DEFAULT 0,
    is_muted INTEGER NOT NULL DEFAULT 0,
    mute_until_ts INTEGER,
    is_favorite INTEGER NOT NULL DEFAULT 0,
    is_locked INTEGER NOT NULL DEFAULT 0,
    is_blocked INTEGER NOT NULL DEFAULT 0,
    unread_count INTEGER NOT NULL DEFAULT 0,
    last_message_preview TEXT NOT NULL DEFAULT '',
    last_message_ts INTEGER NOT NULL DEFAULT 0,
    last_message_from_me INTEGER NOT NULL DEFAULT 0,
    last_message_receipt TEXT,
    last_message_media_tag TEXT,
    about_or_description TEXT,
    ephemeral_secs INTEGER,
    avatar_path TEXT,
    avatar_id TEXT
);

CREATE TABLE IF NOT EXISTS messages (
    chat_jid TEXT NOT NULL,
    id TEXT NOT NULL,
    sender_jid TEXT NOT NULL,
    sender_name TEXT NOT NULL,
    from_me INTEGER NOT NULL DEFAULT 0,
    timestamp INTEGER NOT NULL,
    content_kind TEXT NOT NULL,
    body_text TEXT,
    content_json TEXT,
    receipt TEXT NOT NULL DEFAULT 'Sent',
    is_edited INTEGER NOT NULL DEFAULT 0,
    is_starred INTEGER NOT NULL DEFAULT 0,
    is_forwarded INTEGER NOT NULL DEFAULT 0,
    quoted_json TEXT,
    PRIMARY KEY (chat_jid, id)
);

CREATE TABLE IF NOT EXISTS reactions (
    chat_jid TEXT NOT NULL,
    message_id TEXT NOT NULL,
    sender_jid TEXT NOT NULL,
    emoji TEXT NOT NULL,
    from_me INTEGER NOT NULL DEFAULT 0,
    timestamp INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (chat_jid, message_id, sender_jid)
);

CREATE TABLE IF NOT EXISTS contacts (
    jid TEXT PRIMARY KEY NOT NULL,
    full_name TEXT,
    first_name TEXT,
    push_name TEXT,
    about TEXT,
    phone_display TEXT,
    avatar_path TEXT,
    avatar_id TEXT,
    is_blocked INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS group_participants (
    group_jid TEXT NOT NULL,
    participant_jid TEXT NOT NULL,
    display_name TEXT NOT NULL,
    phone_display TEXT,
    is_admin INTEGER NOT NULL DEFAULT 0,
    is_super_admin INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (group_jid, participant_jid)
);

CREATE TABLE IF NOT EXISTS statuses (
    id TEXT PRIMARY KEY NOT NULL,
    author_jid TEXT NOT NULL,
    author_name TEXT NOT NULL,
    timestamp INTEGER NOT NULL,
    text_preview TEXT NOT NULL,
    bg_color_hex INTEGER NOT NULL DEFAULT 0,
    seen INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS channels (
    jid TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    subscribers INTEGER NOT NULL DEFAULT 0,
    verified INTEGER NOT NULL DEFAULT 0,
    unread_count INTEGER NOT NULL DEFAULT 0,
    last_post_preview TEXT NOT NULL DEFAULT '',
    last_post_ts INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS communities (
    jid TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    subgroup_count INTEGER NOT NULL DEFAULT 0,
    subgroups_json TEXT NOT NULL DEFAULT '[]'
);

CREATE INDEX IF NOT EXISTS idx_messages_chat_ts ON messages (chat_jid, timestamp DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_messages_starred ON messages (is_starred, timestamp DESC) WHERE is_starred = 1;
CREATE INDEX IF NOT EXISTS idx_messages_timeline ON messages (timestamp DESC, chat_jid DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_chats_order ON chats (is_archived, is_pinned DESC, last_message_ts DESC);
CREATE INDEX IF NOT EXISTS idx_chats_last_ts ON chats (last_message_ts DESC);
CREATE INDEX IF NOT EXISTS idx_reactions_msg ON reactions (chat_jid, message_id);
CREATE INDEX IF NOT EXISTS idx_statuses_ts ON statuses (timestamp DESC);
"#;

#[derive(Debug, Clone)]
pub struct ChatsPage {
    pub chats: Vec<ChatSummary>,
    pub archived_count: u32,
    pub total_unread: u32,
    pub active_pinned_chat_ids: Option<Vec<ChatId>>,
}

#[derive(Debug, Clone, Default)]
pub struct HistoryIngestSummary {
    pub conversations_ingested: usize,
    pub messages_ingested: usize,
    pub contacts_updated: usize,
    pub statuses_ingested: usize,
    pub chats_with_messages: Vec<ChatId>,
}

#[derive(Debug, Clone)]
pub enum ExtractedProtoAction {
    Message(Box<UiMessage>),
    Edit {
        chat_id: ChatId,
        target_id: Arc<str>,
        new_text: String,
    },
    Revoke {
        chat_id: ChatId,
        target_id: Arc<str>,
    },
    Reaction {
        chat_id: ChatId,
        target_id: Arc<str>,
        sender_jid: Arc<str>,
        emoji: String,
        from_me: bool,
        timestamp: i64,
    },
    Ignore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryScope {
    Snapshot,
    /// On-demand pages carry only messages, so absent chat settings mean "unchanged".
    Backfill,
}

const SNAPSHOT_CHAT_UPDATE: &str = "
    title = CASE WHEN chats.title = '' OR chats.title = chats.jid THEN excluded.title ELSE COALESCE(NULLIF(excluded.title, excluded.jid), chats.title) END,
    is_group = excluded.is_group,
    is_pinned = excluded.is_pinned,
    is_muted = excluded.is_muted,
    mute_until_ts = excluded.mute_until_ts,
    is_locked = excluded.is_locked,
    unread_count = MAX(chats.unread_count, excluded.unread_count),
    last_message_ts = MAX(chats.last_message_ts, excluded.last_message_ts),
    about_or_description = COALESCE(excluded.about_or_description, chats.about_or_description),
    ephemeral_secs = COALESCE(excluded.ephemeral_secs, chats.ephemeral_secs)";

const BACKFILL_CHAT_UPDATE: &str =
    "last_message_ts = MAX(chats.last_message_ts, excluded.last_message_ts)";

const ADD_STATUS_MEDIA_COLUMN_SQL: &str =
    "ALTER TABLE statuses ADD COLUMN has_media INTEGER NOT NULL DEFAULT 0";

#[derive(QueryableByName)]
struct TableName {
    #[diesel(sql_type = Text)]
    name: String,
}

#[derive(QueryableByName)]
struct ChatRow {
    #[diesel(sql_type = Text)]
    jid: String,
    #[diesel(sql_type = Text)]
    title: String,
    #[diesel(sql_type = Integer)]
    is_group: i32,
    #[diesel(sql_type = Integer)]
    is_archived: i32,
    #[diesel(sql_type = Integer)]
    is_pinned: i32,
    #[diesel(sql_type = Integer)]
    is_muted: i32,
    #[diesel(sql_type = Nullable<BigInt>)]
    mute_until_ts: Option<i64>,
    #[diesel(sql_type = Integer)]
    is_favorite: i32,
    #[diesel(sql_type = Integer)]
    is_locked: i32,
    #[diesel(sql_type = Integer)]
    is_blocked: i32,
    #[diesel(sql_type = Integer)]
    unread_count: i32,
    #[diesel(sql_type = Text)]
    last_message_preview: String,
    #[diesel(sql_type = BigInt)]
    last_message_ts: i64,
    #[diesel(sql_type = Integer)]
    last_message_from_me: i32,
    #[diesel(sql_type = Nullable<Text>)]
    last_message_receipt: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    last_message_media_tag: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    about_or_description: Option<String>,
    #[diesel(sql_type = Nullable<Integer>)]
    ephemeral_secs: Option<i32>,
    #[diesel(sql_type = Nullable<Text>)]
    avatar_path: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    avatar_id: Option<String>,
}

impl ChatRow {
    fn into_summary(self) -> ChatSummary {
        ChatSummary {
            id: ChatId::new(self.jid),
            title: Arc::from(self.title),
            is_group: self.is_group != 0,
            is_archived: self.is_archived != 0,
            is_pinned: self.is_pinned != 0,
            is_muted: self.is_muted != 0,
            mute_until_ts: self.mute_until_ts,
            is_favorite: self.is_favorite != 0,
            is_locked: self.is_locked != 0,
            unread_count: self.unread_count.max(0) as u32,
            last_message_preview: self.last_message_preview,
            last_message_ts: self.last_message_ts,
            last_message_from_me: self.last_message_from_me != 0,
            last_message_receipt: self
                .last_message_receipt
                .as_deref()
                .and_then(receipt_from_str),
            last_message_media_tag: self
                .last_message_media_tag
                .as_deref()
                .and_then(media_badge_from_str),
            presence: PresenceState::Unknown,
            avatar_path: self.avatar_path.map(PathBuf::from),
            avatar_id: self.avatar_id,
            identity: PeerIdentity::Unresolved,
        }
    }
}

fn summarize_tx(conn: &mut SqliteConnection, row: ChatRow) -> QueryResult<ChatSummary> {
    let summary = row.into_summary();
    if summary.is_group {
        return Ok(summary);
    }
    let identity = peer_tx(conn, summary.id.as_str())?.identity;
    Ok(ChatSummary {
        identity,
        ..summary
    })
}

#[derive(QueryableByName)]
struct MessageRow {
    #[diesel(sql_type = Text)]
    chat_jid: String,
    #[diesel(sql_type = Text)]
    id: String,
    #[diesel(sql_type = Text)]
    sender_jid: String,
    #[diesel(sql_type = Text)]
    sender_name: String,
    #[diesel(sql_type = Integer)]
    from_me: i32,
    #[diesel(sql_type = BigInt)]
    timestamp: i64,
    #[diesel(sql_type = Text)]
    content_kind: String,
    #[diesel(sql_type = Nullable<Text>)]
    body_text: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    content_json: Option<String>,
    #[diesel(sql_type = Text)]
    receipt: String,
    #[diesel(sql_type = Integer)]
    is_edited: i32,
    #[diesel(sql_type = Integer)]
    is_starred: i32,
    #[diesel(sql_type = Integer)]
    is_forwarded: i32,
    #[diesel(sql_type = Nullable<Text>)]
    quoted_json: Option<String>,
}

#[derive(QueryableByName)]
struct StarredJoinRow {
    #[diesel(sql_type = Text)]
    chat_jid: String,
    #[diesel(sql_type = Text)]
    chat_title: String,
    #[diesel(sql_type = Text)]
    id: String,
    #[diesel(sql_type = Text)]
    sender_jid: String,
    #[diesel(sql_type = Text)]
    sender_name: String,
    #[diesel(sql_type = Integer)]
    from_me: i32,
    #[diesel(sql_type = BigInt)]
    timestamp: i64,
    #[diesel(sql_type = Text)]
    content_kind: String,
    #[diesel(sql_type = Nullable<Text>)]
    body_text: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    content_json: Option<String>,
    #[diesel(sql_type = Text)]
    receipt: String,
    #[diesel(sql_type = Integer)]
    is_edited: i32,
    #[diesel(sql_type = Integer)]
    is_starred: i32,
    #[diesel(sql_type = Integer)]
    is_forwarded: i32,
    #[diesel(sql_type = Nullable<Text>)]
    quoted_json: Option<String>,
}

#[derive(QueryableByName)]
struct ReactionRow {
    #[diesel(sql_type = Text)]
    message_id: String,
    #[diesel(sql_type = Text)]
    emoji: String,
    #[diesel(sql_type = Integer)]
    from_me: i32,
}

#[derive(QueryableByName)]
struct ParticipantRow {
    #[diesel(sql_type = Text)]
    participant_jid: String,
    #[diesel(sql_type = Text)]
    display_name: String,
    #[diesel(sql_type = Nullable<Text>)]
    phone_display: Option<String>,
    #[diesel(sql_type = Integer)]
    is_admin: i32,
    #[diesel(sql_type = Integer)]
    is_super_admin: i32,
}

#[derive(QueryableByName)]
struct ContactInfoRow {
    #[diesel(sql_type = Nullable<Text>)]
    full_name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    first_name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    push_name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    about: Option<String>,
    #[diesel(sql_type = Integer)]
    is_blocked: i32,
}

#[derive(QueryableByName)]
struct ChannelRow {
    #[diesel(sql_type = Text)]
    jid: String,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Text)]
    description: String,
    #[diesel(sql_type = BigInt)]
    subscribers: i64,
    #[diesel(sql_type = Integer)]
    verified: i32,
    #[diesel(sql_type = Integer)]
    unread_count: i32,
    #[diesel(sql_type = Text)]
    last_post_preview: String,
    #[diesel(sql_type = BigInt)]
    last_post_ts: i64,
}

#[derive(QueryableByName)]
struct CommunityRow {
    #[diesel(sql_type = Text)]
    jid: String,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Text)]
    description: String,
    #[diesel(sql_type = Integer)]
    subgroup_count: i32,
    #[diesel(sql_type = Text)]
    subgroups_json: String,
}

#[derive(QueryableByName)]
struct StatusRow {
    #[diesel(sql_type = Text)]
    id: String,
    #[diesel(sql_type = Text)]
    author_jid: String,
    #[diesel(sql_type = Text)]
    author_name: String,
    #[diesel(sql_type = BigInt)]
    timestamp: i64,
    #[diesel(sql_type = Text)]
    text_preview: String,
    #[diesel(sql_type = BigInt)]
    bg_color_hex: i64,
    #[diesel(sql_type = Integer)]
    seen: i32,
    #[diesel(sql_type = Integer)]
    has_media: i32,
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    val: i64,
}

#[derive(QueryableByName)]
struct TextRow {
    #[diesel(sql_type = Text)]
    val: String,
}

#[derive(QueryableByName)]
struct IntRow {
    #[diesel(sql_type = Integer)]
    val: i32,
}

#[derive(Clone)]
pub struct UiCacheStore {
    pool: SqlitePool,
    db_path: Option<PathBuf>,
}

impl UiCacheStore {
    pub fn open(db_path: &Path) -> Result<Self, crate::model::AppError> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| crate::model::AppError::Io(format!("create db dir: {e}")))?;
        }
        let url = db_path.to_string_lossy().into_owned();
        let manager = ConnectionManager::<SqliteConnection>::new(url);
        let pool = Pool::builder()
            .max_size(4)
            .min_idle(Some(1))
            .connection_customizer(Box::new(PragmaCustomizer))
            .build(manager)
            .map_err(|e| crate::model::AppError::Database(format!("open ui_cache pool: {e}")))?;

        let store = Self {
            pool,
            db_path: Some(db_path.to_path_buf()),
        };
        store.init_schema()?;
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self, crate::model::AppError> {
        let manager = ConnectionManager::<SqliteConnection>::new(":memory:");
        let pool = Pool::builder()
            .max_size(1)
            .connection_customizer(Box::new(PragmaCustomizer))
            .build(manager)
            .map_err(|e| crate::model::AppError::Database(format!("open in-memory pool: {e}")))?;
        let store = Self {
            pool,
            db_path: None,
        };
        store.init_schema()?;
        Ok(store)
    }

    fn conn(&self) -> Result<SqliteConn, crate::model::AppError> {
        self.pool
            .get()
            .map_err(|e| crate::model::AppError::Database(format!("checkout conn: {e}")))
    }

    fn init_schema(&self) -> Result<(), crate::model::AppError> {
        let mut conn = self.conn()?;
        conn.batch_execute(SCHEMA_SQL)
            .and_then(|()| conn.batch_execute(extras::EXTRA_SCHEMA_SQL))
            .and_then(|()| conn.batch_execute(identity::IDENTITY_SCHEMA_SQL))
            .and_then(|()| conn.batch_execute(chat_settings::CHAT_SETTINGS_SCHEMA_SQL))
            .and_then(|()| conn.batch_execute(archive_setting::ARCHIVE_SETTING_SCHEMA_SQL))
            .and_then(|()| match conn.batch_execute(ADD_STATUS_MEDIA_COLUMN_SQL) {
                Err(err) if err.to_string().contains("duplicate column") => Ok(()),
                other => other,
            })
            .and_then(|()| message_limits::init(&mut conn))
            .and_then(|()| archive_setting::add_archive_range_column(&mut conn))
            .map_err(|e| crate::model::AppError::Database(format!("init schema: {e}")))
    }

    pub fn wipe_account_data(&self) -> Result<(), crate::model::AppError> {
        let mut conn = self.conn()?;
        let tables: Vec<TableName> = sql_query(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        )
        .load(&mut conn)
        .map_err(|e| crate::model::AppError::Database(format!("list tables: {e}")))?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            tables.iter().try_for_each(|table| {
                sql_query(format!("DELETE FROM \"{}\"", table.name))
                    .execute(conn)
                    .map(|_| ())
            })
        })
        .and_then(|()| conn.batch_execute("VACUUM"))
        .map_err(|e| crate::model::AppError::Database(format!("wipe ui_cache: {e}")))
    }

    pub fn db_size_bytes(&self) -> u64 {
        let Some(ref path) = self.db_path else {
            return 0;
        };
        let mut total = std::fs::metadata(path).map_or(0, |m| m.len());
        let base = path.as_os_str().to_string_lossy();
        for suffix in ["-wal", "-shm"] {
            let sidecar = PathBuf::from(format!("{base}{suffix}"));
            total = total.saturating_add(std::fs::metadata(sidecar).map_or(0, |m| m.len()));
        }
        total
    }

    pub fn ingest_history_sync(
        &self,
        sync: &LazyHistorySync,
        own_jid: Option<&str>,
        scope: HistoryScope,
    ) -> Result<HistoryIngestSummary, crate::model::AppError> {
        let mut summary = HistoryIngestSummary::default();
        let mut stream = sync.stream();

        while let Some(conv) = stream
            .next_conversation()
            .map_err(|e| crate::model::AppError::Protocol(format!("history sync stream: {e}")))?
        {
            let msg_count = self.ingest_single_conversation(&conv, own_jid, scope)?;
            summary.conversations_ingested += 1;
            summary.messages_ingested += msg_count;
            if msg_count > 0 {
                summary
                    .chats_with_messages
                    .push(ChatId::from(conv.id.as_str()));
            }
            drop(conv);
        }

        let remainder = stream.remainder().map_err(|e| {
            crate::model::AppError::Protocol(format!("history sync remainder: {e}"))
        })?;

        if !remainder.pushnames.is_empty()
            || !remainder.status_v3_messages.is_empty()
            || !remainder.recent_stickers.is_empty()
            || !remainder.favorite_stickers.is_empty()
        {
            let mut conn = self.conn()?;
            conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
                for sticker in remainder
                    .recent_stickers
                    .iter()
                    .filter_map(recent_sticker_item)
                {
                    extras::remember_sticker_tx(conn, &sticker)?;
                }
                for sticker in remainder
                    .favorite_stickers
                    .iter()
                    .filter_map(recent_sticker_item)
                {
                    extras::remember_sticker_tx(
                        conn,
                        &crate::backend::api::StickerItem {
                            is_favorite: true,
                            ..sticker
                        },
                    )?;
                }
                for pn in &remainder.pushnames {
                    let Some(jid) = pn.id.as_deref() else {
                        continue;
                    };
                    let Some(name) = pn.pushname.as_deref().filter(|s| !s.is_empty()) else {
                        continue;
                    };
                    upsert_contact_push_name_tx(conn, jid, name)?;
                    summary.contacts_updated += 1;
                }
                for status_msg in &remainder.status_v3_messages {
                    if let Some(status) = extract_status_item(status_msg, own_jid) {
                        upsert_status_tx(conn, &status)?;
                        summary.statuses_ingested += 1;
                    }
                }
                retitle_all_tx(conn)?;
                Ok(())
            })
            .map_err(|e| crate::model::AppError::Database(format!("history remainder tx: {e}")))?;
        }

        Ok(summary)
    }

    fn ingest_single_conversation(
        &self,
        conv: &wa::Conversation,
        own_jid: Option<&str>,
        scope: HistoryScope,
    ) -> Result<usize, crate::model::AppError> {
        let chat_jid = conv.id.as_str();
        if chat_jid.is_empty() || chat_jid == "status@broadcast" {
            return Ok(0);
        }

        let is_group = chat_jid.ends_with("@g.us");
        let fallback_title = conv
            .name
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| conv.display_name.as_deref().filter(|s| !s.is_empty()))
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| fallback_display_name(chat_jid));

        let is_archived = conv.archived.unwrap_or(false);
        let is_pinned = conv.pinned.unwrap_or(0) > 0;
        let mute_until = conv.mute_end_time.map(|v| v as i64).filter(|&v| v != 0);
        let is_muted = mute_until.is_some();
        let is_locked = conv.locked.unwrap_or(false);
        let unread_count = conv.unread_count.unwrap_or(0) as i32;
        let conv_ts = conv
            .last_msg_timestamp
            .or(conv.conversation_timestamp)
            .unwrap_or(0) as i64;
        let description = conv.description.as_deref();
        let ephemeral_secs = conv
            .ephemeral_expiration
            .filter(|&v| v > 0)
            .map(|v| v as i32);

        let mut conn = self.conn()?;
        let mut ingested = 0usize;
        let on_existing_chat = match scope {
            HistoryScope::Snapshot => SNAPSHOT_CHAT_UPDATE,
            HistoryScope::Backfill => BACKFILL_CHAT_UPDATE,
        };

        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            sql_query(format!(
                "INSERT INTO chats (
                    jid, title, is_group, is_archived, is_pinned, is_muted, mute_until_ts,
                    is_locked, unread_count, last_message_ts, about_or_description, ephemeral_secs
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT(jid) DO UPDATE SET {on_existing_chat}"
            ))
            .bind::<Text, _>(chat_jid)
            .bind::<Text, _>(&fallback_title)
            .bind::<Integer, _>(i32::from(is_group))
            .bind::<Integer, _>(i32::from(is_archived))
            .bind::<Integer, _>(i32::from(is_pinned))
            .bind::<Integer, _>(i32::from(is_muted))
            .bind::<Nullable<BigInt>, _>(mute_until)
            .bind::<Integer, _>(i32::from(is_locked))
            .bind::<Integer, _>(unread_count)
            .bind::<BigInt, _>(conv_ts)
            .bind::<Nullable<Text>, _>(description)
            .bind::<Nullable<Integer>, _>(ephemeral_secs)
            .execute(conn)?;

            for participant in &conv.participant {
                let p_jid = participant.user_jid.as_str();
                if p_jid.is_empty() {
                    continue;
                }
                let rank = participant.rank;
                let is_super_admin = matches!(
                    rank,
                    Some(wa::group_participant::Rank::SUPERADMIN)
                );
                let is_admin =
                    is_super_admin || matches!(rank, Some(wa::group_participant::Rank::ADMIN));
                let display_name = fallback_display_name(p_jid);
                sql_query(
                    "INSERT INTO group_participants (group_jid, participant_jid, display_name, is_admin, is_super_admin)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(group_jid, participant_jid) DO UPDATE SET
                        is_admin = excluded.is_admin,
                        is_super_admin = excluded.is_super_admin",
                )
                .bind::<Text, _>(chat_jid)
                .bind::<Text, _>(p_jid)
                .bind::<Text, _>(&display_name)
                .bind::<Integer, _>(i32::from(is_admin))
                .bind::<Integer, _>(i32::from(is_super_admin))
                .execute(conn)?;
            }

            let mut newest: Option<(i64, String, bool, ReceiptStatus, Option<MediaBadge>)> = None;

            for hist_msg in &conv.messages {
                let Some(web_msg) = hist_msg.message.as_option() else {
                    continue;
                };
                let sent_by_peer = web_msg
                    .key
                    .as_option()
                    .is_some_and(|key| key.from_me != Some(true));
                if !is_group
                    && sent_by_peer
                    && let Some(name) = web_msg.verified_biz_name.as_deref()
                    && !name.is_empty()
                {
                    identity::save_business_name_tx(conn, chat_jid, name)?;
                }
                match extract_web_message_info(chat_jid, web_msg, own_jid) {
                    ExtractedProtoAction::Message(ui_msg) => {
                        upsert_message_row_tx(conn, &ui_msg, web_msg.message.as_option())?;
                        if let Some(payload) = web_msg.message.as_option() {
                            extras::save_payload_tx(conn, chat_jid, &ui_msg.id, payload)?;
                        }
                        let kept = web_msg
                            .keep_in_chat
                            .as_option()
                            .and_then(|keep| keep.keep_type)
                            == Some(wa::KeepType::KEEP_FOR_ALL);
                        if kept {
                            message_limits::keep_tx(conn, chat_jid, &ui_msg.id)?;
                        }
                        for reaction in &web_msg.reactions {
                            if let Some(emoji) = reaction.text.as_deref() {
                                let reactor = reaction
                                    .key
                                    .as_option()
                                    .and_then(|k| {
                                        k.participant
                                            .as_deref()
                                            .or(k.remote_jid.as_deref())
                                    })
                                    .unwrap_or("unknown");
                                let from_me = reaction
                                    .key
                                    .as_option()
                                    .and_then(|k| k.from_me)
                                    .unwrap_or(false);
                                let ts = reaction.sender_timestamp_ms.unwrap_or(ui_msg.timestamp);
                                upsert_reaction_tx(
                                    conn,
                                    chat_jid,
                                    ui_msg.id.as_ref(),
                                    reactor,
                                    emoji,
                                    from_me,
                                    ts,
                                )?;
                            }
                        }
                        if newest
                            .as_ref()
                            .is_none_or(|(ts, _, _, _, _)| ui_msg.timestamp >= *ts)
                        {
                            let (preview, badge) = preview_and_badge_for(&ui_msg.content);
                            newest = Some((
                                ui_msg.timestamp,
                                preview,
                                ui_msg.from_me,
                                ui_msg.receipt,
                                badge,
                            ));
                        }
                        ingested += 1;
                    }
                    ExtractedProtoAction::Edit {
                        chat_id,
                        target_id,
                        new_text,
                    } => {
                        edit_message_tx(conn, chat_id.as_str(), target_id.as_ref(), &new_text)?;
                    }
                    ExtractedProtoAction::Revoke { chat_id, target_id } => {
                        revoke_message_tx(conn, chat_id.as_str(), target_id.as_ref())?;
                    }
                    ExtractedProtoAction::Reaction {
                        chat_id,
                        target_id,
                        sender_jid,
                        emoji,
                        from_me,
                        timestamp,
                    } => {
                        upsert_reaction_tx(
                            conn,
                            chat_id.as_str(),
                            target_id.as_ref(),
                            sender_jid.as_ref(),
                            &emoji,
                            from_me,
                            timestamp,
                        )?;
                    }
                    ExtractedProtoAction::Ignore => {}
                }
            }

            let newest_ts = newest.as_ref().map_or(conv_ts, |(ts, ..)| conv_ts.max(*ts));
            if let Some((ts, preview, from_me, receipt, badge)) = newest {
                sql_query(
                    "UPDATE chats SET
                        last_message_preview = CASE WHEN ?2 >= last_message_ts THEN ?3 ELSE last_message_preview END,
                        last_message_from_me = CASE WHEN ?2 >= last_message_ts THEN ?4 ELSE last_message_from_me END,
                        last_message_receipt = CASE WHEN ?2 >= last_message_ts THEN ?5 ELSE last_message_receipt END,
                        last_message_media_tag = CASE WHEN ?2 >= last_message_ts THEN ?6 ELSE last_message_media_tag END,
                        last_message_ts = MAX(last_message_ts, ?2)
                     WHERE jid = ?1",
                )
                .bind::<Text, _>(chat_jid)
                .bind::<BigInt, _>(ts)
                .bind::<Text, _>(&preview)
                .bind::<Integer, _>(i32::from(from_me))
                .bind::<Nullable<Text>, _>(Some(receipt_to_str(receipt)))
                .bind::<Nullable<Text>, _>(badge.map(media_badge_to_str))
                .execute(conn)?;
            }

            if let (HistoryScope::Snapshot, Some(archived)) = (scope, conv.archived) {
                archive_setting::apply_history_archive_tx(conn, chat_jid, archived, newest_ts)?;
            } else {
                archive_setting::project_archive_intent_tx(conn, chat_jid, true)?;
            }

            Ok(())
        })
        .map_err(|e| crate::model::AppError::Database(format!("ingest conversation tx: {e}")))?;

        Ok(ingested)
    }

    pub fn query_chats(
        &self,
        filter: ChatFilter,
        search: &str,
        include_archived: bool,
        limit: usize,
        offset: usize,
    ) -> Result<ChatsPage, crate::model::AppError> {
        let mut conn = self.conn()?;
        let effective_limit = if limit == 0 { CHAT_PAGE_SIZE } else { limit } as i64;
        let effective_offset = offset as i64;
        let trimmed = search.trim();
        let search_pattern = if trimmed.is_empty() {
            "%".to_string()
        } else {
            format!("%{}%", escape_like(trimmed))
        };

        let archived_flag = i32::from(include_archived);
        let filter_clause = match filter {
            ChatFilter::All => "",
            ChatFilter::Unread => " AND unread_count > 0",
            ChatFilter::Favorites => " AND is_favorite = 1",
            ChatFilter::Groups => " AND is_group = 1",
        };

        let query_str = format!(
            "SELECT jid, title, is_group, is_archived, is_pinned, is_muted, mute_until_ts,
                    is_favorite, is_locked, is_blocked, unread_count, last_message_preview,
                    last_message_ts, last_message_from_me, last_message_receipt,
                    last_message_media_tag, about_or_description, ephemeral_secs,
                    avatar_path, avatar_id
             FROM chats
             WHERE is_archived = ?1
               AND (title LIKE ?2 ESCAPE '\\' OR jid LIKE ?2 ESCAPE '\\' OR last_message_preview LIKE ?2 ESCAPE '\\'
                    OR jid IN (SELECT lid_jid FROM lid_numbers WHERE pn_jid LIKE ?2 ESCAPE '\\'))
               {filter_clause}
             ORDER BY is_pinned DESC, last_message_ts DESC, jid ASC
             LIMIT ?3 OFFSET ?4"
        );

        let rows: Vec<ChatRow> = sql_query(&query_str)
            .bind::<Integer, _>(archived_flag)
            .bind::<Text, _>(&search_pattern)
            .bind::<BigInt, _>(effective_limit)
            .bind::<BigInt, _>(effective_offset)
            .load(&mut conn)
            .map_err(|e| crate::model::AppError::Database(format!("query_chats: {e}")))?;

        let archived_count: i64 =
            sql_query("SELECT COUNT(*) AS val FROM chats WHERE is_archived = 1")
                .get_result::<CountRow>(&mut conn)
                .map_err(|e| crate::model::AppError::Database(format!("archived_count: {e}")))?
                .val;

        let total_unread: i64 = sql_query(
            "SELECT COUNT(*) AS val FROM chats WHERE is_archived = 0 AND unread_count > 0",
        )
        .get_result::<CountRow>(&mut conn)
        .map_err(|e| crate::model::AppError::Database(format!("total_unread: {e}")))?
        .val;

        let chats = rows
            .into_iter()
            .map(|row| summarize_tx(&mut conn, row))
            .collect::<QueryResult<Vec<_>>>()
            .map_err(|e| crate::model::AppError::Database(format!("query_chats identity: {e}")))?;

        let active_pinned_chat_ids = match Self::query_active_pinned_chat_ids(&mut conn) {
            Ok(ids) => Some(ids),
            Err(err) => {
                log::warn!("could not read active chat pins: {err}");
                None
            }
        };
        Ok(ChatsPage {
            chats,
            archived_count: archived_count.max(0) as u32,
            total_unread: total_unread.max(0) as u32,
            active_pinned_chat_ids,
        })
    }

    fn query_active_pinned_chat_ids(conn: &mut SqliteConnection) -> QueryResult<Vec<ChatId>> {
        // Keep the quota independent of search, folder, filter and page offset.
        sql_query(
            "SELECT jid AS val FROM chats
             WHERE is_archived = 0 AND is_pinned != 0 AND jid NOT LIKE '%@newsletter'
             ORDER BY jid",
        )
        .load::<TextRow>(conn)
        .map(|rows| rows.into_iter().map(|row| ChatId::from(row.val)).collect())
    }

    pub(crate) fn active_pinned_chat_ids(&self) -> Result<Vec<ChatId>, crate::model::AppError> {
        let mut conn = self.conn()?;
        Self::query_active_pinned_chat_ids(&mut conn)
            .map_err(|err| crate::model::AppError::Database(format!("active chat pins: {err}")))
    }

    pub(crate) fn chat_pin_reply_facts(
        &self,
        chat_id: &ChatId,
    ) -> Result<(Vec<ChatId>, Option<bool>), crate::model::AppError> {
        let mut conn = self.conn()?;
        // Pair the persisted target and canonical pin facts in one read snapshot.
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            let ids = Self::query_active_pinned_chat_ids(conn)?;
            let pinned = sql_query("SELECT is_pinned AS val FROM chats WHERE jid = ?1")
                .bind::<Text, _>(chat_id.as_str())
                .get_result::<IntRow>(conn)
                .optional()?
                .map(|row| row.val != 0);
            Ok((ids, pinned))
        })
        .map_err(|err| crate::model::AppError::Database(format!("chat pin reply: {err}")))
    }

    /// Recheck against SQLite when the command reaches the actor. A phone may
    /// have changed the pin set since the UI checked its last snapshot.
    pub(crate) fn check_chat_pin_admission(
        &self,
        chat_id: &ChatId,
    ) -> Result<(), crate::model::AppError> {
        use crate::model::{
            ACTIVE_CHAT_PIN_LIMIT, AppError, CHAT_PIN_LIMIT_NOTICE, CHAT_PIN_SYNC_NOTICE,
        };

        let chat = self
            .get_chat_summary(chat_id)?
            .ok_or_else(|| AppError::Protocol(CHAT_PIN_SYNC_NOTICE.into()))?;
        if chat.in_active_chat_pin_scope()
            && !chat.is_pinned
            && self.active_pinned_chat_ids()?.len() >= ACTIVE_CHAT_PIN_LIMIT
        {
            return Err(AppError::Protocol(CHAT_PIN_LIMIT_NOTICE.into()));
        }
        Ok(())
    }

    pub fn get_chat_summary(
        &self,
        chat_id: &ChatId,
    ) -> Result<Option<ChatSummary>, crate::model::AppError> {
        let mut conn = self.conn()?;
        let row = sql_query(
            "SELECT jid, title, is_group, is_archived, is_pinned, is_muted, mute_until_ts,
                    is_favorite, is_locked, is_blocked, unread_count, last_message_preview,
                    last_message_ts, last_message_from_me, last_message_receipt,
                    last_message_media_tag, about_or_description, ephemeral_secs,
                    avatar_path, avatar_id
             FROM chats WHERE jid = ?1",
        )
        .bind::<Text, _>(chat_id.as_str())
        .get_result::<ChatRow>(&mut conn)
        .optional()
        .map_err(|e| crate::model::AppError::Database(format!("get_chat_summary: {e}")))?;
        row.map(|row| summarize_tx(&mut conn, row))
            .transpose()
            .map_err(|e| crate::model::AppError::Database(format!("chat identity: {e}")))
    }

    pub fn query_messages(
        &self,
        chat_id: &ChatId,
        before_ts: Option<i64>,
        limit: usize,
    ) -> Result<(Vec<UiMessage>, bool), crate::model::AppError> {
        self.query_message_page(chat_id, before_ts, None, limit)
    }

    pub(super) fn query_messages_before(
        &self,
        chat_id: &ChatId,
        before: &MessagePageCursor,
        limit: usize,
    ) -> Result<(Vec<UiMessage>, bool), crate::model::AppError> {
        self.query_message_page(
            chat_id,
            Some(before.timestamp),
            Some(before.message_id.as_ref()),
            limit,
        )
    }

    fn query_message_page(
        &self,
        chat_id: &ChatId,
        before_ts: Option<i64>,
        before_id: Option<&str>,
        limit: usize,
    ) -> Result<(Vec<UiMessage>, bool), crate::model::AppError> {
        let mut conn = self.conn()?;
        let effective_limit = limit.max(1);
        let fetch_limit = (effective_limit + 1) as i64;

        let mut rows: Vec<MessageRow> =
            if let (Some(cursor_ts), Some(cursor_id)) = (before_ts, before_id) {
                // The ID breaks timestamp ties at the page cut, matching the composite index order.
                sql_query(
                    "SELECT chat_jid, id, sender_jid, sender_name, from_me, timestamp,
                        content_kind, body_text, content_json, receipt, is_edited,
                        is_starred, is_forwarded, quoted_json
                 FROM messages
                 WHERE chat_jid = ?1 AND (timestamp, id) < (?2, ?3)
                 ORDER BY timestamp DESC, id DESC
                 LIMIT ?4",
                )
                .bind::<Text, _>(chat_id.as_str())
                .bind::<BigInt, _>(cursor_ts)
                .bind::<Text, _>(cursor_id)
                .bind::<BigInt, _>(fetch_limit)
                .load(&mut conn)
            } else if let Some(cursor_ts) = before_ts {
                sql_query(
                    "SELECT chat_jid, id, sender_jid, sender_name, from_me, timestamp,
                        content_kind, body_text, content_json, receipt, is_edited,
                        is_starred, is_forwarded, quoted_json
                 FROM messages
                 WHERE chat_jid = ?1 AND timestamp < ?2
                 ORDER BY timestamp DESC, id DESC
                 LIMIT ?3",
                )
                .bind::<Text, _>(chat_id.as_str())
                .bind::<BigInt, _>(cursor_ts)
                .bind::<BigInt, _>(fetch_limit)
                .load(&mut conn)
            } else {
                sql_query(
                    "SELECT chat_jid, id, sender_jid, sender_name, from_me, timestamp,
                        content_kind, body_text, content_json, receipt, is_edited,
                        is_starred, is_forwarded, quoted_json
                 FROM messages
                 WHERE chat_jid = ?1
                 ORDER BY timestamp DESC, id DESC
                 LIMIT ?2",
                )
                .bind::<Text, _>(chat_id.as_str())
                .bind::<BigInt, _>(fetch_limit)
                .load(&mut conn)
            }
            .map_err(|e| crate::model::AppError::Database(format!("query_messages: {e}")))?;

        let has_more = rows.len() > effective_limit;
        if has_more {
            rows.truncate(effective_limit);
        }
        rows.reverse();

        let reactions_map = load_reactions_for_chat(&mut conn, chat_id.as_str())?;
        let messages = rows
            .into_iter()
            .map(|row| {
                identity::label_group_sender_tx(&mut conn, row_to_ui_message(row, &reactions_map))
            })
            .collect::<QueryResult<Vec<_>>>()
            .map_err(|e| crate::model::AppError::Database(format!("label senders: {e}")))?;
        Ok((messages, has_more))
    }

    pub fn search_messages_in_chat(
        &self,
        chat_id: &ChatId,
        query: &str,
        limit: usize,
    ) -> Result<Vec<UiMessage>, crate::model::AppError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let mut conn = self.conn()?;
        let pattern = format!("%{}%", escape_like(trimmed));
        let rows: Vec<MessageRow> = sql_query(
            "SELECT chat_jid, id, sender_jid, sender_name, from_me, timestamp,
                    content_kind, body_text, content_json, receipt, is_edited,
                    is_starred, is_forwarded, quoted_json
             FROM messages
             WHERE chat_jid = ?1 AND body_text LIKE ?2 ESCAPE '\\'
             ORDER BY timestamp DESC, id DESC
             LIMIT ?3",
        )
        .bind::<Text, _>(chat_id.as_str())
        .bind::<Text, _>(&pattern)
        .bind::<BigInt, _>(limit.max(1) as i64)
        .load(&mut conn)
        .map_err(|e| crate::model::AppError::Database(format!("search_messages_in_chat: {e}")))?;

        let reactions_map = load_reactions_for_chat(&mut conn, chat_id.as_str())?;
        Ok(rows
            .into_iter()
            .map(|row| row_to_ui_message(row, &reactions_map))
            .collect())
    }

    pub fn query_starred_messages(
        &self,
    ) -> Result<Vec<StarredMessageItem>, crate::model::AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<StarredJoinRow> = sql_query(
            "SELECT m.chat_jid, COALESCE(c.title, m.chat_jid) AS chat_title,
                    m.id, m.sender_jid, m.sender_name, m.from_me, m.timestamp,
                    m.content_kind, m.body_text, m.content_json, m.receipt,
                    m.is_edited, m.is_starred, m.is_forwarded, m.quoted_json
             FROM messages m
             LEFT JOIN chats c ON c.jid = m.chat_jid
             WHERE m.is_starred = 1
             ORDER BY m.timestamp DESC, m.id DESC
             LIMIT 200",
        )
        .load(&mut conn)
        .map_err(|e| crate::model::AppError::Database(format!("query_starred_messages: {e}")))?;

        let mut reaction_cache: HashMap<String, HashMap<String, Vec<ReactionSummary>>> =
            HashMap::new();
        let mut items = Vec::with_capacity(rows.len());
        for row in rows {
            let reactions_for_chat = match reaction_cache.get(&row.chat_jid) {
                Some(map) => map,
                None => {
                    let loaded = load_reactions_for_chat(&mut conn, &row.chat_jid)?;
                    reaction_cache.entry(row.chat_jid.clone()).or_insert(loaded)
                }
            };
            let chat_id = ChatId::new(row.chat_jid.clone());
            let chat_title: Arc<str> = Arc::from(row.chat_title);
            let msg_row = MessageRow {
                chat_jid: row.chat_jid,
                id: row.id,
                sender_jid: row.sender_jid,
                sender_name: row.sender_name,
                from_me: row.from_me,
                timestamp: row.timestamp,
                content_kind: row.content_kind,
                body_text: row.body_text,
                content_json: row.content_json,
                receipt: row.receipt,
                is_edited: row.is_edited,
                is_starred: row.is_starred,
                is_forwarded: row.is_forwarded,
                quoted_json: row.quoted_json,
            };
            items.push(StarredMessageItem {
                chat_id,
                chat_title,
                message: row_to_ui_message(msg_row, reactions_for_chat),
            });
        }
        Ok(items)
    }

    pub fn upsert_message(
        &self,
        msg: &UiMessage,
        increment_unread: bool,
    ) -> Result<ChatSummary, crate::model::AppError> {
        self.upsert_message_with_cached_media(msg, increment_unread, None)
            .map(|(summary, _)| summary)
    }

    pub fn upsert_sent_message(
        &self,
        msg: &UiMessage,
    ) -> Result<ChatSummary, crate::model::AppError> {
        self.store_message(msg, false, true, None)
            .map(|(summary, _)| summary)
    }

    pub(super) fn upsert_message_with_cached_media(
        &self,
        msg: &UiMessage,
        increment_unread: bool,
        payload: Option<&wa::Message>,
    ) -> Result<(ChatSummary, Option<MediaAttachment>), crate::model::AppError> {
        self.store_message(msg, increment_unread, false, payload)
    }

    fn store_message(
        &self,
        msg: &UiMessage,
        increment_unread: bool,
        sent_here: bool,
        payload: Option<&wa::Message>,
    ) -> Result<(ChatSummary, Option<MediaAttachment>), crate::model::AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            let already_stored = message_exists_tx(conn, &msg.chat_id, &msg.id)?;
            let preserved_media = upsert_message_row_tx(conn, msg, payload)?;

            let chat_jid = msg.chat_id.as_str();
            let is_group = msg.chat_id.is_group();
            let sender_name = (!is_group && !msg.from_me && !msg.sender_name.is_empty())
                .then(|| msg.sender_name.to_string());
            let peer = peer_tx(conn, chat_jid)?;
            let default_title = peer
                .title()
                .map(ToOwned::to_owned)
                .or(sender_name)
                .unwrap_or_else(|| fallback_display_name(chat_jid));
            let (preview, badge) = preview_and_badge_for(&msg.content);
            let unread_delta = i32::from(increment_unread && !msg.from_me && !already_stored);

            sql_query(
                "INSERT INTO chats (
                    jid, title, is_group, unread_count, last_message_preview,
                    last_message_ts, last_message_from_me, last_message_receipt,
                    last_message_media_tag
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(jid) DO UPDATE SET
                    title = CASE WHEN chats.title = '' OR chats.title = chats.jid THEN excluded.title ELSE chats.title END,
                    unread_count = chats.unread_count + ?4,
                    last_message_preview = CASE WHEN excluded.last_message_ts >= chats.last_message_ts THEN excluded.last_message_preview ELSE chats.last_message_preview END,
                    last_message_from_me = CASE WHEN excluded.last_message_ts >= chats.last_message_ts THEN excluded.last_message_from_me ELSE chats.last_message_from_me END,
                    last_message_receipt = CASE WHEN excluded.last_message_ts >= chats.last_message_ts THEN excluded.last_message_receipt ELSE chats.last_message_receipt END,
                    last_message_media_tag = CASE WHEN excluded.last_message_ts >= chats.last_message_ts THEN excluded.last_message_media_tag ELSE chats.last_message_media_tag END,
                    last_message_ts = MAX(chats.last_message_ts, excluded.last_message_ts)",
            )
            .bind::<Text, _>(chat_jid)
            .bind::<Text, _>(&default_title)
            .bind::<Integer, _>(i32::from(is_group))
            .bind::<Integer, _>(unread_delta)
            .bind::<Text, _>(&preview)
            .bind::<BigInt, _>(msg.timestamp)
            .bind::<Integer, _>(i32::from(msg.from_me))
            .bind::<Nullable<Text>, _>(Some(receipt_to_str(msg.receipt)))
            .bind::<Nullable<Text>, _>(badge.map(media_badge_to_str))
            .execute(conn)?;
            archive_setting::project_archive_intent_tx(conn, chat_jid, true)?;
            let confirmed = !msg.from_me || !matches!(msg.receipt, ReceiptStatus::Pending | ReceiptStatus::Failed);
            if confirmed && (!already_stored || msg.from_me) {
                archive_setting::unarchive_for_new_message_tx(conn, chat_jid, msg.timestamp)?;
            }

            if sent_here {
                message_limits::note_sent_tx(conn, chat_jid, &msg.id)?;
            }
            if let Some(payload) = payload {
                extras::save_payload_tx(conn, chat_jid, &msg.id, payload)?;
            }

            let row: ChatRow = sql_query(
                "SELECT jid, title, is_group, is_archived, is_pinned, is_muted, mute_until_ts,
                        is_favorite, is_locked, is_blocked, unread_count, last_message_preview,
                        last_message_ts, last_message_from_me, last_message_receipt,
                        last_message_media_tag, about_or_description, ephemeral_secs,
                        avatar_path, avatar_id
                 FROM chats WHERE jid = ?1",
            )
            .bind::<Text, _>(chat_jid)
            .get_result(conn)?;
            Ok((summarize_tx(conn, row)?, preserved_media))
        })
        .map_err(|e| crate::model::AppError::Database(format!("upsert_message: {e}")))
    }

    pub fn confirm_sent_message(
        &self,
        chat_id: &ChatId,
        temp_id: &str,
        server_id: &str,
        receipt: ReceiptStatus,
    ) -> Result<(), crate::model::AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            sql_query(
                "UPDATE messages SET id = ?3, receipt = ?4
                 WHERE chat_jid = ?1 AND id = ?2",
            )
            .bind::<Text, _>(chat_id.as_str())
            .bind::<Text, _>(temp_id)
            .bind::<Text, _>(server_id)
            .bind::<Text, _>(receipt_to_str(receipt))
            .execute(conn)?;

            sql_query(
                "UPDATE reactions SET message_id = ?3
                 WHERE chat_jid = ?1 AND message_id = ?2",
            )
            .bind::<Text, _>(chat_id.as_str())
            .bind::<Text, _>(temp_id)
            .bind::<Text, _>(server_id)
            .execute(conn)?;

            sql_query(
                "UPDATE chats SET last_message_receipt = ?2
                 WHERE jid = ?1 AND last_message_from_me = 1",
            )
            .bind::<Text, _>(chat_id.as_str())
            .bind::<Text, _>(receipt_to_str(receipt))
            .execute(conn)?;
            message_limits::rename_tx(conn, chat_id.as_str(), temp_id, server_id)?;
            Ok(())
        })
        .map_err(|e| crate::model::AppError::Database(format!("confirm_sent_message: {e}")))
    }

    pub fn edit_message(
        &self,
        chat_id: &ChatId,
        message_id: &str,
        new_text: &str,
    ) -> Result<bool, crate::model::AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            edit_message_tx(conn, chat_id.as_str(), message_id, new_text)
        })
        .map_err(|e| crate::model::AppError::Database(format!("edit_message: {e}")))
    }

    pub fn revoke_message(
        &self,
        chat_id: &ChatId,
        message_id: &str,
    ) -> Result<bool, crate::model::AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            revoke_message_tx(conn, chat_id.as_str(), message_id)
        })
        .map_err(|e| crate::model::AppError::Database(format!("revoke_message: {e}")))
    }

    pub fn delete_message(
        &self,
        chat_id: &ChatId,
        message_id: &str,
    ) -> Result<bool, crate::model::AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            sql_query("DELETE FROM reactions WHERE chat_jid = ?1 AND message_id = ?2")
                .bind::<Text, _>(chat_id.as_str())
                .bind::<Text, _>(message_id)
                .execute(conn)?;
            let affected = sql_query("DELETE FROM messages WHERE chat_jid = ?1 AND id = ?2")
                .bind::<Text, _>(chat_id.as_str())
                .bind::<Text, _>(message_id)
                .execute(conn)?;
            if affected > 0 {
                refresh_chat_last_message_tx(conn, chat_id.as_str())?;
            }
            Ok(affected > 0)
        })
        .map_err(|e| crate::model::AppError::Database(format!("delete_message: {e}")))
    }

    pub fn update_receipt(
        &self,
        chat_id: &ChatId,
        message_id: &str,
        receipt: ReceiptStatus,
    ) -> Result<bool, crate::model::AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            let current: Option<TextRow> = sql_query(
                "SELECT receipt AS val FROM messages WHERE chat_jid = ?1 AND id = ?2",
            )
            .bind::<Text, _>(chat_id.as_str())
            .bind::<Text, _>(message_id)
            .get_result(conn)
            .optional()?;

            let Some(current) = current else {
                return Ok(false);
            };
            let current_status = receipt_from_str(&current.val).unwrap_or(ReceiptStatus::Pending);
            if !should_upgrade_receipt(current_status, receipt) {
                return Ok(false);
            }

            sql_query("UPDATE messages SET receipt = ?3 WHERE chat_jid = ?1 AND id = ?2")
                .bind::<Text, _>(chat_id.as_str())
                .bind::<Text, _>(message_id)
                .bind::<Text, _>(receipt_to_str(receipt))
                .execute(conn)?;

            let latest_id: Option<TextRow> = sql_query(
                "SELECT id AS val FROM messages WHERE chat_jid = ?1 ORDER BY timestamp DESC, id DESC LIMIT 1",
            )
            .bind::<Text, _>(chat_id.as_str())
            .get_result(conn)
            .optional()?;
            if latest_id.is_some_and(|r| r.val == message_id) {
                sql_query("UPDATE chats SET last_message_receipt = ?2 WHERE jid = ?1")
                    .bind::<Text, _>(chat_id.as_str())
                    .bind::<Text, _>(receipt_to_str(receipt))
                    .execute(conn)?;
            }
            Ok(true)
        })
        .map_err(|e| crate::model::AppError::Database(format!("update_receipt: {e}")))
    }

    pub fn set_message_starred(
        &self,
        chat_id: &ChatId,
        message_id: &str,
        starred: bool,
    ) -> Result<bool, crate::model::AppError> {
        let mut conn = self.conn()?;
        let affected =
            sql_query("UPDATE messages SET is_starred = ?3 WHERE chat_jid = ?1 AND id = ?2")
                .bind::<Text, _>(chat_id.as_str())
                .bind::<Text, _>(message_id)
                .bind::<Integer, _>(i32::from(starred))
                .execute(&mut conn)
                .map_err(|e| {
                    crate::model::AppError::Database(format!("set_message_starred: {e}"))
                })?;
        Ok(affected > 0)
    }

    pub fn upsert_reaction(
        &self,
        chat_id: &ChatId,
        message_id: &str,
        sender_jid: &str,
        emoji: &str,
        from_me: bool,
        timestamp: i64,
    ) -> Result<Vec<ReactionSummary>, crate::model::AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            upsert_reaction_tx(
                conn,
                chat_id.as_str(),
                message_id,
                sender_jid,
                emoji,
                from_me,
                timestamp,
            )?;
            load_reactions_for_message_tx(conn, chat_id.as_str(), message_id)
        })
        .map_err(|e| crate::model::AppError::Database(format!("upsert_reaction: {e}")))
    }

    #[cfg(test)]
    pub fn update_chat_archive(
        &self,
        jid: &ChatId,
        archived: bool,
        range_end: Option<i64>,
    ) -> Result<(), crate::model::AppError> {
        self.update_chat_archive_at(
            jid,
            archived,
            range_end,
            ArchiveRevision::synced(wacore::time::now_millis(), false),
        )
    }

    pub fn update_chat_archive_at(
        &self,
        jid: &ChatId,
        archived: bool,
        range_end: Option<i64>,
        revision: ArchiveRevision,
    ) -> Result<(), crate::model::AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            archive_setting::record_archive_intent_tx(
                conn,
                jid.as_str(),
                archived,
                range_end,
                revision,
            )?;
            archive_setting::project_archive_intent_tx(conn, jid.as_str(), false)
        })
        .map_err(|e| crate::model::AppError::Database(format!("archive intent: {e}")))
    }

    pub fn update_chat_pin(
        &self,
        chat_id: &ChatId,
        pinned: bool,
    ) -> Result<(), crate::model::AppError> {
        let mut conn = self.conn()?;
        sql_query("UPDATE chats SET is_pinned = ?2 WHERE jid = ?1")
            .bind::<Text, _>(chat_id.as_str())
            .bind::<Integer, _>(i32::from(pinned))
            .execute(&mut conn)
            .map_err(|e| crate::model::AppError::Database(format!("update_chat_pin: {e}")))?;
        Ok(())
    }

    pub fn update_chat_lock(
        &self,
        chat_id: &ChatId,
        locked: bool,
    ) -> Result<(), crate::model::AppError> {
        let mut conn = self.conn()?;
        sql_query("UPDATE chats SET is_locked = ?2 WHERE jid = ?1")
            .bind::<Text, _>(chat_id.as_str())
            .bind::<Integer, _>(i32::from(locked))
            .execute(&mut conn)
            .map_err(|e| crate::model::AppError::Database(format!("update_chat_lock: {e}")))?;
        Ok(())
    }

    pub fn update_chat_read(
        &self,
        chat_id: &ChatId,
        read: bool,
    ) -> Result<(), crate::model::AppError> {
        let mut conn = self.conn()?;
        if read {
            sql_query("UPDATE chats SET unread_count = 0 WHERE jid = ?1")
                .bind::<Text, _>(chat_id.as_str())
                .execute(&mut conn)
        } else {
            sql_query("UPDATE chats SET unread_count = MAX(unread_count, 1) WHERE jid = ?1")
                .bind::<Text, _>(chat_id.as_str())
                .execute(&mut conn)
        }
        .map_err(|e| crate::model::AppError::Database(format!("update_chat_read: {e}")))?;
        Ok(())
    }

    // Seed legacy cache rows only. A live confirmation needs a connection receipt.
    #[cfg(test)]
    pub fn update_chat_blocked(
        &self,
        chat_id: &ChatId,
        blocked: bool,
    ) -> Result<(), crate::model::AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            sql_query("UPDATE chats SET is_blocked = ?2 WHERE jid = ?1")
                .bind::<Text, _>(chat_id.as_str())
                .bind::<Integer, _>(i32::from(blocked))
                .execute(conn)?;
            sql_query(
                "INSERT INTO contacts (jid, is_blocked) VALUES (?1, ?2)
                 ON CONFLICT(jid) DO UPDATE SET is_blocked = excluded.is_blocked",
            )
            .bind::<Text, _>(chat_id.as_str())
            .bind::<Integer, _>(i32::from(blocked))
            .execute(conn)?;
            Ok(())
        })
        .map_err(|e| crate::model::AppError::Database(format!("update_chat_blocked: {e}")))
    }

    pub fn update_chat_favorite(
        &self,
        chat_id: &ChatId,
        favorite: bool,
    ) -> Result<(), crate::model::AppError> {
        let mut conn = self.conn()?;
        sql_query("UPDATE chats SET is_favorite = ?2 WHERE jid = ?1")
            .bind::<Text, _>(chat_id.as_str())
            .bind::<Integer, _>(i32::from(favorite))
            .execute(&mut conn)
            .map_err(|e| crate::model::AppError::Database(format!("update_chat_favorite: {e}")))?;
        Ok(())
    }

    pub fn replace_favorites(
        &self,
        favorite_jids: &[String],
    ) -> Result<(), crate::model::AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            sql_query("UPDATE chats SET is_favorite = 0 WHERE is_favorite = 1").execute(conn)?;
            sql_query("DELETE FROM favorites").execute(conn)?;
            for (position, jid) in favorite_jids.iter().enumerate() {
                sql_query("INSERT OR IGNORE INTO favorites (jid, position) VALUES (?1, ?2)")
                    .bind::<Text, _>(jid)
                    .bind::<BigInt, _>(position as i64)
                    .execute(conn)?;
                sql_query("UPDATE chats SET is_favorite = 1 WHERE jid = ?1")
                    .bind::<Text, _>(jid)
                    .execute(conn)?;
            }
            Ok(())
        })
        .map_err(|e| crate::model::AppError::Database(format!("replace_favorites: {e}")))
    }

    pub fn clear_chat(
        &self,
        chat_id: &ChatId,
        delete_starred: bool,
    ) -> Result<(), crate::model::AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            if delete_starred {
                sql_query("DELETE FROM reactions WHERE chat_jid = ?1")
                    .bind::<Text, _>(chat_id.as_str())
                    .execute(conn)?;
                sql_query("DELETE FROM messages WHERE chat_jid = ?1")
                    .bind::<Text, _>(chat_id.as_str())
                    .execute(conn)?;
            } else {
                sql_query(
                    "DELETE FROM reactions WHERE chat_jid = ?1
                     AND message_id IN (SELECT id FROM messages WHERE chat_jid = ?1 AND is_starred = 0)",
                )
                .bind::<Text, _>(chat_id.as_str())
                .execute(conn)?;
                sql_query("DELETE FROM messages WHERE chat_jid = ?1 AND is_starred = 0")
                    .bind::<Text, _>(chat_id.as_str())
                    .execute(conn)?;
            }
            refresh_chat_last_message_tx(conn, chat_id.as_str())?;
            sql_query("UPDATE chats SET unread_count = 0 WHERE jid = ?1")
                .bind::<Text, _>(chat_id.as_str())
                .execute(conn)?;
            Ok(())
        })
        .map_err(|e| crate::model::AppError::Database(format!("clear_chat: {e}")))
    }

    pub fn delete_chat(&self, chat_id: &ChatId) -> Result<(), crate::model::AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            sql_query("DELETE FROM reactions WHERE chat_jid = ?1")
                .bind::<Text, _>(chat_id.as_str())
                .execute(conn)?;
            sql_query("DELETE FROM messages WHERE chat_jid = ?1")
                .bind::<Text, _>(chat_id.as_str())
                .execute(conn)?;
            sql_query("DELETE FROM group_participants WHERE group_jid = ?1")
                .bind::<Text, _>(chat_id.as_str())
                .execute(conn)?;
            sql_query("DELETE FROM chats WHERE jid = ?1")
                .bind::<Text, _>(chat_id.as_str())
                .execute(conn)?;
            Ok(())
        })
        .map_err(|e| crate::model::AppError::Database(format!("delete_chat: {e}")))
    }

    pub fn upsert_contact(
        &self,
        jid: &str,
        full_name: Option<&str>,
        first_name: Option<&str>,
        push_name: Option<&str>,
    ) -> Result<(), crate::model::AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            let phone_display = phone_display_from_jid(jid);
            sql_query(
                "INSERT INTO contacts (jid, full_name, first_name, push_name, phone_display)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(jid) DO UPDATE SET
                    full_name = COALESCE(excluded.full_name, contacts.full_name),
                    first_name = COALESCE(excluded.first_name, contacts.first_name),
                    push_name = COALESCE(excluded.push_name, contacts.push_name),
                    phone_display = COALESCE(excluded.phone_display, contacts.phone_display)",
            )
            .bind::<Text, _>(jid)
            .bind::<Nullable<Text>, _>(full_name.filter(|s| !s.is_empty()))
            .bind::<Nullable<Text>, _>(first_name.filter(|s| !s.is_empty()))
            .bind::<Nullable<Text>, _>(push_name.filter(|s| !s.is_empty()))
            .bind::<Nullable<Text>, _>(phone_display.as_deref())
            .execute(conn)?;
            retitle_contact_chats_tx(conn, jid)
        })
        .map_err(|e| crate::model::AppError::Database(format!("upsert_contact: {e}")))
    }

    pub fn remove_contact(&self, jid: &str) -> Result<(), crate::model::AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            identity::forget_saved_name_tx(conn, jid)
        })
        .map_err(|e| crate::model::AppError::Database(format!("remove_contact: {e}")))
    }

    pub fn update_user_about(&self, jid: &str, about: &str) -> Result<(), crate::model::AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            sql_query(
                "INSERT INTO contacts (jid, about) VALUES (?1, ?2)
                 ON CONFLICT(jid) DO UPDATE SET about = excluded.about",
            )
            .bind::<Text, _>(jid)
            .bind::<Text, _>(about)
            .execute(conn)?;
            sql_query("UPDATE chats SET about_or_description = ?2 WHERE jid = ?1 AND is_group = 0")
                .bind::<Text, _>(jid)
                .bind::<Text, _>(about)
                .execute(conn)?;
            Ok(())
        })
        .map_err(|e| crate::model::AppError::Database(format!("update_user_about: {e}")))
    }

    pub fn update_chat_avatar(
        &self,
        chat_id: &ChatId,
        avatar_path: Option<&Path>,
        avatar_id: Option<&str>,
    ) -> Result<(), crate::model::AppError> {
        let mut conn = self.conn()?;
        let path_str = avatar_path.map(|p| p.to_string_lossy().into_owned());
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            sql_query("UPDATE chats SET avatar_path = ?2, avatar_id = ?3 WHERE jid = ?1")
                .bind::<Text, _>(chat_id.as_str())
                .bind::<Nullable<Text>, _>(path_str.as_deref())
                .bind::<Nullable<Text>, _>(avatar_id)
                .execute(conn)?;
            sql_query("UPDATE contacts SET avatar_path = ?2, avatar_id = ?3 WHERE jid = ?1")
                .bind::<Text, _>(chat_id.as_str())
                .bind::<Nullable<Text>, _>(path_str.as_deref())
                .bind::<Nullable<Text>, _>(avatar_id)
                .execute(conn)?;
            Ok(())
        })
        .map_err(|e| crate::model::AppError::Database(format!("update_chat_avatar: {e}")))
    }

    pub fn update_message_media_paths(
        &self,
        chat_id: &ChatId,
        message_id: &str,
        local_path: &Path,
        thumb_path: Option<&Path>,
    ) -> Result<bool, crate::model::AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            let row: Option<MessageRow> = sql_query(
                "SELECT chat_jid, id, sender_jid, sender_name, from_me, timestamp,
                        content_kind, body_text, content_json, receipt, is_edited,
                        is_starred, is_forwarded, quoted_json
                 FROM messages WHERE chat_jid = ?1 AND id = ?2",
            )
            .bind::<Text, _>(chat_id.as_str())
            .bind::<Text, _>(message_id)
            .get_result(conn)
            .optional()?;
            let Some(row) = row else {
                return Ok(false);
            };
            let mut content = decode_message_content(
                &row.content_kind,
                row.body_text.as_deref(),
                row.content_json.as_deref(),
            );
            if let MessageContent::Media {
                ref mut attachment, ..
            } = content
            {
                let Some(hash) = attachment.file_sha256.as_deref().filter(|h| h.len() == 32) else {
                    return Ok(false);
                };
                let stem = crate::backend::media_cache::attachment_stem(
                    chat_id,
                    message_id,
                    attachment.kind,
                    hash,
                );
                if local_path.file_stem().and_then(|s| s.to_str()) != Some(stem.as_str()) {
                    return Ok(false);
                }
                attachment.local_path = Some(local_path.to_path_buf());
                attachment.thumb_path = thumb_path.map(Path::to_path_buf);
                attachment.download_state = MediaDownloadState::Ready;
                let (kind, body, json) = encode_message_content(&content);
                sql_query(
                    "UPDATE messages SET content_kind = ?3, body_text = ?4, content_json = ?5
                     WHERE chat_jid = ?1 AND id = ?2",
                )
                .bind::<Text, _>(chat_id.as_str())
                .bind::<Text, _>(message_id)
                .bind::<Text, _>(kind)
                .bind::<Nullable<Text>, _>(body.as_deref())
                .bind::<Nullable<Text>, _>(json.as_deref())
                .execute(conn)?;
                return Ok(true);
            }
            Ok(false)
        })
        .map_err(|e| crate::model::AppError::Database(format!("update_message_media_paths: {e}")))
    }

    pub fn get_message_media_attachment(
        &self,
        chat_id: &ChatId,
        message_id: &str,
    ) -> Result<Option<MediaAttachment>, crate::model::AppError> {
        let mut conn = self.conn()?;
        let row: Option<MessageRow> = sql_query(
            "SELECT chat_jid, id, sender_jid, sender_name, from_me, timestamp,
                    content_kind, body_text, content_json, receipt, is_edited,
                    is_starred, is_forwarded, quoted_json
             FROM messages WHERE chat_jid = ?1 AND id = ?2",
        )
        .bind::<Text, _>(chat_id.as_str())
        .bind::<Text, _>(message_id)
        .get_result(&mut conn)
        .optional()
        .map_err(|e| crate::model::AppError::Database(format!("get_message_media: {e}")))?;

        Ok(row.and_then(|r| {
            match decode_message_content(
                &r.content_kind,
                r.body_text.as_deref(),
                r.content_json.as_deref(),
            ) {
                MessageContent::Media { attachment, .. } => Some(*attachment),
                _ => None,
            }
        }))
    }

    pub fn get_message_from_me(
        &self,
        chat_id: &ChatId,
        message_id: &str,
    ) -> Result<Option<bool>, crate::model::AppError> {
        let mut conn = self.conn()?;
        let row: Option<IntRow> =
            sql_query("SELECT from_me AS val FROM messages WHERE chat_jid = ?1 AND id = ?2")
                .bind::<Text, _>(chat_id.as_str())
                .bind::<Text, _>(message_id)
                .get_result(&mut conn)
                .optional()
                .map_err(|e| {
                    crate::model::AppError::Database(format!("get_message_from_me: {e}"))
                })?;
        Ok(row.map(|r| r.val != 0))
    }

    pub fn upsert_group_metadata(
        &self,
        chat_id: &ChatId,
        subject: Option<&str>,
        description: Option<&str>,
        ephemeral_secs: Option<u32>,
        participants: &[GroupParticipantInfo],
    ) -> Result<(), crate::model::AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            let title = subject
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| fallback_display_name(chat_id.as_str()));
            sql_query(
                "INSERT INTO chats (jid, title, is_group, about_or_description, ephemeral_secs)
                 VALUES (?1, ?2, 1, ?3, ?4)
                 ON CONFLICT(jid) DO UPDATE SET
                    title = CASE WHEN ?5 = 1 THEN excluded.title ELSE chats.title END,
                    is_group = 1,
                    about_or_description = COALESCE(excluded.about_or_description, chats.about_or_description),
                    ephemeral_secs = COALESCE(excluded.ephemeral_secs, chats.ephemeral_secs)",
            )
            .bind::<Text, _>(chat_id.as_str())
            .bind::<Text, _>(&title)
            .bind::<Nullable<Text>, _>(description)
            .bind::<Nullable<Integer>, _>(ephemeral_secs.map(|s| s as i32))
            .bind::<Integer, _>(i32::from(subject.is_some_and(|s| !s.is_empty())))
            .execute(conn)?;

            if !participants.is_empty() {
                sql_query("DELETE FROM group_participants WHERE group_jid = ?1")
                    .bind::<Text, _>(chat_id.as_str())
                    .execute(conn)?;
                for p in participants {
                    sql_query(
                        "INSERT INTO group_participants (
                            group_jid, participant_jid, display_name, phone_display,
                            is_admin, is_super_admin
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    )
                    .bind::<Text, _>(chat_id.as_str())
                    .bind::<Text, _>(p.jid.as_ref())
                    .bind::<Text, _>(p.display_name.as_ref())
                    .bind::<Nullable<Text>, _>(p.phone_display.as_deref())
                    .bind::<Integer, _>(i32::from(p.is_admin))
                    .bind::<Integer, _>(i32::from(p.is_super_admin))
                    .execute(conn)?;
                }
            }
            Ok(())
        })
        .map_err(|e| crate::model::AppError::Database(format!("upsert_group_metadata: {e}")))
    }

    pub fn load_chat_details(
        &self,
        chat_id: &ChatId,
    ) -> Result<Option<ChatDetails>, crate::model::AppError> {
        let mut conn = self.conn()?;
        let chat: Option<ChatRow> = sql_query(
            "SELECT jid, title, is_group, is_archived, is_pinned, is_muted, mute_until_ts,
                    is_favorite, is_locked, is_blocked, unread_count, last_message_preview,
                    last_message_ts, last_message_from_me, last_message_receipt,
                    last_message_media_tag, about_or_description, ephemeral_secs,
                    avatar_path, avatar_id
             FROM chats WHERE jid = ?1",
        )
        .bind::<Text, _>(chat_id.as_str())
        .get_result(&mut conn)
        .optional()
        .map_err(|e| crate::model::AppError::Database(format!("load_chat_details: {e}")))?;

        let Some(chat) = chat else {
            return Ok(None);
        };

        let contacts = contact_rows_tx(&mut conn, chat_id.as_str())
            .map_err(|e| crate::model::AppError::Database(format!("load contact info: {e}")))?;
        let peer = peer_tx(&mut conn, chat_id.as_str())
            .map_err(|e| crate::model::AppError::Database(format!("load contact identity: {e}")))?;

        let participant_rows: Vec<ParticipantRow> = if chat.is_group != 0 {
            sql_query(
                "SELECT participant_jid, display_name, phone_display, is_admin, is_super_admin
                 FROM group_participants
                 WHERE group_jid = ?1
                 ORDER BY is_super_admin DESC, is_admin DESC, display_name ASC",
            )
            .bind::<Text, _>(chat_id.as_str())
            .load(&mut conn)
            .map_err(|e| crate::model::AppError::Database(format!("load participants: {e}")))?
        } else {
            Vec::new()
        };

        let participants: Vec<GroupParticipantInfo> = participant_rows
            .into_iter()
            .map(|p| GroupParticipantInfo {
                avatar_color_idx: avatar_color_index_for(&p.participant_jid),
                jid: Arc::from(p.participant_jid),
                display_name: Arc::from(p.display_name),
                phone_display: p.phone_display,
                is_admin: p.is_admin != 0,
                is_super_admin: p.is_super_admin != 0,
            })
            .collect();

        let starred_count: i64 = sql_query(
            "SELECT COUNT(*) AS val FROM messages WHERE chat_jid = ?1 AND is_starred = 1",
        )
        .bind::<Text, _>(chat_id.as_str())
        .get_result::<CountRow>(&mut conn)
        .map_err(|e| crate::model::AppError::Database(format!("starred_count: {e}")))?
        .val;

        let shared_media_count: i64 = sql_query(
            "SELECT COUNT(*) AS val FROM messages WHERE chat_jid = ?1 AND content_kind = 'media'",
        )
        .bind::<Text, _>(chat_id.as_str())
        .get_result::<CountRow>(&mut conn)
        .map_err(|e| crate::model::AppError::Database(format!("shared_media_count: {e}")))?
        .val;

        let media_rows: Vec<MessageRow> = sql_query(
            "SELECT chat_jid, id, sender_jid, sender_name, from_me, timestamp,
                    content_kind, body_text, content_json, receipt, is_edited,
                    is_starred, is_forwarded, quoted_json
             FROM messages
             WHERE chat_jid = ?1 AND content_kind = 'media'
             ORDER BY timestamp DESC, id DESC
             LIMIT 12",
        )
        .bind::<Text, _>(chat_id.as_str())
        .load(&mut conn)
        .map_err(|e| crate::model::AppError::Database(format!("shared_media_thumbs: {e}")))?;

        let shared_media_thumbs: Vec<MediaThumbItem> = media_rows
            .into_iter()
            .filter_map(|row| {
                let MessageContent::Media {
                    attachment,
                    caption,
                } = decode_message_content(
                    &row.content_kind,
                    row.body_text.as_deref(),
                    row.content_json.as_deref(),
                )
                else {
                    return None;
                };
                let label = attachment
                    .file_name
                    .clone()
                    .or(caption)
                    .unwrap_or_else(|| media_kind_label(attachment.kind).to_string());
                Some(MediaThumbItem {
                    message_id: Arc::from(row.id),
                    thumb_path: attachment.thumb_path.or(attachment.local_path),
                    kind: attachment.kind,
                    label,
                })
            })
            .collect();

        let is_group = chat.is_group != 0;
        let subtitle = if is_group {
            format!("Group · {} participants", participants.len())
        } else {
            peer.phone.unwrap_or_default()
        };
        let title: Arc<str> = (!is_group)
            .then_some(peer.name)
            .flatten()
            .map_or_else(|| Arc::from(chat.title), Arc::from);
        let about_or_description = chat
            .about_or_description
            .or_else(|| contacts.iter().find_map(|c| c.about.clone()));
        let is_blocked = chat.is_blocked != 0 || contacts.iter().any(|c| c.is_blocked != 0);
        let can_change_settings = chat_settings::can_change_settings_tx(&mut conn, chat_id)
            .map_err(|e| crate::model::AppError::Database(format!("group access: {e}")))?;

        Ok(Some(ChatDetails {
            chat_id: ChatId::new(chat.jid),
            title,
            subtitle,
            about_or_description,
            is_group,
            is_blocked,
            is_muted: chat.is_muted != 0,
            is_archived: chat.is_archived != 0,
            is_pinned: chat.is_pinned != 0,
            ephemeral_secs: chat.ephemeral_secs.filter(|&v| v > 0).map(|v| v as u32),
            starred_count: starred_count.max(0) as u32,
            participants,
            shared_media_thumbs,
            shared_media_count: shared_media_count.max(0) as u32,
            can_change_settings,
        }))
    }

    pub fn upsert_channels(
        &self,
        channels: &[ChannelSummary],
    ) -> Result<(), crate::model::AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            for ch in channels {
                sql_query(
                    "INSERT INTO channels (
                        jid, name, description, subscribers, verified,
                        unread_count, last_post_preview, last_post_ts
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                     ON CONFLICT(jid) DO UPDATE SET
                        name = excluded.name,
                        description = excluded.description,
                        subscribers = excluded.subscribers,
                        verified = excluded.verified,
                        unread_count = excluded.unread_count,
                        last_post_preview = CASE WHEN excluded.last_post_ts >= channels.last_post_ts THEN excluded.last_post_preview ELSE channels.last_post_preview END,
                        last_post_ts = MAX(channels.last_post_ts, excluded.last_post_ts)",
                )
                .bind::<Text, _>(ch.id.as_str())
                .bind::<Text, _>(ch.name.as_ref())
                .bind::<Text, _>(&ch.description)
                .bind::<BigInt, _>(ch.subscribers as i64)
                .bind::<Integer, _>(i32::from(ch.verified))
                .bind::<Integer, _>(ch.unread_count as i32)
                .bind::<Text, _>(&ch.last_post_preview)
                .bind::<BigInt, _>(ch.last_post_ts)
                .execute(conn)?;
            }
            Ok(())
        })
        .map_err(|e| crate::model::AppError::Database(format!("upsert_channels: {e}")))
    }

    pub fn load_channels(&self) -> Result<Vec<ChannelSummary>, crate::model::AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<ChannelRow> = sql_query(
            "SELECT jid, name, description, subscribers, verified, unread_count,
                    last_post_preview, last_post_ts
             FROM channels
             ORDER BY last_post_ts DESC, name ASC",
        )
        .load(&mut conn)
        .map_err(|e| crate::model::AppError::Database(format!("load_channels: {e}")))?;

        Ok(rows
            .into_iter()
            .map(|r| ChannelSummary {
                avatar_color_idx: avatar_color_index_for(&r.jid),
                id: ChatId::new(r.jid),
                name: Arc::from(r.name),
                description: r.description,
                subscribers: r.subscribers.max(0) as u64,
                verified: r.verified != 0,
                unread_count: r.unread_count.max(0) as u32,
                last_post_preview: r.last_post_preview,
                last_post_ts: r.last_post_ts,
            })
            .collect())
    }

    pub fn upsert_communities(
        &self,
        communities: &[CommunitySummary],
    ) -> Result<(), crate::model::AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            for comm in communities {
                let subgroups_json =
                    serde_json::to_string(&comm.subgroups).unwrap_or_else(|_| "[]".to_string());
                sql_query(
                    "INSERT INTO communities (jid, name, description, subgroup_count, subgroups_json)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(jid) DO UPDATE SET
                        name = excluded.name,
                        description = excluded.description,
                        subgroup_count = excluded.subgroup_count,
                        subgroups_json = excluded.subgroups_json",
                )
                .bind::<Text, _>(comm.id.as_str())
                .bind::<Text, _>(comm.name.as_ref())
                .bind::<Text, _>(&comm.description)
                .bind::<Integer, _>(comm.subgroup_count as i32)
                .bind::<Text, _>(&subgroups_json)
                .execute(conn)?;
            }
            Ok(())
        })
        .map_err(|e| crate::model::AppError::Database(format!("upsert_communities: {e}")))
    }

    pub fn load_communities(&self) -> Result<Vec<CommunitySummary>, crate::model::AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<CommunityRow> = sql_query(
            "SELECT jid, name, description, subgroup_count, subgroups_json
             FROM communities
             ORDER BY name ASC",
        )
        .load(&mut conn)
        .map_err(|e| crate::model::AppError::Database(format!("load_communities: {e}")))?;

        Ok(rows
            .into_iter()
            .map(|r| {
                let subgroups: Vec<ChatSummary> =
                    serde_json::from_str(&r.subgroups_json).unwrap_or_default();
                CommunitySummary {
                    avatar_color_idx: avatar_color_index_for(&r.jid),
                    id: ChatId::new(r.jid),
                    name: Arc::from(r.name),
                    description: r.description,
                    subgroup_count: r.subgroup_count.max(0) as u32,
                    subgroups,
                }
            })
            .collect())
    }

    pub fn upsert_status(&self, status: &StatusItem) -> Result<(), crate::model::AppError> {
        let mut conn = self.conn()?;
        upsert_status_tx(&mut conn, status)
            .map(|_| ())
            .map_err(|e| crate::model::AppError::Database(format!("upsert_status: {e}")))
    }

    /// Only the author can delete a status. Returns whether one was removed.
    pub fn delete_status(
        &self,
        status_id: &str,
        author_jid: &str,
    ) -> Result<bool, crate::model::AppError> {
        let mut conn = self.conn()?;
        sql_query("DELETE FROM statuses WHERE id = ?1 AND author_jid = ?2")
            .bind::<Text, _>(status_id)
            .bind::<Text, _>(author_jid)
            .execute(&mut conn)
            .map(|removed| removed > 0)
            .map_err(|e| crate::model::AppError::Database(format!("delete_status: {e}")))
    }

    pub fn mark_status_seen(&self, status_id: &str) -> Result<(), crate::model::AppError> {
        let mut conn = self.conn()?;
        sql_query("UPDATE statuses SET seen = 1 WHERE id = ?1")
            .bind::<Text, _>(status_id)
            .execute(&mut conn)
            .map(|_| ())
            .map_err(|e| crate::model::AppError::Database(format!("mark_status_seen: {e}")))
    }

    pub fn load_statuses(&self, oldest: i64) -> Result<Vec<StatusItem>, crate::model::AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<StatusRow> = sql_query(
            "SELECT id, author_jid, author_name, timestamp, text_preview, bg_color_hex, seen, has_media
             FROM statuses
             WHERE timestamp >= ?1
             ORDER BY timestamp DESC
             LIMIT 100",
        )
        .bind::<BigInt, _>(oldest)
        .load(&mut conn)
        .map_err(|e| crate::model::AppError::Database(format!("load_statuses: {e}")))?;

        Ok(rows
            .into_iter()
            .map(|r| StatusItem {
                avatar_color_idx: avatar_color_index_for(&r.author_jid),
                id: Arc::from(r.id),
                author_jid: Arc::from(r.author_jid),
                author_name: Arc::from(r.author_name),
                timestamp: r.timestamp,
                text_preview: r.text_preview,
                bg_color_hex: r.bg_color_hex as u32,
                seen: r.seen != 0,
                has_media: r.has_media != 0,
            })
            .collect())
    }
}

fn upsert_contact_push_name_tx(
    conn: &mut SqliteConnection,
    jid: &str,
    push_name: &str,
) -> QueryResult<()> {
    sql_query(
        "INSERT INTO contacts (jid, push_name, phone_display)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(jid) DO UPDATE SET
            push_name = excluded.push_name,
            phone_display = COALESCE(contacts.phone_display, excluded.phone_display)",
    )
    .bind::<Text, _>(jid)
    .bind::<Text, _>(push_name)
    .bind::<Nullable<Text>, _>(phone_display_from_jid(jid))
    .execute(conn)?;
    retitle_contact_chats_tx(conn, jid)
}

fn upsert_status_tx(conn: &mut SqliteConnection, status: &StatusItem) -> QueryResult<usize> {
    sql_query(
        "INSERT INTO statuses (id, author_jid, author_name, timestamp, text_preview, bg_color_hex, seen, has_media)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(id) DO UPDATE SET
            has_media = excluded.has_media,
            author_name = excluded.author_name,
            text_preview = excluded.text_preview,
            bg_color_hex = excluded.bg_color_hex,
            seen = MAX(statuses.seen, excluded.seen)",
    )
    .bind::<Text, _>(status.id.as_ref())
    .bind::<Text, _>(status.author_jid.as_ref())
    .bind::<Text, _>(status.author_name.as_ref())
    .bind::<BigInt, _>(status.timestamp)
    .bind::<Text, _>(&status.text_preview)
    .bind::<BigInt, _>(i64::from(status.bg_color_hex))
    .bind::<Integer, _>(i32::from(status.seen))
    .bind::<Integer, _>(i32::from(status.has_media))
    .execute(conn)
}

fn message_exists_tx(
    conn: &mut SqliteConnection,
    chat_id: &ChatId,
    message_id: &str,
) -> QueryResult<bool> {
    sql_query("SELECT id AS val FROM messages WHERE chat_jid = ?1 AND id = ?2")
        .bind::<Text, _>(chat_id.as_str())
        .bind::<Text, _>(message_id)
        .get_result::<TextRow>(conn)
        .optional()
        .map(|row| row.is_some())
}

fn upsert_message_row_tx(
    conn: &mut SqliteConnection,
    msg: &UiMessage,
    payload: Option<&wa::Message>,
) -> QueryResult<Option<MediaAttachment>> {
    let preserved = if payload.is_some_and(|message| !message.is_view_once()) {
        preserve_cached_media_tx(conn, msg)?
    } else {
        None
    };
    let (content_kind, body_text, content_json) =
        encode_message_content(preserved.as_ref().unwrap_or(&msg.content));
    let quoted_json = msg
        .quoted
        .as_ref()
        .and_then(|q| serde_json::to_string(q).ok());

    sql_query(
        "INSERT INTO messages (
            chat_jid, id, sender_jid, sender_name, from_me, timestamp,
            content_kind, body_text, content_json, receipt, is_edited,
            is_starred, is_forwarded, quoted_json
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
         ON CONFLICT(chat_jid, id) DO UPDATE SET
            sender_name = CASE WHEN excluded.sender_name != '' THEN excluded.sender_name ELSE messages.sender_name END,
            content_kind = excluded.content_kind,
            body_text = excluded.body_text,
            content_json = excluded.content_json,
            is_edited = MAX(messages.is_edited, excluded.is_edited),
            is_starred = MAX(messages.is_starred, excluded.is_starred),
            quoted_json = COALESCE(excluded.quoted_json, messages.quoted_json)",
    )
    .bind::<Text, _>(msg.chat_id.as_str())
    .bind::<Text, _>(msg.id.as_ref())
    .bind::<Text, _>(msg.sender_jid.as_ref())
    .bind::<Text, _>(msg.sender_name.as_ref())
    .bind::<Integer, _>(i32::from(msg.from_me))
    .bind::<BigInt, _>(msg.timestamp)
    .bind::<Text, _>(content_kind)
    .bind::<Nullable<Text>, _>(body_text.as_deref())
    .bind::<Nullable<Text>, _>(content_json.as_deref())
    .bind::<Text, _>(receipt_to_str(msg.receipt))
    .bind::<Integer, _>(i32::from(msg.is_edited))
    .bind::<Integer, _>(i32::from(msg.is_starred))
    .bind::<Integer, _>(i32::from(msg.is_forwarded))
    .bind::<Nullable<Text>, _>(quoted_json.as_deref())
    .execute(conn)?;
    Ok(preserved.and_then(|content| match content {
        MessageContent::Media { attachment, .. } => Some(*attachment),
        _ => None,
    }))
}

fn preserve_cached_media_tx(
    conn: &mut SqliteConnection,
    msg: &UiMessage,
) -> QueryResult<Option<MessageContent>> {
    let MessageContent::Media {
        attachment,
        caption,
    } = &msg.content
    else {
        return Ok(None);
    };
    let Some(hash) = attachment
        .file_sha256
        .as_deref()
        .filter(|hash| hash.len() == 32)
    else {
        return Ok(None);
    };
    if attachment.local_path.is_some() {
        return Ok(None);
    }
    let row = sql_query(
        "SELECT COALESCE(content_json, '') AS val FROM messages
         WHERE chat_jid = ?1 AND id = ?2 AND content_kind = 'media'",
    )
    .bind::<Text, _>(msg.chat_id.as_str())
    .bind::<Text, _>(msg.id.as_ref())
    .get_result::<TextRow>(conn)
    .optional()?;
    let Some(MessageContent::Media {
        attachment: cached, ..
    }) = row.and_then(|row| serde_json::from_str::<MessageContent>(&row.val).ok())
    else {
        return Ok(None);
    };
    if cached.kind != attachment.kind
        || cached.file_sha256.as_deref() != Some(hash)
        || !cached.local_path.as_deref().is_some_and(Path::is_file)
        || cached.download_state != MediaDownloadState::Ready
    {
        return Ok(None);
    }
    let mut merged = attachment.clone();
    merged.local_path = cached.local_path;
    merged.thumb_path = cached.thumb_path;
    merged.download_state = MediaDownloadState::Ready;
    Ok(Some(MessageContent::Media {
        attachment: merged,
        caption: caption.clone(),
    }))
}

fn edit_message_tx(
    conn: &mut SqliteConnection,
    chat_jid: &str,
    message_id: &str,
    new_text: &str,
) -> QueryResult<bool> {
    let media = sql_query(
        "SELECT content_json AS val FROM messages
         WHERE chat_jid = ?1 AND id = ?2 AND content_kind = 'media' AND content_json IS NOT NULL",
    )
    .bind::<Text, _>(chat_jid)
    .bind::<Text, _>(message_id)
    .get_result::<TextRow>(conn)
    .optional()?;
    let (kind, body_text, content_json) =
        match media.and_then(|row| serde_json::from_str::<MessageContent>(&row.val).ok()) {
            Some(MessageContent::Media { attachment, .. }) => {
                encode_message_content(&MessageContent::Media {
                    attachment,
                    caption: (!new_text.is_empty()).then(|| new_text.to_string()),
                })
            }
            _ => encode_message_content(&MessageContent::Text(new_text.to_string())),
        };
    let affected = sql_query(
        "UPDATE messages SET content_kind = ?3, body_text = ?4, content_json = ?5, is_edited = 1
         WHERE chat_jid = ?1 AND id = ?2",
    )
    .bind::<Text, _>(chat_jid)
    .bind::<Text, _>(message_id)
    .bind::<Text, _>(kind)
    .bind::<Nullable<Text>, _>(body_text)
    .bind::<Nullable<Text>, _>(content_json)
    .execute(conn)?;
    if affected > 0 {
        refresh_chat_last_message_tx(conn, chat_jid)?;
    }
    Ok(affected > 0)
}

fn revoke_message_tx(
    conn: &mut SqliteConnection,
    chat_jid: &str,
    message_id: &str,
) -> QueryResult<bool> {
    let affected = sql_query(
        "UPDATE messages SET content_kind = 'revoked', body_text = NULL, content_json = NULL
         WHERE chat_jid = ?1 AND id = ?2",
    )
    .bind::<Text, _>(chat_jid)
    .bind::<Text, _>(message_id)
    .execute(conn)?;
    if affected > 0 {
        refresh_chat_last_message_tx(conn, chat_jid)?;
    }
    Ok(affected > 0)
}

fn upsert_reaction_tx(
    conn: &mut SqliteConnection,
    chat_jid: &str,
    message_id: &str,
    sender_jid: &str,
    emoji: &str,
    from_me: bool,
    timestamp: i64,
) -> QueryResult<usize> {
    if emoji.is_empty() {
        sql_query(
            "DELETE FROM reactions
             WHERE chat_jid = ?1 AND message_id = ?2 AND sender_jid = ?3",
        )
        .bind::<Text, _>(chat_jid)
        .bind::<Text, _>(message_id)
        .bind::<Text, _>(sender_jid)
        .execute(conn)
    } else {
        sql_query(
            "INSERT INTO reactions (chat_jid, message_id, sender_jid, emoji, from_me, timestamp)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(chat_jid, message_id, sender_jid) DO UPDATE SET
                emoji = excluded.emoji,
                from_me = excluded.from_me,
                timestamp = excluded.timestamp",
        )
        .bind::<Text, _>(chat_jid)
        .bind::<Text, _>(message_id)
        .bind::<Text, _>(sender_jid)
        .bind::<Text, _>(emoji)
        .bind::<Integer, _>(i32::from(from_me))
        .bind::<BigInt, _>(timestamp)
        .execute(conn)
    }
}

fn refresh_chat_last_message_tx(conn: &mut SqliteConnection, chat_jid: &str) -> QueryResult<()> {
    let latest: Option<MessageRow> = sql_query(
        "SELECT chat_jid, id, sender_jid, sender_name, from_me, timestamp,
                content_kind, body_text, content_json, receipt, is_edited,
                is_starred, is_forwarded, quoted_json
         FROM messages
         WHERE chat_jid = ?1
         ORDER BY timestamp DESC, id DESC
         LIMIT 1",
    )
    .bind::<Text, _>(chat_jid)
    .get_result(conn)
    .optional()?;

    match latest {
        Some(row) => {
            let content = decode_message_content(
                &row.content_kind,
                row.body_text.as_deref(),
                row.content_json.as_deref(),
            );
            let (preview, badge) = preview_and_badge_for(&content);
            sql_query(
                "UPDATE chats SET
                    last_message_preview = ?2,
                    last_message_ts = ?3,
                    last_message_from_me = ?4,
                    last_message_receipt = ?5,
                    last_message_media_tag = ?6
                 WHERE jid = ?1",
            )
            .bind::<Text, _>(chat_jid)
            .bind::<Text, _>(&preview)
            .bind::<BigInt, _>(row.timestamp)
            .bind::<Integer, _>(row.from_me)
            .bind::<Nullable<Text>, _>(Some(&row.receipt))
            .bind::<Nullable<Text>, _>(badge.map(media_badge_to_str))
            .execute(conn)?;
        }
        None => {
            sql_query(
                "UPDATE chats SET
                    last_message_preview = '',
                    last_message_from_me = 0,
                    last_message_receipt = NULL,
                    last_message_media_tag = NULL
                 WHERE jid = ?1",
            )
            .bind::<Text, _>(chat_jid)
            .execute(conn)?;
        }
    }
    Ok(())
}

fn load_reactions_for_chat(
    conn: &mut SqliteConnection,
    chat_jid: &str,
) -> Result<HashMap<String, Vec<ReactionSummary>>, crate::model::AppError> {
    let rows: Vec<ReactionRow> =
        sql_query("SELECT message_id, emoji, from_me FROM reactions WHERE chat_jid = ?1")
            .bind::<Text, _>(chat_jid)
            .load(conn)
            .map_err(|e| {
                crate::model::AppError::Database(format!("load_reactions_for_chat: {e}"))
            })?;

    let mut by_msg: HashMap<String, BTreeMap<String, (u32, bool)>> = HashMap::new();
    for row in rows {
        let entry = by_msg
            .entry(row.message_id)
            .or_default()
            .entry(row.emoji)
            .or_insert((0, false));
        entry.0 = entry.0.saturating_add(1);
        entry.1 |= row.from_me != 0;
    }

    Ok(by_msg
        .into_iter()
        .map(|(msg_id, counts)| {
            let mut summaries: Vec<ReactionSummary> = counts
                .into_iter()
                .map(|(emoji, (count, from_me))| ReactionSummary {
                    emoji,
                    count,
                    from_me,
                })
                .collect();
            summaries.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.emoji.cmp(&b.emoji)));
            (msg_id, summaries)
        })
        .collect())
}

fn load_reactions_for_message_tx(
    conn: &mut SqliteConnection,
    chat_jid: &str,
    message_id: &str,
) -> QueryResult<Vec<ReactionSummary>> {
    let rows: Vec<ReactionRow> = sql_query(
        "SELECT message_id, emoji, from_me FROM reactions
         WHERE chat_jid = ?1 AND message_id = ?2",
    )
    .bind::<Text, _>(chat_jid)
    .bind::<Text, _>(message_id)
    .load(conn)?;

    let mut counts: BTreeMap<String, (u32, bool)> = BTreeMap::new();
    for row in rows {
        let entry = counts.entry(row.emoji).or_insert((0, false));
        entry.0 = entry.0.saturating_add(1);
        entry.1 |= row.from_me != 0;
    }

    let mut summaries: Vec<ReactionSummary> = counts
        .into_iter()
        .map(|(emoji, (count, from_me))| ReactionSummary {
            emoji,
            count,
            from_me,
        })
        .collect();
    summaries.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.emoji.cmp(&b.emoji)));
    Ok(summaries)
}

fn row_to_ui_message(
    row: MessageRow,
    reactions_map: &HashMap<String, Vec<ReactionSummary>>,
) -> UiMessage {
    let reactions = reactions_map.get(&row.id).cloned().unwrap_or_default();
    let from_me = row.from_me != 0;
    let mut content = decode_message_content(
        &row.content_kind,
        row.body_text.as_deref(),
        row.content_json.as_deref(),
    );
    if from_me && let MessageContent::ReceivedEvent(card) = &mut content {
        card.schedule = None;
    }
    let quoted = row
        .quoted_json
        .as_deref()
        .and_then(|s| serde_json::from_str::<QuotedMessage>(s).ok());
    let sender_color_idx = avatar_color_index_for(&row.sender_jid);

    UiMessage {
        id: Arc::from(row.id),
        chat_id: ChatId::new(row.chat_jid),
        sender_jid: Arc::from(row.sender_jid),
        sender_name: Arc::from(row.sender_name),
        sender_color_idx,
        from_me,
        timestamp: row.timestamp,
        content,
        receipt: receipt_from_str(&row.receipt).unwrap_or(ReceiptStatus::Sent),
        is_edited: row.is_edited != 0,
        is_starred: row.is_starred != 0,
        is_forwarded: row.is_forwarded != 0,
        quoted,
        reactions,
    }
}

fn encode_message_content(
    content: &MessageContent,
) -> (&'static str, Option<String>, Option<String>) {
    match content {
        MessageContent::Text(text) => ("text", Some(text.clone()), None),
        MessageContent::Link { text, .. } => (
            "link",
            Some(text.clone()),
            serde_json::to_string(content).ok(),
        ),
        MessageContent::Media {
            attachment,
            caption,
        } => {
            let searchable = caption.clone().or_else(|| attachment.file_name.clone());
            let json = serde_json::to_string(content).ok();
            ("media", searchable, json)
        }
        MessageContent::Poll { question, .. } => {
            let json = serde_json::to_string(content).ok();
            ("poll", Some(question.clone()), json)
        }
        MessageContent::System(text) => ("system", Some(text.clone()), None),
        MessageContent::Revoked => ("revoked", None, None),
        MessageContent::Unsupported(label) => ("unsupported", Some(label.clone()), None),
        MessageContent::ReceivedEvent(card) => received_event_cache::encode(card),
        MessageContent::Withheld(reason) => {
            let json = serde_json::to_string(content).ok();
            ("withheld", Some(reason.label().to_string()), json)
        }
    }
}

fn decode_ordinary_cache_json(raw: &str) -> Option<MessageContent> {
    serde_json::from_str(raw)
        .ok()
        .filter(|content| !matches!(content, MessageContent::ReceivedEvent(_)))
}

fn decode_message_content(
    kind: &str,
    body_text: Option<&str>,
    content_json: Option<&str>,
) -> MessageContent {
    match kind {
        received_event_cache::KIND => received_event_cache::decode(body_text, content_json),
        "text" => MessageContent::Text(body_text.unwrap_or_default().to_string()),
        "link" => content_json
            .and_then(decode_ordinary_cache_json)
            .unwrap_or_else(|| MessageContent::Text(body_text.unwrap_or_default().to_string())),
        "media" | "poll" | "withheld" => content_json
            .and_then(decode_ordinary_cache_json)
            .unwrap_or_else(|| {
                MessageContent::Unsupported(body_text.unwrap_or("Attachment").to_string())
            }),
        "system" => MessageContent::System(body_text.unwrap_or_default().to_string()),
        "revoked" => MessageContent::Revoked,
        _ => MessageContent::Unsupported(body_text.unwrap_or("Unsupported message").to_string()),
    }
}

pub fn preview_and_badge_for(content: &MessageContent) -> (String, Option<MediaBadge>) {
    match content {
        MessageContent::Text(text) | MessageContent::Link { text, .. } => {
            (truncate_preview(text), None)
        }
        MessageContent::Media {
            attachment,
            caption,
        } => {
            let badge = match attachment.kind {
                MediaKind::Image => MediaBadge::Image,
                MediaKind::Video => MediaBadge::Video,
                MediaKind::Audio => MediaBadge::Audio,
                MediaKind::VoiceNote => MediaBadge::VoiceNote,
                MediaKind::Document => MediaBadge::Document,
                MediaKind::Sticker => MediaBadge::Sticker,
            };
            let label = caption
                .as_deref()
                .filter(|s| !s.is_empty())
                .or(attachment.file_name.as_deref())
                .unwrap_or_else(|| media_kind_label(attachment.kind));
            (truncate_preview(label), Some(badge))
        }
        MessageContent::Poll { question, .. } => {
            (truncate_preview(question), Some(MediaBadge::Poll))
        }
        MessageContent::System(text) => (truncate_preview(text), None),
        MessageContent::Revoked => (
            "This message was deleted".to_string(),
            Some(MediaBadge::Deleted),
        ),
        MessageContent::Unsupported(label) => (truncate_preview(label), None),
        MessageContent::ReceivedEvent(card) => (truncate_preview(&card.label), None),
        MessageContent::Withheld(reason) => (truncate_preview(reason.label()), reason.badge()),
    }
}

fn truncate_preview(text: &str) -> String {
    let single_line: String = text
        .chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .take(120)
        .collect();
    single_line.trim().to_string()
}

fn media_kind_label(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Image => "Photo",
        MediaKind::Video => "Video",
        MediaKind::Audio => "Audio",
        MediaKind::VoiceNote => "Voice message",
        MediaKind::Document => "Document",
        MediaKind::Sticker => "Sticker",
    }
}

fn receipt_to_str(status: ReceiptStatus) -> &'static str {
    match status {
        ReceiptStatus::Pending => "Pending",
        ReceiptStatus::Sent => "Sent",
        ReceiptStatus::Delivered => "Delivered",
        ReceiptStatus::Read => "Read",
        ReceiptStatus::Played => "Played",
        ReceiptStatus::Failed => "Failed",
    }
}

fn receipt_from_str(s: &str) -> Option<ReceiptStatus> {
    match s {
        "Pending" => Some(ReceiptStatus::Pending),
        "Sent" => Some(ReceiptStatus::Sent),
        "Delivered" => Some(ReceiptStatus::Delivered),
        "Read" => Some(ReceiptStatus::Read),
        "Played" => Some(ReceiptStatus::Played),
        "Failed" => Some(ReceiptStatus::Failed),
        _ => None,
    }
}

fn receipt_rank(status: ReceiptStatus) -> u8 {
    match status {
        ReceiptStatus::Failed => 0,
        ReceiptStatus::Pending => 1,
        ReceiptStatus::Sent => 2,
        ReceiptStatus::Delivered => 3,
        ReceiptStatus::Read => 4,
        ReceiptStatus::Played => 5,
    }
}

fn should_upgrade_receipt(current: ReceiptStatus, next: ReceiptStatus) -> bool {
    next == ReceiptStatus::Failed || receipt_rank(next) > receipt_rank(current)
}

fn media_badge_to_str(badge: MediaBadge) -> &'static str {
    match badge {
        MediaBadge::Image => "Image",
        MediaBadge::Video => "Video",
        MediaBadge::Audio => "Audio",
        MediaBadge::VoiceNote => "VoiceNote",
        MediaBadge::Document => "Document",
        MediaBadge::Sticker => "Sticker",
        MediaBadge::Poll => "Poll",
        MediaBadge::Location => "Location",
        MediaBadge::Contact => "Contact",
        MediaBadge::Deleted => "Deleted",
        MediaBadge::Passcode => "Passcode",
    }
}

fn media_badge_from_str(s: &str) -> Option<MediaBadge> {
    match s {
        "Image" => Some(MediaBadge::Image),
        "Video" => Some(MediaBadge::Video),
        "Audio" => Some(MediaBadge::Audio),
        "VoiceNote" => Some(MediaBadge::VoiceNote),
        "Document" => Some(MediaBadge::Document),
        "Sticker" => Some(MediaBadge::Sticker),
        "Poll" => Some(MediaBadge::Poll),
        "Location" => Some(MediaBadge::Location),
        "Contact" => Some(MediaBadge::Contact),
        "Deleted" => Some(MediaBadge::Deleted),
        "Passcode" => Some(MediaBadge::Passcode),
        _ => None,
    }
}

fn escape_like(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            other => out.push(other),
        }
    }
    out
}

pub fn fallback_display_name(jid: &str) -> String {
    if let Some(phone) = phone_display_from_jid(jid) {
        return phone;
    }
    jid.split('@').next().unwrap_or(jid).to_string()
}

pub fn phone_display_from_jid(jid: &str) -> Option<String> {
    let (user, server) = jid.split_once('@')?;
    if server != "s.whatsapp.net" && server != "c.us" {
        return None;
    }
    let digits = user.split(':').next().unwrap_or(user);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(crate::phone::format_digits(digits))
}

pub struct ProtoMessageMeta {
    pub chat_id: ChatId,
    pub message_id: Arc<str>,
    pub sender_jid: Arc<str>,
    pub sender_name: Arc<str>,
    pub from_me: bool,
    pub timestamp: i64,
    pub receipt: ReceiptStatus,
    pub is_starred: bool,
}

pub fn extract_proto_message(
    meta: ProtoMessageMeta,
    message: &wa::Message,
) -> ExtractedProtoAction {
    let ProtoMessageMeta {
        chat_id,
        message_id,
        sender_jid,
        sender_name,
        from_me,
        timestamp,
        receipt,
        is_starred,
    } = meta;
    let base = message.get_base_message();

    if let Some(proto_msg) = base.protocol_message.as_option() {
        let proto_type = proto_msg.r#type;
        if let Some(target_id) = revoked_message_id(base) {
            return ExtractedProtoAction::Revoke {
                chat_id,
                target_id: Arc::from(target_id),
            };
        }
        if let Some(wa::message::protocol_message::Type::MESSAGE_EDIT) = proto_type
            && let Some(target_id) = proto_msg.key.as_option().and_then(|k| k.id.as_deref())
            && let Some(edited) = proto_msg.edited_message.as_option()
            && let Some(new_text) = edited.text_content()
        {
            return ExtractedProtoAction::Edit {
                chat_id,
                target_id: Arc::from(target_id),
                new_text: new_text.to_string(),
            };
        }
        return ExtractedProtoAction::Ignore;
    }

    if let Some(reaction) = base.reaction_message.as_option()
        && let Some(target_id) = reaction.key.as_option().and_then(|k| k.id.as_deref())
    {
        return ExtractedProtoAction::Reaction {
            chat_id,
            target_id: Arc::from(target_id),
            sender_jid,
            emoji: reaction.text.clone().unwrap_or_default(),
            from_me,
            timestamp: reaction.sender_timestamp_ms.unwrap_or(timestamp),
        };
    }

    let is_edited = message.edited_message.as_option().is_some();
    let (content, ctx_info) = extract_content_and_context(base);
    let Some(content) = content else {
        return ExtractedProtoAction::Ignore;
    };
    let content = received_event_cache::project(content, message, from_me);

    let is_forwarded = ctx_info.is_some_and(|ctx| {
        ctx.is_forwarded.unwrap_or(false) || ctx.forwarding_score.unwrap_or(0) > 0
    });
    let quoted = ctx_info.and_then(extract_quoted_message);
    let sender_color_idx = avatar_color_index_for(&sender_jid);

    ExtractedProtoAction::Message(Box::new(UiMessage {
        id: message_id,
        chat_id,
        sender_jid,
        sender_name,
        sender_color_idx,
        from_me,
        timestamp,
        content,
        receipt,
        is_edited,
        is_starred,
        is_forwarded,
        quoted,
        reactions: Vec::new(),
    }))
}

fn extract_web_message_info(
    chat_jid: &str,
    web_msg: &wa::WebMessageInfo,
    own_jid: Option<&str>,
) -> ExtractedProtoAction {
    let Some(key) = web_msg.key.as_option() else {
        return ExtractedProtoAction::Ignore;
    };
    let Some(msg_id) = key.id.as_deref().filter(|s| !s.is_empty()) else {
        return ExtractedProtoAction::Ignore;
    };
    let from_me = key.from_me.unwrap_or(false);
    let timestamp = web_msg.message_timestamp.unwrap_or(0) as i64;
    let sender_jid: Arc<str> = if from_me {
        Arc::from(own_jid.unwrap_or("me"))
    } else {
        Arc::from(
            web_msg
                .participant
                .as_deref()
                .or(key.participant.as_deref())
                .unwrap_or(chat_jid),
        )
    };
    let sender_name: Arc<str> = if from_me {
        Arc::from("You")
    } else {
        Arc::from(
            web_msg
                .push_name
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| fallback_display_name(&sender_jid)),
        )
    };
    let receipt = web_msg
        .status
        .map(|s| match s {
            wa::web_message_info::Status::ERROR => ReceiptStatus::Failed,
            wa::web_message_info::Status::PENDING => ReceiptStatus::Pending,
            wa::web_message_info::Status::SERVER_ACK => ReceiptStatus::Sent,
            wa::web_message_info::Status::DELIVERY_ACK => ReceiptStatus::Delivered,
            wa::web_message_info::Status::READ => ReceiptStatus::Read,
            wa::web_message_info::Status::PLAYED => ReceiptStatus::Played,
            _ => ReceiptStatus::Sent,
        })
        .unwrap_or(ReceiptStatus::Sent);
    let is_starred = web_msg.starred.unwrap_or(false);

    if web_msg.message_stub_type == Some(wa::web_message_info::StubType::REVOKE) {
        return ExtractedProtoAction::Message(Box::new(UiMessage {
            id: Arc::from(msg_id),
            chat_id: ChatId::new(chat_jid),
            sender_jid: Arc::clone(&sender_jid),
            sender_name,
            sender_color_idx: avatar_color_index_for(&sender_jid),
            from_me,
            timestamp,
            content: MessageContent::Revoked,
            receipt,
            is_edited: false,
            is_starred,
            is_forwarded: false,
            quoted: None,
            reactions: Vec::new(),
        }));
    }

    let Some(proto_msg) = web_msg.message.as_option() else {
        return ExtractedProtoAction::Ignore;
    };

    extract_proto_message(
        ProtoMessageMeta {
            chat_id: ChatId::new(chat_jid),
            message_id: Arc::from(msg_id),
            sender_jid,
            sender_name,
            from_me,
            timestamp,
            receipt,
            is_starred,
        },
        proto_msg,
    )
}

/// The caption or placeholder of a photo, video or voice status; `None` for text.
pub fn media_status_preview(base: &wa::Message) -> Option<String> {
    let captioned = |caption: &Option<String>, fallback: &str| {
        caption.clone().unwrap_or_else(|| fallback.to_string())
    };
    base.image_message
        .as_option()
        .map(|image| captioned(&image.caption, "Photo status"))
        .or_else(|| {
            base.video_message
                .as_option()
                .map(|video| captioned(&video.caption, "Video status"))
        })
        .or_else(|| {
            base.audio_message
                .as_option()
                .map(|_| "Voice status".to_string())
        })
}

pub fn revoked_message_id(base: &wa::Message) -> Option<&str> {
    let protocol = base.protocol_message.as_option()?;
    if protocol.r#type != Some(wa::message::protocol_message::Type::REVOKE) {
        return None;
    }
    protocol.key.as_option()?.id.as_deref()
}

fn extract_status_item(web_msg: &wa::WebMessageInfo, own_jid: Option<&str>) -> Option<StatusItem> {
    let key = web_msg.key.as_option()?;
    let id = key.id.as_deref().filter(|s| !s.is_empty())?;
    let from_me = key.from_me.unwrap_or(false);
    let author_jid = if from_me {
        own_jid.unwrap_or("me")
    } else {
        web_msg
            .participant
            .as_deref()
            .or(key.participant.as_deref())
            .or(key.remote_jid.as_deref())?
    };
    let author_name = web_msg
        .push_name
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| fallback_display_name(author_jid));
    let timestamp = web_msg.message_timestamp.unwrap_or(0) as i64;
    let msg = web_msg.message.as_option()?;
    let base = msg.get_base_message();
    let bg_color_hex = base
        .extended_text_message
        .as_option()
        .and_then(|ext| ext.background_argb)
        .unwrap_or(0xFF1F_2C34);
    let media_preview = media_status_preview(base);
    let has_media = media_preview.is_some();
    let text_preview = base
        .text_content()
        .map(ToOwned::to_owned)
        .or(media_preview)
        .unwrap_or_else(|| "Status update".to_string());

    Some(StatusItem {
        id: Arc::from(id),
        author_jid: Arc::from(author_jid),
        author_name: Arc::from(author_name),
        timestamp,
        text_preview: truncate_preview(&text_preview),
        bg_color_hex,
        seen: from_me || web_msg.status_already_viewed.unwrap_or(false),
        avatar_color_idx: avatar_color_index_for(author_jid),
        has_media,
    })
}

fn extract_content_and_context(
    base: &wa::Message,
) -> (Option<MessageContent>, Option<&wa::ContextInfo>) {
    if let Some(text) = base.conversation.as_deref() {
        return (Some(MessageContent::Text(text.to_string())), None);
    }
    if let Some(ext) = base.extended_text_message.as_option() {
        let text = ext.text.clone().unwrap_or_default();
        let content = match link_preview::link_preview(ext) {
            Some(preview) => MessageContent::Link {
                text,
                preview: Box::new(preview),
            },
            None => MessageContent::Text(text),
        };
        return (Some(content), ext.context_info.as_option());
    }
    if let Some(img) = base.image_message.as_option() {
        let attachment = MediaAttachment {
            kind: MediaKind::Image,
            mime_type: img
                .mimetype
                .clone()
                .unwrap_or_else(|| "image/jpeg".to_string()),
            file_name: None,
            file_size_bytes: img.file_length,
            duration_secs: None,
            width: img.width,
            height: img.height,
            waveform: Vec::new(),
            local_path: None,
            thumb_path: None,
            thumbnail: img
                .jpeg_thumbnail
                .as_deref()
                .and_then(InlineThumbnail::from_jpeg),
            download_state: MediaDownloadState::RemoteAvailable,
            direct_path: img.direct_path.clone(),
            media_key: img.media_key.clone(),
            file_sha256: img.file_sha256.clone(),
            file_enc_sha256: img.file_enc_sha256.clone(),
        };
        return (
            Some(MessageContent::Media {
                attachment: Box::new(attachment),
                caption: img.caption.clone().filter(|s| !s.is_empty()),
            }),
            img.context_info.as_option(),
        );
    }
    if let Some(vid) = base.video_message.as_option() {
        let attachment = MediaAttachment {
            kind: MediaKind::Video,
            mime_type: vid
                .mimetype
                .clone()
                .unwrap_or_else(|| "video/mp4".to_string()),
            file_name: None,
            file_size_bytes: vid.file_length,
            duration_secs: vid.seconds,
            width: vid.width,
            height: vid.height,
            waveform: Vec::new(),
            local_path: None,
            thumb_path: None,
            thumbnail: vid
                .jpeg_thumbnail
                .as_deref()
                .and_then(InlineThumbnail::from_jpeg),
            download_state: MediaDownloadState::RemoteAvailable,
            direct_path: vid.direct_path.clone(),
            media_key: vid.media_key.clone(),
            file_sha256: vid.file_sha256.clone(),
            file_enc_sha256: vid.file_enc_sha256.clone(),
        };
        return (
            Some(MessageContent::Media {
                attachment: Box::new(attachment),
                caption: vid.caption.clone().filter(|s| !s.is_empty()),
            }),
            vid.context_info.as_option(),
        );
    }
    if let Some(aud) = base.audio_message.as_option() {
        let kind = if aud.ptt.unwrap_or(false) {
            MediaKind::VoiceNote
        } else {
            MediaKind::Audio
        };
        let attachment = MediaAttachment {
            kind,
            mime_type: aud
                .mimetype
                .clone()
                .unwrap_or_else(|| "audio/ogg; codecs=opus".to_string()),
            file_name: None,
            file_size_bytes: aud.file_length,
            duration_secs: aud.seconds,
            width: None,
            height: None,
            waveform: aud.waveform.clone().unwrap_or_default(),
            local_path: None,
            thumb_path: None,
            thumbnail: None,
            download_state: MediaDownloadState::RemoteAvailable,
            direct_path: aud.direct_path.clone(),
            media_key: aud.media_key.clone(),
            file_sha256: aud.file_sha256.clone(),
            file_enc_sha256: aud.file_enc_sha256.clone(),
        };
        return (
            Some(MessageContent::Media {
                attachment: Box::new(attachment),
                caption: None,
            }),
            aud.context_info.as_option(),
        );
    }
    if let Some(doc) = base.document_message.as_option() {
        let attachment = MediaAttachment {
            kind: MediaKind::Document,
            mime_type: doc
                .mimetype
                .clone()
                .unwrap_or_else(|| "application/octet-stream".to_string()),
            file_name: doc.file_name.clone().or_else(|| doc.title.clone()),
            file_size_bytes: doc.file_length,
            duration_secs: None,
            width: None,
            height: None,
            waveform: Vec::new(),
            local_path: None,
            thumb_path: None,
            thumbnail: None,
            download_state: MediaDownloadState::RemoteAvailable,
            direct_path: doc.direct_path.clone(),
            media_key: doc.media_key.clone(),
            file_sha256: doc.file_sha256.clone(),
            file_enc_sha256: doc.file_enc_sha256.clone(),
        };
        return (
            Some(MessageContent::Media {
                attachment: Box::new(attachment),
                caption: doc.caption.clone().filter(|s| !s.is_empty()),
            }),
            doc.context_info.as_option(),
        );
    }
    if let Some(stk) = base.sticker_message.as_option() {
        let attachment = MediaAttachment {
            kind: MediaKind::Sticker,
            mime_type: stk
                .mimetype
                .clone()
                .unwrap_or_else(|| "image/webp".to_string()),
            file_name: None,
            file_size_bytes: stk.file_length,
            duration_secs: None,
            width: stk.width,
            height: stk.height,
            waveform: Vec::new(),
            local_path: None,
            thumb_path: None,
            thumbnail: None,
            download_state: MediaDownloadState::RemoteAvailable,
            direct_path: stk.direct_path.clone(),
            media_key: stk.media_key.clone(),
            file_sha256: stk.file_sha256.clone(),
            file_enc_sha256: stk.file_enc_sha256.clone(),
        };
        return (
            Some(MessageContent::Media {
                attachment: Box::new(attachment),
                caption: None,
            }),
            stk.context_info.as_option(),
        );
    }
    if let Some(poll) = base
        .poll_creation_message
        .as_option()
        .or_else(|| base.poll_creation_message_v2.as_option())
        .or_else(|| base.poll_creation_message_v3.as_option())
    {
        let options = poll
            .options
            .iter()
            .filter_map(|o| {
                o.option_name.as_deref().map(|name| PollOptionView {
                    name: name.to_string(),
                    votes: 0,
                    selected_by_me: false,
                })
            })
            .collect();
        return (
            Some(MessageContent::Poll {
                question: poll.name.clone().unwrap_or_else(|| "Poll".to_string()),
                options,
                total_votes: 0,
            }),
            poll.context_info.as_option(),
        );
    }
    if let Some(loc) = base.location_message.as_option() {
        let name = loc
            .name
            .as_deref()
            .or(loc.address.as_deref())
            .unwrap_or("Shared location");
        return (
            Some(MessageContent::Unsupported(format!("Location: {name}"))),
            loc.context_info.as_option(),
        );
    }
    if let Some(contact) = base.contact_message.as_option() {
        let name = contact.display_name.as_deref().unwrap_or("Contact card");
        return (
            Some(MessageContent::Unsupported(contacts_label(&[name]))),
            contact.context_info.as_option(),
        );
    }
    if let Some(array) = base.contacts_array_message.as_option() {
        let names: Vec<&str> = array
            .contacts
            .iter()
            .map(|contact| contact.display_name.as_deref().unwrap_or("Contact card"))
            .collect();
        return (
            Some(MessageContent::Unsupported(contacts_label(&names))),
            array.context_info.as_option(),
        );
    }
    if let Some(event) = base.event_message.as_option() {
        return (
            Some(MessageContent::Unsupported(event_label(
                event.name.as_deref().unwrap_or("Untitled"),
            ))),
            event.context_info.as_option(),
        );
    }
    business::business_content(base)
        .map_or((None, None), |(content, context)| (Some(content), context))
}

fn extract_quoted_message(ctx: &wa::ContextInfo) -> Option<QuotedMessage> {
    let stanza_id = ctx.stanza_id.as_deref().filter(|s| !s.is_empty())?;
    let participant = ctx.participant.as_deref().unwrap_or("unknown");
    let (preview, media_badge) = ctx
        .quoted_message
        .as_option()
        .map(|qm| {
            let (content, _) = extract_content_and_context(qm.get_base_message());
            content
                .map(|c| preview_and_badge_for(&c))
                .unwrap_or_else(|| ("Message".to_string(), None))
        })
        .unwrap_or_else(|| ("Message".to_string(), None));

    Some(QuotedMessage {
        message_id: Arc::from(stanza_id),
        sender_name: Arc::from(fallback_display_name(participant)),
        sender_color_idx: avatar_color_index_for(participant),
        preview,
        media_badge,
        sender_jid: ctx.participant.as_deref().map(Arc::from),
        origin_chat: ctx.remote_jid.as_deref().map(ChatId::new),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn sample_msg(
        chat: &str,
        id: &str,
        ts: i64,
        from_me: bool,
        text: &str,
    ) -> UiMessage {
        let sender = if from_me {
            "15550000000@s.whatsapp.net"
        } else {
            chat
        };
        UiMessage {
            id: Arc::from(id),
            chat_id: ChatId::new(chat),
            sender_jid: Arc::from(sender),
            sender_name: Arc::from(if from_me { "You" } else { "Alice" }),
            sender_color_idx: avatar_color_index_for(sender),
            from_me,
            timestamp: ts,
            content: MessageContent::Text(text.to_string()),
            receipt: ReceiptStatus::Sent,
            is_edited: false,
            is_starred: false,
            is_forwarded: false,
            quoted: None,
            reactions: Vec::new(),
        }
    }

    #[test]
    fn media_replay_preserves_a_downloaded_attachment() {
        let dir = crate::backend::test_support::temp_dir("store-media-replay");
        let db = dir.join("ui_cache.db");
        let store = UiCacheStore::open(&db).unwrap();
        let mut message = sample_msg("15550001002@s.whatsapp.net", "image", 1, false, "");
        let mut image = wa::message::ImageMessage::default();
        image.mimetype = Some("image/png".into());
        image.file_sha256 = Some(vec![7; 32]);
        let mut proto = wa::Message::default();
        proto.image_message = waproto::protobuf::MessageField::some(image);
        message.content = extract_content_and_context(&proto).0.unwrap();

        store.upsert_message(&message, true).unwrap();
        let path_for = |hash: u8| {
            let stem = crate::backend::media_cache::attachment_stem(
                &message.chat_id,
                &message.id,
                MediaKind::Image,
                &[hash; 32],
            );
            dir.join(format!("{stem}.png"))
        };
        let local = path_for(7);
        let thumb = dir.join("image_thumb.png");
        std::fs::write(&local, b"existing cached image").unwrap();
        std::fs::write(&thumb, b"existing cached thumbnail").unwrap();
        store
            .update_message_media_paths(&message.chat_id, &message.id, &local, Some(&thumb))
            .unwrap();
        let (_, published) = store
            .upsert_message_with_cached_media(&message, true, Some(&proto))
            .unwrap();
        assert_eq!(
            published.unwrap().local_path.as_deref(),
            Some(local.as_path())
        );
        assert_eq!(
            store.load_payload(&message.chat_id, &message.id).unwrap(),
            Some(proto.clone())
        );
        drop(store);

        let store = UiCacheStore::open(&db).unwrap();
        let media = store
            .get_message_media_attachment(&message.chat_id, &message.id)
            .unwrap()
            .unwrap();
        assert_eq!(media.local_path.as_deref(), Some(local.as_path()));
        assert_eq!(media.thumb_path.as_deref(), Some(thumb.as_path()));
        assert_eq!(media.download_state, MediaDownloadState::Ready);

        // A cache eviction can leave the saved path behind. Replay must make
        // the attachment downloadable again instead of publishing a Ready row.
        std::fs::remove_file(&local).unwrap();
        let (_, published) = store
            .upsert_message_with_cached_media(&message, false, Some(&proto))
            .unwrap();
        assert!(published.is_none(), "do not preserve a missing original");
        let missing = store
            .get_message_media_attachment(&message.chat_id, &message.id)
            .unwrap()
            .unwrap();
        assert!(missing.local_path.is_none());
        assert_eq!(missing.download_state, MediaDownloadState::RemoteAvailable);
        std::fs::write(&local, b"downloaded again").unwrap();
        store
            .update_message_media_paths(&message.chat_id, &message.id, &local, Some(&thumb))
            .unwrap();

        // The same chat/message key is not sufficient to reuse a local file
        // when the incoming attachment describes different plaintext.
        let MessageContent::Media { attachment, .. } = &mut message.content else {
            panic!("expected media");
        };
        attachment.file_sha256 = Some(vec![8; 32]);
        proto.image_message.as_option_mut().unwrap().file_sha256 = Some(vec![8; 32]);
        let (_, published) = store
            .upsert_message_with_cached_media(&message, false, Some(&proto))
            .unwrap();
        assert!(published.is_none());
        let changed = store
            .get_message_media_attachment(&message.chat_id, &message.id)
            .unwrap()
            .unwrap();
        assert!(changed.local_path.is_none());
        assert_eq!(changed.download_state, MediaDownloadState::RemoteAvailable);

        // The first transfer can finish after a replacement with the same ID.
        // Neither its file nor its thumbnail belongs to the new row.
        assert!(
            !store
                .update_message_media_paths(&message.chat_id, &message.id, &local, Some(&thumb))
                .unwrap()
        );
        let replacement = store
            .get_message_media_attachment(&message.chat_id, &message.id)
            .unwrap()
            .unwrap();
        assert!(replacement.local_path.is_none());
        assert!(replacement.thumb_path.is_none());
        assert_eq!(
            replacement.download_state,
            MediaDownloadState::RemoteAvailable
        );

        let new_local = path_for(8);
        assert_ne!(new_local, local);
        std::fs::write(&new_local, b"replacement").unwrap();
        assert!(
            store
                .update_message_media_paths(&message.chat_id, &message.id, &new_local, None)
                .unwrap()
        );
        proto.image_message.as_option_mut().unwrap().view_once = Some(true);
        let (_, published) = store
            .upsert_message_with_cached_media(&message, false, Some(&proto))
            .unwrap();
        assert!(
            published.is_none(),
            "never reuse a cached path for View Once"
        );
        let view_once = store
            .get_message_media_attachment(&message.chat_id, &message.id)
            .unwrap()
            .unwrap();
        assert!(view_once.local_path.is_none());
    }

    #[test]
    fn concurrent_message_writes_wait_for_each_other() {
        let dir = crate::backend::test_support::temp_dir("store-concurrent");
        let store = UiCacheStore::open(&dir.join("ui_cache.db")).unwrap();
        let chat = "15550001002@s.whatsapp.net";
        let writers: Vec<_> = (0..4)
            .map(|writer| {
                let store = store.clone();
                std::thread::spawn(move || {
                    (0..25).try_for_each(|n| {
                        let id = format!("w{writer}-{n}");
                        store
                            .upsert_message(&sample_msg(chat, &id, n, true, "hi"), false)
                            .map(drop)
                    })
                })
            })
            .collect();

        for writer in writers {
            writer.join().unwrap().unwrap();
        }
        let (messages, _) = store.query_messages(&ChatId::new(chat), None, 200).unwrap();
        assert_eq!(messages.len(), 100);
    }

    #[test]
    fn editing_a_media_caption_keeps_the_attachment() {
        let store = UiCacheStore::open_in_memory().unwrap();
        let chat = "15550001001@s.whatsapp.net";
        let attachment = MediaAttachment {
            kind: MediaKind::Image,
            mime_type: "image/jpeg".to_string(),
            file_name: Some("trail.jpg".to_string()),
            file_size_bytes: Some(2048),
            duration_secs: None,
            width: None,
            height: None,
            waveform: Vec::new(),
            local_path: Some(PathBuf::from("trail.jpg")),
            thumb_path: None,
            thumbnail: None,
            download_state: MediaDownloadState::Ready,
            direct_path: None,
            media_key: None,
            file_sha256: None,
            file_enc_sha256: None,
        };
        let mut message = sample_msg(chat, "m1", 100, true, "");
        message.content = MessageContent::Media {
            attachment: Box::new(attachment.clone()),
            caption: Some("Before".to_string()),
        };
        store.upsert_message(&message, false).unwrap();

        assert!(
            store
                .edit_message(&ChatId::new(chat), "m1", "After")
                .unwrap()
        );

        let messages = store
            .query_messages(&ChatId::new(chat), None, 10)
            .unwrap()
            .0;
        assert_eq!(
            messages[0].content,
            MessageContent::Media {
                attachment: Box::new(attachment),
                caption: Some("After".to_string()),
            }
        );
        assert!(messages[0].is_edited);
    }

    #[test]
    fn chat_list_filtering_ordering_and_pagination() {
        let store = UiCacheStore::open_in_memory().unwrap();

        store
            .upsert_message(
                &sample_msg("15550001001@s.whatsapp.net", "m1", 100, false, "Hello"),
                true,
            )
            .unwrap();
        store
            .upsert_message(
                &sample_msg("15550001002@s.whatsapp.net", "m2", 200, true, "Pinned msg"),
                false,
            )
            .unwrap();
        store
            .upsert_message(
                &sample_msg("120363000000000001@g.us", "m3", 300, false, "Group ping"),
                true,
            )
            .unwrap();
        store
            .upsert_message(
                &sample_msg(
                    "15550001003@s.whatsapp.net",
                    "m4",
                    400,
                    false,
                    "Archived chat",
                ),
                true,
            )
            .unwrap();
        store
            .upsert_message(
                &sample_msg("15550001001@s.whatsapp.net", "m5", 150, false, "Again"),
                true,
            )
            .unwrap();

        store
            .upsert_contact(
                "15550001001@s.whatsapp.net",
                Some("Alice Smith"),
                None,
                None,
            )
            .unwrap();
        store
            .upsert_contact("15550001002@s.whatsapp.net", Some("Bob Jones"), None, None)
            .unwrap();
        store
            .update_chat_pin(&ChatId::new("15550001002@s.whatsapp.net"), true)
            .unwrap();
        store
            .update_chat_favorite(&ChatId::new("15550001001@s.whatsapp.net"), true)
            .unwrap();
        store
            .update_chat_archive(&ChatId::new("15550001003@s.whatsapp.net"), true, None)
            .unwrap();

        let page = store.query_chats(ChatFilter::All, "", false, 2, 0).unwrap();
        assert_eq!(page.archived_count, 1);
        assert_eq!(page.total_unread, 2);
        assert_eq!(page.chats.len(), 2);
        assert_eq!(page.chats[0].id.as_str(), "15550001002@s.whatsapp.net");
        assert_eq!(page.chats[1].id.as_str(), "120363000000000001@g.us");

        let page2 = store.query_chats(ChatFilter::All, "", false, 2, 2).unwrap();
        assert_eq!(page2.chats.len(), 1);
        assert_eq!(page2.chats[0].id.as_str(), "15550001001@s.whatsapp.net");

        let unread = store
            .query_chats(ChatFilter::Unread, "", false, CHAT_PAGE_SIZE, 0)
            .unwrap();
        assert_eq!(unread.chats.len(), 2);

        let favs = store
            .query_chats(ChatFilter::Favorites, "", false, CHAT_PAGE_SIZE, 0)
            .unwrap();
        assert_eq!(favs.chats.len(), 1);
        assert_eq!(favs.chats[0].id.as_str(), "15550001001@s.whatsapp.net");

        let groups = store
            .query_chats(ChatFilter::Groups, "", false, CHAT_PAGE_SIZE, 0)
            .unwrap();
        assert_eq!(groups.chats.len(), 1);
        assert!(groups.chats[0].is_group);

        let archived = store
            .query_chats(ChatFilter::All, "", true, CHAT_PAGE_SIZE, 0)
            .unwrap();
        assert_eq!(archived.chats.len(), 1);
        assert_eq!(archived.chats[0].id.as_str(), "15550001003@s.whatsapp.net");

        let searched = store
            .query_chats(ChatFilter::All, "alice", false, CHAT_PAGE_SIZE, 0)
            .unwrap();
        assert_eq!(searched.chats.len(), 1);
        assert_eq!(searched.chats[0].title.as_ref(), "Alice Smith");
    }

    #[test]
    fn pin_chat_limit_cache_is_independent_of_page_filters_and_excludes_archived() {
        let store = UiCacheStore::open_in_memory().unwrap();
        let active_pins = [
            ChatId::from("15550001001@s.whatsapp.net"),
            ChatId::from("15550001002@s.whatsapp.net"),
            ChatId::from("15550001003@s.whatsapp.net"),
        ];
        let visible = ChatId::from("15550001004@s.whatsapp.net");
        let archived = ChatId::from("15550001005@s.whatsapp.net");
        for (index, chat) in active_pins.iter().chain([&visible, &archived]).enumerate() {
            let body = if chat == &visible {
                "only visible"
            } else {
                "hidden"
            };
            store
                .upsert_message(
                    &sample_msg(
                        chat.as_str(),
                        &format!("m{index}"),
                        100 + index as i64,
                        true,
                        body,
                    ),
                    false,
                )
                .unwrap();
        }
        for chat in &active_pins {
            store.update_chat_pin(chat, true).unwrap();
        }
        store.update_chat_archive(&archived, true, None).unwrap();
        // Simulate an independently synced stale pin on an archived row.
        store.update_chat_pin(&archived, true).unwrap();
        store.update_chat_favorite(&visible, true).unwrap();

        let filtered = store
            .query_chats(ChatFilter::Favorites, "only", false, 1, 0)
            .unwrap();
        assert_eq!(
            filtered
                .chats
                .iter()
                .map(|chat| &chat.id)
                .collect::<Vec<_>>(),
            [&visible]
        );
        assert_eq!(
            filtered.active_pinned_chat_ids.as_deref(),
            Some(active_pins.as_slice())
        );
        let offset = store.query_chats(ChatFilter::All, "", false, 1, 3).unwrap();
        assert_eq!(
            offset.active_pinned_chat_ids.as_deref(),
            Some(active_pins.as_slice())
        );
        assert!(store.check_chat_pin_admission(&visible).is_err());
        assert!(
            store
                .check_chat_pin_admission(&ChatId::from("15550001006@s.whatsapp.net"))
                .is_err()
        );
        store.update_chat_pin(&active_pins[0], false).unwrap();
        assert!(store.check_chat_pin_admission(&visible).is_ok());
    }

    #[test]
    fn reopening_preserves_every_message_across_a_same_timestamp_page_boundary() {
        let dir = crate::backend::test_support::temp_dir("same-timestamp-paging");
        let path = dir.join("ui_cache.db");
        let chat = ChatId::new("15550002011@s.whatsapp.net");
        let control = ChatId::new("15550002012@s.whatsapp.net");

        {
            let store = UiCacheStore::open(&path).unwrap();
            for (id, stamp) in [
                ("same-b", 100),
                ("after", 101),
                ("before", 99),
                ("same-c", 100),
                ("same-a", 100),
                ("same-b", 100),
            ] {
                store
                    .upsert_message(&sample_msg(chat.as_str(), id, stamp, false, id), true)
                    .unwrap();
            }
            store
                .upsert_message(
                    &sample_msg(control.as_str(), "same-b", 100, false, "control"),
                    true,
                )
                .unwrap();
            let mut conn = store.conn().unwrap();
            let aborted = conn.immediate_transaction::<(), _, _>(|conn| {
                upsert_message_row_tx(
                    conn,
                    &sample_msg(chat.as_str(), "aborted", 102, false, "rolled back"),
                    None,
                )?;
                Err(diesel::result::Error::RollbackTransaction)
            });
            assert!(matches!(
                aborted,
                Err(diesel::result::Error::RollbackTransaction)
            ));
        }

        let store = UiCacheStore::open(&path).unwrap();
        assert_eq!(
            store.get_chat_summary(&chat).unwrap().unwrap().unread_count,
            5
        );
        let ids = |page: Vec<UiMessage>| page.into_iter().map(|row| row.id).collect::<Vec<_>>();
        let (all, more) = store.query_messages(&chat, None, 8).unwrap();
        assert!(!more);
        let persisted = ids(all);
        assert_eq!(
            persisted.iter().map(AsRef::as_ref).collect::<Vec<_>>(),
            ["before", "same-a", "same-b", "same-c", "after"]
        );

        let (control_rows, more) = store.query_messages(&control, None, 2).unwrap();
        assert!(!more);
        assert_eq!(control_rows.len(), 1);
        assert_eq!(control_rows[0].id.as_ref(), "same-b");
        assert_eq!(
            control_rows[0].content,
            MessageContent::Text("control".into())
        );

        let (newest, more) = store.query_messages(&chat, None, 2).unwrap();
        assert!(more);
        assert_eq!(newest.len(), 2);
        let (legacy, legacy_more) = store.query_messages(&chat, Some(100), 2).unwrap();
        assert!(!legacy_more);
        assert_eq!(ids(legacy), [Arc::<str>::from("before")]);
        let mut before = MessagePageCursor::from(&newest[0]);
        let mut pages = ids(newest);
        let mut exhausted = false;
        for _ in 0..4 {
            let (page, more) = store.query_messages_before(&chat, &before, 2).unwrap();
            assert!(page.len() <= 2);
            if let Some(next) = page.first() {
                before = MessagePageCursor::from(next);
            }
            pages.splice(..0, ids(page));
            if !more {
                exhausted = true;
                break;
            }
        }
        assert!(
            exhausted,
            "the tiny probe should never use unbounded paging"
        );
        assert_eq!(
            pages, persisted,
            "paging skipped persisted rows at a tied timestamp"
        );
    }

    #[test]
    fn message_pagination_edit_revoke_react_receipt_and_starred() {
        let store = UiCacheStore::open_in_memory().unwrap();
        let chat = ChatId::new("15550002001@s.whatsapp.net");

        for i in 1..=5 {
            store
                .upsert_message(
                    &sample_msg(
                        chat.as_str(),
                        &format!("id-{i}"),
                        i * 10,
                        true,
                        &format!("msg {i}"),
                    ),
                    false,
                )
                .unwrap();
        }

        let (newest, has_more) = store.query_messages(&chat, None, 2).unwrap();
        assert!(has_more);
        assert_eq!(newest.len(), 2);
        assert_eq!(newest[0].id.as_ref(), "id-4");
        assert_eq!(newest[1].id.as_ref(), "id-5");

        let (older, has_more_older) = store
            .query_messages(&chat, Some(newest[0].timestamp), 2)
            .unwrap();
        assert!(has_more_older);
        assert_eq!(older[0].id.as_ref(), "id-2");
        assert_eq!(older[1].id.as_ref(), "id-3");

        let (oldest, has_more_oldest) = store
            .query_messages(&chat, Some(older[0].timestamp), 2)
            .unwrap();
        assert!(!has_more_oldest);
        assert_eq!(oldest.len(), 1);
        assert_eq!(oldest[0].id.as_ref(), "id-1");

        assert!(store.edit_message(&chat, "id-5", "edited msg 5").unwrap());
        assert!(store.revoke_message(&chat, "id-4").unwrap());
        assert!(
            store
                .update_receipt(&chat, "id-5", ReceiptStatus::Read)
                .unwrap()
        );
        assert!(
            !store
                .update_receipt(&chat, "id-5", ReceiptStatus::Delivered)
                .unwrap()
        );

        let reactions = store
            .upsert_reaction(&chat, "id-5", "15550002001@s.whatsapp.net", "👍", false, 55)
            .unwrap();
        assert_eq!(reactions.len(), 1);
        assert_eq!(reactions[0].emoji, "👍");
        assert_eq!(reactions[0].count, 1);

        let reactions = store
            .upsert_reaction(&chat, "id-5", "15550000000@s.whatsapp.net", "👍", true, 56)
            .unwrap();
        assert_eq!(reactions[0].count, 2);
        assert!(reactions[0].from_me);

        let reactions = store
            .upsert_reaction(&chat, "id-5", "15550000000@s.whatsapp.net", "", true, 57)
            .unwrap();
        assert_eq!(reactions[0].count, 1);
        assert!(!reactions[0].from_me);

        assert!(store.set_message_starred(&chat, "id-5", true).unwrap());
        let starred = store.query_starred_messages().unwrap();
        assert_eq!(starred.len(), 1);
        assert_eq!(starred[0].message.id.as_ref(), "id-5");
        assert!(starred[0].message.is_edited);
        assert_eq!(starred[0].message.receipt, ReceiptStatus::Read);
        assert_eq!(
            starred[0].message.content,
            MessageContent::Text("edited msg 5".to_string())
        );

        let (after_ops, _) = store.query_messages(&chat, None, 2).unwrap();
        assert_eq!(after_ops[0].content, MessageContent::Revoked);
        assert_eq!(after_ops[1].reactions.len(), 1);

        store.clear_chat(&chat, false).unwrap();
        let (remaining, _) = store.query_messages(&chat, None, 10).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id.as_ref(), "id-5");
    }

    #[test]
    fn chat_details_loads_group_participants_and_media_thumbs() {
        let store = UiCacheStore::open_in_memory().unwrap();
        let group = ChatId::new("120363000000000099@g.us");
        let participants = vec![
            GroupParticipantInfo {
                jid: Arc::from("15550003001@s.whatsapp.net"),
                display_name: Arc::from("Admin Alice"),
                phone_display: Some("+15550003001".to_string()),
                is_admin: true,
                is_super_admin: true,
                avatar_color_idx: 0,
            },
            GroupParticipantInfo {
                jid: Arc::from("15550003002@s.whatsapp.net"),
                display_name: Arc::from("Member Bob"),
                phone_display: Some("+15550003002".to_string()),
                is_admin: false,
                is_super_admin: false,
                avatar_color_idx: 1,
            },
        ];
        store
            .upsert_group_metadata(
                &group,
                Some("Rust Group"),
                Some("Systems chat"),
                Some(86_400),
                &participants,
            )
            .unwrap();

        let media_msg = UiMessage {
            id: Arc::from("media-1"),
            chat_id: group.clone(),
            sender_jid: Arc::from("15550003001@s.whatsapp.net"),
            sender_name: Arc::from("Admin Alice"),
            sender_color_idx: 0,
            from_me: false,
            timestamp: 1_000,
            content: MessageContent::Media {
                attachment: Box::new(MediaAttachment {
                    kind: MediaKind::Image,
                    mime_type: "image/png".to_string(),
                    file_name: Some("diagram.png".to_string()),
                    file_size_bytes: Some(2048),
                    duration_secs: None,
                    width: Some(640),
                    height: Some(480),
                    waveform: Vec::new(),
                    local_path: Some(PathBuf::from("/tmp/diagram.png")),
                    thumb_path: Some(PathBuf::from("/tmp/diagram_thumb.png")),
                    thumbnail: None,
                    download_state: MediaDownloadState::Ready,
                    direct_path: None,
                    media_key: None,
                    file_sha256: None,
                    file_enc_sha256: None,
                }),
                caption: Some("Architecture".to_string()),
            },
            receipt: ReceiptStatus::Delivered,
            is_edited: false,
            is_starred: true,
            is_forwarded: false,
            quoted: None,
            reactions: Vec::new(),
        };
        store.upsert_message(&media_msg, false).unwrap();

        let details = store.load_chat_details(&group).unwrap().unwrap();
        assert_eq!(details.title.as_ref(), "Rust Group");
        assert_eq!(
            details.about_or_description.as_deref(),
            Some("Systems chat")
        );
        assert_eq!(details.ephemeral_secs, Some(86_400));
        assert_eq!(details.participants.len(), 2);
        assert!(details.participants[0].is_super_admin);
        assert_eq!(details.starred_count, 1);
        assert_eq!(details.shared_media_count, 1);
        assert_eq!(details.shared_media_thumbs.len(), 1);
        assert_eq!(details.shared_media_thumbs[0].label, "diagram.png");
    }

    #[test]
    fn history_conversation_ingest_and_proto_actions_work() {
        let store = UiCacheStore::open_in_memory().unwrap();
        let mut conv = wa::Conversation::default();
        conv.id = "15550004001@s.whatsapp.net".to_string();
        conv.name = Some("Dana Tester".to_string());
        conv.pinned = Some(1);
        conv.unread_count = Some(2);

        let mut web_msg = wa::WebMessageInfo::default();
        let mut key = wa::MessageKey::default();
        key.id = Some("hist-1".to_string());
        key.from_me = Some(false);
        web_msg.key = waproto::protobuf::MessageField::some(key);
        web_msg.message_timestamp = Some(1_700_000_000);
        web_msg.push_name = Some("Dana".to_string());
        web_msg.starred = Some(true);
        let mut proto = wa::Message::default();
        proto.conversation = Some("Hello from history".to_string());
        web_msg.message = waproto::protobuf::MessageField::some(proto);

        let mut hmsg = wa::HistorySyncMsg::default();
        hmsg.message = waproto::protobuf::MessageField::some(web_msg);
        conv.messages.push(hmsg);

        let count = store
            .ingest_single_conversation(
                &conv,
                Some("15550000000@s.whatsapp.net"),
                HistoryScope::Snapshot,
            )
            .unwrap();
        assert_eq!(count, 1);

        let chat_id = ChatId::new("15550004001@s.whatsapp.net");
        let summary = store.get_chat_summary(&chat_id).unwrap().unwrap();
        assert_eq!(summary.title.as_ref(), "Dana Tester");
        assert!(summary.is_pinned);
        assert_eq!(summary.unread_count, 2);
        assert_eq!(summary.last_message_preview, "Hello from history");

        let (msgs, has_more) = store.query_messages(&chat_id, None, 10).unwrap();
        assert!(!has_more);
        assert_eq!(msgs.len(), 1);
        assert!(msgs[0].is_starred);
        assert_eq!(
            msgs[0].content,
            MessageContent::Text("Hello from history".to_string())
        );

        let search = store
            .search_messages_in_chat(&chat_id, "history", 10)
            .unwrap();
        assert_eq!(search.len(), 1);
    }

    #[test]
    fn loading_older_history_leaves_the_chat_settings_alone() {
        let store = UiCacheStore::open_in_memory().unwrap();
        let mut conv = wa::Conversation::default();
        conv.id = "120363000000000001@g.us".to_string();
        conv.name = Some("Rust Core".to_string());
        conv.pinned = Some(1);
        conv.archived = Some(true);
        conv.locked = Some(true);
        conv.mute_end_time = Some(u64::MAX);
        store
            .ingest_single_conversation(&conv, None, HistoryScope::Snapshot)
            .unwrap();

        let mut older = wa::Conversation::default();
        older.id = conv.id.clone();
        store
            .ingest_single_conversation(&older, None, HistoryScope::Backfill)
            .unwrap();

        let chat_id = ChatId::new("120363000000000001@g.us");
        let summary = store.get_chat_summary(&chat_id).unwrap().unwrap();
        assert_eq!(summary.title.as_ref(), "Rust Core");
        assert!(summary.is_pinned && summary.is_archived);
        assert!(summary.is_muted && summary.is_locked);
    }

    #[test]
    fn a_media_status_is_still_flagged_after_reopening_the_cache() {
        let path = crate::backend::test_support::temp_dir("status_media").join("ui_cache.db");
        let status = StatusItem {
            has_media: true,
            ..sample_status("photo", 100)
        };
        UiCacheStore::open(&path)
            .unwrap()
            .upsert_status(&status)
            .unwrap();

        let reopened = UiCacheStore::open(&path).unwrap();

        assert!(reopened.load_statuses(0).unwrap()[0].has_media);
    }

    #[test]
    fn a_status_marked_seen_stays_seen_after_reload() {
        let store = UiCacheStore::open_in_memory().unwrap();
        let author = "15550100001@s.whatsapp.net";
        let status = StatusItem {
            id: Arc::from("status-a"),
            author_jid: Arc::from(author),
            author_name: Arc::from("Maya"),
            timestamp: 100,
            text_preview: "hello".to_string(),
            bg_color_hex: 0x103529,
            seen: false,
            avatar_color_idx: avatar_color_index_for(author),
            has_media: false,
        };
        store.upsert_status(&status).unwrap();
        assert!(!store.load_statuses(0).unwrap()[0].seen);

        store.mark_status_seen("status-a").unwrap();
        assert!(store.load_statuses(0).unwrap()[0].seen);

        store.upsert_status(&status).unwrap();
        assert!(store.load_statuses(0).unwrap()[0].seen);
    }

    fn sample_status(id: &str, timestamp: i64) -> StatusItem {
        let author = "15550100001@s.whatsapp.net";
        StatusItem {
            id: Arc::from(id),
            author_jid: Arc::from(author),
            author_name: Arc::from("Maya"),
            timestamp,
            text_preview: format!("status {id}"),
            bg_color_hex: 0x103529,
            seen: false,
            avatar_color_idx: avatar_color_index_for(author),
            has_media: false,
        }
    }

    #[test]
    fn loading_statuses_drops_those_older_than_the_cutoff_and_sorts_newest_first() {
        let store = UiCacheStore::open_in_memory().unwrap();
        for (id, timestamp) in [("expired", 999), ("older", 1_000), ("newer", 1_500)] {
            store.upsert_status(&sample_status(id, timestamp)).unwrap();
        }

        let ids: Vec<String> = store
            .load_statuses(1_000)
            .unwrap()
            .iter()
            .map(|s| s.id.to_string())
            .collect();
        assert_eq!(ids, ["newer", "older"]);
    }

    #[test]
    fn a_status_we_posted_in_history_sync_is_already_seen() {
        let status_msg = |from_me: bool, already_viewed: Option<bool>| {
            let mut key = wa::MessageKey::default();
            key.id = Some("status-1".to_string());
            key.from_me = Some(from_me);
            key.remote_jid = Some("status@broadcast".to_string());
            key.participant = Some("15550100001@s.whatsapp.net".to_string());
            let mut web_msg = wa::WebMessageInfo::default();
            web_msg.key = waproto::protobuf::MessageField::some(key);
            web_msg.message_timestamp = Some(1_700_000_000);
            web_msg.status_already_viewed = already_viewed;
            let mut proto = wa::Message::default();
            proto.conversation = Some("hi".to_string());
            web_msg.message = waproto::protobuf::MessageField::some(proto);
            web_msg
        };
        let own = Some("15550000000@s.whatsapp.net");

        assert!(
            extract_status_item(&status_msg(true, None), own)
                .unwrap()
                .seen
        );
        assert!(
            !extract_status_item(&status_msg(false, None), own)
                .unwrap()
                .seen
        );
        assert!(
            extract_status_item(&status_msg(false, Some(true)), own)
                .unwrap()
                .seen
        );
    }
}
