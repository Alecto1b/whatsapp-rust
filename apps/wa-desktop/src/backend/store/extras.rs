use super::{
    MessageRow, TextRow, UiCacheStore, encode_message_content, fallback_display_name,
    load_reactions_for_message_tx, phone_display_from_jid, resolve_contact_name_tx,
    row_to_ui_message,
};
use crate::backend::api::{ContactEntry, StickerItem};
use crate::model::{
    AppError, ChatId, MediaAttachment, MediaDownloadState, MediaKind, MessageContent, UiMessage,
};
use base64::Engine as _;
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::{BigInt, Binary, Integer, Nullable, Text};
use std::collections::HashMap;
use std::sync::Arc;
use waproto::codec;
use waproto::whatsapp as wa;

pub type RecordedVote = (String, Vec<Vec<u8>>);

const STICKER_LIBRARY_LIMIT: i64 = 200;
const MEDIA_INDEX_SCAN_LIMIT: i64 = 600;

/// Triggers keep the side tables honest without every message mutation having to
/// remember them: an edited or revoked body must never be forwarded as it was.
pub(super) const EXTRA_SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS message_payloads (
    chat_jid TEXT NOT NULL,
    id TEXT NOT NULL,
    proto BLOB NOT NULL,
    PRIMARY KEY (chat_jid, id)
);

CREATE TABLE IF NOT EXISTS poll_votes (
    chat_jid TEXT NOT NULL,
    poll_id TEXT NOT NULL,
    voter TEXT NOT NULL,
    hashes_json TEXT NOT NULL,
    timestamp_ms INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (chat_jid, poll_id, voter)
);

CREATE TABLE IF NOT EXISTS stickers (
    id TEXT PRIMARY KEY NOT NULL,
    attachment_json TEXT NOT NULL,
    is_animated INTEGER NOT NULL DEFAULT 0,
    is_favorite INTEGER NOT NULL DEFAULT 0,
    last_used_ts INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS favorites (
    jid TEXT PRIMARY KEY NOT NULL,
    position INTEGER NOT NULL
);

INSERT OR IGNORE INTO favorites (jid, position)
    SELECT jid, rowid FROM chats WHERE is_favorite = 1;

CREATE TRIGGER IF NOT EXISTS trg_favorite_new_chat AFTER INSERT ON chats
WHEN EXISTS (SELECT 1 FROM favorites WHERE jid = NEW.jid)
BEGIN
    UPDATE chats SET is_favorite = 1 WHERE jid = NEW.jid;
END;

CREATE TRIGGER IF NOT EXISTS trg_message_deleted AFTER DELETE ON messages
BEGIN
    DELETE FROM message_payloads WHERE chat_jid = OLD.chat_jid AND id = OLD.id;
    DELETE FROM poll_votes WHERE chat_jid = OLD.chat_jid AND poll_id = OLD.id;
END;

CREATE TRIGGER IF NOT EXISTS trg_message_revoked AFTER UPDATE OF content_kind ON messages
WHEN NEW.content_kind = 'revoked'
BEGIN
    DELETE FROM message_payloads WHERE chat_jid = NEW.chat_jid AND id = NEW.id;
END;

CREATE TRIGGER IF NOT EXISTS trg_message_edited AFTER UPDATE OF is_edited ON messages
WHEN NEW.is_edited = 1 AND NEW.content_kind != 'poll'
BEGIN
    DELETE FROM message_payloads WHERE chat_jid = NEW.chat_jid AND id = NEW.id;
END;
"#;

#[derive(QueryableByName)]
struct TimerRow {
    #[diesel(sql_type = Nullable<Integer>)]
    secs: Option<i32>,
}

#[derive(QueryableByName)]
struct BlobRow {
    #[diesel(sql_type = Binary)]
    val: Vec<u8>,
}

#[derive(QueryableByName)]
struct StickerRow {
    #[diesel(sql_type = Text)]
    id: String,
    #[diesel(sql_type = Text)]
    attachment_json: String,
    #[diesel(sql_type = Integer)]
    is_animated: i32,
    #[diesel(sql_type = Integer)]
    is_favorite: i32,
    #[diesel(sql_type = BigInt)]
    last_used_ts: i64,
}

impl StickerRow {
    fn into_item(self) -> Option<StickerItem> {
        Some(StickerItem {
            attachment: serde_json::from_str(&self.attachment_json).ok()?,
            id: Arc::from(self.id),
            is_animated: self.is_animated != 0,
            is_favorite: self.is_favorite != 0,
            last_used_ts: self.last_used_ts,
        })
    }
}

#[derive(QueryableByName)]
struct VoteRow {
    #[diesel(sql_type = Text)]
    voter: String,
    #[diesel(sql_type = Text)]
    hashes_json: String,
}

#[derive(QueryableByName)]
struct PersonRow {
    #[diesel(sql_type = Text)]
    jid: String,
    #[diesel(sql_type = Nullable<Text>)]
    full_name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    first_name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    push_name: Option<String>,
}

fn database(context: &'static str) -> impl Fn(diesel::result::Error) -> AppError {
    move |error| AppError::Database(format!("{context}: {error}"))
}

/// WhatsApp indexes stickers by the base64 SHA-256 of the sticker file.
pub fn sticker_id(file_sha256: &[u8]) -> Arc<str> {
    Arc::from(base64::engine::general_purpose::STANDARD.encode(file_sha256))
}

fn remote_sticker_attachment(
    file_sha256: Option<Vec<u8>>,
    file_enc_sha256: Option<Vec<u8>>,
    media_key: Option<Vec<u8>>,
    direct_path: Option<String>,
    mimetype: Option<String>,
    size: (Option<u32>, Option<u32>, Option<u64>),
) -> Option<MediaAttachment> {
    let (width, height, file_size_bytes) = size;
    Some(MediaAttachment {
        kind: MediaKind::Sticker,
        mime_type: mimetype.unwrap_or_else(|| "image/webp".to_string()),
        file_name: None,
        file_size_bytes,
        duration_secs: None,
        width,
        height,
        waveform: Vec::new(),
        local_path: None,
        thumb_path: None,
        thumbnail: None,
        download_state: MediaDownloadState::RemoteAvailable,
        direct_path: Some(direct_path?),
        media_key: Some(media_key?),
        file_sha256: Some(file_sha256?),
        file_enc_sha256,
    })
}

pub fn recent_sticker_item(meta: &wa::StickerMetadata) -> Option<StickerItem> {
    let sha = meta.file_sha256.clone()?;
    Some(StickerItem {
        id: sticker_id(&sha),
        attachment: remote_sticker_attachment(
            Some(sha),
            meta.file_enc_sha256.clone(),
            meta.media_key.clone(),
            meta.direct_path.clone(),
            meta.mimetype.clone(),
            (meta.width, meta.height, meta.file_length),
        )?,
        is_animated: false,
        is_favorite: false,
        last_used_ts: meta.last_sticker_sent_ts.unwrap_or(0),
    })
}

pub fn favorite_sticker_item(
    filehash: &str,
    action: &wa::sync_action_value::StickerAction,
) -> Option<StickerItem> {
    let sha = base64::engine::general_purpose::STANDARD
        .decode(filehash)
        .ok()?;
    Some(StickerItem {
        id: Arc::from(filehash),
        attachment: remote_sticker_attachment(
            Some(sha),
            action.file_enc_sha256.clone(),
            action.media_key.clone(),
            action.direct_path.clone(),
            action.mimetype.clone(),
            (action.width, action.height, action.file_length),
        )?,
        is_animated: false,
        is_favorite: true,
        last_used_ts: 0,
    })
}

pub fn received_sticker_item(attachment: &MediaAttachment) -> Option<StickerItem> {
    (attachment.kind == MediaKind::Sticker).then_some(())?;
    Some(StickerItem {
        id: sticker_id(attachment.file_sha256.as_deref()?),
        attachment: attachment.clone(),
        is_animated: false,
        is_favorite: false,
        last_used_ts: 0,
    })
}

pub(super) fn save_payload_tx(
    conn: &mut SqliteConnection,
    chat_jid: &str,
    message_id: &str,
    message: &wa::Message,
) -> QueryResult<usize> {
    super::message_limits::note_payload_tx(conn, chat_jid, message_id, message)?;
    sql_query(
        "INSERT OR REPLACE INTO message_payloads (chat_jid, id, proto)
         SELECT ?1, ?2, ?3 WHERE EXISTS (SELECT 1 FROM messages WHERE chat_jid = ?1 AND id = ?2)",
    )
    .bind::<Text, _>(chat_jid)
    .bind::<Text, _>(message_id)
    .bind::<Binary, _>(codec::message_to_vec(message))
    .execute(conn)
}

pub(super) fn remember_sticker_tx(
    conn: &mut SqliteConnection,
    sticker: &StickerItem,
) -> QueryResult<usize> {
    let json = serde_json::to_string(&sticker.attachment)
        .map_err(|e| diesel::result::Error::SerializationError(Box::new(e)))?;
    sql_query(
        "INSERT INTO stickers (id, attachment_json, is_animated, is_favorite, last_used_ts)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(id) DO UPDATE SET
            attachment_json = excluded.attachment_json,
            is_animated = MAX(stickers.is_animated, excluded.is_animated),
            is_favorite = MAX(stickers.is_favorite, excluded.is_favorite),
            last_used_ts = MAX(stickers.last_used_ts, excluded.last_used_ts)",
    )
    .bind::<Text, _>(sticker.id.as_ref())
    .bind::<Text, _>(&json)
    .bind::<Integer, _>(i32::from(sticker.is_animated))
    .bind::<Integer, _>(i32::from(sticker.is_favorite))
    .bind::<BigInt, _>(sticker.last_used_ts)
    .execute(conn)
}

fn prune_stickers_tx(conn: &mut SqliteConnection) -> QueryResult<usize> {
    sql_query("DELETE FROM stickers WHERE is_favorite = 0 AND last_used_ts = 0").execute(conn)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageSender {
    pub id: Arc<str>,
    pub sender: Arc<str>,
}

impl UiCacheStore {
    /// A send cut short by quitting the app never finished.
    pub fn fail_interrupted_sends(&self) -> Result<usize, AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            let failed = sql_query(
                "UPDATE messages SET receipt = 'Failed' WHERE from_me = 1 AND receipt = 'Pending'",
            )
            .execute(conn)?;
            sql_query(
                "UPDATE chats SET last_message_receipt = 'Failed'
                 WHERE last_message_from_me = 1 AND last_message_receipt = 'Pending'",
            )
            .execute(conn)?;
            Ok(failed)
        })
        .map_err(database("fail_interrupted_sends"))
    }

    pub fn save_payload(
        &self,
        chat_id: &ChatId,
        message_id: &str,
        message: &wa::Message,
    ) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        save_payload_tx(&mut conn, chat_id.as_str(), message_id, message)
            .map_err(database("save_payload"))?;
        Ok(())
    }

    pub fn load_payload(
        &self,
        chat_id: &ChatId,
        message_id: &str,
    ) -> Result<Option<wa::Message>, AppError> {
        let mut conn = self.conn()?;
        let row: Option<BlobRow> =
            sql_query("SELECT proto AS val FROM message_payloads WHERE chat_jid = ?1 AND id = ?2")
                .bind::<Text, _>(chat_id.as_str())
                .bind::<Text, _>(message_id)
                .get_result(&mut conn)
                .optional()
                .map_err(database("load_payload"))?;
        Ok(row.and_then(|row| codec::message_decode(&row.val).ok()))
    }

    /// Senders of the given messages that are cached, in the order asked.
    pub fn message_senders(
        &self,
        chat_id: &ChatId,
        message_ids: &[Arc<str>],
    ) -> Result<Vec<MessageSender>, AppError> {
        let mut conn = self.conn()?;
        let found = message_ids.iter().map(|id| {
            sql_query("SELECT sender_jid AS val FROM messages WHERE chat_jid = ?1 AND id = ?2")
                .bind::<Text, _>(chat_id.as_str())
                .bind::<Text, _>(id.as_ref())
                .get_result::<TextRow>(&mut conn)
                .optional()
                .map(|row| {
                    row.map(|row| MessageSender {
                        id: Arc::clone(id),
                        sender: Arc::from(row.val),
                    })
                })
                .map_err(database("message_senders"))
        });
        found.filter_map(Result::transpose).collect()
    }

    pub fn get_message(
        &self,
        chat_id: &ChatId,
        message_id: &str,
    ) -> Result<Option<UiMessage>, AppError> {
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
        .map_err(database("get_message"))?;
        let Some(row) = row else {
            return Ok(None);
        };
        let reactions = load_reactions_for_message_tx(&mut conn, chat_id.as_str(), message_id)
            .map_err(database("get_message reactions"))?;
        Ok(Some(row_to_ui_message(
            row,
            &HashMap::from([(message_id.to_string(), reactions)]),
        )))
    }

    pub fn set_message_content(
        &self,
        chat_id: &ChatId,
        message_id: &str,
        content: &MessageContent,
    ) -> Result<(), AppError> {
        let (kind, body, json) = encode_message_content(content);
        let mut conn = self.conn()?;
        sql_query(
            "UPDATE messages SET content_kind = ?3, body_text = ?4, content_json = ?5
             WHERE chat_jid = ?1 AND id = ?2",
        )
        .bind::<Text, _>(chat_id.as_str())
        .bind::<Text, _>(message_id)
        .bind::<Text, _>(kind)
        .bind::<Nullable<Text>, _>(body.as_deref())
        .bind::<Nullable<Text>, _>(json.as_deref())
        .execute(&mut conn)
        .map_err(database("set_message_content"))?;
        Ok(())
    }

    pub fn query_media_candidates(&self, chat_id: &ChatId) -> Result<Vec<UiMessage>, AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<MessageRow> = sql_query(
            "SELECT chat_jid, id, sender_jid, sender_name, from_me, timestamp,
                    content_kind, body_text, content_json, receipt, is_edited,
                    is_starred, is_forwarded, quoted_json
             FROM messages
             WHERE chat_jid = ?1 AND (content_kind = 'media' OR
                   (content_kind = 'text' AND (body_text LIKE '%http%' OR body_text LIKE '%www.%')))
             ORDER BY timestamp DESC, id DESC
             LIMIT ?2",
        )
        .bind::<Text, _>(chat_id.as_str())
        .bind::<BigInt, _>(MEDIA_INDEX_SCAN_LIMIT)
        .load(&mut conn)
        .map_err(database("query_media_candidates"))?;
        let no_reactions = HashMap::new();
        Ok(rows
            .into_iter()
            .map(|row| row_to_ui_message(row, &no_reactions))
            .collect())
    }

    pub fn record_poll_vote(
        &self,
        chat_id: &ChatId,
        poll_id: &str,
        voter: &str,
        hashes: &[Vec<u8>],
        timestamp_ms: i64,
    ) -> Result<(), AppError> {
        let json = serde_json::to_string(hashes)
            .map_err(|e| AppError::Database(format!("encode vote: {e}")))?;
        let mut conn = self.conn()?;
        sql_query(
            "INSERT INTO poll_votes (chat_jid, poll_id, voter, hashes_json, timestamp_ms)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(chat_jid, poll_id, voter) DO UPDATE SET
                hashes_json = excluded.hashes_json,
                timestamp_ms = excluded.timestamp_ms
             WHERE excluded.timestamp_ms >= poll_votes.timestamp_ms",
        )
        .bind::<Text, _>(chat_id.as_str())
        .bind::<Text, _>(poll_id)
        .bind::<Text, _>(voter)
        .bind::<Text, _>(&json)
        .bind::<BigInt, _>(timestamp_ms)
        .execute(&mut conn)
        .map_err(database("record_poll_vote"))?;
        Ok(())
    }

    pub fn poll_votes(
        &self,
        chat_id: &ChatId,
        poll_id: &str,
    ) -> Result<Vec<RecordedVote>, AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<VoteRow> = sql_query(
            "SELECT voter, hashes_json FROM poll_votes WHERE chat_jid = ?1 AND poll_id = ?2",
        )
        .bind::<Text, _>(chat_id.as_str())
        .bind::<Text, _>(poll_id)
        .load(&mut conn)
        .map_err(database("poll_votes"))?;
        Ok(rows
            .into_iter()
            .filter_map(|row| Some((row.voter, serde_json::from_str(&row.hashes_json).ok()?)))
            .collect())
    }

    pub fn remember_sticker(&self, sticker: &StickerItem) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        remember_sticker_tx(&mut conn, sticker).map_err(database("remember_sticker"))?;
        Ok(())
    }

    pub fn unfavorite_sticker(&self, id: &str) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            sql_query("UPDATE stickers SET is_favorite = 0 WHERE id = ?1")
                .bind::<Text, _>(id)
                .execute(conn)?;
            prune_stickers_tx(conn)
        })
        .map_err(database("unfavorite_sticker"))?;
        Ok(())
    }

    /// `not_after` keeps a sticker that was used again after the removal.
    pub fn forget_recent_sticker(&self, id: &str, not_after: Option<i64>) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            sql_query(
                "UPDATE stickers SET last_used_ts = 0
                 WHERE id = ?1 AND (?2 IS NULL OR last_used_ts <= ?2)",
            )
            .bind::<Text, _>(id)
            .bind::<Nullable<BigInt>, _>(not_after)
            .execute(conn)?;
            prune_stickers_tx(conn)
        })
        .map_err(database("forget_recent_sticker"))?;
        Ok(())
    }

    pub fn list_stickers(&self) -> Result<Vec<StickerItem>, AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<StickerRow> = sql_query(
            "SELECT id, attachment_json, is_animated, is_favorite, last_used_ts FROM stickers
             ORDER BY is_favorite DESC, last_used_ts DESC, id LIMIT ?1",
        )
        .bind::<BigInt, _>(STICKER_LIBRARY_LIMIT)
        .load(&mut conn)
        .map_err(database("list_stickers"))?;
        Ok(rows.into_iter().filter_map(StickerRow::into_item).collect())
    }

    pub fn set_chat_timer(&self, chat_id: &ChatId, secs: u32) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        sql_query("UPDATE chats SET ephemeral_secs = ?1 WHERE jid = ?2")
            .bind::<Integer, _>(i32::try_from(secs).unwrap_or(i32::MAX))
            .bind::<Text, _>(chat_id.as_str())
            .execute(&mut conn)
            .map_err(database("set_chat_timer"))?;
        Ok(())
    }

    pub fn chat_timer(&self, chat_id: &ChatId) -> Result<Option<u32>, AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<TimerRow> =
            sql_query("SELECT ephemeral_secs AS secs FROM chats WHERE jid = ?1")
                .bind::<Text, _>(chat_id.as_str())
                .load(&mut conn)
                .map_err(database("chat_timer"))?;
        Ok(rows
            .into_iter()
            .find_map(|row| row.secs)
            .and_then(|secs| u32::try_from(secs).ok())
            .filter(|secs| *secs > 0))
    }

    pub fn remove_channel(&self, jid: &str) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        sql_query("DELETE FROM channels WHERE jid = ?1")
            .bind::<Text, _>(jid)
            .execute(&mut conn)
            .map_err(database("remove_channel"))?;
        Ok(())
    }

    /// Return only labels and IDs for ordinary cached direct chats, never content/previews.
    pub fn favorite_candidates(
        &self,
        only: Option<&str>,
    ) -> Result<Vec<(ChatId, String)>, AppError> {
        #[derive(QueryableByName)]
        struct Candidate {
            #[diesel(sql_type = Text)]
            jid: String,
            #[diesel(sql_type = Text)]
            title: String,
        }
        let rows = sql_query(
            "WITH peers AS (
                SELECT c.jid, COALESCE(l.pn_jid,c.jid) AS person,
                       (c.is_group OR c.is_locked OR c.is_archived OR c.is_blocked OR c.is_favorite) AS excluded
                FROM chats c LEFT JOIN lid_numbers l ON c.jid=l.lid_jid
                WHERE c.jid GLOB '*@s.whatsapp.net' OR c.jid GLOB '*@lid'
             ), favorites_people AS (
                SELECT COALESCE(l.pn_jid,f.jid) AS person
                FROM favorites f LEFT JOIN lid_numbers l ON l.lid_jid=f.jid
             ), allowed AS (
                SELECT COALESCE(MAX(CASE WHEN jid=person THEN jid END),MIN(jid)) AS jid
                FROM peers GROUP BY person
                HAVING MAX(excluded)=0 AND person NOT IN (SELECT person FROM favorites_people)
             )
             SELECT c.jid,c.title FROM allowed a JOIN chats c ON c.jid=a.jid
             WHERE (?1 IS NULL OR c.jid=?1) ORDER BY c.title COLLATE NOCASE,c.jid",
        )
        .bind::<Nullable<Text>, _>(only)
        .load::<Candidate>(&mut *self.conn()?)
        .map_err(database("favorite_candidates"))?;
        Ok(rows
            .into_iter()
            .map(|r| (ChatId::new(r.jid), r.title))
            .collect())
    }

    pub fn favorite_jids(&self) -> Result<Vec<String>, AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<TextRow> =
            sql_query("SELECT jid AS val FROM favorites ORDER BY position, jid")
                .load(&mut conn)
                .map_err(database("favorite_jids"))?;
        Ok(rows.into_iter().map(|row| row.val).collect())
    }

    pub fn contacts(&self) -> Result<Vec<ContactEntry>, AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<PersonRow> = sql_query(
            "SELECT jid, full_name, first_name, push_name FROM contacts
             WHERE jid LIKE '%@s.whatsapp.net'",
        )
        .load(&mut conn)
        .map_err(database("contacts"))?;
        let mut entries: Vec<ContactEntry> = rows
            .into_iter()
            .filter_map(|row| {
                let phone = phone_display_from_jid(&row.jid)?;
                let saved = row
                    .full_name
                    .or(row.first_name)
                    .filter(|name| !name.is_empty());
                let is_saved = saved.is_some();
                let name = saved
                    .or(row.push_name.filter(|name| !name.is_empty()))
                    .unwrap_or_else(|| fallback_display_name(&row.jid));
                Some(
                    super::identity::chat_for_contact_tx(&mut conn, &row.jid).map(|chat| {
                        ContactEntry {
                            jid: ChatId::new(chat),
                            name: Arc::from(name),
                            phone,
                            is_saved,
                        }
                    }),
                )
            })
            .collect::<QueryResult<_>>()
            .map_err(database("contact chats"))?;
        entries.sort_by_cached_key(|entry| entry.name.to_lowercase());
        Ok(entries)
    }

    pub fn display_name(&self, jid: &str) -> Result<String, AppError> {
        let mut conn = self.conn()?;
        Ok(resolve_contact_name_tx(&mut conn, jid).unwrap_or_else(|| fallback_display_name(jid)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wacore::proto_helpers::MessageBuilderExt;

    const CHAT: &str = "15550100201@s.whatsapp.net";

    fn text_message(id: &str, text: &str) -> UiMessage {
        UiMessage {
            id: Arc::from(id),
            chat_id: ChatId::from(CHAT),
            sender_jid: Arc::from(CHAT),
            sender_name: Arc::from("Alice"),
            sender_color_idx: 0,
            from_me: false,
            timestamp: 100,
            content: MessageContent::Text(text.to_string()),
            receipt: crate::model::ReceiptStatus::Delivered,
            is_edited: false,
            is_starred: false,
            is_forwarded: false,
            quoted: None,
            reactions: Vec::new(),
        }
    }

    #[test]
    fn stored_payload_is_dropped_when_the_message_changes() {
        let store = UiCacheStore::open_in_memory().expect("store");
        let chat = ChatId::from(CHAT);
        let payload = wa::Message::text("original");
        for id in ["edited", "revoked", "deleted", "kept"] {
            store
                .upsert_message(&text_message(id, "original"), false)
                .expect("message");
            store.save_payload(&chat, id, &payload).expect("payload");
        }
        store.edit_message(&chat, "edited", "new").expect("edit");
        store.revoke_message(&chat, "revoked").expect("revoke");
        store.delete_message(&chat, "deleted").expect("delete");
        store
            .set_message_starred(&chat, "kept", true)
            .expect("star");

        let stored = |id| store.load_payload(&chat, id).expect("load");
        assert_eq!(stored("edited"), None);
        assert_eq!(stored("revoked"), None);
        assert_eq!(stored("deleted"), None);
        assert_eq!(stored("kept"), Some(payload));
    }

    #[test]
    fn message_senders_are_looked_up_per_message() {
        let store = UiCacheStore::open_in_memory().expect("store");
        let bob = UiMessage {
            sender_jid: Arc::from("15550100202@s.whatsapp.net"),
            ..text_message("from-bob", "hi")
        };
        store
            .upsert_message(&text_message("from-alice", "hi"), false)
            .expect("alice");
        store.upsert_message(&bob, false).expect("bob");

        let senders = store
            .message_senders(
                &ChatId::from(CHAT),
                &[
                    Arc::from("from-bob"),
                    Arc::from("unknown"),
                    Arc::from("from-alice"),
                ],
            )
            .expect("senders");

        assert_eq!(
            senders,
            vec![
                MessageSender {
                    id: Arc::from("from-bob"),
                    sender: Arc::from("15550100202@s.whatsapp.net"),
                },
                MessageSender {
                    id: Arc::from("from-alice"),
                    sender: Arc::from(CHAT),
                },
            ]
        );
    }

    #[test]
    fn favorite_candidates_exclude_locked_archived_blocked_and_nonordinary_rows() {
        let store = UiCacheStore::open_in_memory().unwrap();
        sql_query("INSERT INTO chats(jid,title,is_group,is_locked,is_archived,is_blocked,is_favorite) VALUES
          ('101@lid','Eligible',0,0,0,0,0), ('102@s.whatsapp.net','Archived',0,0,1,0,0),
          ('103@s.whatsapp.net','Locked',0,1,0,0,0), ('104@lid','Blocked',0,0,0,1,0),
          ('105@lid','Already favorite',0,0,0,0,1), ('106@g.us','Group',1,0,0,0,0),
          ('107@newsletter','Other',0,0,0,0,0)").execute(&mut *store.conn().unwrap()).unwrap();
        assert_eq!(
            store.favorite_candidates(None).unwrap(),
            vec![(ChatId::from("101@lid"), "Eligible".into())]
        );
        assert!(
            store
                .favorite_candidates(Some("103@s.whatsapp.net"))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn favorite_candidates_apply_eligibility_to_all_known_addresses_of_one_person() {
        let store = UiCacheStore::open_in_memory().unwrap();
        let mut c = store.conn().unwrap();
        sql_query(
            "INSERT INTO chats(jid,title,is_locked) VALUES
          ('11@lid','Alias',0),('111@s.whatsapp.net','Locked primary',1),
          ('22@lid','Locked alias',1),('222@s.whatsapp.net','Other title',0),
          ('33@lid','Safe alias',0),('333@s.whatsapp.net','Safe primary',0),
          ('44@lid','Already chosen on primary',0)",
        )
        .execute(&mut *c)
        .unwrap();
        sql_query("INSERT INTO lid_numbers(lid_jid,pn_jid) VALUES
           ('11@lid','111@s.whatsapp.net'),('22@lid','222@s.whatsapp.net'),('33@lid','333@s.whatsapp.net'),('44@lid','444@s.whatsapp.net')").execute(&mut *c).unwrap();
        sql_query("INSERT INTO favorites(jid,position) VALUES('444@s.whatsapp.net',0)")
            .execute(&mut *c)
            .unwrap();
        drop(c);
        assert_eq!(
            store.favorite_candidates(None).unwrap(),
            [(ChatId::from("333@s.whatsapp.net"), "Safe primary".into())]
        );
        assert!(
            store
                .favorite_candidates(Some("11@lid"))
                .unwrap()
                .is_empty()
        );
        assert!(
            store
                .favorite_candidates(Some("222@s.whatsapp.net"))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn favorites_survive_until_their_chat_appears() {
        let store = UiCacheStore::open_in_memory().expect("store");
        store
            .replace_favorites(&[CHAT.to_string()])
            .expect("favorites");
        assert_eq!(store.favorite_jids().expect("list"), [CHAT]);

        let summary = store
            .upsert_message(&text_message("a", "hi"), false)
            .expect("message");
        let reread = store
            .get_chat_summary(&summary.id)
            .expect("summary")
            .expect("chat");
        assert!(reread.is_favorite);
    }

    #[test]
    fn sticker_library_keeps_favorites_and_forgets_removed_recents() {
        let store = UiCacheStore::open_in_memory().expect("store");
        let meta = |sha: u8, used: i64| {
            let mut meta = wa::StickerMetadata::default();
            meta.file_sha256 = Some(vec![sha; 32]);
            meta.media_key = Some(vec![9; 32]);
            meta.direct_path = Some("/v/sticker".to_string());
            meta.last_sticker_sent_ts = Some(used);
            recent_sticker_item(&meta).expect("item")
        };
        let recent = meta(1, 50);
        let favorite = StickerItem {
            is_favorite: true,
            ..meta(2, 10)
        };
        store.remember_sticker(&recent).expect("recent");
        store.remember_sticker(&favorite).expect("favorite");
        let ids = || -> Vec<Arc<str>> {
            store
                .list_stickers()
                .expect("list")
                .into_iter()
                .map(|s| s.id)
                .collect()
        };
        assert_eq!(ids(), [Arc::clone(&favorite.id), Arc::clone(&recent.id)]);

        store
            .forget_recent_sticker(&recent.id, Some(40))
            .expect("older removal");
        assert_eq!(ids().len(), 2);
        store
            .forget_recent_sticker(&recent.id, None)
            .expect("removal");
        store
            .forget_recent_sticker(&favorite.id, None)
            .expect("removal");
        assert_eq!(ids(), [favorite.id]);
    }
}
