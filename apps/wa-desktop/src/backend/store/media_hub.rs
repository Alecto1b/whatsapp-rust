//! Media, documents and links from every chat, one page at a time.

use super::{
    MessageRow, UiCacheStore, escape_like, fallback_display_name, identity, row_to_ui_message,
    upsert_message_row_tx,
};
use crate::model::{
    AppError, ChatId, ChatSummary, HubCursor, HubFilter, HubItem, HubPage, HubQuery, HubSort,
    HubTab, SentBy, UiMessage, message_links,
};
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::{BigInt, Integer, Nullable, Text};
use std::collections::HashMap;
use std::sync::Arc;

diesel::define_sql_function! {
    /// The string or number at a JSON pointer. The bundled SQLite is built
    /// without its JSON functions.
    fn content_field(content: Nullable<Text>, pointer: Text) -> Nullable<Text>;
}

fn read_field(content: &str, pointer: &str) -> Option<String> {
    let document: serde_json::Value = serde_json::from_str(content).ok()?;
    match document.pointer(pointer)? {
        serde_json::Value::String(text) => Some(text.clone()),
        serde_json::Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

pub(super) fn register_functions(conn: &mut SqliteConnection) -> QueryResult<()> {
    content_field_utils::register_impl(conn, |content: Option<String>, pointer: String| {
        content.and_then(|content| read_field(&content, &pointer))
    })
}

macro_rules! has_link {
    ($value:literal) => {
        concat!(
            "(",
            $value,
            " LIKE '%http://%' OR ",
            $value,
            " LIKE '%https://%' OR ",
            $value,
            " LIKE '%www.%')"
        )
    };
}

macro_rules! matches_needle {
    ($value:literal) => {
        concat!($value, " LIKE ?3 ESCAPE '\\'")
    };
}

const MEDIA_CONTENT: &str = "m.content_kind = 'media'
    AND content_field(m.content_json, '/Media/attachment/kind') IN ('Image', 'Video')";
const DOCS_CONTENT: &str = "m.content_kind = 'media'
    AND content_field(m.content_json, '/Media/attachment/kind') = 'Document'";
const LINKS_CONTENT: &str = concat!(
    "m.content_kind = 'link' OR (m.content_kind = 'text' AND ",
    has_link!("m.body_text"),
    ") OR (m.content_kind = 'media' AND ",
    has_link!("content_field(m.content_json, '/Media/caption')"),
    ")"
);

const NAMES_FILTER: &str = concat!(
    matches_needle!("c.title"),
    " OR (m.from_me = 0 AND (",
    matches_needle!("m.sender_name"),
    " OR EXISTS (SELECT 1 FROM contacts k
        WHERE (k.jid = m.sender_jid
            OR k.jid = (SELECT pn_jid FROM lid_numbers WHERE lid_jid = m.sender_jid))
        AND (",
    matches_needle!("k.full_name"),
    " OR ",
    matches_needle!("k.push_name"),
    "))))"
);
const MEDIA_TEXT_FILTER: &str = matches_needle!("content_field(m.content_json, '/Media/caption')");
const DOCS_TEXT_FILTER: &str = concat!(
    matches_needle!("content_field(m.content_json, '/Media/caption')"),
    " OR ",
    matches_needle!("content_field(m.content_json, '/Media/attachment/file_name')")
);
const LINKS_TEXT_FILTER: &str = concat!(
    matches_needle!("m.body_text"),
    " OR ",
    matches_needle!("content_field(m.content_json, '/Link/preview/title')"),
    " OR ",
    matches_needle!("content_field(m.content_json, '/Link/preview/description')")
);

#[derive(QueryableByName)]
struct HubRow {
    #[diesel(embed)]
    message: MessageRow,
    #[diesel(sql_type = Text)]
    chat_title: String,
    #[diesel(sql_type = Integer)]
    is_group: i32,
    #[diesel(sql_type = Nullable<BigInt>)]
    expires_at: Option<i64>,
    #[diesel(sql_type = BigInt)]
    sort_key: i64,
}

fn sql(query: &HubQuery) -> String {
    let content = match query.tab {
        HubTab::Media => MEDIA_CONTENT,
        HubTab::Docs => DOCS_CONTENT,
        HubTab::Links => LINKS_CONTENT,
    };
    let filter = match (&query.filter, query.tab) {
        (HubFilter::Everything, _) => "1",
        (HubFilter::Names(_), _) => NAMES_FILTER,
        (HubFilter::Text(_), HubTab::Media) => MEDIA_TEXT_FILTER,
        (HubFilter::Text(_), HubTab::Docs) => DOCS_TEXT_FILTER,
        (HubFilter::Text(_), HubTab::Links) => LINKS_TEXT_FILTER,
    };
    let key = match query.sort {
        HubSort::Newest | HubSort::Oldest => "m.timestamp",
        HubSort::Largest => {
            "CAST(COALESCE(content_field(m.content_json, '/Media/attachment/file_size_bytes'), 0)
                  AS INTEGER)"
        }
    };
    let (past, direction) = match query.sort {
        HubSort::Newest | HubSort::Largest => ("<", "DESC"),
        HubSort::Oldest => (">", "ASC"),
    };
    format!(
        "SELECT m.chat_jid, m.id, m.sender_jid, m.sender_name, m.from_me, m.timestamp,
                m.content_kind, m.body_text, m.content_json, m.receipt, m.is_edited,
                m.is_starred, m.is_forwarded, m.quoted_json,
                c.title AS chat_title, c.is_group AS is_group, l.expires_at AS expires_at,
                {key} AS sort_key
         FROM messages m
         JOIN chats c ON c.jid = m.chat_jid
         LEFT JOIN message_limits l ON l.chat_jid = m.chat_jid AND l.id = m.id
         WHERE c.is_locked = 0
           AND m.chat_jid NOT LIKE '%@newsletter' AND m.chat_jid NOT LIKE '%@broadcast'
           AND COALESCE(l.view_once, 0) = 0
           AND (l.expires_at IS NULL OR l.expires_at > ?1)
           AND (?2 IS NULL OR m.from_me = ?2)
           AND ({content})
           AND ({filter})
           AND (?4 IS NULL OR ({key}, m.chat_jid, m.id) {past} (?4, ?5, ?6))
         ORDER BY {key} {direction}, m.chat_jid {direction}, m.id {direction}
         LIMIT ?7"
    )
}

fn load_rows(
    conn: &mut SqliteConnection,
    query: &HubQuery,
    now: i64,
    limit: usize,
) -> QueryResult<Vec<HubRow>> {
    let from_me = match query.sent_by {
        SentBy::All => None,
        SentBy::You => Some(1),
        SentBy::Others => Some(0),
    };
    let needle = match &query.filter {
        HubFilter::Everything => None,
        HubFilter::Names(needle) | HubFilter::Text(needle) => {
            Some(format!("%{}%", escape_like(needle)))
        }
    };
    let after = query.after.as_ref();
    sql_query(sql(query))
        .bind::<BigInt, _>(now)
        .bind::<Nullable<Integer>, _>(from_me)
        .bind::<Nullable<Text>, _>(needle)
        .bind::<Nullable<BigInt>, _>(after.map(|cursor| cursor.key))
        .bind::<Nullable<Text>, _>(after.map(|cursor| cursor.chat_id.as_str()))
        .bind::<Nullable<Text>, _>(after.map(|cursor| cursor.message_id.as_ref()))
        .bind::<BigInt, _>(i64::try_from(limit).unwrap_or(i64::MAX))
        .load(conn)
}

fn hub_item(conn: &mut SqliteConnection, row: HubRow) -> QueryResult<HubItem> {
    let message =
        identity::label_group_sender_tx(conn, row_to_ui_message(row.message, &HashMap::new()))?;
    let jid = message.chat_id.as_str();
    let chat_title: Arc<str> = if row.chat_title.is_empty() || row.chat_title == jid {
        Arc::from(fallback_display_name(jid))
    } else {
        Arc::from(row.chat_title)
    };
    Ok(HubItem {
        chat_title,
        is_group: row.is_group != 0,
        expires_at: row.expires_at,
        message,
    })
}

fn page_tx(conn: &mut SqliteConnection, query: &HubQuery, now: i64) -> QueryResult<HubPage> {
    let limit = query.limit.max(1);
    let rows = load_rows(conn, query, now, limit + 1)?;
    let next = rows
        .get(limit - 1)
        .filter(|_| rows.len() > limit)
        .map(|row| HubCursor {
            key: row.sort_key,
            chat_id: ChatId::new(row.message.chat_jid.clone()),
            message_id: Arc::from(row.message.id.as_str()),
        });
    let items = rows
        .into_iter()
        .take(limit)
        .map(|row| hub_item(conn, row))
        .filter(|item| {
            query.tab != HubTab::Links
                || !matches!(item, Ok(item) if message_links(&item.message.content).is_empty())
        })
        .collect::<QueryResult<Vec<_>>>()?;
    match next {
        // A page made only of look-alikes such as a bare "www." moves on.
        Some(after) if items.is_empty() => page_tx(
            conn,
            &HubQuery {
                after: Some(after),
                ..query.clone()
            },
            now,
        ),
        next => Ok(HubPage { items, next }),
    }
}

impl UiCacheStore {
    /// Locked chats, view once media and messages past their timer stay out.
    pub fn query_media_hub(&self, query: &HubQuery, now: i64) -> Result<HubPage, AppError> {
        let mut conn = self.conn()?;
        page_tx(&mut conn, query, now)
            .map_err(|e| AppError::Database(format!("query_media_hub: {e}")))
    }

    /// Fills an empty cache from messages held in memory, so the demo chats are
    /// searched by the same query as a real account.
    pub fn seed_media_hub<'a>(
        &self,
        chats: &[ChatSummary],
        messages: impl IntoIterator<Item = &'a UiMessage>,
    ) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            chats.iter().try_for_each(|chat| {
                sql_query(
                    "INSERT INTO chats (jid, title, is_group, is_locked) VALUES (?1, ?2, ?3, ?4)",
                )
                .bind::<Text, _>(chat.id.as_str())
                .bind::<Text, _>(chat.title.as_ref())
                .bind::<Integer, _>(i32::from(chat.is_group))
                .bind::<Integer, _>(i32::from(chat.is_locked))
                .execute(conn)
                .map(drop)
            })?;
            messages
                .into_iter()
                .try_for_each(|message| upsert_message_row_tx(conn, message, None).map(drop))
        })
        .map_err(|e| AppError::Database(format!("seed_media_hub: {e}")))
    }
}

#[cfg(test)]
#[path = "media_hub_tests.rs"]
mod tests;
