use super::UiCacheStore;
use crate::model::{AppError, ChatId};
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::{BigInt, Integer, Nullable, Text};

/// A chat opened from New chat has no row until its first message, so a mute set before that
/// waits here and the trigger applies it the moment the row appears.
pub(super) const CHAT_SETTINGS_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS group_access (
    jid TEXT PRIMARY KEY NOT NULL,
    can_change_settings INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS pending_mutes (
    jid TEXT PRIMARY KEY NOT NULL,
    mute_until_ts INTEGER
);

CREATE TRIGGER IF NOT EXISTS trg_pending_mute_new_chat AFTER INSERT ON chats
WHEN EXISTS (SELECT 1 FROM pending_mutes WHERE jid = NEW.jid)
BEGIN
    UPDATE chats SET is_muted = 1,
        mute_until_ts = (SELECT mute_until_ts FROM pending_mutes WHERE jid = NEW.jid)
    WHERE jid = NEW.jid;
    DELETE FROM pending_mutes WHERE jid = NEW.jid;
END;";

#[derive(QueryableByName)]
struct AccessRow {
    #[diesel(sql_type = Integer)]
    can_change_settings: i32,
}

impl UiCacheStore {
    pub fn set_group_settings_access(
        &self,
        chat_id: &ChatId,
        can_change: bool,
    ) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        sql_query(
            "INSERT INTO group_access (jid, can_change_settings) VALUES (?1, ?2)
             ON CONFLICT(jid) DO UPDATE SET can_change_settings = excluded.can_change_settings",
        )
        .bind::<Text, _>(chat_id.as_str())
        .bind::<Integer, _>(i32::from(can_change))
        .execute(&mut conn)
        .map_err(|e| AppError::Database(format!("set_group_settings_access: {e}")))?;
        Ok(())
    }

    pub fn update_chat_mute(
        &self,
        chat_id: &ChatId,
        muted: bool,
        mute_until_ts: Option<i64>,
    ) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        let until = if muted { mute_until_ts } else { None };
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            let updated =
                sql_query("UPDATE chats SET is_muted = ?2, mute_until_ts = ?3 WHERE jid = ?1")
                    .bind::<Text, _>(chat_id.as_str())
                    .bind::<Integer, _>(i32::from(muted))
                    .bind::<Nullable<BigInt>, _>(until)
                    .execute(conn)?;
            if updated > 0 || !muted {
                sql_query("DELETE FROM pending_mutes WHERE jid = ?1")
                    .bind::<Text, _>(chat_id.as_str())
                    .execute(conn)?;
                return Ok(());
            }
            sql_query(
                "INSERT INTO pending_mutes (jid, mute_until_ts) VALUES (?1, ?2)
                 ON CONFLICT(jid) DO UPDATE SET mute_until_ts = excluded.mute_until_ts",
            )
            .bind::<Text, _>(chat_id.as_str())
            .bind::<Nullable<BigInt>, _>(until)
            .execute(conn)?;
            Ok(())
        })
        .map_err(|e| AppError::Database(format!("update_chat_mute: {e}")))
    }
}

/// Until the group's metadata has been read the user is assumed to be allowed, so the server is
/// the one to refuse rather than the app hiding a setting it cannot know about yet.
pub(super) fn can_change_settings_tx(
    conn: &mut SqliteConnection,
    chat_id: &ChatId,
) -> QueryResult<bool> {
    let rows: Vec<AccessRow> =
        sql_query("SELECT can_change_settings FROM group_access WHERE jid = ?1")
            .bind::<Text, _>(chat_id.as_str())
            .load(conn)?;
    Ok(rows.first().is_none_or(|row| row.can_change_settings != 0))
}

#[cfg(test)]
mod tests {
    use super::super::tests::sample_msg;
    use crate::backend::store::UiCacheStore;
    use crate::model::ChatId;

    const NEW_CHAT: &str = "15550100042@s.whatsapp.net";
    const UNTIL_MS: i64 = 1_900_000_000_000;

    #[test]
    fn a_mute_set_before_the_chat_exists_holds_once_its_first_message_lands() {
        let store = UiCacheStore::open_in_memory().expect("store");
        let chat = ChatId::from(NEW_CHAT);
        store
            .update_chat_mute(&chat, true, Some(UNTIL_MS))
            .expect("mute");
        assert!(store.get_chat_summary(&chat).expect("summary").is_none());

        store
            .upsert_message(&sample_msg(NEW_CHAT, "first", 10, true, "hi"), false)
            .expect("first message");
        let summary = store
            .get_chat_summary(&chat)
            .expect("summary")
            .expect("listed");
        assert!(summary.is_muted);
        assert_eq!(summary.mute_until_ts, Some(UNTIL_MS));
    }

    #[test]
    fn unmuting_before_the_first_message_leaves_the_chat_unmuted() {
        let store = UiCacheStore::open_in_memory().expect("store");
        let chat = ChatId::from(NEW_CHAT);
        store.update_chat_mute(&chat, true, None).expect("mute");
        store.update_chat_mute(&chat, false, None).expect("unmute");
        store
            .upsert_message(&sample_msg(NEW_CHAT, "first", 10, true, "hi"), false)
            .expect("first message");
        let summary = store
            .get_chat_summary(&chat)
            .expect("summary")
            .expect("listed");
        assert!(!summary.is_muted);
    }

    #[test]
    fn a_group_reads_as_changeable_until_its_metadata_says_otherwise() {
        let store = UiCacheStore::open_in_memory().expect("store");
        let group = ChatId::from("120363000000000042@g.us");
        store
            .upsert_group_metadata(&group, Some("Ops"), None, None, &[])
            .expect("group");
        let details = |store: &UiCacheStore| {
            store
                .load_chat_details(&group)
                .expect("details")
                .expect("group row")
        };
        assert!(details(&store).can_change_settings);
        store
            .set_group_settings_access(&group, false)
            .expect("locked");
        assert!(!details(&store).can_change_settings);
    }
}
