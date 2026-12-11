use super::UiCacheStore;
use crate::model::AppError;
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::Text;

/// Authors whose status updates the account hid, synced as `userStatusMute`.
pub(super) const HIDDEN_STATUSES_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS hidden_status_authors (
    jid TEXT PRIMARY KEY NOT NULL
) WITHOUT ROWID;";

#[derive(QueryableByName)]
struct AuthorRow {
    #[diesel(sql_type = Text)]
    jid: String,
}

impl UiCacheStore {
    /// Returns every address the hide was kept under. An unhide clears the author's linked phone
    /// number or hidden id too, because the phone may sync it under the other one.
    pub fn set_status_hidden(&self, author: &str, hidden: bool) -> Result<Vec<String>, AppError> {
        let mut conn = self.conn()?;
        let query = if hidden {
            "INSERT INTO hidden_status_authors (jid) VALUES (?1)
             ON CONFLICT (jid) DO UPDATE SET jid = excluded.jid RETURNING jid"
        } else {
            "DELETE FROM hidden_status_authors
             WHERE jid = ?1
                OR jid IN (SELECT pn_jid FROM lid_numbers WHERE lid_jid = ?1)
                OR jid IN (SELECT lid_jid FROM lid_numbers WHERE pn_jid = ?1)
             RETURNING jid"
        };
        let rows: Vec<AuthorRow> = sql_query(query)
            .bind::<Text, _>(author)
            .load(&mut conn)
            .map_err(|e| AppError::Database(format!("set_status_hidden: {e}")))?;
        Ok(rows.into_iter().map(|row| row.jid).collect())
    }

    pub fn hidden_status_authors(&self) -> Result<Vec<String>, AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<AuthorRow> = sql_query("SELECT jid FROM hidden_status_authors ORDER BY jid")
            .load(&mut conn)
            .map_err(|e| AppError::Database(format!("hidden_status_authors: {e}")))?;
        Ok(rows.into_iter().map(|row| row.jid).collect())
    }
}

#[cfg(test)]
mod tests {
    use crate::backend::store::UiCacheStore;

    const AUTHOR: &str = "15550100021@s.whatsapp.net";

    #[test]
    fn a_hidden_author_stays_hidden_until_unhidden() {
        let store = UiCacheStore::open_in_memory().expect("store");
        store.set_status_hidden(AUTHOR, true).expect("hide");
        store.set_status_hidden(AUTHOR, true).expect("hide again");
        assert_eq!(
            store.hidden_status_authors().expect("authors"),
            [AUTHOR.to_string()]
        );
        store.set_status_hidden(AUTHOR, false).expect("unhide");
        assert!(store.hidden_status_authors().expect("authors").is_empty());
    }

    #[test]
    fn unhiding_under_the_hidden_id_clears_a_hide_kept_under_the_phone_number() {
        const LID: &str = "80000000000021@lid";
        let dir = crate::backend::test_support::temp_dir("hidden_status_linked");
        let path = dir.join("ui_cache.db");
        let store = UiCacheStore::open(&path).expect("store");
        store.set_status_hidden(AUTHOR, true).expect("hide");
        store
            .save_lid_numbers(&[(LID.to_string(), AUTHOR.to_string())])
            .expect("link");

        assert_eq!(
            store.set_status_hidden(LID, false).expect("unhide"),
            [AUTHOR.to_string()]
        );
        drop(store);

        let reopened = UiCacheStore::open(&path).expect("reopen");
        assert!(
            reopened
                .hidden_status_authors()
                .expect("authors")
                .is_empty()
        );
    }
}
