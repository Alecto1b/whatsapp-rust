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
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS pending_status_unhides (
    author TEXT NOT NULL,
    route TEXT NOT NULL,
    PRIMARY KEY(author, route)
) WITHOUT ROWID;";

/// The other addresses of the person at `?1`.
const OTHER_ADDRESSES_SQL: &str = "
SELECT pn_jid AS jid FROM lid_numbers WHERE lid_jid = ?1
UNION SELECT lid_jid FROM lid_numbers WHERE pn_jid = ?1";

/// Never send an unhide to a formerly linked address after an identity mapping changes.
fn unhide_routes(conn: &mut SqliteConnection, author: &str) -> QueryResult<Vec<String>> {
    let inconsistent: Vec<AuthorRow> = sql_query(format!(
        "WITH related(jid) AS (SELECT ?1 UNION {OTHER_ADDRESSES_SQL}),
              owed(author) AS (
                SELECT author FROM pending_status_unhides
                 WHERE author IN related OR route IN related
              )
         SELECT route AS jid FROM pending_status_unhides
          WHERE author IN owed AND (author NOT IN related OR route NOT IN related) LIMIT 1"
    ))
    .bind::<Text, _>(author)
    .load(conn)?;
    if !inconsistent.is_empty() {
        return Err(diesel::result::Error::RollbackTransaction);
    }
    let rows = sql_query(format!(
        "WITH related(jid) AS (SELECT ?1 UNION {OTHER_ADDRESSES_SQL}),
              owed(author) AS (
                SELECT author FROM pending_status_unhides
                 WHERE author IN related OR route IN related
              )
         SELECT jid FROM status_mutes WHERE jid IN related
         UNION SELECT route FROM pending_status_unhides WHERE author IN owed
         ORDER BY 1"
    ))
    .bind::<Text, _>(author)
    .load(conn)?;
    let routes = jids(rows);
    Ok(if routes.is_empty() {
        vec![author.to_owned()]
    } else {
        routes
    })
}

/// A person may have a row under each address. Prefer the newest; if two previously
/// unlinked rows disagree at exactly the same time, keep the person hidden.
const HIDDEN_AUTHORS_SQL: &str = "
WITH links (jid, other) AS (
    SELECT jid, jid FROM status_mutes
    UNION SELECT s.jid, l.pn_jid FROM status_mutes s JOIN lid_numbers l ON l.lid_jid = s.jid
    UNION SELECT s.jid, l.lid_jid FROM status_mutes s JOIN lid_numbers l ON l.pn_jid = s.jid
),
ranked AS (
    SELECT k.jid, m.muted,
           ROW_NUMBER() OVER (
               PARTITION BY k.jid ORDER BY m.changed_at DESC, m.muted DESC
           ) AS priority
      FROM links k JOIN status_mutes m ON m.jid = k.other
)
SELECT DISTINCT k.other AS jid
  FROM ranked n JOIN links k ON k.jid = n.jid
 WHERE n.priority = 1 AND n.muted
 UNION SELECT author FROM pending_status_unhides
 UNION SELECT route FROM pending_status_unhides
 UNION SELECT l.pn_jid FROM lid_numbers l JOIN pending_status_unhides p ON l.lid_jid = p.route
 UNION SELECT l.lid_jid FROM lid_numbers l JOIN pending_status_unhides p ON l.pn_jid = p.route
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
        self.store_status_change(author, hidden, change, None)
    }

    /// Persist the whole group before sending anything. The first route may succeed and its
    /// unhide echo may arrive long after a different route failed, even after a restart.
    pub fn prepare_status_unhide(&self, author: &str) -> Result<Vec<String>, AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            let routes = unhide_routes(conn, author)?;
            if routes.len() > 1 {
                for route in &routes {
                    sql_query(
                        "INSERT OR IGNORE INTO pending_status_unhides(author,route) VALUES (?1,?2)",
                    )
                    .bind::<Text, _>(author)
                    .bind::<Text, _>(route)
                    .execute(conn)?;
                }
            }
            Ok(routes)
        })
        .map_err(|e| AppError::Database(format!("prepare status unhide: {e}")))
    }

    pub fn finish_status_unhide(
        &self,
        author: &str,
        routes: &[String],
        at: i64,
    ) -> Result<Vec<String>, AppError> {
        self.store_status_change(author, false, StatusChange::Live(at), Some(routes))
    }

    fn store_status_change(
        &self,
        author: &str,
        hidden: bool,
        change: StatusChange,
        accepted_routes: Option<&[String]>,
    ) -> Result<Vec<String>, AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            if let Some(routes) = accepted_routes {
                // Never release a hold for a smaller group, even if the address book changed.
                let confirmed = unhide_routes(conn, author)?;
                if confirmed != routes {
                    return Err(diesel::result::Error::RollbackTransaction);
                }
                for route in &confirmed {
                    sql_query("DELETE FROM pending_status_unhides WHERE route = ?1")
                        .bind::<Text, _>(route)
                        .execute(conn)?;
                }
            } else if !hidden {
                let held: Vec<AuthorRow> = sql_query(format!(
                    "SELECT route AS jid FROM pending_status_unhides
                     WHERE author = ?1 OR route = ?1 OR route IN ({OTHER_ADDRESSES_SQL})
                        OR author IN ({OTHER_ADDRESSES_SQL}) LIMIT 1"
                ))
                .bind::<Text, _>(author)
                .load(conn)?;
                if !held.is_empty() {
                    return Ok(Vec::new());
                }
            }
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
                          WHERE (jid = ?1 OR jid IN ({OTHER_ADDRESSES_SQL}))
                            AND (changed_at > ?2 OR (changed_at = ?2 AND muted AND NOT ?3))"
                    ))
                    .bind::<Text, _>(author)
                    .bind::<BigInt, _>(at)
                    .bind::<Bool, _>(hidden)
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
    use super::StatusChange::{Live, Replayed};
    use crate::backend::store::UiCacheStore;

    const AUTHOR: &str = "15550100021@s.whatsapp.net";
    const LID: &str = "80000000000021@lid";

    fn held_pair(store: &UiCacheStore) -> Vec<String> {
        store
            .set_status_hidden(AUTHOR, true, Live(10))
            .expect("hide PN");
        store
            .set_status_hidden(LID, true, Live(10))
            .expect("hide LID");
        store
            .save_lid_numbers(&[(LID.into(), AUTHOR.into())])
            .expect("link");
        let routes = store.prepare_status_unhide(AUTHOR).expect("prepare");
        assert_eq!(routes, [AUTHOR, LID]);
        routes
    }

    #[test]
    fn a_partial_unhide_keeps_both_addresses_hidden_after_a_restart_until_the_whole_group_succeeds()
    {
        let dir = crate::backend::test_support::temp_dir("status-partial-unhide");
        let path = dir.join("ui_cache.db");
        let store = UiCacheStore::open(&path).expect("open");
        let routes = held_pair(&store);
        // A PN change echoed, but the LID request failed before acceptance.
        assert!(
            store
                .set_status_hidden(AUTHOR, false, Live(20))
                .expect("echo")
                .is_empty()
        );
        assert!(
            store
                .finish_status_unhide(AUTHOR, &routes[..1], 21)
                .is_err()
        );
        drop(store);

        let store = UiCacheStore::open(&path).expect("reopen");
        assert_eq!(
            store.hidden_status_authors().expect("still hidden"),
            [AUTHOR, LID]
        );
        assert!(
            store
                .set_status_hidden(LID, false, Replayed(22))
                .expect("replay")
                .is_empty()
        );
        let other = "15550100022@s.whatsapp.net";
        store
            .set_status_hidden(other, true, Live(23))
            .expect("other hide");
        store
            .set_status_hidden(other, false, Live(24))
            .expect("other unhide");
        assert_eq!(
            store
                .hidden_status_authors()
                .expect("unrelated not blocked"),
            [AUTHOR, LID]
        );
        let retry = store
            .prepare_status_unhide(LID)
            .expect("retry by other address");
        assert_eq!(retry, routes);
        store
            .finish_status_unhide(LID, &retry, 25)
            .expect("all accepted");
        drop(store);
        assert!(
            UiCacheStore::open(&path)
                .expect("reopen")
                .hidden_status_authors()
                .expect("shown")
                .is_empty()
        );
    }

    #[test]
    fn a_changed_mapping_cannot_redirect_an_outstanding_unhide_to_another_person() {
        let store = UiCacheStore::open_in_memory().expect("store");
        let routes = held_pair(&store);
        let different = "15550100022@s.whatsapp.net";
        store
            .save_lid_numbers(&[(LID.into(), different.into())])
            .expect("remap");
        assert!(store.prepare_status_unhide(AUTHOR).is_err());
        assert!(store.prepare_status_unhide(different).is_err());
        assert!(store.finish_status_unhide(AUTHOR, &routes, 30).is_err());
        assert!(
            store
                .hidden_status_authors()
                .expect("hold")
                .contains(&AUTHOR.to_owned())
        );
    }

    #[test]
    fn replay_on_the_same_address_cannot_undo_a_newer_change() {
        let store = UiCacheStore::open_in_memory().expect("store");
        store
            .set_status_hidden(AUTHOR, true, Live(20))
            .expect("hide");
        for at in [10, 20] {
            assert!(
                store
                    .set_status_hidden(AUTHOR, false, Replayed(at))
                    .expect("replay")
                    .is_empty()
            );
            assert_eq!(store.hidden_status_authors().expect("hidden"), [AUTHOR]);
        }
        store
            .set_status_hidden(AUTHOR, false, Live(30))
            .expect("unhide");
        assert!(
            store
                .set_status_hidden(AUTHOR, true, Replayed(20))
                .expect("stale hide")
                .is_empty()
        );
        assert!(store.hidden_status_authors().expect("shown").is_empty());
    }

    #[test]
    fn conflicting_equal_time_records_still_hide_after_aliases_are_learned() {
        for (hidden, shown) in [(AUTHOR, LID), (LID, AUTHOR)] {
            let store = UiCacheStore::open_in_memory().expect("store");
            store
                .set_status_hidden(hidden, true, Replayed(7))
                .expect("hide");
            store
                .set_status_hidden(shown, false, Replayed(7))
                .expect("show");
            store
                .save_lid_numbers(&[(LID.into(), AUTHOR.into())])
                .expect("link");
            assert_eq!(
                store.hidden_status_authors().expect("hidden"),
                [AUTHOR, LID]
            );
        }
    }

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
            store.prepare_status_unhide(AUTHOR).expect("addresses"),
            [LID.to_string()]
        );
    }
}
