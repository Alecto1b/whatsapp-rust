use super::{ChatRow, UiCacheStore, summarize_tx};
use crate::backend::chat_lock::{
    ChatLockSettings, ChatLockSnapshot, CodeEncoding, LockCheck, SecretCode,
};
use crate::model::{AppError, ChatId};
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::{BigInt, Binary, Integer, Nullable, Text};
use std::collections::HashSet;
use std::num::NonZeroU32;

/// Lock state lives apart from `chats` because it can arrive before the chat has a row, and
/// under either of a person's two addresses. The `chats.is_locked` column is what older
/// builds wrote and only seeds the table.
///
/// `decided_at` is when app state said so, and empty for what history or an older build said.
/// A person's addresses are decided together: the newest app state decision wins over every
/// other row, and without one any lock counts.
pub(super) const CHAT_LOCK_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS chat_locks (
    jid TEXT PRIMARY KEY NOT NULL,
    locked INTEGER NOT NULL,
    decided_at INTEGER
);
CREATE TABLE IF NOT EXISTS chat_lock_backfill (id INTEGER PRIMARY KEY CHECK (id = 1));
CREATE TABLE IF NOT EXISTS chat_lock_settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    hide_entry INTEGER NOT NULL,
    encoding INTEGER,
    iterations INTEGER,
    salt BLOB,
    digest BLOB
);
INSERT OR IGNORE INTO chat_locks (jid, locked) SELECT jid, 1 FROM chats WHERE is_locked = 1;
DROP VIEW IF EXISTS chat_view;
DROP VIEW IF EXISTS locked_jids;
CREATE VIEW locked_jids AS
    WITH ranked AS (
        SELECT person, locked, ROW_NUMBER() OVER (
            PARTITION BY person ORDER BY decided_at IS NULL, decided_at DESC, locked DESC
        ) AS place
        FROM (
            SELECT COALESCE(n.pn_jid, l.jid) AS person, l.locked, l.decided_at
            FROM chat_locks l LEFT JOIN lid_numbers n ON n.lid_jid = l.jid
        )
    ),
    people AS (SELECT person FROM ranked WHERE place = 1 AND locked = 1)
    SELECT person AS jid FROM people
    UNION SELECT n.lid_jid FROM people JOIN lid_numbers n ON n.pn_jid = people.person;
CREATE VIEW chat_view AS SELECT
    jid, title, is_group, is_archived, is_pinned, is_muted, mute_until_ts, is_favorite,
    jid IN (SELECT jid FROM locked_jids) AS is_locked,
    is_blocked, unread_count, last_message_preview, last_message_ts, last_message_from_me,
    last_message_receipt, last_message_media_tag, about_or_description, ephemeral_secs,
    avatar_path, avatar_id
FROM chats;";

const ENCODING_UTF8: i32 = 0;
const ENCODING_UTF8_BROKEN: i32 = 1;

#[derive(QueryableByName)]
struct JidRow {
    #[diesel(sql_type = Text)]
    jid: String,
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    count: i64,
}

#[derive(QueryableByName)]
struct SettingsRow {
    #[diesel(sql_type = Integer)]
    hide_entry: i32,
    #[diesel(sql_type = Nullable<Integer>)]
    encoding: Option<i32>,
    #[diesel(sql_type = Nullable<BigInt>)]
    iterations: Option<i64>,
    #[diesel(sql_type = Nullable<Binary>)]
    salt: Option<Vec<u8>>,
    #[diesel(sql_type = Nullable<Binary>)]
    digest: Option<Vec<u8>>,
}

impl SettingsRow {
    fn into_settings(self) -> ChatLockSettings {
        let secret_code = || {
            Some(SecretCode {
                encoding: match self.encoding? {
                    ENCODING_UTF8 => CodeEncoding::Utf8,
                    ENCODING_UTF8_BROKEN => CodeEncoding::Utf8Broken,
                    _ => return None,
                },
                iterations: NonZeroU32::new(u32::try_from(self.iterations?).ok()?)?,
                salt: self.salt?,
                digest: self.digest?,
            })
        };
        ChatLockSettings {
            hide_entry: self.hide_entry != 0,
            secret_code: secret_code(),
        }
    }
}

/// History sync is an older snapshot than app state, so it never overrides a decision.
pub(super) fn history_lock_tx(conn: &mut SqliteConnection, jids: &[&str]) -> QueryResult<()> {
    jids.iter().try_for_each(|jid| {
        sql_query("INSERT OR IGNORE INTO chat_locks (jid, locked) VALUES (?1, 1)")
            .bind::<Text, _>(*jid)
            .execute(conn)
            .map(drop)
    })
}

/// A decision older than the one on file, as a replay can bring, changes nothing.
fn set_lock_tx(
    conn: &mut SqliteConnection,
    jid: &str,
    locked: bool,
    decided_at: i64,
) -> QueryResult<()> {
    sql_query(
        "INSERT INTO chat_locks (jid, locked, decided_at)
         SELECT address, ?2, ?3 FROM (
             SELECT ?1 AS address
             UNION SELECT lid_jid FROM lid_numbers WHERE pn_jid = ?1
             UNION SELECT pn_jid FROM lid_numbers WHERE lid_jid = ?1
         ) WHERE true
         ON CONFLICT(jid) DO UPDATE SET
             locked = excluded.locked, decided_at = excluded.decided_at
         WHERE chat_locks.decided_at IS NULL OR excluded.decided_at >= chat_locks.decided_at",
    )
    .bind::<Text, _>(jid)
    .bind::<Integer, _>(i32::from(locked))
    .bind::<BigInt, _>(decided_at)
    .execute(conn)
    .map(drop)
}

pub(super) fn locked_jids_tx(conn: &mut SqliteConnection) -> QueryResult<HashSet<ChatId>> {
    Ok(sql_query("SELECT jid FROM locked_jids")
        .load::<JidRow>(conn)?
        .into_iter()
        .map(|row| ChatId::new(row.jid))
        .collect())
}

fn backfilled_tx(conn: &mut SqliteConnection) -> QueryResult<bool> {
    sql_query("SELECT COUNT(*) AS count FROM chat_lock_backfill")
        .get_result::<CountRow>(conn)
        .map(|row| row.count > 0)
}

#[cfg(test)]
impl UiCacheStore {
    /// Makes saving a lock fail, until called again with `false`.
    pub(crate) fn refuse_chat_locks(&self, refuse: bool) {
        let statement = if refuse {
            "CREATE TRIGGER refuse_locks BEFORE INSERT ON chat_locks
             BEGIN SELECT RAISE(ABORT, 'refused'); END"
        } else {
            "DROP TRIGGER refuse_locks"
        };
        let mut conn = self.conn().expect("connection");
        sql_query(statement).execute(&mut conn).expect("trigger");
    }

    pub(crate) fn drop_chat_lock_marker(&self) {
        let mut conn = self.conn().expect("connection");
        sql_query("DROP TABLE chat_lock_backfill")
            .execute(&mut conn)
            .expect("drop");
    }
}

impl UiCacheStore {
    /// `decided_at` is the app state action's time in milliseconds.
    pub fn set_chat_lock(
        &self,
        chat_id: &ChatId,
        locked: bool,
        decided_at: i64,
    ) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        set_lock_tx(&mut conn, chat_id.as_str(), locked, decided_at)
            .map_err(|e| AppError::Database(format!("set_chat_lock: {e}")))
    }

    /// Whether locks from before the app listened for them have been read again.
    pub fn chat_lock_backfilled(&self) -> Result<bool, AppError> {
        let mut conn = self.conn()?;
        backfilled_tx(&mut conn)
            .map_err(|e| AppError::Database(format!("chat_lock_backfilled: {e}")))
    }

    pub fn mark_chat_lock_backfilled(&self) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        sql_query("INSERT OR IGNORE INTO chat_lock_backfill (id) VALUES (1)")
            .execute(&mut conn)
            .map(drop)
            .map_err(|e| AppError::Database(format!("mark_chat_lock_backfilled: {e}")))
    }

    pub fn save_chat_lock_settings(&self, settings: &ChatLockSettings) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        let code = settings.secret_code.as_ref();
        sql_query(
            "INSERT OR REPLACE INTO chat_lock_settings
                (id, hide_entry, encoding, iterations, salt, digest)
             VALUES (1, ?1, ?2, ?3, ?4, ?5)",
        )
        .bind::<Integer, _>(i32::from(settings.hide_entry))
        .bind::<Nullable<Integer>, _>(code.map(|code| match code.encoding {
            CodeEncoding::Utf8 => ENCODING_UTF8,
            CodeEncoding::Utf8Broken => ENCODING_UTF8_BROKEN,
        }))
        .bind::<Nullable<BigInt>, _>(code.map(|code| i64::from(code.iterations.get())))
        .bind::<Nullable<Binary>, _>(code.map(|code| code.salt.as_slice()))
        .bind::<Nullable<Binary>, _>(code.map(|code| code.digest.as_slice()))
        .execute(&mut conn)
        .map(drop)
        .map_err(|e| AppError::Database(format!("save_chat_lock_settings: {e}")))
    }

    pub fn chat_lock_snapshot(&self) -> Result<ChatLockSnapshot, AppError> {
        let mut conn = self.conn()?;
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            let jids = locked_jids_tx(conn)?;
            let chats = sql_query(
                "SELECT * FROM chat_view WHERE is_locked = 1
                 ORDER BY is_pinned DESC, last_message_ts DESC, jid ASC",
            )
            .load::<ChatRow>(conn)?
            .into_iter()
            .map(|row| summarize_tx(conn, row))
            .collect::<QueryResult<Vec<_>>>()?;
            let settings = sql_query(
                "SELECT hide_entry, encoding, iterations, salt, digest
                 FROM chat_lock_settings WHERE id = 1",
            )
            .get_result::<SettingsRow>(conn)
            .optional()?
            .map(SettingsRow::into_settings)
            .unwrap_or_default();
            let check = if backfilled_tx(conn)? {
                LockCheck::Verified
            } else {
                LockCheck::Checking
            };
            Ok(ChatLockSnapshot {
                check,
                chats,
                jids,
                settings,
            })
        })
        .map_err(|e| AppError::Database(format!("chat_lock_snapshot: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::sample_msg;
    use super::super::{HistoryScope, UiCacheStore};
    use crate::backend::chat_lock::{ChatLockSettings, CodeEncoding, SecretCode};
    use crate::model::{ChatFilter, ChatId, CommunitySummary, StatusItem};
    use diesel::prelude::*;
    use diesel::sql_query;
    use std::num::NonZeroU32;
    use std::sync::Arc;
    use waproto::whatsapp as wa;

    const PN: &str = "15550100001@s.whatsapp.net";
    const LID: &str = "100000000000001@lid";
    const OTHER: &str = "15550100002@s.whatsapp.net";

    fn id(jid: &str) -> ChatId {
        ChatId::new(jid)
    }

    fn store_with(chats: &[&str]) -> UiCacheStore {
        let store = UiCacheStore::open_in_memory().expect("store");
        for (index, chat) in chats.iter().enumerate() {
            receive(&store, chat, index as i64);
        }
        store
    }

    fn receive(store: &UiCacheStore, chat: &str, at: i64) {
        let message = sample_msg(chat, &format!("m-{chat}-{at}"), 1_000 + at, false, "plans");
        store.upsert_message(&message, true).expect("message");
    }

    fn listed(store: &UiCacheStore, search: &str, archived: bool) -> Vec<ChatId> {
        store
            .query_chats(ChatFilter::All, search, archived, 50, 0)
            .expect("chats")
            .chats
            .into_iter()
            .map(|chat| chat.id)
            .collect()
    }

    fn locked(store: &UiCacheStore) -> Vec<ChatId> {
        store
            .chat_lock_snapshot()
            .expect("snapshot")
            .chats
            .into_iter()
            .map(|chat| chat.id)
            .collect()
    }

    fn from_history(store: &UiCacheStore, chat: &str, locked: bool) {
        let mut conversation = wa::Conversation::default();
        conversation.id = chat.to_string();
        conversation.locked = Some(locked);
        store
            .ingest_single_conversation(&conversation, None, HistoryScope::Snapshot)
            .expect("ingest");
    }

    #[test]
    fn a_locked_chat_is_in_no_page_search_or_count_until_it_is_unlocked() {
        let store = store_with(&[PN, OTHER]);
        store.set_chat_lock(&id(PN), true, 1).expect("lock");

        let page = store
            .query_chats(ChatFilter::All, "", false, 50, 0)
            .expect("chats");
        assert_eq!(page.total_unread, 1);
        assert_eq!(listed(&store, "", false), [id(OTHER)]);
        assert_eq!(listed(&store, "0001", false), []);
        assert_eq!(locked(&store), [id(PN)]);
        assert!(
            store
                .get_chat_summary(&id(PN))
                .expect("summary")
                .is_some_and(|chat| chat.is_locked)
        );

        store.update_chat_archive(&id(PN), true).expect("archive");
        let archive = store
            .query_chats(ChatFilter::All, "", true, 50, 0)
            .expect("archive");
        assert_eq!((archive.chats.len(), archive.archived_count), (0, 0));

        store.set_chat_lock(&id(PN), false, 2).expect("unlock");
        assert_eq!(listed(&store, "", true), [id(PN)]);
    }

    #[test]
    fn a_lock_that_arrives_before_the_chat_applies_once_it_appears() {
        let store = store_with(&[]);
        store.set_chat_lock(&id(PN), true, 1).expect("lock");

        receive(&store, PN, 0);

        assert_eq!(listed(&store, "", false), []);
        assert_eq!(locked(&store), [id(PN)]);
    }

    #[test]
    fn a_lock_covers_both_addresses_of_a_person() {
        let mapping = [(LID.to_string(), PN.to_string())];
        let store = store_with(&[LID]);
        store.set_chat_lock(&id(PN), true, 1).expect("lock");
        store.save_lid_numbers(&mapping).expect("mapping");

        assert_eq!(listed(&store, "", false), []);
        assert!(
            store
                .chat_lock_snapshot()
                .expect("snapshot")
                .jids
                .contains(&id(LID))
        );

        store.set_chat_lock(&id(LID), false, 2).expect("unlock");
        assert_eq!(listed(&store, "", false), [id(LID)]);
    }

    #[test]
    fn history_sync_locks_a_chat_without_undoing_a_later_unlock() {
        let store = store_with(&[]);
        from_history(&store, PN, true);
        assert_eq!(locked(&store), [id(PN)]);

        store.set_chat_lock(&id(PN), false, 2).expect("unlock");
        from_history(&store, PN, true);

        assert_eq!(listed(&store, "", false), [id(PN)]);
    }

    #[test]
    fn locks_an_older_build_stored_on_the_chat_row_are_kept() {
        let store = store_with(&[PN]);
        sql_query("UPDATE chats SET is_locked = 1")
            .execute(&mut store.conn().expect("conn"))
            .expect("old row");

        store.init_schema().expect("upgrade");

        assert_eq!(listed(&store, "", false), []);
    }

    #[test]
    fn starred_messages_statuses_and_community_groups_skip_locked_chats() {
        let store = store_with(&[PN]);
        store
            .set_message_starred(&id(PN), &format!("m-{PN}-0"), true)
            .expect("star");
        store
            .upsert_status(&StatusItem {
                id: Arc::from("s-1"),
                author_jid: Arc::from(PN),
                author_name: Arc::from("Maya"),
                timestamp: 1_000,
                text_preview: "at the beach".to_string(),
                bg_color_hex: 0,
                seen: false,
                avatar_color_idx: 0,
                has_media: false,
            })
            .expect("status");
        let group = store
            .get_chat_summary(&id(PN))
            .expect("summary")
            .expect("chat");
        store
            .upsert_communities(&[CommunitySummary {
                id: id("120363000000000900@g.us"),
                name: Arc::from("Makers"),
                description: String::new(),
                subgroup_count: 1,
                subgroups: vec![group],
                avatar_color_idx: 0,
            }])
            .expect("community");
        let shown = || {
            let community = store.load_communities().expect("communities").remove(0);
            (
                store.query_starred_messages().expect("starred").len(),
                store.load_statuses(0).expect("statuses").len(),
                community.subgroups.len(),
                community.subgroup_count,
            )
        };
        assert_eq!(shown(), (1, 1, 1, 1));

        store.set_chat_lock(&id(PN), true, 1).expect("lock");

        assert_eq!(shown(), (0, 0, 0, 0));
    }

    #[test]
    fn an_unlock_from_the_phone_beats_a_history_lock_under_the_other_address() {
        let store = store_with(&[LID]);
        from_history(&store, LID, true);
        store.set_chat_lock(&id(PN), false, 2).expect("unlock");

        store
            .save_lid_numbers(&[(LID.to_string(), PN.to_string())])
            .expect("mapping");

        assert_eq!(listed(&store, "", false), [id(LID)]);
        assert_eq!(locked(&store), []);
    }

    #[test]
    fn the_newest_decision_wins_across_both_addresses_and_replays() {
        let store = store_with(&[LID]);
        store.set_chat_lock(&id(LID), true, 1).expect("lock");
        store.set_chat_lock(&id(PN), false, 2).expect("unlock");
        store
            .save_lid_numbers(&[(LID.to_string(), PN.to_string())])
            .expect("mapping");
        assert_eq!(locked(&store), []);

        store.set_chat_lock(&id(LID), true, 1).expect("replayed");

        assert_eq!(listed(&store, "", false), [id(LID)]);
        assert_eq!(locked(&store), []);
    }

    #[test]
    fn history_pairs_the_two_addresses_of_a_locked_person() {
        let store = store_with(&[]);
        store.set_chat_lock(&id(PN), true, 1).expect("lock");
        let mut conversation = wa::Conversation::default();
        conversation.id = LID.to_string();
        conversation.pn_jid = Some(PN.to_string());

        store
            .ingest_single_conversation(&conversation, None, HistoryScope::Snapshot)
            .expect("ingest");

        assert_eq!(listed(&store, "", false), []);
        assert_eq!(locked(&store), [id(LID)]);
    }

    #[test]
    fn locked_and_status_addresses_are_looked_up_for_their_other_form() {
        const STATUS_AUTHOR: &str = "100000000000002@lid";
        let store = store_with(&[]);
        store.set_chat_lock(&id(LID), true, 1).expect("lock");
        store
            .upsert_status(&StatusItem {
                id: Arc::from("s-2"),
                author_jid: Arc::from(STATUS_AUTHOR),
                author_name: Arc::from("Maya"),
                timestamp: 1_000,
                text_preview: "at the beach".to_string(),
                bg_color_hex: 0,
                seen: false,
                avatar_color_idx: 0,
                has_media: false,
            })
            .expect("status");

        assert_eq!(
            store.unmapped_lid_jids().expect("unmapped"),
            [LID, STATUS_AUTHOR]
        );
    }

    #[test]
    fn the_secret_code_verifier_survives_a_round_trip() {
        let store = store_with(&[]);
        let settings = ChatLockSettings {
            hide_entry: true,
            secret_code: Some(SecretCode {
                encoding: CodeEncoding::Utf8Broken,
                iterations: NonZeroU32::new(1_000).expect("iterations"),
                salt: vec![1, 2, 3],
                digest: vec![4, 5, 6],
            }),
        };

        store.save_chat_lock_settings(&settings).expect("save");

        assert_eq!(
            store.chat_lock_snapshot().expect("snapshot").settings,
            settings
        );
    }
}
