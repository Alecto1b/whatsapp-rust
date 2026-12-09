use super::UiCacheStore;
use crate::model::{AppError, ChatId, ReceiptStatus, RecipientReceipt};
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::{BigInt, Nullable, Text};

/// When each recipient got, read and played one of our messages, for Message info.
pub(super) const RECEIPTS_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS message_receipts (
    chat_jid TEXT NOT NULL,
    message_id TEXT NOT NULL,
    recipient TEXT NOT NULL,
    delivered_at INTEGER,
    read_at INTEGER,
    played_at INTEGER,
    PRIMARY KEY (chat_jid, message_id, recipient)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS message_audience (
    chat_jid TEXT NOT NULL,
    message_id TEXT NOT NULL,
    members INTEGER NOT NULL,
    PRIMARY KEY (chat_jid, message_id)
) WITHOUT ROWID;

CREATE TRIGGER IF NOT EXISTS trg_message_receipts_gone AFTER DELETE ON messages
BEGIN
    DELETE FROM message_receipts WHERE chat_jid = OLD.chat_jid AND message_id = OLD.id;
END;

CREATE TRIGGER IF NOT EXISTS trg_message_audience_gone AFTER DELETE ON messages
BEGIN
    DELETE FROM message_audience WHERE chat_jid = OLD.chat_jid AND message_id = OLD.id;
END;";

#[derive(QueryableByName)]
struct ReceiptRow {
    #[diesel(sql_type = Text)]
    recipient: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    delivered_at: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    read_at: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    played_at: Option<i64>,
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    count: i64,
}

/// One recipient's receipt, counted only for our own messages.
#[derive(Debug, Clone, Copy)]
pub struct ReceiptFrom<'a> {
    pub chat_id: &'a ChatId,
    pub message_id: &'a str,
    pub recipient: &'a str,
    pub status: ReceiptStatus,
    pub at: i64,
}

fn column_of(status: ReceiptStatus) -> Option<&'static str> {
    match status {
        ReceiptStatus::Delivered => Some("delivered_at"),
        ReceiptStatus::Read => Some("read_at"),
        ReceiptStatus::Played => Some("played_at"),
        ReceiptStatus::Pending | ReceiptStatus::Sent | ReceiptStatus::Failed => None,
    }
}

impl UiCacheStore {
    /// Keeps the first time of each kind, so a repeated receipt changes nothing.
    /// Returns whether the recipient's row changed.
    pub fn record_receipt(&self, receipt: ReceiptFrom<'_>) -> Result<bool, AppError> {
        let Some(column) = column_of(receipt.status) else {
            return Ok(false);
        };
        let mut conn = self.conn()?;
        let changed = sql_query(format!(
            "INSERT INTO message_receipts (chat_jid, message_id, recipient, {column})
             SELECT chat_jid, id, ?3, ?4 FROM messages
             WHERE chat_jid = ?1 AND id = ?2 AND from_me = 1
             ON CONFLICT(chat_jid, message_id, recipient)
             DO UPDATE SET {column} = excluded.{column} WHERE {column} IS NULL"
        ))
        .bind::<Text, _>(receipt.chat_id.as_str())
        .bind::<Text, _>(receipt.message_id)
        .bind::<Text, _>(receipt.recipient)
        .bind::<BigInt, _>(receipt.at)
        .execute(&mut conn)
        .map_err(|e| AppError::Database(format!("record_receipt: {e}")))?;
        Ok(changed > 0)
    }

    pub fn message_receipts(
        &self,
        chat_id: &ChatId,
        message_id: &str,
    ) -> Result<Vec<RecipientReceipt>, AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<ReceiptRow> = sql_query(
            "SELECT recipient, delivered_at, read_at, played_at FROM message_receipts
             WHERE chat_jid = ?1 AND message_id = ?2 ORDER BY recipient",
        )
        .bind::<Text, _>(chat_id.as_str())
        .bind::<Text, _>(message_id)
        .load(&mut conn)
        .map_err(|e| AppError::Database(format!("message_receipts: {e}")))?;
        Ok(rows
            .into_iter()
            .map(|row| RecipientReceipt {
                recipient: ChatId::new(row.recipient),
                delivered_at: row.delivered_at,
                read_at: row.read_at,
                played_at: row.played_at,
            })
            .collect())
    }

    /// How many other members one of our group messages went to. The roster is frozen for the
    /// message the first time it is known, so people who join or leave later change neither
    /// its ticks nor its Message info. `None` while the member list is unknown.
    pub fn message_audience(
        &self,
        chat_id: &ChatId,
        message_id: &str,
        own_users: &[String],
    ) -> Result<Option<u32>, AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            let frozen: Vec<CountRow> = sql_query(
                "SELECT members AS count FROM message_audience
                 WHERE chat_jid = ?1 AND message_id = ?2",
            )
            .bind::<Text, _>(chat_id.as_str())
            .bind::<Text, _>(message_id)
            .load(conn)?;
            if let Some(row) = frozen.first() {
                return Ok(u32::try_from(row.count).ok());
            }
            let Some(members) = other_member_count(conn, chat_id, own_users)? else {
                return Ok(None);
            };
            sql_query(
                "INSERT INTO message_audience (chat_jid, message_id, members)
                 SELECT chat_jid, id, ?3 FROM messages
                 WHERE chat_jid = ?1 AND id = ?2 AND from_me = 1",
            )
            .bind::<Text, _>(chat_id.as_str())
            .bind::<Text, _>(message_id)
            .bind::<BigInt, _>(i64::from(members))
            .execute(conn)?;
            Ok(Some(members))
        })
        .map_err(|e| AppError::Database(format!("message_audience: {e}")))
    }

    /// The ticks of one of our group messages; `None` while its audience is unknown, because one
    /// member's receipt says nothing about the rest.
    pub fn group_ticks(
        &self,
        chat_id: &ChatId,
        message_id: &str,
        own_users: &[String],
    ) -> Result<Option<ReceiptStatus>, AppError> {
        match self.message_audience(chat_id, message_id, own_users)? {
            Some(members) if members > 0 => Ok(Some(group_receipt(
                &self.message_receipts(chat_id, message_id)?,
                members,
            ))),
            _ => Ok(None),
        }
    }
}

fn other_member_count(
    conn: &mut SqliteConnection,
    chat_id: &ChatId,
    own_users: &[String],
) -> QueryResult<Option<u32>> {
    let own = |index: usize| own_users.get(index).map_or("", String::as_str);
    let known: CountRow =
        sql_query("SELECT COUNT(*) AS count FROM group_participants WHERE group_jid = ?1")
            .bind::<Text, _>(chat_id.as_str())
            .get_result(conn)?;
    if known.count == 0 {
        return Ok(None);
    }
    let others: CountRow = sql_query(
        "SELECT COUNT(*) AS count FROM group_participants
         WHERE group_jid = ?1
           AND substr(participant_jid, 1, instr(participant_jid, '@') - 1) NOT IN (?2, ?3)",
    )
    .bind::<Text, _>(chat_id.as_str())
    .bind::<Text, _>(own(0))
    .bind::<Text, _>(own(1))
    .get_result(conn)?;
    Ok(u32::try_from(others.count).ok())
}

/// WA Web turns a group message's ticks blue only once every member read it.
pub fn group_receipt(receipts: &[RecipientReceipt], members: u32) -> ReceiptStatus {
    let reached = |status: ReceiptStatus| {
        let count = receipts
            .iter()
            .filter(|receipt| receipt.reached(status))
            .count();
        u32::try_from(count).unwrap_or(u32::MAX) >= members
    };
    if reached(ReceiptStatus::Read) {
        ReceiptStatus::Read
    } else if reached(ReceiptStatus::Delivered) {
        ReceiptStatus::Delivered
    } else {
        ReceiptStatus::Sent
    }
}

#[cfg(test)]
#[derive(QueryableByName)]
struct IntRow {
    #[diesel(sql_type = diesel::sql_types::Integer)]
    value: i32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::store::tests::sample_msg;

    const CHAT: &str = "15550100001@s.whatsapp.net";

    fn store_with_own_message(id: &str) -> UiCacheStore {
        let store = UiCacheStore::open_in_memory().expect("store");
        store
            .upsert_message(&sample_msg(CHAT, id, 100, true, "hello"), false)
            .expect("message");
        store
    }

    fn receipt<'a>(
        chat_id: &'a ChatId,
        recipient: &'a str,
        status: ReceiptStatus,
        at: i64,
    ) -> ReceiptFrom<'a> {
        ReceiptFrom {
            chat_id,
            message_id: "m1",
            recipient,
            status,
            at,
        }
    }

    #[test]
    fn each_kind_of_receipt_keeps_the_first_time_it_arrived() {
        let store = store_with_own_message("m1");
        let chat = ChatId::from(CHAT);
        assert!(
            store
                .record_receipt(receipt(&chat, CHAT, ReceiptStatus::Delivered, 110))
                .expect("delivered")
        );
        assert!(
            !store
                .record_receipt(receipt(&chat, CHAT, ReceiptStatus::Delivered, 120))
                .expect("again")
        );
        assert!(
            store
                .record_receipt(receipt(&chat, CHAT, ReceiptStatus::Read, 130))
                .expect("read")
        );

        let receipts = store.message_receipts(&chat, "m1").expect("receipts");
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0].delivered_at, Some(110));
        assert_eq!(receipts[0].read_at, Some(130));
        assert_eq!(receipts[0].played_at, None);
    }

    #[test]
    fn receipts_for_messages_we_did_not_send_or_deleted_are_not_kept() {
        let store = store_with_own_message("m1");
        let chat = ChatId::from(CHAT);
        store
            .upsert_message(&sample_msg(CHAT, "theirs", 100, false, "hi"), false)
            .expect("incoming");
        let theirs = ReceiptFrom {
            message_id: "theirs",
            ..receipt(&chat, CHAT, ReceiptStatus::Read, 110)
        };
        assert!(!store.record_receipt(theirs).expect("incoming read"));

        store
            .record_receipt(receipt(&chat, CHAT, ReceiptStatus::Read, 110))
            .expect("read");
        store.delete_message(&chat, "m1").expect("delete");
        let mut conn = store.conn().expect("conn");
        let left: IntRow = sql_query("SELECT COUNT(*) AS value FROM message_receipts")
            .get_result(&mut conn)
            .expect("count");
        assert_eq!(left.value, 0);
    }

    #[test]
    fn a_group_message_turns_read_only_once_every_member_read_it() {
        let read = |recipient: &str, read_at: Option<i64>| RecipientReceipt {
            recipient: ChatId::from(recipient),
            delivered_at: Some(1),
            read_at,
            played_at: None,
        };
        let one_read = [
            read("15550100002@s.whatsapp.net", Some(5)),
            read("15550100003@s.whatsapp.net", None),
        ];
        assert_eq!(group_receipt(&one_read, 2), ReceiptStatus::Delivered);
        assert_eq!(group_receipt(&one_read[..1], 2), ReceiptStatus::Sent);
        let both = [
            read("15550100002@s.whatsapp.net", Some(5)),
            read("15550100003@s.whatsapp.net", Some(6)),
        ];
        assert_eq!(group_receipt(&both, 2), ReceiptStatus::Read);
    }

    const GROUP: &str = "120363000000000077@g.us";
    const OWN_USER: &str = "15550100009";
    const ALICE: &str = "15550100011@s.whatsapp.net";
    const BOB: &str = "15550100012@s.whatsapp.net";
    const CAROL: &str = "15550100013@s.whatsapp.net";
    const DAN: &str = "15550100014@s.whatsapp.net";

    fn member(jid: &str) -> crate::model::GroupParticipantInfo {
        crate::model::GroupParticipantInfo {
            jid: jid.into(),
            display_name: jid.into(),
            phone_display: None,
            is_admin: false,
            is_super_admin: false,
            avatar_color_idx: 0,
        }
    }

    fn set_roster(store: &UiCacheStore, members: &[&str]) {
        let own = format!("{OWN_USER}@s.whatsapp.net");
        let roster: Vec<_> = members
            .iter()
            .copied()
            .chain([own.as_str()])
            .map(member)
            .collect();
        store
            .upsert_group_metadata(&ChatId::from(GROUP), Some("Crew"), None, None, &roster)
            .expect("roster");
    }

    fn group_message() -> UiCacheStore {
        let store = UiCacheStore::open_in_memory().expect("store");
        store
            .upsert_message(&sample_msg(GROUP, "m1", 100, true, "hello"), false)
            .expect("message");
        store
    }

    fn hear(store: &UiCacheStore, from: &str, status: ReceiptStatus) -> Option<ReceiptStatus> {
        let chat = ChatId::from(GROUP);
        store
            .record_receipt(receipt(&chat, from, status, 200))
            .expect("record");
        store
            .group_ticks(&chat, "m1", &[OWN_USER.to_string()])
            .expect("ticks")
    }

    #[test]
    fn one_members_read_says_nothing_while_the_group_members_are_unknown() {
        let store = group_message();
        assert_eq!(hear(&store, ALICE, ReceiptStatus::Read), None);
        let info = store
            .message_audience(&ChatId::from(GROUP), "m1", &[OWN_USER.to_string()])
            .expect("audience");
        assert_eq!(info, None);

        set_roster(&store, &[ALICE, BOB]);
        assert_eq!(
            hear(&store, BOB, ReceiptStatus::Delivered),
            Some(ReceiptStatus::Delivered)
        );
    }

    #[test]
    fn people_who_join_or_leave_after_the_first_receipt_change_neither_ticks_nor_count() {
        let store = group_message();
        set_roster(&store, &[ALICE, BOB, CAROL]);
        for person in [ALICE, BOB] {
            hear(&store, person, ReceiptStatus::Delivered);
        }
        assert_eq!(
            hear(&store, CAROL, ReceiptStatus::Delivered),
            Some(ReceiptStatus::Delivered)
        );

        set_roster(&store, &[ALICE, BOB, DAN]);
        hear(&store, ALICE, ReceiptStatus::Read);
        assert_eq!(
            hear(&store, BOB, ReceiptStatus::Read),
            Some(ReceiptStatus::Delivered)
        );
        let audience = store
            .message_audience(&ChatId::from(GROUP), "m1", &[OWN_USER.to_string()])
            .expect("audience");
        assert_eq!(audience, Some(3));

        set_roster(&store, &[ALICE]);
        assert_eq!(
            hear(&store, CAROL, ReceiptStatus::Read),
            Some(ReceiptStatus::Read)
        );
    }
}
