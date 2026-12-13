use super::UiCacheStore;
use super::identity::peer_tx;
use crate::backend::api::{StatusViewer, StatusViews};
use crate::model::AppError;
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::{BigInt, Text};
use std::sync::Arc;

pub(super) const STATUS_VIEWERS_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS own_status_viewers (
    status_id TEXT NOT NULL,
    viewer_jid TEXT NOT NULL,
    viewed_at INTEGER NOT NULL,
    PRIMARY KEY (status_id, viewer_jid)
) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS trg_own_status_viewers_gone
AFTER DELETE ON statuses
BEGIN
    DELETE FROM own_status_viewers WHERE status_id = OLD.id;
END;";

#[derive(QueryableByName)]
struct ViewRow {
    #[diesel(sql_type = Text)]
    jid: String,
    #[diesel(sql_type = BigInt)]
    viewed_at: i64,
}

#[derive(QueryableByName)]
struct LidRow {
    #[diesel(sql_type = Text)]
    jid: String,
}

fn listed_viewer(conn: &mut SqliteConnection, row: ViewRow) -> QueryResult<Option<StatusViewer>> {
    let peer = peer_tx(conn, &row.jid)?;
    let Some(phone) = peer.phone else {
        return Ok(None);
    };
    let push_name = peer.identity.tilde_name().map(Arc::from);
    Ok(Some(StatusViewer {
        jid: Arc::from(row.jid),
        name: peer.name.unwrap_or(phone),
        push_name,
        viewed_at: row.viewed_at,
    }))
}

pub(super) fn prune_status_views_tx(conn: &mut SqliteConnection, oldest: i64) -> QueryResult<()> {
    // Keep recent receipts whose status may still arrive. Once the status is
    // known, its timestamp governs the lifetime of every receipt it owns.
    sql_query(
        "DELETE FROM own_status_viewers
         WHERE status_id IN (SELECT id FROM statuses WHERE timestamp < ?1)
            OR (viewed_at < ?1 AND status_id NOT IN (SELECT id FROM statuses))",
    )
    .bind::<BigInt, _>(oldest)
    .execute(conn)
    .map(|_| ())
}

impl UiCacheStore {
    /// A receipt can overtake the status it is about, so a view is kept before the status is
    /// stored. Views older than `forget_before` whose status never arrived are dropped.
    pub fn record_status_view(
        &self,
        status_id: &str,
        viewer: &str,
        viewed_at: i64,
        forget_before: i64,
    ) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            sql_query(
                "INSERT INTO own_status_viewers (status_id, viewer_jid, viewed_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(status_id, viewer_jid)
                 DO UPDATE SET viewed_at = MIN(own_status_viewers.viewed_at, excluded.viewed_at)",
            )
            .bind::<Text, _>(status_id)
            .bind::<Text, _>(viewer)
            .bind::<BigInt, _>(viewed_at)
            .execute(conn)?;
            prune_status_views_tx(conn, forget_before)
        })
        .map_err(|e| AppError::Database(format!("record_status_view: {e}")))
    }

    /// Newest view first. Like WA Web, someone known only by a hidden identifier is counted
    /// but not listed, and one person seen under both addresses is one viewer.
    pub fn status_views(&self, status_id: &str) -> Result<StatusViews, AppError> {
        let mut conn = self.conn()?;
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            let rows: Vec<ViewRow> = sql_query(
                "SELECT COALESCE(n.pn_jid, v.viewer_jid) AS jid, MIN(v.viewed_at) AS viewed_at
                 FROM own_status_viewers v
                 LEFT JOIN lid_numbers n ON n.lid_jid = v.viewer_jid
                 WHERE v.status_id = ?1
                 GROUP BY 1
                 ORDER BY 2 DESC, 1",
            )
            .bind::<Text, _>(status_id)
            .load(conn)?;
            let total = rows.len();
            let listed = rows
                .into_iter()
                .filter_map(|row| listed_viewer(conn, row).transpose())
                .collect::<QueryResult<Vec<_>>>()?;
            Ok(StatusViews { total, listed })
        })
        .map_err(|e| AppError::Database(format!("status_views: {e}")))
    }

    /// Viewers whose phone number still has to be asked for.
    pub fn unnumbered_status_viewers(&self, status_id: &str) -> Result<Vec<String>, AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<LidRow> = sql_query(
            "SELECT viewer_jid AS jid FROM own_status_viewers
             WHERE status_id = ?1 AND viewer_jid LIKE '%@lid'
               AND viewer_jid NOT IN (SELECT lid_jid FROM lid_numbers)",
        )
        .bind::<Text, _>(status_id)
        .load(&mut conn)
        .map_err(|e| AppError::Database(format!("unnumbered_status_viewers: {e}")))?;
        Ok(rows.into_iter().map(|row| row.jid).collect())
    }
}

#[cfg(test)]
mod tests {
    use crate::backend::store::UiCacheStore;
    use crate::backend::test_support::temp_dir;
    use crate::model::StatusItem;
    use std::sync::Arc;

    const OWN: &str = "15550100001@s.whatsapp.net";
    const ANA: &str = "15550100021@s.whatsapp.net";
    const ANA_LID: &str = "100000000000021@lid";
    const BEN: &str = "15550100022@s.whatsapp.net";
    const HIDDEN: &str = "100000000000099@lid";

    fn own_status(id: &str) -> StatusItem {
        StatusItem {
            id: Arc::from(id),
            author_jid: Arc::from(OWN),
            author_name: Arc::from("You"),
            timestamp: 1_700_000_000,
            text_preview: "Out for a ride".to_string(),
            bg_color_hex: 0x0054_5F6B,
            seen: true,
            avatar_color_idx: 0,
            has_media: false,
        }
    }

    fn viewers(store: &UiCacheStore, status_id: &str) -> Vec<(String, i64)> {
        store
            .status_views(status_id)
            .expect("views")
            .listed
            .into_iter()
            .map(|viewer| (viewer.jid.to_string(), viewer.viewed_at))
            .collect()
    }

    #[test]
    fn a_viewer_is_kept_once_with_the_first_view_time_until_the_status_is_deleted() {
        let path = temp_dir("status_viewers").join("ui_cache.db");
        {
            let store = UiCacheStore::open(&path).expect("store");
            store.upsert_status(&own_status("s-1")).expect("status");
            store
                .save_lid_numbers(&[(ANA_LID.to_string(), ANA.to_string())])
                .expect("mapping");
            for (viewer, at) in [(ANA, 200), (BEN, 300), (ANA_LID, 100), (BEN, 400)] {
                store
                    .record_status_view("s-1", viewer, at, 0)
                    .expect("view");
            }
        }

        let store = UiCacheStore::open(&path).expect("reopen");
        assert_eq!(
            viewers(&store, "s-1"),
            [(BEN.to_string(), 300), (ANA.to_string(), 100)]
        );
        assert_eq!(store.status_views("s-1").expect("views").total, 2);

        assert!(store.delete_status("s-1", OWN).expect("delete"));
        assert_eq!(store.status_views("s-1").expect("views").total, 0);
    }

    #[test]
    fn viewers_are_named_and_one_known_only_by_hidden_identifier_is_counted_not_listed() {
        let store = UiCacheStore::open_in_memory().expect("store");
        store.upsert_status(&own_status("s-1")).expect("status");
        store
            .upsert_contact(ANA, Some("Ana Test"), None, None)
            .expect("contact");
        store
            .upsert_contact(BEN, None, None, Some("Benny"))
            .expect("contact");
        for (viewer, at) in [(ANA, 300), (BEN, 200), (HIDDEN, 100)] {
            store
                .record_status_view("s-1", viewer, at, 0)
                .expect("view");
        }

        let views = store.status_views("s-1").expect("views");

        assert_eq!(views.total, 3);
        let names: Vec<(&str, Option<&str>)> = views
            .listed
            .iter()
            .map(|viewer| (viewer.name.as_str(), viewer.push_name.as_deref()))
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert_eq!(names[0], ("Ana Test", None));
        assert_eq!(names[1].1, Some("Benny"));
        assert!(names[1].0.starts_with('+'), "{names:?}");
        assert_eq!(
            store.unnumbered_status_viewers("s-1").expect("unnumbered"),
            [HIDDEN]
        );
    }

    #[test]
    fn refreshing_statuses_prunes_expired_views_and_keeps_recent_views() {
        let store = UiCacheStore::open_in_memory().expect("store");
        let expired = own_status("expired");
        let oldest = expired.timestamp + 1;
        let active = StatusItem {
            timestamp: oldest,
            ..own_status("active")
        };
        for status in [&expired, &active] {
            store.upsert_status(status).expect("status");
        }
        for id in ["expired", "active", "early"] {
            store
                .record_status_view(id, ANA, oldest + 10, expired.timestamp)
                .expect("view");
        }

        let current = store.load_statuses(oldest).expect("refresh");
        assert_eq!(current.len(), 1);
        assert_eq!(current[0].id.as_ref(), "active");
        assert_eq!(viewers(&store, "expired"), []);
        assert_eq!(viewers(&store, "active"), [(ANA.to_string(), oldest + 10)]);
        assert_eq!(viewers(&store, "early"), [(ANA.to_string(), oldest + 10)]);

        store
            .record_status_view("expired", BEN, oldest + 20, oldest)
            .expect("late view");
        assert_eq!(viewers(&store, "expired"), []);
    }

    #[test]
    fn a_view_waits_for_its_status_but_not_forever() {
        let store = UiCacheStore::open_in_memory().expect("store");
        store
            .record_status_view("early", ANA, 1_000, 0)
            .expect("view");
        store
            .record_status_view("never", ANA, 1_000, 0)
            .expect("view");
        store.upsert_status(&own_status("early")).expect("status");

        store
            .record_status_view("later", BEN, 90_000, 5_000)
            .expect("view");

        assert_eq!(viewers(&store, "early"), [(ANA.to_string(), 1_000)]);
        assert_eq!(viewers(&store, "never"), []);
    }
}
