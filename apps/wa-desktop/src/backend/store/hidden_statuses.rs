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
    pub fn set_status_hidden(&self, author: &str, hidden: bool) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        let query = if hidden {
            "INSERT OR IGNORE INTO hidden_status_authors (jid) VALUES (?1)"
        } else {
            "DELETE FROM hidden_status_authors WHERE jid = ?1"
        };
        sql_query(query)
            .bind::<Text, _>(author)
            .execute(&mut conn)
            .map_err(|e| AppError::Database(format!("set_status_hidden: {e}")))?;
        Ok(())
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
}
