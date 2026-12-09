use super::UiCacheStore;
use crate::model::{AppError, ChatId};
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::{Integer, Text};

/// The account's synced `setting_unarchiveChats`, a single row once the phone has sent it.
pub(super) const ARCHIVE_SETTING_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS archive_setting (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    unarchive_chats INTEGER NOT NULL
);";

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

    /// WA Web moves an archived chat back to the list on a new message unless the account keeps
    /// chats archived, which only a synced `unarchiveChats = false` says. Returns whether it moved.
    pub fn unarchive_for_new_message(&self, chat_id: &ChatId) -> Result<bool, AppError> {
        let mut conn = self.conn()?;
        let moved = sql_query(
            "UPDATE chats SET is_archived = 0
             WHERE jid = ?1 AND is_archived = 1
               AND COALESCE((SELECT unarchive_chats FROM archive_setting WHERE id = 1), 1) = 1",
        )
        .bind::<Text, _>(chat_id.as_str())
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
        store.update_chat_archive(&chat, true).expect("archive");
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
        assert!(store.unarchive_for_new_message(&chat).expect("unarchive"));
        assert!(!is_archived(&store, &chat));

        store.update_chat_archive(&chat, true).expect("archive");
        store.set_unarchive_chats(false).expect("keep archived");
        assert!(!store.unarchive_for_new_message(&chat).expect("kept"));
        assert!(is_archived(&store, &chat));

        store.set_unarchive_chats(true).expect("unarchive again");
        assert_eq!(store.unarchive_chats().expect("setting"), Some(true));
        assert!(store.unarchive_for_new_message(&chat).expect("unarchive"));
        assert!(!is_archived(&store, &chat));
    }

    #[test]
    fn a_chat_that_was_not_archived_reports_no_move() {
        let (store, chat) = archived_chat();
        store.update_chat_archive(&chat, false).expect("unarchive");
        assert!(!store.unarchive_for_new_message(&chat).expect("nothing"));
    }
}
