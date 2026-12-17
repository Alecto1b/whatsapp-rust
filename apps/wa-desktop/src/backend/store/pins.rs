use super::UiCacheStore;
use super::extras::database;
use crate::backend::pins::{
    ChatPins, KeepUpdate, MAX_PINS, PinState, PinTarget, PinUpdate, PinnedMessage,
};
use crate::model::{AppError, ChatId};
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::{BigInt, Integer, Nullable, Text};
use std::sync::Arc;

/// Unpins and undone keeps stay as rows so an older change that arrives late cannot
/// bring them back.
pub(super) const PINS_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS message_pins (
    chat_jid TEXT NOT NULL,
    message_id TEXT NOT NULL,
    sender_jid TEXT NOT NULL,
    from_me INTEGER NOT NULL,
    pinned INTEGER NOT NULL,
    at_ms INTEGER NOT NULL,
    expires_at INTEGER,
    PRIMARY KEY (chat_jid, message_id)
);
CREATE TABLE IF NOT EXISTS kept_messages (
    chat_jid TEXT NOT NULL,
    message_id TEXT NOT NULL,
    kept INTEGER NOT NULL,
    at_ms INTEGER NOT NULL,
    PRIMARY KEY (chat_jid, message_id)
);
";

#[derive(QueryableByName)]
struct PinRow {
    #[diesel(sql_type = Text)]
    message_id: String,
    #[diesel(sql_type = Text)]
    sender_jid: String,
    #[diesel(sql_type = Integer)]
    from_me: i32,
    #[diesel(sql_type = BigInt)]
    at_ms: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    expires_at: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    message_expires_at: Option<i64>,
}

#[derive(QueryableByName)]
struct KeptRow {
    #[diesel(sql_type = Text)]
    message_id: String,
}

pub(super) fn apply_pin_tx(conn: &mut SqliteConnection, update: &PinUpdate) -> QueryResult<()> {
    let (pinned, expires_at) = match update.state {
        PinState::Pinned { expires_at } => (1, expires_at),
        PinState::Unpinned => (0, None),
    };
    sql_query(
        "INSERT INTO message_pins
            (chat_jid, message_id, sender_jid, from_me, pinned, at_ms, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(chat_jid, message_id) DO UPDATE SET
            sender_jid = CASE WHEN excluded.sender_jid = '' THEN sender_jid
                              ELSE excluded.sender_jid END,
            from_me = max(from_me, excluded.from_me),
            pinned = excluded.pinned,
            at_ms = excluded.at_ms,
            expires_at = excluded.expires_at
         WHERE (excluded.at_ms, -excluded.pinned)
             > (message_pins.at_ms, -message_pins.pinned)",
    )
    .bind::<Text, _>(update.chat_id.as_str())
    .bind::<Text, _>(update.target.message_id.as_ref())
    .bind::<Text, _>(update.target.sender_jid.as_ref())
    .bind::<Integer, _>(i32::from(update.target.from_me))
    .bind::<Integer, _>(pinned)
    .bind::<BigInt, _>(update.at_ms)
    .bind::<Nullable<BigInt>, _>(expires_at)
    .execute(conn)?;
    Ok(())
}

pub(super) fn apply_keep_tx(conn: &mut SqliteConnection, update: &KeepUpdate) -> QueryResult<()> {
    sql_query(
        "INSERT INTO kept_messages (chat_jid, message_id, kept, at_ms)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(chat_jid, message_id) DO UPDATE SET
            kept = excluded.kept,
            at_ms = excluded.at_ms
         WHERE (excluded.at_ms, -excluded.kept)
             > (kept_messages.at_ms, -kept_messages.kept)",
    )
    .bind::<Text, _>(update.chat_id.as_str())
    .bind::<Text, _>(update.message_id.as_ref())
    .bind::<Integer, _>(i32::from(update.kept))
    .bind::<BigInt, _>(update.at_ms)
    .execute(conn)?;
    Ok(())
}

/// WhatsApp Web deletes the pins and keeps that point at a message when it removes it.
pub(super) fn forget_message_tx(
    conn: &mut SqliteConnection,
    chat_jid: &str,
    message_id: &str,
) -> QueryResult<()> {
    for sql in [
        "DELETE FROM message_pins WHERE chat_jid = ?1 AND message_id = ?2",
        "DELETE FROM kept_messages WHERE chat_jid = ?1 AND message_id = ?2",
    ] {
        sql_query(sql)
            .bind::<Text, _>(chat_jid)
            .bind::<Text, _>(message_id)
            .execute(conn)?;
    }
    Ok(())
}

/// After a chat is cleared or deleted only the messages it still holds keep their pins.
pub(super) fn forget_removed_tx(conn: &mut SqliteConnection, chat_jid: &str) -> QueryResult<()> {
    for sql in [
        "DELETE FROM message_pins WHERE chat_jid = ?1
         AND message_id NOT IN (SELECT id FROM messages WHERE chat_jid = ?1)",
        "DELETE FROM kept_messages WHERE chat_jid = ?1
         AND message_id NOT IN (SELECT id FROM messages WHERE chat_jid = ?1)",
    ] {
        sql_query(sql).bind::<Text, _>(chat_jid).execute(conn)?;
    }
    Ok(())
}

impl UiCacheStore {
    pub(crate) fn pin_preview_allowed(
        &self,
        chat_id: &ChatId,
        id: &str,
        now: i64,
    ) -> Result<bool, AppError> {
        let mut conn = self.conn()?;
        sql_query(
            "SELECT id AS message_id FROM message_limits WHERE chat_jid = ?1 AND id = ?2
             AND (view_once = 1 OR expires_at <= ?3)",
        )
        .bind::<Text, _>(chat_id.as_str())
        .bind::<Text, _>(id)
        .bind::<BigInt, _>(now)
        .get_result::<KeptRow>(&mut conn)
        .optional()
        .map(|restricted| restricted.is_none())
        .map_err(database("pin preview"))
    }

    pub fn apply_pin(&self, update: &PinUpdate) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction(|conn| apply_pin_tx(conn, update))
            .map_err(database("apply_pin"))
    }

    pub fn apply_keep(&self, update: &KeepUpdate) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        apply_keep_tx(&mut conn, update).map_err(database("apply_keep"))
    }

    /// The chat's pins that have not expired by `now_secs`, dropping the ones that have.
    pub fn chat_pins(&self, chat_id: &ChatId, now_secs: i64) -> Result<ChatPins, AppError> {
        let (rows, kept) = {
            let mut conn = self.conn()?;
            sql_query(
                "UPDATE message_pins SET pinned = 0, expires_at = NULL
                 WHERE chat_jid = ?1 AND pinned = 1 AND expires_at IS NOT NULL
                   AND expires_at <= ?2",
            )
            .bind::<Text, _>(chat_id.as_str())
            .bind::<BigInt, _>(now_secs)
            .execute(&mut conn)
            .map_err(database("expire pins"))?;
            let rows: Vec<PinRow> = sql_query(
                "SELECT p.message_id, p.sender_jid, p.from_me, p.at_ms, p.expires_at,
                        l.expires_at AS message_expires_at
                 FROM message_pins p LEFT JOIN message_limits l
                   ON l.chat_jid = p.chat_jid AND l.id = p.message_id
                 WHERE p.chat_jid = ?1 AND p.pinned = 1
                 ORDER BY p.at_ms DESC, p.message_id LIMIT ?2",
            )
            .bind::<Text, _>(chat_id.as_str())
            .bind::<BigInt, _>(i64::try_from(MAX_PINS).unwrap_or(i64::MAX))
            .load(&mut conn)
            .map_err(database("chat_pins"))?;
            let kept: Vec<KeptRow> =
                sql_query("SELECT message_id FROM kept_messages WHERE chat_jid = ?1 AND kept = 1")
                    .bind::<Text, _>(chat_id.as_str())
                    .load(&mut conn)
                    .map_err(database("kept_messages"))?;
            (rows, kept)
        };
        let pins = rows
            .into_iter()
            .map(|row| {
                let message = if self.pin_preview_allowed(chat_id, &row.message_id, now_secs)? {
                    self.get_message(chat_id, &row.message_id)?.map(Box::new)
                } else {
                    None
                };
                let from_me = message
                    .as_ref()
                    .map_or(row.from_me != 0, |message| message.from_me);
                Ok(PinnedMessage {
                    target: PinTarget {
                        message_id: Arc::from(row.message_id),
                        sender_jid: Arc::from(row.sender_jid),
                        from_me,
                    },
                    pinned_at_ms: row.at_ms,
                    expires_at: row
                        .expires_at
                        .into_iter()
                        .chain(row.message_expires_at)
                        .min(),
                    message,
                })
            })
            .collect::<Result<Vec<_>, AppError>>()?;
        Ok(ChatPins::sorted(
            chat_id.clone(),
            pins,
            kept.into_iter()
                .map(|row| Arc::from(row.message_id))
                .collect(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{MessageContent, ReceiptStatus, UiMessage};

    const CHAT: &str = "15550100002@s.whatsapp.net";

    fn message(id: &str, starred: bool) -> UiMessage {
        UiMessage {
            id: Arc::from(id),
            chat_id: ChatId::from(CHAT),
            sender_jid: Arc::from(CHAT),
            sender_name: Arc::from("Bob"),
            sender_color_idx: 0,
            from_me: false,
            timestamp: 1_700_000_000,
            content: MessageContent::Text("hi".into()),
            receipt: ReceiptStatus::Delivered,
            is_edited: false,
            is_starred: starred,
            is_forwarded: false,
            quoted: None,
            reactions: Vec::new(),
        }
    }

    fn pin_and_keep(store: &UiCacheStore, id: &str, at_ms: i64) {
        store
            .apply_pin(&pin(id, PinState::Pinned { expires_at: None }, at_ms))
            .expect("pin");
        store
            .apply_keep(&KeepUpdate {
                chat_id: ChatId::from(CHAT),
                message_id: Arc::from(id),
                kept: true,
                at_ms,
            })
            .expect("keep");
    }

    fn kept_ids(store: &UiCacheStore) -> Vec<String> {
        let mut ids: Vec<String> = store
            .chat_pins(&ChatId::from(CHAT), 0)
            .expect("pins")
            .kept
            .iter()
            .map(ToString::to_string)
            .collect();
        ids.sort();
        ids
    }

    #[test]
    fn removing_messages_forgets_their_pins_and_keeps() {
        let store = UiCacheStore::open_in_memory().expect("store");
        let chat = ChatId::from(CHAT);
        for (id, starred) in [("A", false), ("B", false), ("S", true)] {
            store
                .upsert_message(&message(id, starred), true)
                .expect("message");
        }
        for (at_ms, id) in [(1, "A"), (2, "S"), (3, "UNCACHED")] {
            pin_and_keep(&store, id, at_ms);
        }

        store.delete_message(&chat, "A").expect("delete");
        assert_eq!(pinned_ids(&store, 0), ["S", "UNCACHED"]);
        assert_eq!(kept_ids(&store), ["S", "UNCACHED"]);

        store.clear_chat(&chat, false).expect("clear");
        assert_eq!(
            pinned_ids(&store, 0),
            ["S"],
            "a starred message stays pinned"
        );
        assert_eq!(kept_ids(&store), ["S"]);

        store.delete_chat(&chat).expect("delete chat");
        assert!(pinned_ids(&store, 0).is_empty());
        assert!(kept_ids(&store).is_empty());
    }

    #[test]
    fn a_pin_that_does_not_know_the_message_is_mine_keeps_it_mine() {
        let store = UiCacheStore::open_in_memory().expect("store");
        let mine = PinUpdate {
            target: PinTarget {
                from_me: true,
                ..pin("M", PinState::Unpinned, 0).target
            },
            ..pin("M", PinState::Pinned { expires_at: None }, 1)
        };
        store.apply_pin(&mine).expect("my pin");
        store
            .apply_pin(&pin("M", PinState::Pinned { expires_at: None }, 2))
            .expect("their pin");
        let pins = store.chat_pins(&ChatId::from(CHAT), 0).expect("pins");
        assert!(pins.pins[0].target.from_me);
    }

    #[test]
    fn a_cached_message_says_whose_the_pinned_message_is() {
        let store = UiCacheStore::open_in_memory().expect("store");
        let mine = UiMessage {
            from_me: true,
            ..message("M", false)
        };
        store.upsert_message(&mine, false).expect("message");
        store
            .apply_pin(&pin("M", PinState::Pinned { expires_at: None }, 1))
            .expect("pin");
        let pins = store.chat_pins(&ChatId::from(CHAT), 0).expect("pins");
        assert!(pins.pins[0].target.from_me);
    }

    fn pin(id: &str, state: PinState, at_ms: i64) -> PinUpdate {
        PinUpdate {
            chat_id: ChatId::from(CHAT),
            target: PinTarget {
                message_id: Arc::from(id),
                sender_jid: Arc::from(CHAT),
                from_me: false,
            },
            state,
            at_ms,
        }
    }

    fn pinned_ids(store: &UiCacheStore, now: i64) -> Vec<String> {
        let mut ids: Vec<String> = store
            .chat_pins(&ChatId::from(CHAT), now)
            .expect("pins")
            .pins
            .into_iter()
            .map(|pin| pin.target.message_id.to_string())
            .collect();
        ids.sort();
        ids
    }

    #[test]
    fn pins_survive_a_reopen_until_they_expire() {
        let dir = crate::backend::test_support::temp_dir("pins-reopen");
        let db = dir.join("cache.db");
        {
            let store = UiCacheStore::open(&db).expect("store");
            store
                .apply_pin(&pin(
                    "A",
                    PinState::Pinned {
                        expires_at: Some(2_000),
                    },
                    1_000,
                ))
                .expect("pin");
            store
                .apply_pin(&pin("B", PinState::Pinned { expires_at: None }, 1_100))
                .expect("pin");
        }
        let store = UiCacheStore::open(&db).expect("reopen");
        assert_eq!(pinned_ids(&store, 1_999), ["A", "B"]);
        assert_eq!(pinned_ids(&store, 2_000), ["B"]);
        store
            .apply_pin(&pin(
                "A",
                PinState::Pinned {
                    expires_at: Some(2_000),
                },
                1_000,
            ))
            .expect("same historical pin replayed");
        assert_eq!(
            pinned_ids(&store, 1_000),
            ["B"],
            "expiry keeps the anti-replay marker"
        );
    }

    #[test]
    fn the_later_change_wins_whatever_order_they_arrive_in() {
        let store = UiCacheStore::open_in_memory().expect("store");
        store
            .apply_pin(&pin("A", PinState::Unpinned, 2_000))
            .expect("unpin");
        store
            .apply_pin(&pin("A", PinState::Pinned { expires_at: None }, 1_000))
            .expect("late pin");
        assert!(pinned_ids(&store, 0).is_empty());

        store
            .apply_pin(&pin("A", PinState::Pinned { expires_at: None }, 3_000))
            .expect("pin again");
        assert_eq!(pinned_ids(&store, 0), ["A"]);
    }

    #[test]
    fn displaying_the_newest_three_never_fabricates_an_unpin() {
        let store = UiCacheStore::open_in_memory().expect("store");
        for (id, at) in [("A", 1), ("B", 2), ("C", 3), ("D", 4)] {
            store
                .apply_pin(&pin(id, PinState::Pinned { expires_at: None }, at))
                .expect("pin");
        }
        assert_eq!(pinned_ids(&store, 0), ["B", "C", "D"]);
        store
            .apply_pin(&pin("D", PinState::Unpinned, 5))
            .expect("unpin");
        assert_eq!(pinned_ids(&store, 0), ["A", "B", "C"]);
    }

    #[test]
    fn keep_and_unkeep_survive_reopens_and_reject_stale_updates() {
        let dir = crate::backend::test_support::temp_dir("keeps-reopen");
        let db = dir.join("cache.db");
        let keep = |kept, at_ms| KeepUpdate {
            chat_id: ChatId::from(CHAT),
            message_id: Arc::from("K"),
            kept,
            at_ms,
        };

        {
            let store = UiCacheStore::open(&db).expect("store");
            store
                .upsert_message(&message("K", false), true)
                .expect("cache message");
            store.apply_keep(&keep(true, 10)).expect("keep");
        }
        {
            let store = UiCacheStore::open(&db).expect("reopen after keep");
            assert_eq!(kept_ids(&store), ["K"]);
            store.apply_keep(&keep(false, 5)).expect("stale unkeep");
            assert_eq!(kept_ids(&store), ["K"]);

            store.apply_keep(&keep(false, 20)).expect("unkeep");
        }

        let store = UiCacheStore::open(&db).expect("reopen after unkeep");
        assert!(kept_ids(&store).is_empty());
        store.apply_keep(&keep(true, 15)).expect("stale keep");
        assert!(kept_ids(&store).is_empty());
        store.apply_keep(&keep(true, 20)).expect("equal replay");
        assert!(kept_ids(&store).is_empty());
    }
}
