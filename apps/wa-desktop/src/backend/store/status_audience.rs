use super::UiCacheStore;
use crate::model::AppError;
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::Text;

/// Who each status this device posted went to, so deleting it reaches the same people.
pub(super) const STATUS_AUDIENCE_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS own_status_audience (
    status_id TEXT NOT NULL,
    recipient TEXT NOT NULL,
    PRIMARY KEY (status_id, recipient)
) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS trg_own_status_audience_gone
AFTER DELETE ON statuses
BEGIN
    DELETE FROM own_status_audience WHERE status_id = OLD.id;
END;
CREATE TABLE IF NOT EXISTS own_status_revoke (
    stanza_id TEXT PRIMARY KEY,
    status_id TEXT NOT NULL
) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS trg_own_status_revoke_gone
AFTER DELETE ON statuses
BEGIN
    DELETE FROM own_status_revoke WHERE status_id = OLD.id;
END;";

#[derive(QueryableByName)]
struct RecipientRow {
    #[diesel(sql_type = Text)]
    recipient: String,
}

#[derive(QueryableByName)]
struct StatusIdRow {
    #[diesel(sql_type = Text)]
    status_id: String,
}

impl UiCacheStore {
    /// Remembers which status a revoke stanza deletes until the server answers it.
    pub fn keep_status_revoke(&self, stanza_id: &str, status_id: &str) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        sql_query("INSERT OR REPLACE INTO own_status_revoke (stanza_id, status_id) VALUES (?1, ?2)")
            .bind::<Text, _>(stanza_id)
            .bind::<Text, _>(status_id)
            .execute(&mut conn)
            .map(|_| ())
            .map_err(|e| AppError::Database(format!("keep_status_revoke: {e}")))
    }

    /// The status a revoke stanza deletes, `None` for any other stanza.
    pub fn status_revoked_by(&self, stanza_id: &str) -> Result<Option<String>, AppError> {
        let mut conn = self.conn()?;
        sql_query("SELECT status_id FROM own_status_revoke WHERE stanza_id = ?1")
            .bind::<Text, _>(stanza_id)
            .get_result::<StatusIdRow>(&mut conn)
            .optional()
            .map(|row| row.map(|row| row.status_id))
            .map_err(|e| AppError::Database(format!("status_revoked_by: {e}")))
    }

    /// Removes a status whose revoke the server took. Returns whether one was removed.
    pub fn delete_revoked_status(&self, status_id: &str) -> Result<bool, AppError> {
        let mut conn = self.conn()?;
        sql_query("DELETE FROM statuses WHERE id = ?1")
            .bind::<Text, _>(status_id)
            .execute(&mut conn)
            .map(|removed| removed > 0)
            .map_err(|e| AppError::Database(format!("delete_revoked_status: {e}")))
    }

    pub fn has_status(&self, status_id: &str) -> Result<bool, AppError> {
        let mut conn = self.conn()?;
        sql_query("SELECT id AS status_id FROM statuses WHERE id = ?1")
            .bind::<Text, _>(status_id)
            .get_result::<StatusIdRow>(&mut conn)
            .optional()
            .map(|row| row.is_some())
            .map_err(|e| AppError::Database(format!("has_status: {e}")))
    }

    pub fn keep_status_audience(
        &self,
        status_id: &str,
        recipients: &[String],
    ) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            recipients.iter().try_for_each(|recipient| {
                sql_query(
                    "INSERT OR IGNORE INTO own_status_audience (status_id, recipient) \
                     VALUES (?1, ?2)",
                )
                .bind::<Text, _>(status_id)
                .bind::<Text, _>(recipient)
                .execute(conn)
                .map(|_| ())
            })
        })
        .map_err(|e| AppError::Database(format!("keep_status_audience: {e}")))
    }

    /// `None` when this device did not post the status, so its audience is unknown.
    pub fn status_audience(&self, status_id: &str) -> Result<Option<Vec<String>>, AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<RecipientRow> = sql_query(
            "SELECT recipient FROM own_status_audience WHERE status_id = ?1 ORDER BY recipient",
        )
        .bind::<Text, _>(status_id)
        .load(&mut conn)
        .map_err(|e| AppError::Database(format!("status_audience: {e}")))?;
        Ok((!rows.is_empty()).then(|| rows.into_iter().map(|row| row.recipient).collect()))
    }
}

#[cfg(test)]
mod tests {
    use crate::backend::store::UiCacheStore;
    use crate::model::StatusItem;
    use std::sync::Arc;

    const OWN: &str = "15550100001@s.whatsapp.net";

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

    #[test]
    fn a_status_keeps_its_audience_until_it_is_deleted() {
        let store = UiCacheStore::open_in_memory().expect("store");
        store.upsert_status(&own_status("s-1")).expect("status");
        let recipients = [
            "15550100021@s.whatsapp.net".to_string(),
            "15550100022@s.whatsapp.net".to_string(),
        ];
        store
            .keep_status_audience("s-1", &recipients)
            .expect("audience");

        assert_eq!(
            store.status_audience("s-1").expect("read"),
            Some(recipients.to_vec())
        );
        assert_eq!(store.status_audience("s-2").expect("read"), None);

        assert!(store.delete_status("s-1", OWN).expect("delete"));
        assert_eq!(store.status_audience("s-1").expect("read"), None);
    }
}
