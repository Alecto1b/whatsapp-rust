use super::UiCacheStore;
use crate::model::AppError;
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::{BigInt, Bool, Text};

/// What the account hid or showed again, synced as `userStatusMute`. A shown author keeps its
/// row, so an older hide kept under their other address cannot hide them again.
pub(super) const HIDDEN_STATUSES_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS status_mutes (
    jid TEXT PRIMARY KEY NOT NULL,
    muted INTEGER NOT NULL,
    changed_at INTEGER NOT NULL
) WITHOUT ROWID;";

/// The other addresses of the person at `?1`.
const OTHER_ADDRESSES_SQL: &str = "
SELECT pn_jid AS jid FROM lid_numbers WHERE lid_jid = ?1
UNION SELECT lid_jid FROM lid_numbers WHERE pn_jid = ?1";

/// A person may have a row under each address, and the newest one holds.
const HIDDEN_AUTHORS_SQL: &str = "
WITH links (jid, other) AS (
    SELECT jid, jid FROM status_mutes
    UNION SELECT s.jid, l.pn_jid FROM status_mutes s JOIN lid_numbers l ON l.lid_jid = s.jid
    UNION SELECT s.jid, l.lid_jid FROM status_mutes s JOIN lid_numbers l ON l.pn_jid = s.jid
),
newest AS (
    SELECT k.jid, m.muted, MAX(m.changed_at)
      FROM links k JOIN status_mutes m ON m.jid = k.other
     GROUP BY k.jid
)
SELECT DISTINCT k.other AS jid
  FROM newest n JOIN links k ON k.jid = n.jid
 WHERE n.muted
 ORDER BY 1";

/// When a change was made, in milliseconds, and how it was delivered.
#[derive(Debug, Clone, Copy)]
pub enum StatusChange {
    /// Delivered in the server's order, so it replaces whatever is kept.
    Live(i64),
    /// Replayed from a snapshot, whose records come in no useful order.
    Replayed(i64),
}

#[derive(QueryableByName)]
struct AuthorRow {
    #[diesel(sql_type = Text)]
    jid: String,
}

fn jids(rows: Vec<AuthorRow>) -> Vec<String> {
    rows.into_iter().map(|row| row.jid).collect()
}

impl UiCacheStore {
    /// Returns every address of the person the change applied to, `author` first, or none when
    /// a newer change under another of their addresses stands.
    pub fn set_status_hidden(
        &self,
        author: &str,
        hidden: bool,
        change: StatusChange,
    ) -> Result<Vec<String>, AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            let others = jids(
                sql_query(OTHER_ADDRESSES_SQL)
                    .bind::<Text, _>(author)
                    .load(conn)?,
            );
            let changed_at = match change {
                StatusChange::Live(at) => at,
                StatusChange::Replayed(at) => {
                    let newer: Vec<AuthorRow> = sql_query(format!(
                        "SELECT jid FROM status_mutes
                          WHERE changed_at > ?2 AND jid IN ({OTHER_ADDRESSES_SQL})"
                    ))
                    .bind::<Text, _>(author)
                    .bind::<BigInt, _>(at)
                    .load(conn)?;
                    if !newer.is_empty() {
                        return Ok(Vec::new());
                    }
                    at
                }
            };
            sql_query(
                "INSERT INTO status_mutes (jid, muted, changed_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT (jid) DO UPDATE
                 SET muted = excluded.muted, changed_at = excluded.changed_at",
            )
            .bind::<Text, _>(author)
            .bind::<Bool, _>(hidden)
            .bind::<BigInt, _>(changed_at)
            .execute(conn)?;
            sql_query(format!(
                "UPDATE status_mutes SET muted = ?2, changed_at = ?3
                  WHERE jid IN ({OTHER_ADDRESSES_SQL})"
            ))
            .bind::<Text, _>(author)
            .bind::<Bool, _>(hidden)
            .bind::<BigInt, _>(changed_at)
            .execute(conn)?;
            Ok(std::iter::once(author.to_string()).chain(others).collect())
        })
        .map_err(|e| AppError::Database(format!("set_status_hidden: {e}")))
    }

    pub fn hidden_status_authors(&self) -> Result<Vec<String>, AppError> {
        let mut conn = self.conn()?;
        sql_query(HIDDEN_AUTHORS_SQL)
            .load(&mut conn)
            .map(jids)
            .map_err(|e| AppError::Database(format!("hidden_status_authors: {e}")))
    }

    /// The addresses of this person that WhatsApp holds a setting under.
    pub fn status_setting_addresses(&self, author: &str) -> Result<Vec<String>, AppError> {
        let mut conn = self.conn()?;
        sql_query(format!(
            "SELECT jid FROM status_mutes
              WHERE jid = ?1 OR jid IN ({OTHER_ADDRESSES_SQL})
              ORDER BY jid"
        ))
        .bind::<Text, _>(author)
        .load(&mut conn)
        .map(jids)
        .map_err(|e| AppError::Database(format!("status_setting_addresses: {e}")))
    }

    pub fn has_other_address(&self, address: &str) -> Result<bool, AppError> {
        let mut conn = self.conn()?;
        sql_query(OTHER_ADDRESSES_SQL)
            .bind::<Text, _>(address)
            .load::<AuthorRow>(&mut conn)
            .map(|rows| !rows.is_empty())
            .map_err(|e| AppError::Database(format!("has_other_address: {e}")))
    }

    pub fn unlinked_status_addresses(&self) -> Result<Vec<String>, AppError> {
        let mut conn = self.conn()?;
        sql_query(
            "SELECT jid FROM status_mutes
              WHERE jid NOT IN (SELECT lid_jid FROM lid_numbers)
                AND jid NOT IN (SELECT pn_jid FROM lid_numbers)
              ORDER BY jid",
        )
        .load(&mut conn)
        .map(jids)
        .map_err(|e| AppError::Database(format!("unlinked_status_addresses: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::StatusChange::Live;
    use crate::backend::store::UiCacheStore;

    const AUTHOR: &str = "15550100021@s.whatsapp.net";
    const LID: &str = "80000000000021@lid";

    #[test]
    fn a_hidden_author_stays_hidden_until_unhidden() {
        let store = UiCacheStore::open_in_memory().expect("store");
        store
            .set_status_hidden(AUTHOR, true, Live(1))
            .expect("hide");
        store
            .set_status_hidden(AUTHOR, true, Live(2))
            .expect("hide again");
        assert_eq!(
            store.hidden_status_authors().expect("authors"),
            [AUTHOR.to_string()]
        );
        store
            .set_status_hidden(AUTHOR, false, Live(3))
            .expect("unhide");
        assert!(store.hidden_status_authors().expect("authors").is_empty());
    }

    #[test]
    fn unhiding_under_the_hidden_id_clears_a_hide_kept_under_the_phone_number() {
        let dir = crate::backend::test_support::temp_dir("hidden_status_linked");
        let path = dir.join("ui_cache.db");
        let store = UiCacheStore::open(&path).expect("store");
        store
            .set_status_hidden(AUTHOR, true, Live(1))
            .expect("hide");
        store
            .save_lid_numbers(&[(LID.to_string(), AUTHOR.to_string())])
            .expect("link");

        assert_eq!(
            store
                .set_status_hidden(LID, false, Live(2))
                .expect("unhide"),
            [LID.to_string(), AUTHOR.to_string()]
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

    #[test]
    fn a_setting_is_found_under_the_address_it_was_made_on() {
        let store = UiCacheStore::open_in_memory().expect("store");
        store.set_status_hidden(LID, true, Live(1)).expect("hide");
        store
            .save_lid_numbers(&[(LID.to_string(), AUTHOR.to_string())])
            .expect("link");

        assert_eq!(
            store.status_setting_addresses(AUTHOR).expect("addresses"),
            [LID.to_string()]
        );
    }
}
