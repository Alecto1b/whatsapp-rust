use super::{TextRow, UiCacheStore};
use crate::model::{AppError, ChatId};
use diesel::connection::SimpleConnection;
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::{BigInt, Integer, Nullable, Text};

/// `archive_setting` is the account's synced `setting_unarchiveChats`, a single row once the phone
/// has sent it. `archive_setting_resync` holds a row while an upgraded cache still owes the resync
/// that recovers a setting synced before the cache could keep it.
pub(super) const ARCHIVE_SETTING_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS archive_setting (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    unarchive_chats INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS archive_setting_resync (id INTEGER PRIMARY KEY CHECK (id = 1));
CREATE TABLE IF NOT EXISTS archive_setting_revision (
 id INTEGER PRIMARY KEY CHECK (id=1), changed_at_ms INTEGER NOT NULL, origin INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS archive_intents (
 jid TEXT PRIMARY KEY NOT NULL, archived INTEGER NOT NULL, range_end_ts INTEGER NOT NULL,
 changed_at_ms INTEGER NOT NULL, origin INTEGER NOT NULL) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS retire_archive_intent_with_chat AFTER DELETE ON chats
BEGIN DELETE FROM archive_intents WHERE jid=OLD.jid; END;";

/// Chats archived before the column existed keep their newest stored message as the cutoff, so a
/// late pre-archive message cannot unarchive them. It runs once, with the column it fills.
const ADD_ARCHIVE_RANGE_COLUMN_SQL: &str = "
ALTER TABLE chats ADD COLUMN archive_range_end_ts INTEGER;
UPDATE chats SET archive_range_end_ts = COALESCE(
    (SELECT MAX(timestamp) FROM messages WHERE messages.chat_jid = chats.jid),
    last_message_ts
) WHERE is_archived = 1;
INSERT OR IGNORE INTO archive_setting_resync (id) SELECT 1 FROM chats LIMIT 1;";

// A chat keeps `archive_range_end_ts` for as long as its latest archive action says "archived",
// even while a newer message shows it in the list, so the setting can move it back and forth
// (`WAWebArchiveChatSync`, `WAWebArchiveSettingSync`). Only `unarchiveChats = false` keeps a chat
// archived. A message inside the range never moves one (`WAWebActiveMessageRanges`), so a late
// pre-archive message cannot undo the archive.

const UNARCHIVE_FOR_MESSAGE_SQL: &str = "
UPDATE chats SET is_archived = 0
WHERE jid = ?1 AND is_archived = 1
  AND ?2 > archive_range_end_ts
  AND COALESCE((SELECT unarchive_chats FROM archive_setting WHERE id = 1), 1) = 1";

const UNARCHIVE_PAST_RANGE_SQL: &str = "
UPDATE chats SET is_archived = 0
WHERE (?1 IS NULL OR jid = ?1) AND is_archived = 1
  AND COALESCE((SELECT unarchive_chats FROM archive_setting WHERE id = 1), 1) = 1
  AND EXISTS (SELECT 1 FROM messages
              WHERE chat_jid = chats.jid AND timestamp > chats.archive_range_end_ts
 AND (from_me=0 OR COALESCE(receipt,'') NOT IN ('Pending','Failed')))";

const REARCHIVE_SQL: &str =
    "UPDATE chats SET is_archived = 1 WHERE archive_range_end_ts IS NOT NULL";

#[derive(Debug, Clone, Copy)]
pub struct ArchiveRevision {
    at_ms: i64,
    origin: i32,
}
impl ArchiveRevision {
    pub fn synced(at_ms: i64, replay: bool) -> Self {
        Self {
            at_ms: at_ms.max(0),
            origin: if replay { 1 } else { 2 },
        }
    }
    fn history(seconds: i64) -> Self {
        Self {
            at_ms: seconds.saturating_mul(1000),
            origin: 0,
        }
    }
}
const SEED_INTENTS_SQL: &str = "
INSERT OR IGNORE INTO archive_intents (jid,archived,range_end_ts,changed_at_ms,origin)
SELECT jid,1,archive_range_end_ts,MIN(MAX(archive_range_end_ts,0),9223372036854775)*1000,0
FROM chats WHERE archive_range_end_ts IS NOT NULL
AND NOT EXISTS(SELECT 1 FROM archive_intents WHERE archive_intents.jid=chats.jid);";

pub(super) fn add_archive_range_column(conn: &mut SqliteConnection) -> QueryResult<()> {
    conn.transaction(|conn| conn.batch_execute(ADD_ARCHIVE_RANGE_COLUMN_SQL))
        .or_else(|err| {
            if err.to_string().contains("duplicate column") {
                Ok(())
            } else {
                Err(err)
            }
        })
        .and_then(|()| conn.batch_execute(SEED_INTENTS_SQL))
}

pub(super) fn unarchive_for_new_message_tx(
    conn: &mut SqliteConnection,
    chat_jid: &str,
    message_ts: i64,
) -> QueryResult<()> {
    sql_query(UNARCHIVE_FOR_MESSAGE_SQL)
        .bind::<Text, _>(chat_jid)
        .bind::<BigInt, _>(message_ts)
        .execute(conn)
        .map(drop)
}

/// For an archive that is applied after messages newer than it were already stored.
pub(super) fn unarchive_past_range_tx(
    conn: &mut SqliteConnection,
    chat_jid: Option<&str>,
) -> QueryResult<()> {
    sql_query(UNARCHIVE_PAST_RANGE_SQL)
        .bind::<Nullable<Text>, _>(chat_jid)
        .execute(conn)
        .map(drop)
}

/// History is fallback evidence and never replaces an explicit app-state action.
pub(super) fn apply_history_archive_tx(
    conn: &mut SqliteConnection,
    jid: &str,
    archived: bool,
    ts: i64,
) -> QueryResult<()> {
    record_archive_intent_tx(
        conn,
        jid,
        archived,
        (ts > 0).then_some(ts),
        ArchiveRevision::history(ts),
    )?;
    project_archive_intent_tx(conn, jid, false)
}
pub(super) fn record_archive_intent_tx(
    conn: &mut SqliteConnection,
    jid: &str,
    archived: bool,
    range_end: Option<i64>,
    revision: ArchiveRevision,
) -> QueryResult<()> {
    sql_query("INSERT INTO archive_intents (jid,archived,range_end_ts,changed_at_ms,origin)
 VALUES (?1,?2,COALESCE(?3,(SELECT MAX(timestamp) FROM messages WHERE chat_jid=?1
 AND (from_me=0 OR COALESCE(receipt,'') NOT IN ('Pending','Failed'))),
 (SELECT last_message_ts FROM chats WHERE jid=?1 AND COALESCE(last_message_receipt,'')
 NOT IN ('Pending','Failed')),0),?4,?5)
 ON CONFLICT(jid) DO UPDATE SET archived=excluded.archived,range_end_ts=excluded.range_end_ts,
 changed_at_ms=excluded.changed_at_ms,origin=excluded.origin
 WHERE (excluded.origin>0 AND archive_intents.origin=0) OR
 ((excluded.origin=0)=(archive_intents.origin=0) AND
 (excluded.changed_at_ms>archive_intents.changed_at_ms OR
 (excluded.changed_at_ms=archive_intents.changed_at_ms AND
 (excluded.origin>archive_intents.origin OR (excluded.origin=archive_intents.origin AND
 (excluded.origin=2 OR excluded.archived<archive_intents.archived OR
 (excluded.archived=archive_intents.archived AND excluded.range_end_ts>archive_intents.range_end_ts)))))))")
 .bind::<Text,_>(jid).bind::<Integer,_>(i32::from(archived)).bind::<Nullable<BigInt>,_>(range_end)
 .bind::<BigInt,_>(revision.at_ms).bind::<Integer,_>(revision.origin).execute(conn).map(drop)
}
pub(super) fn project_archive_intent_tx(
    conn: &mut SqliteConnection,
    jid: &str,
    pending_only: bool,
) -> QueryResult<()> {
    let updated = sql_query(
        "UPDATE chats SET is_archived=(SELECT archived FROM archive_intents WHERE jid=?1),
 archive_range_end_ts=(SELECT range_end_ts FROM archive_intents WHERE jid=?1 AND archived=1)
 WHERE jid=?1 AND EXISTS(SELECT 1 FROM archive_intents WHERE jid=?1 AND
 (?2=0 OR (archived=1 AND chats.archive_range_end_ts IS NULL)))",
    )
    .bind::<Text, _>(jid)
    .bind::<Integer, _>(i32::from(pending_only))
    .execute(conn)?;
    if updated != 0 {
        unarchive_past_range_tx(conn, Some(jid))?;
    }
    Ok(())
}

#[derive(QueryableByName)]
struct SettingRow {
    #[diesel(sql_type = Integer)]
    unarchive_chats: i32,
}

#[derive(QueryableByName)]
struct CutoffRow {
    #[diesel(sql_type = BigInt)]
    cutoff: i64,
}
impl UiCacheStore {
    pub fn archive_message_cutoff(&self, jid: &ChatId) -> Result<i64, AppError> {
        let mut conn = self.conn()?;
        sql_query(
            "SELECT COALESCE((SELECT MAX(timestamp) FROM messages WHERE chat_jid=?1
          AND (from_me=0 OR COALESCE(receipt,'') NOT IN ('Pending','Failed'))),
          (SELECT last_message_ts FROM chats WHERE jid=?1 AND COALESCE(last_message_receipt,'')
          NOT IN ('Pending','Failed')),0) AS cutoff",
        )
        .bind::<Text, _>(jid.as_str())
        .get_result::<CutoffRow>(&mut conn)
        .map(|x| x.cutoff)
        .map_err(|e| AppError::Database(format!("archive cutoff: {e}")))
    }

    /// The setting can arrive after the messages it governs, so chats already moved the other
    /// way are put right.
    pub fn set_unarchive_chats_at(
        &self,
        unarchive_chats: bool,
        revision: ArchiveRevision,
    ) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            let changed=sql_query("INSERT INTO archive_setting_revision(id,changed_at_ms,origin)
            VALUES(1,?1,?2) ON CONFLICT(id) DO UPDATE SET changed_at_ms=excluded.changed_at_ms,origin=excluded.origin
            WHERE excluded.changed_at_ms>archive_setting_revision.changed_at_ms OR
            (excluded.changed_at_ms=archive_setting_revision.changed_at_ms AND
            (excluded.origin>archive_setting_revision.origin OR (excluded.origin=archive_setting_revision.origin
            AND (excluded.origin=2 OR ?3=0))))")
            .bind::<BigInt,_>(revision.at_ms).bind::<Integer,_>(revision.origin)
            .bind::<Integer,_>(i32::from(unarchive_chats)).execute(conn)?;
            if changed==0 { return Ok(()); }
            sql_query(
                "INSERT INTO archive_setting (id, unarchive_chats) VALUES (1, ?1)
                 ON CONFLICT(id) DO UPDATE SET unarchive_chats = excluded.unarchive_chats",
            )
            .bind::<Integer, _>(i32::from(unarchive_chats))
            .execute(conn)?;
            if unarchive_chats {
                unarchive_past_range_tx(conn, None)
            } else {
                sql_query(REARCHIVE_SQL).execute(conn).map(drop)
            }
        })
        .map_err(|e| AppError::Database(format!("set_unarchive_chats: {e}")))
    }

    pub fn archive_setting_resync_owed(&self) -> Result<bool, AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<TextRow> =
            sql_query("SELECT CAST(id AS TEXT) AS val FROM archive_setting_resync")
                .load(&mut conn)
                .map_err(|e| AppError::Database(format!("archive_setting_resync_owed: {e}")))?;
        Ok(!rows.is_empty())
    }

    pub fn confirm_archive_setting_replay(
        &self,
        unarchive_chats: bool,
        wire_stamp_ms: i64,
    ) -> Result<(), AppError> {
        if wire_stamp_ms <= 0 {
            return Ok(());
        }
        let mut conn = self.conn()?;
        let replay = ArchiveRevision::synced(wire_stamp_ms, true);
        // A stale write succeeds as a no-op; compare the actual persisted choice.
        sql_query(
            "DELETE FROM archive_setting_resync WHERE EXISTS (
               SELECT 1 FROM archive_setting s JOIN archive_setting_revision r ON r.id = s.id
               WHERE s.id = 1 AND s.unarchive_chats = ?1 AND r.changed_at_ms = ?2 AND r.origin = ?3
             )",
        )
        .bind::<Integer, _>(i32::from(unarchive_chats))
        .bind::<BigInt, _>(replay.at_ms)
        .bind::<Integer, _>(replay.origin)
        .execute(&mut conn)
        .map_err(|e| AppError::Database(format!("confirm_archive_setting_replay: {e}")))?;
        Ok(())
    }

    #[cfg(test)]
    fn set_unarchive_chats(&self, unarchive_chats: bool) -> Result<(), AppError> {
        self.set_unarchive_chats_at(
            unarchive_chats,
            ArchiveRevision::synced(wacore::time::now_millis(), false),
        )
    }

    pub fn owe_archive_setting_resync(&self) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        sql_query("INSERT OR IGNORE INTO archive_setting_resync (id) VALUES (1)")
            .execute(&mut conn)
            .map_err(|e| AppError::Database(format!("owe_archive_setting_resync: {e}")))?;
        Ok(())
    }

    #[cfg(test)]
    pub fn refuse_archive_writes(&self, refuse: bool) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        let sql = if refuse {
            "CREATE TRIGGER IF NOT EXISTS refuse_setting_insert BEFORE INSERT ON archive_setting
             BEGIN SELECT RAISE(ABORT, 'refused'); END;
             CREATE TRIGGER IF NOT EXISTS refuse_setting_update BEFORE UPDATE ON archive_setting
             BEGIN SELECT RAISE(ABORT, 'refused'); END;
             CREATE TRIGGER IF NOT EXISTS refuse_archive_state
             BEFORE UPDATE OF is_archived, archive_range_end_ts ON chats
             BEGIN SELECT RAISE(ABORT, 'refused'); END;"
        } else {
            "DROP TRIGGER IF EXISTS refuse_setting_insert;
             DROP TRIGGER IF EXISTS refuse_setting_update;
             DROP TRIGGER IF EXISTS refuse_archive_state;"
        };
        SimpleConnection::batch_execute(&mut conn, sql)
            .map_err(|e| AppError::Database(format!("refuse_archive_writes: {e}")))
    }

    /// Whether the chat holds a message from someone else that a read up to `ts` does not cover.
    pub fn has_peer_message_after(&self, chat_id: &ChatId, ts: i64) -> Result<bool, AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<TextRow> = sql_query(
            "SELECT id AS val FROM messages
             WHERE chat_jid = ?1 AND from_me = 0 AND timestamp > ?2 LIMIT 1",
        )
        .bind::<Text, _>(chat_id.as_str())
        .bind::<BigInt, _>(ts)
        .load(&mut conn)
        .map_err(|e| AppError::Database(format!("has_peer_message_after: {e}")))?;
        Ok(!rows.is_empty())
    }

    /// `None` until the phone syncs the setting.
    pub fn unarchive_chats(&self) -> Result<Option<bool>, AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<SettingRow> =
            sql_query("SELECT unarchive_chats FROM archive_setting WHERE id = 1")
                .load(&mut conn)
                .map_err(|e| AppError::Database(format!("unarchive_chats: {e}")))?;
        Ok(rows.first().map(|row| row.unarchive_chats != 0))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::sample_msg;
    use super::ArchiveRevision;
    use crate::backend::store::{HistoryScope, UiCacheStore};
    use crate::model::ChatId;
    use wacore::proto_helpers::MessageBuilderExt;
    use waproto::protobuf::MessageField;
    use waproto::whatsapp as wa;

    const CHAT: &str = "15550100043@s.whatsapp.net";

    fn archived_chat() -> (UiCacheStore, ChatId) {
        let store = UiCacheStore::open_in_memory().expect("store");
        let chat = ChatId::from(CHAT);
        store
            .upsert_message(&sample_msg(CHAT, "old", 10, false, "hi"), false)
            .expect("message");
        store
            .update_chat_archive(&chat, true, None)
            .expect("archive");
        (store, chat)
    }

    fn is_archived(store: &UiCacheStore, chat: &ChatId) -> bool {
        store
            .get_chat_summary(chat)
            .expect("summary")
            .expect("listed")
            .is_archived
    }

    fn arrives(store: &UiCacheStore, chat: &str, ts: i64) {
        let message = sample_msg(chat, &format!("m-{ts}"), ts, false, "hi");
        store.upsert_message(&message, true).expect("message");
    }

    #[test]
    fn a_new_message_unarchives_until_the_phone_says_to_keep_chats_archived() {
        let (store, chat) = archived_chat();
        assert_eq!(store.unarchive_chats().expect("setting"), None);
        arrives(&store, CHAT, 11);
        assert!(!is_archived(&store, &chat));

        store
            .update_chat_archive(&chat, true, None)
            .expect("archive");
        store.set_unarchive_chats(false).expect("keep archived");
        arrives(&store, CHAT, 12);
        assert!(is_archived(&store, &chat));

        store.set_unarchive_chats(true).expect("unarchive again");
        assert_eq!(store.unarchive_chats().expect("setting"), Some(true));
        store
            .update_chat_archive(&chat, true, None)
            .expect("archive");
        arrives(&store, CHAT, 13);
        assert!(!is_archived(&store, &chat));
    }

    #[test]
    fn a_late_message_from_before_a_local_archive_keeps_the_chat_archived() {
        let (store, chat) = archived_chat();
        arrives(&store, CHAT, 5);
        assert!(is_archived(&store, &chat));

        arrives(&store, CHAT, 11);
        assert!(!is_archived(&store, &chat));
    }

    #[test]
    fn keeping_chats_archived_leaves_alone_a_chat_the_user_unarchived() {
        let (store, chat) = archived_chat();
        store
            .update_chat_archive(&chat, false, None)
            .expect("unarchive");

        store.set_unarchive_chats(false).expect("keep archived");

        assert!(!is_archived(&store, &chat));
    }

    #[test]
    fn a_late_message_inside_the_synced_archive_range_keeps_the_chat_archived() {
        let (store, chat) = archived_chat();
        store
            .update_chat_archive(&chat, true, Some(100))
            .expect("synced archive");
        arrives(&store, CHAT, 50);
        assert!(is_archived(&store, &chat));

        arrives(&store, CHAT, 101);
        assert!(!is_archived(&store, &chat));
    }

    #[test]
    fn the_synced_setting_and_archive_range_survive_a_restart() {
        let path =
            crate::backend::test_support::temp_dir("archive_setting_reopen").join("ui_cache.db");
        let chat = ChatId::from(CHAT);
        {
            let store = UiCacheStore::open(&path).expect("open");
            store
                .upsert_message(&sample_msg(CHAT, "old", 10, false, "hi"), false)
                .expect("message");
            store
                .update_chat_archive(&chat, true, Some(100))
                .expect("archive");
            store.set_unarchive_chats(false).expect("keep archived");
        }
        {
            let store = UiCacheStore::open(&path).expect("reopen");
            assert_eq!(store.unarchive_chats().expect("setting"), Some(false));
            store.set_unarchive_chats(true).expect("unarchive chats");
        }
        let store = UiCacheStore::open(&path).expect("reopen again");
        assert_eq!(store.unarchive_chats().expect("setting"), Some(true));
        arrives(&store, CHAT, 50);
        assert!(is_archived(&store, &chat));
        arrives(&store, CHAT, 101);
        assert!(!is_archived(&store, &chat));
    }

    #[test]
    fn chats_archived_before_the_upgrade_keep_their_newest_message_as_the_cutoff() {
        use diesel::connection::SimpleConnection;
        use diesel::{Connection, SqliteConnection};

        const NO_MESSAGES: &str = "15550100044@s.whatsapp.net";
        let path =
            crate::backend::test_support::temp_dir("archive_setting_upgrade").join("ui_cache.db");
        {
            let mut conn =
                SqliteConnection::establish(&path.to_string_lossy()).expect("pre-upgrade db");
            conn.batch_execute(super::super::SCHEMA_SQL)
                .expect("pre-upgrade schema");
            conn.batch_execute(&format!(
                "INSERT INTO chats (jid, title, is_archived, last_message_ts)
                     VALUES ('{CHAT}', 'Maya', 1, 15), ('{NO_MESSAGES}', 'Owen', 1, 30);
                 INSERT INTO messages (chat_jid, id, sender_jid, sender_name, timestamp, content_kind)
                     VALUES ('{CHAT}', 'a', '{CHAT}', 'Maya', 10, 'text'),
                            ('{CHAT}', 'b', '{CHAT}', 'Maya', 20, 'text');"
            ))
            .expect("pre-upgrade rows");
        }
        drop(UiCacheStore::open(&path).expect("upgrade"));
        let store = UiCacheStore::open(&path).expect("reopen");
        let chat = ChatId::from(CHAT);
        let no_messages = ChatId::from(NO_MESSAGES);

        history(&store, Some(false), 18);
        assert!(is_archived(&store, &chat));
        arrives(&store, CHAT, 18);
        assert!(is_archived(&store, &chat));
        arrives(&store, CHAT, 21);
        assert!(!is_archived(&store, &chat));

        arrives(&store, NO_MESSAGES, 25);
        assert!(is_archived(&store, &no_messages));
        arrives(&store, NO_MESSAGES, 31);
        assert!(!is_archived(&store, &no_messages));
    }

    #[test]
    fn only_an_upgraded_cache_owes_a_resync_for_the_setting_and_only_once() {
        use diesel::connection::SimpleConnection;
        use diesel::{Connection, SqliteConnection};

        let dir = crate::backend::test_support::temp_dir("archive_setting_resync");
        let fresh = UiCacheStore::open(&dir.join("fresh.db")).expect("fresh");
        assert!(!fresh.archive_setting_resync_owed().expect("fresh"));

        let path = dir.join("old.db");
        {
            let mut conn =
                SqliteConnection::establish(&path.to_string_lossy()).expect("pre-upgrade db");
            conn.batch_execute(super::super::SCHEMA_SQL)
                .expect("pre-upgrade schema");
            conn.batch_execute(&format!(
                "INSERT INTO chats (jid, title) VALUES ('{CHAT}', 'Maya');"
            ))
            .expect("pre-upgrade rows");
        }
        drop(UiCacheStore::open(&path).expect("upgrade"));

        let store = UiCacheStore::open(&path).expect("reopen");
        assert!(store.archive_setting_resync_owed().expect("owed"));
        store
            .confirm_archive_setting_replay(true, 10_000)
            .expect("missing setting");
        assert!(store.archive_setting_resync_owed().expect("still owed"));
        store
            .set_unarchive_chats_at(false, ArchiveRevision::synced(10_000, true))
            .expect("write setting");
        store
            .confirm_archive_setting_replay(true, 10_000)
            .expect("different value");
        assert!(store.archive_setting_resync_owed().expect("still owed"));
        store
            .confirm_archive_setting_replay(false, 10_000)
            .expect("resynced");
        drop(store);
        let store = UiCacheStore::open(&path).expect("reopen again");
        assert!(!store.archive_setting_resync_owed().expect("done"));
    }

    fn history(store: &UiCacheStore, archived: Option<bool>, message_ts: u64) {
        let mut key = wa::MessageKey::default();
        key.id = Some(format!("h-{message_ts}"));
        let mut info = wa::WebMessageInfo::default();
        info.key = MessageField::some(key);
        info.message = MessageField::some(wa::Message::text("from history"));
        info.message_timestamp = Some(message_ts);
        let mut entry = wa::HistorySyncMsg::default();
        entry.message = MessageField::some(info);
        let mut conversation = wa::Conversation::default();
        conversation.id = CHAT.to_string();
        conversation.archived = archived;
        conversation.messages = vec![entry];
        store
            .ingest_single_conversation(&conversation, None, HistoryScope::Snapshot)
            .expect("history");
    }

    #[test]
    fn an_old_message_never_unarchives_a_chat_that_history_archived() {
        let store = UiCacheStore::open_in_memory().expect("store");
        history(&store, Some(true), 100);

        arrives(&store, CHAT, 50);

        assert!(is_archived(&store, &ChatId::from(CHAT)));
    }

    #[test]
    fn a_history_chunk_without_the_archived_flag_keeps_the_chat_archived() {
        let store = UiCacheStore::open_in_memory().unwrap();
        let chat = ChatId::from(CHAT);
        history(&store, Some(true), 4);

        history(&store, None, 5);

        assert!(is_archived(&store, &chat));

        history(&store, Some(false), 6);

        assert!(!is_archived(&store, &chat));
    }
}

#[cfg(test)]
mod recovery_regressions {
    use super::super::{UiCacheStore, tests::sample_msg};
    use super::ArchiveRevision;
    use crate::model::{ChatId, ReceiptStatus};

    const PHONE: &str = "15550100047@s.whatsapp.net";

    #[test]
    fn archive_ordering_survives_reopen() {
        let path =
            crate::backend::test_support::temp_dir("archive_ordering_disk").join("ui_cache.db");
        let jid = ChatId::from(PHONE);
        {
            let store = UiCacheStore::open(&path).unwrap();
            store
                .upsert_message(&sample_msg(PHONE, "one", 9, false, "one"), true)
                .unwrap();
            store
                .update_chat_archive_at(&jid, false, None, ArchiveRevision::synced(20_000, false))
                .unwrap();
            store
                .set_unarchive_chats_at(true, ArchiveRevision::synced(20_000, false))
                .unwrap();
        }
        let store = UiCacheStore::open(&path).unwrap();
        let old = ArchiveRevision::synced(10_000, true);
        store
            .update_chat_archive_at(&jid, true, Some(10), old)
            .unwrap();
        store.set_unarchive_chats_at(false, old).unwrap();
        assert_eq!(store.unarchive_chats().unwrap(), Some(true));
        assert!(!store.get_chat_summary(&jid).unwrap().unwrap().is_archived);
    }

    #[test]
    fn pending_archive_creates_no_ghost_and_only_confirmed_new_media_unarchives() {
        let store = UiCacheStore::open_in_memory().unwrap();
        let jid = ChatId::from(PHONE);
        store
            .update_chat_archive_at(&jid, true, Some(10), ArchiveRevision::synced(10_000, true))
            .unwrap();
        assert!(store.get_chat_summary(&jid).unwrap().is_none());
        assert!(
            store
                .upsert_message(&sample_msg(PHONE, "same-second", 10, false, "first"), true)
                .unwrap()
                .is_archived
        );
        let mut media = sample_msg(PHONE, "pending", 11, true, "attachment");
        media.receipt = ReceiptStatus::Pending;
        assert!(store.upsert_sent_message(&media).unwrap().is_archived);
        assert_eq!(store.archive_message_cutoff(&jid).unwrap(), 10);
        media.receipt = ReceiptStatus::Sent;
        store
            .update_receipt(&jid, &media.id, ReceiptStatus::Sent)
            .unwrap();
        assert!(!store.upsert_message(&media, false).unwrap().is_archived);
    }

    #[test]
    fn removing_a_cached_chat_retires_its_archive_metadata() {
        let store = UiCacheStore::open_in_memory().unwrap();
        let jid = ChatId::from(PHONE);
        store
            .upsert_message(&sample_msg(PHONE, "before", 9, false, "before"), true)
            .unwrap();
        store
            .update_chat_archive_at(&jid, true, Some(10), ArchiveRevision::synced(10_000, true))
            .unwrap();
        store
            .set_unarchive_chats_at(false, ArchiveRevision::synced(10_000, true))
            .unwrap();
        store.delete_chat(&jid).unwrap();
        assert!(
            !store
                .upsert_message(&sample_msg(PHONE, "after", 11, false, "after"), true)
                .unwrap()
                .is_archived
        );
    }
}
