//! What limits who may still see a message: the disappearing timer and view once.

use super::IntRow;
use diesel::connection::SimpleConnection;
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::{BigInt, Binary, Integer, Nullable, Text};
use wacore::proto_helpers::MessageExt;
use waproto::codec;
use waproto::whatsapp as wa;

const SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS message_limits (
    chat_jid TEXT NOT NULL,
    id TEXT NOT NULL,
    expires_at INTEGER,
    view_once INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (chat_jid, id)
);
CREATE TRIGGER IF NOT EXISTS trg_message_limits_deleted AFTER DELETE ON messages
BEGIN
    DELETE FROM message_limits WHERE chat_jid = OLD.chat_jid AND id = OLD.id;
END;
";

#[derive(QueryableByName)]
struct KeyRow {
    #[diesel(sql_type = Text)]
    chat_jid: String,
    #[diesel(sql_type = Text)]
    id: String,
}

#[derive(QueryableByName)]
struct PayloadRow {
    #[diesel(sql_type = Binary)]
    proto: Vec<u8>,
}

/// Text sent from here never saved a payload, so the chat's timer is all there is.
const BACKFILL_SENT_SQL: &str = "
INSERT OR IGNORE INTO message_limits (chat_jid, id, expires_at, view_once)
SELECT m.chat_jid, m.id, m.timestamp + c.ephemeral_secs, 0
FROM messages m JOIN chats c ON c.jid = m.chat_jid
WHERE m.from_me = 1 AND c.ephemeral_secs > 0
  AND NOT EXISTS (SELECT 1 FROM message_payloads p WHERE p.chat_jid = m.chat_jid AND p.id = m.id)
";

/// Messages cached before this table existed are read back from their payloads.
pub(super) fn init(conn: &mut SqliteConnection) -> QueryResult<()> {
    conn.immediate_transaction(|conn| {
        let existing: IntRow = sql_query(
            "SELECT COUNT(*) AS val FROM sqlite_master
             WHERE type = 'table' AND name = 'message_limits'",
        )
        .get_result(conn)?;
        conn.batch_execute(SCHEMA_SQL)?;
        if existing.val > 0 {
            return Ok(());
        }
        sql_query("SELECT chat_jid, id FROM message_payloads")
            .load::<KeyRow>(conn)?
            .iter()
            .try_for_each(|key| backfill_tx(conn, key))?;
        sql_query(BACKFILL_SENT_SQL).execute(conn)?;
        Ok(())
    })
}

fn backfill_tx(conn: &mut SqliteConnection, key: &KeyRow) -> QueryResult<()> {
    let row: PayloadRow =
        sql_query("SELECT proto FROM message_payloads WHERE chat_jid = ?1 AND id = ?2")
            .bind::<Text, _>(&key.chat_jid)
            .bind::<Text, _>(&key.id)
            .get_result(conn)?;
    match codec::message_decode(&row.proto) {
        Ok(message) => note_payload_tx(conn, &key.chat_jid, &key.id, &message),
        Err(_) => Ok(()),
    }
}

pub(super) fn note_payload_tx(
    conn: &mut SqliteConnection,
    chat_jid: &str,
    message_id: &str,
    message: &wa::Message,
) -> QueryResult<()> {
    let timer = message.get_base_message().get_ephemeral_expiration();
    let view_once = message.is_view_once();
    if timer.is_none() && !view_once {
        return Ok(());
    }
    sql_query(
        "INSERT OR REPLACE INTO message_limits (chat_jid, id, expires_at, view_once)
         SELECT chat_jid, id, timestamp + ?3, ?4 FROM messages WHERE chat_jid = ?1 AND id = ?2",
    )
    .bind::<Text, _>(chat_jid)
    .bind::<Text, _>(message_id)
    .bind::<Nullable<BigInt>, _>(timer.map(i64::from))
    .bind::<Integer, _>(i32::from(view_once))
    .execute(conn)?;
    Ok(())
}

/// A message sent from here carries no timer yet: the chat's applies on the way out.
pub(super) fn note_sent_tx(
    conn: &mut SqliteConnection,
    chat_jid: &str,
    message_id: &str,
) -> QueryResult<usize> {
    sql_query(
        "INSERT OR IGNORE INTO message_limits (chat_jid, id, expires_at, view_once)
         SELECT m.chat_jid, m.id, m.timestamp + c.ephemeral_secs, 0
         FROM messages m JOIN chats c ON c.jid = m.chat_jid
         WHERE m.chat_jid = ?1 AND m.id = ?2 AND c.ephemeral_secs > 0",
    )
    .bind::<Text, _>(chat_jid)
    .bind::<Text, _>(message_id)
    .execute(conn)
}

/// Earlier builds represented kept disappearing media by clearing its expiry.
pub(super) fn recover_legacy_keeps(conn: &mut SqliteConnection) -> QueryResult<()> {
    conn.immediate_transaction(|conn| {
        let candidates = sql_query(
            "SELECT l.chat_jid, l.id FROM message_limits l
             JOIN message_payloads p ON p.chat_jid = l.chat_jid AND p.id = l.id
             WHERE l.expires_at IS NULL AND l.view_once = 0",
        )
        .load::<KeyRow>(conn)?;
        for key in candidates {
            backfill_tx(conn, &key)?;
            sql_query(
                "INSERT OR IGNORE INTO kept_messages(chat_jid,message_id,kept,at_ms)
                 SELECT chat_jid,id,1,0 FROM message_limits
                 WHERE chat_jid=?1 AND id=?2 AND expires_at IS NOT NULL AND view_once=0",
            )
            .bind::<Text, _>(&key.chat_jid)
            .bind::<Text, _>(&key.id)
            .execute(conn)?;
        }
        Ok(())
    })
}

pub(super) fn rename_tx(
    conn: &mut SqliteConnection,
    chat_jid: &str,
    old_id: &str,
    new_id: &str,
) -> QueryResult<usize> {
    sql_query("UPDATE OR REPLACE message_limits SET id = ?3 WHERE chat_jid = ?1 AND id = ?2")
        .bind::<Text, _>(chat_jid)
        .bind::<Text, _>(old_id)
        .bind::<Text, _>(new_id)
        .execute(conn)
}
