use super::{MessageRow, UiCacheStore, hydrate_rows};
use crate::backend::api::{HistoryAnchor, HistoryPage};
use crate::model::{AppError, ChatId};
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::{BigInt, Nullable, Text};
use std::sync::Arc;

#[derive(QueryableByName)]
struct CursorRow {
    #[diesel(sql_type = Text)]
    id: String,
    #[diesel(sql_type = BigInt)]
    timestamp: i64,
}

#[derive(QueryableByName)]
struct EarliestRow {
    #[diesel(sql_type = Nullable<BigInt>)]
    val: Option<i64>,
}

fn find_cursor(
    conn: &mut SqliteConnection,
    chat_id: &ChatId,
    anchor: &HistoryAnchor,
) -> QueryResult<Option<CursorRow>> {
    match anchor {
        HistoryAnchor::Message(id) => {
            sql_query("SELECT id, timestamp FROM messages WHERE chat_jid = ?1 AND id = ?2")
                .bind::<Text, _>(chat_id.as_str())
                .bind::<Text, _>(id.as_ref())
                .get_result(conn)
                .optional()
        }
        HistoryAnchor::Since(start) => {
            let after = sql_query(
                "SELECT id, timestamp FROM messages
                 WHERE chat_jid = ?1 AND timestamp >= ?2 AND content_kind != 'system'
                 ORDER BY timestamp ASC, id ASC LIMIT 1",
            )
            .bind::<Text, _>(chat_id.as_str())
            .bind::<BigInt, _>(*start)
            .get_result(conn)
            .optional()?;
            if after.is_some() {
                return Ok(after);
            }
            sql_query(
                "SELECT id, timestamp FROM messages
                 WHERE chat_jid = ?1 AND timestamp < ?2 AND content_kind != 'system'
                 ORDER BY timestamp DESC, id DESC LIMIT 1",
            )
            .bind::<Text, _>(chat_id.as_str())
            .bind::<BigInt, _>(*start)
            .get_result(conn)
            .optional()
        }
    }
}

fn rows_beside(
    conn: &mut SqliteConnection,
    chat_id: &ChatId,
    cursor: &CursorRow,
    query: &str,
    limit: usize,
) -> QueryResult<Vec<MessageRow>> {
    sql_query(query)
        .bind::<Text, _>(chat_id.as_str())
        .bind::<BigInt, _>(cursor.timestamp)
        .bind::<Text, _>(cursor.id.as_str())
        .bind::<BigInt, _>(limit as i64)
        .load(conn)
}

impl UiCacheStore {
    pub fn earliest_message_ts(&self) -> Result<Option<i64>, AppError> {
        let mut conn = self.conn()?;
        sql_query("SELECT MIN(timestamp) AS val FROM messages WHERE timestamp > 0")
            .get_result::<EarliestRow>(&mut conn)
            .map(|row| row.val)
            .map_err(|e| AppError::Database(format!("earliest_message_ts: {e}")))
    }

    /// Up to `limit` messages holding the anchored one: two thirds from it onwards, the rest
    /// older, and older ones take whatever the newer side leaves free.
    pub fn messages_around(
        &self,
        chat_id: &ChatId,
        anchor: &HistoryAnchor,
        limit: usize,
    ) -> Result<Option<HistoryPage>, AppError> {
        let mut conn = self.conn()?;
        let failed = |e: diesel::result::Error| AppError::Database(format!("messages_around: {e}"));
        let Some(cursor) = find_cursor(&mut conn, chat_id, anchor).map_err(failed)? else {
            return Ok(None);
        };

        let newer_limit = (limit - limit / 3).max(1);
        let newer = rows_beside(
            &mut conn,
            chat_id,
            &cursor,
            "SELECT chat_jid, id, sender_jid, sender_name, from_me, timestamp,
                    content_kind, body_text, content_json, receipt, is_edited,
                    is_starred, is_forwarded, quoted_json
             FROM messages
             WHERE chat_jid = ?1 AND (timestamp, id) >= (?2, ?3)
             ORDER BY timestamp ASC, id ASC
             LIMIT ?4",
            newer_limit + 1,
        )
        .map_err(failed)?;
        let has_newer = newer.len() > newer_limit;

        let older_limit = limit.saturating_sub(newer.len().min(newer_limit));
        let older = rows_beside(
            &mut conn,
            chat_id,
            &cursor,
            "SELECT chat_jid, id, sender_jid, sender_name, from_me, timestamp,
                    content_kind, body_text, content_json, receipt, is_edited,
                    is_starred, is_forwarded, quoted_json
             FROM messages
             WHERE chat_jid = ?1 AND (timestamp, id) < (?2, ?3)
             ORDER BY timestamp DESC, id DESC
             LIMIT ?4",
            older_limit + 1,
        )
        .map_err(failed)?;
        let has_older = older.len() > older_limit;

        let rows = older
            .into_iter()
            .take(older_limit)
            .rev()
            .chain(newer.into_iter().take(newer_limit))
            .collect();
        Ok(Some(HistoryPage {
            target: Arc::from(cursor.id),
            messages: hydrate_rows(&mut conn, chat_id, rows)?,
            has_older,
            has_newer,
        }))
    }
}

#[cfg(test)]
#[path = "history_tests.rs"]
mod tests;
