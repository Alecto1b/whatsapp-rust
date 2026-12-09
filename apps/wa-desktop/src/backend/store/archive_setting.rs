use super::UiCacheStore;
use crate::model::{AppError, ChatId};
use diesel::connection::SimpleConnection;
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::{BigInt, Integer, Text};

/// The account's synced `setting_unarchiveChats`, a single row once the phone has sent it.
pub(super) const ARCHIVE_SETTING_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS archive_setting (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    unarchive_chats INTEGER NOT NULL
);";

/// Chats archived before the column existed keep their newest stored message as the cutoff, so a
/// late pre-archive message cannot unarchive them. It runs once, with the column it fills.
const ADD_ARCHIVE_RANGE_COLUMN_SQL: &str = "
ALTER TABLE chats ADD COLUMN archive_range_end_ts INTEGER;
UPDATE chats SET archive_range_end_ts = COALESCE(
    (SELECT MAX(timestamp) FROM messages WHERE messages.chat_jid = chats.jid),
    last_message_ts
) WHERE is_archived = 1;";

pub(super) fn add_archive_range_column(conn: &mut SqliteConnection) -> QueryResult<()> {
    conn.transaction(|conn| conn.batch_execute(ADD_ARCHIVE_RANGE_COLUMN_SQL))
        .or_else(|err| {
            if err.to_string().contains("duplicate column") {
                Ok(())
            } else {
                Err(err)
            }
        })
}

#[derive(QueryableByName)]
struct SettingRow {
    #[diesel(sql_type = Integer)]
    unarchive_chats: i32,
}

impl UiCacheStore {
    pub fn set_unarchive_chats(&self, unarchive_chats: bool) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        sql_query(
            "INSERT INTO archive_setting (id, unarchive_chats) VALUES (1, ?1)
             ON CONFLICT(id) DO UPDATE SET unarchive_chats = excluded.unarchive_chats",
        )
        .bind::<Integer, _>(i32::from(unarchive_chats))
        .execute(&mut conn)
        .map_err(|e| AppError::Database(format!("set_unarchive_chats: {e}")))?;
        Ok(())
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

    /// WA Web (`WAWebActiveMessageRanges.rangeContainsMessage`) leaves a chat archived for a
    /// message inside the archive action's range, so a pre-archive message arriving late cannot
    /// undo the archive. A newer one moves the chat back to the list unless the account keeps
    /// chats archived, which only a synced `unarchiveChats = false` says. Returns whether it moved.
    pub fn unarchive_for_new_message(
        &self,
        chat_id: &ChatId,
        message_ts: i64,
    ) -> Result<bool, AppError> {
        let mut conn = self.conn()?;
        let moved = sql_query(
            "UPDATE chats SET is_archived = 0, archive_range_end_ts = NULL
             WHERE jid = ?1 AND is_archived = 1
               AND (archive_range_end_ts IS NULL OR ?2 > archive_range_end_ts)
               AND COALESCE((SELECT unarchive_chats FROM archive_setting WHERE id = 1), 1) = 1",
        )
        .bind::<Text, _>(chat_id.as_str())
        .bind::<BigInt, _>(message_ts)
        .execute(&mut conn)
        .map_err(|e| AppError::Database(format!("unarchive_for_new_message: {e}")))?;
        Ok(moved > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::sample_msg;
    use crate::backend::store::UiCacheStore;
    use crate::model::ChatId;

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

    #[test]
    fn a_new_message_unarchives_until_the_phone_says_to_keep_chats_archived() {
        let (store, chat) = archived_chat();
        assert_eq!(store.unarchive_chats().expect("setting"), None);
        assert!(
            store
                .unarchive_for_new_message(&chat, 11)
                .expect("unarchive")
        );
        assert!(!is_archived(&store, &chat));

        store
            .update_chat_archive(&chat, true, None)
            .expect("archive");
        store.set_unarchive_chats(false).expect("keep archived");
        assert!(!store.unarchive_for_new_message(&chat, 12).expect("kept"));
        assert!(is_archived(&store, &chat));

        store.set_unarchive_chats(true).expect("unarchive again");
        assert_eq!(store.unarchive_chats().expect("setting"), Some(true));
        assert!(
            store
                .unarchive_for_new_message(&chat, 13)
                .expect("unarchive")
        );
        assert!(!is_archived(&store, &chat));
    }

    #[test]
    fn a_late_message_from_before_a_local_archive_keeps_the_chat_archived() {
        let (store, chat) = archived_chat();
        assert!(!store.unarchive_for_new_message(&chat, 5).expect("kept"));
        assert!(is_archived(&store, &chat));

        assert!(store.unarchive_for_new_message(&chat, 11).expect("newer"));
        assert!(!is_archived(&store, &chat));
    }

    #[test]
    fn a_late_message_inside_the_synced_archive_range_keeps_the_chat_archived() {
        let (store, chat) = archived_chat();
        store
            .update_chat_archive(&chat, true, Some(100))
            .expect("synced archive");
        assert!(!store.unarchive_for_new_message(&chat, 50).expect("kept"));
        assert!(is_archived(&store, &chat));

        assert!(store.unarchive_for_new_message(&chat, 101).expect("newer"));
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
        assert!(!store.unarchive_for_new_message(&chat, 50).expect("kept"));
        assert!(store.unarchive_for_new_message(&chat, 101).expect("newer"));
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

        assert!(!store.unarchive_for_new_message(&chat, 18).expect("late"));
        assert!(is_archived(&store, &chat));
        assert!(store.unarchive_for_new_message(&chat, 21).expect("newer"));
        assert!(!is_archived(&store, &chat));

        assert!(
            !store
                .unarchive_for_new_message(&no_messages, 25)
                .expect("late")
        );
        assert!(
            store
                .unarchive_for_new_message(&no_messages, 31)
                .expect("newer")
        );
    }

    #[test]
    fn a_chat_that_was_not_archived_reports_no_move() {
        let (store, chat) = archived_chat();
        store
            .update_chat_archive(&chat, false, None)
            .expect("unarchive");
        assert!(!store.unarchive_for_new_message(&chat, 11).expect("nothing"));
    }
}
