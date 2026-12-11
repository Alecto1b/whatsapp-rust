use super::UiCacheStore;
use crate::model::{AppError, ChatId, ReceiptStatus, RecipientReceipt};
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::{BigInt, Nullable, Text};
use whatsapp_rust::GroupAudience;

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

CREATE TABLE IF NOT EXISTS message_audience_members (
    chat_jid TEXT NOT NULL,
    message_id TEXT NOT NULL,
    member TEXT NOT NULL,
    alternate TEXT,
    PRIMARY KEY (chat_jid, message_id, member)
) WITHOUT ROWID;

CREATE TRIGGER IF NOT EXISTS trg_message_receipts_gone AFTER DELETE ON messages
BEGIN
    DELETE FROM message_receipts WHERE chat_jid = OLD.chat_jid AND message_id = OLD.id;
END;

CREATE TRIGGER IF NOT EXISTS trg_message_audience_members_gone AFTER DELETE ON messages
BEGIN
    DELETE FROM message_audience_members WHERE chat_jid = OLD.chat_jid AND message_id = OLD.id;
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

/// Someone one of our group messages was sent to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudienceMember {
    pub member: String,
    /// Their other address, a receipt may name either.
    pub alternate: Option<String>,
}

impl AudienceMember {
    /// Empty unless the send was a group message.
    pub fn of_send(audience: Option<&GroupAudience>) -> Vec<Self> {
        audience
            .into_iter()
            .flat_map(GroupAudience::members)
            .map(|member| Self {
                member: member.jid.to_non_ad_string(),
                alternate: member.alternate.map(|jid| jid.to_non_ad_string()),
            })
            .collect()
    }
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

    /// The address a message's audience knows a receipt's sender by. A member can be remembered
    /// under one address while the receipt names them by the other. The sender's own address wins,
    /// and the alternate counts only when it points at exactly one member.
    pub fn audience_address<'a>(
        &self,
        chat_id: &ChatId,
        message_id: &str,
        sender: &'a str,
        alternate: &'a str,
    ) -> Result<&'a str, AppError> {
        let mut conn = self.conn()?;
        let row: CountRow = sql_query(
            "SELECT COUNT(*) AS count FROM message_audience_members
             WHERE chat_jid = ?1 AND message_id = ?2 AND ?4 IN (member, alternate)
               AND NOT EXISTS (
                    SELECT 1 FROM message_audience_members
                    WHERE chat_jid = ?1 AND message_id = ?2 AND ?3 IN (member, alternate))",
        )
        .bind::<Text, _>(chat_id.as_str())
        .bind::<Text, _>(message_id)
        .bind::<Text, _>(sender)
        .bind::<Text, _>(alternate)
        .get_result(&mut conn)
        .map_err(|e| AppError::Database(format!("audience_address: {e}")))?;
        Ok(if row.count == 1 { alternate } else { sender })
    }

    /// Once a message's audience is known, only its members are listed, each under one address.
    pub fn message_receipts(
        &self,
        chat_id: &ChatId,
        message_id: &str,
    ) -> Result<Vec<RecipientReceipt>, AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<ReceiptRow> = sql_query(
            "SELECT COALESCE(a.member, r.recipient) AS recipient,
                    MIN(r.delivered_at) AS delivered_at,
                    MIN(r.read_at) AS read_at,
                    MIN(r.played_at) AS played_at
             FROM message_receipts r
             LEFT JOIN message_audience_members a
               ON a.chat_jid = r.chat_jid AND a.message_id = r.message_id
              AND r.recipient IN (a.member, a.alternate)
             WHERE r.chat_jid = ?1 AND r.message_id = ?2
               AND (a.member IS NOT NULL OR NOT EXISTS (
                    SELECT 1 FROM message_audience_members
                    WHERE chat_jid = ?1 AND message_id = ?2))
             GROUP BY 1 ORDER BY 1",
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

    /// Keeps who one of our messages went to, as the send reported it.
    pub fn save_audience(
        &self,
        chat_id: &ChatId,
        message_id: &str,
        audience: &[AudienceMember],
    ) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            audience.iter().try_for_each(|member| {
                sql_query(
                    "INSERT OR IGNORE INTO message_audience_members
                        (chat_jid, message_id, member, alternate)
                     SELECT chat_jid, id, ?3, ?4 FROM messages
                     WHERE chat_jid = ?1 AND id = ?2 AND from_me = 1",
                )
                .bind::<Text, _>(chat_id.as_str())
                .bind::<Text, _>(message_id)
                .bind::<Text, _>(&member.member)
                .bind::<Nullable<Text>, _>(member.alternate.as_deref())
                .execute(conn)
                .map(drop)
            })
        })
        .map_err(|e| AppError::Database(format!("save_audience: {e}")))
    }

    /// How many people one of our group messages was sent to, `None` when that was not kept.
    /// Today's member list is no substitute, people join and leave after a send.
    pub fn message_audience(
        &self,
        chat_id: &ChatId,
        message_id: &str,
    ) -> Result<Option<u32>, AppError> {
        let mut conn = self.conn()?;
        let row: CountRow = sql_query(
            "SELECT COUNT(*) AS count FROM message_audience_members
             WHERE chat_jid = ?1 AND message_id = ?2",
        )
        .bind::<Text, _>(chat_id.as_str())
        .bind::<Text, _>(message_id)
        .get_result(&mut conn)
        .map_err(|e| AppError::Database(format!("message_audience: {e}")))?;
        Ok(u32::try_from(row.count).ok().filter(|members| *members > 0))
    }

    /// The ticks of one of our group messages; `None` while its audience is unknown, because one
    /// member's receipt says nothing about the rest.
    pub fn group_ticks(
        &self,
        chat_id: &ChatId,
        message_id: &str,
    ) -> Result<Option<ReceiptStatus>, AppError> {
        let Some(members) = self.message_audience(chat_id, message_id)? else {
            return Ok(None);
        };
        let receipts = self.message_receipts(chat_id, message_id)?;
        Ok(Some(group_receipt(&receipts, members)))
    }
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
    const ALICE: &str = "15550100011@s.whatsapp.net";
    const ALICE_LID: &str = "200000000000011@lid";
    const BOB: &str = "15550100012@s.whatsapp.net";
    const CAROL: &str = "15550100013@s.whatsapp.net";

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
        let roster: Vec<_> = members.iter().copied().map(member).collect();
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

    fn sent_to(store: &UiCacheStore, members: &[(&str, Option<&str>)]) {
        let audience: Vec<_> = members
            .iter()
            .map(|(member, alternate)| AudienceMember {
                member: (*member).to_string(),
                alternate: alternate.map(str::to_string),
            })
            .collect();
        store
            .save_audience(&ChatId::from(GROUP), "m1", &audience)
            .expect("audience");
    }

    fn hear(store: &UiCacheStore, from: &str, status: ReceiptStatus) -> Option<ReceiptStatus> {
        let chat = ChatId::from(GROUP);
        store
            .record_receipt(receipt(&chat, from, status, 200))
            .expect("record");
        store.group_ticks(&chat, "m1").expect("ticks")
    }

    fn audience_size(store: &UiCacheStore) -> Option<u32> {
        store
            .message_audience(&ChatId::from(GROUP), "m1")
            .expect("audience")
    }

    fn listed(store: &UiCacheStore) -> Vec<RecipientReceipt> {
        store
            .message_receipts(&ChatId::from(GROUP), "m1")
            .expect("receipts")
    }

    #[test]
    fn without_a_stored_audience_receipts_are_listed_but_nothing_is_totalled() {
        let store = group_message();
        set_roster(&store, &[ALICE, BOB]);
        assert_eq!(hear(&store, ALICE, ReceiptStatus::Read), None);
        assert_eq!(hear(&store, BOB, ReceiptStatus::Read), None);
        assert_eq!(audience_size(&store), None);
        assert_eq!(listed(&store).len(), 2);
    }

    #[test]
    fn someone_who_left_before_the_first_receipt_is_still_waited_for() {
        let store = group_message();
        sent_to(&store, &[(ALICE, None), (BOB, None)]);
        set_roster(&store, &[BOB]);
        assert_eq!(
            hear(&store, BOB, ReceiptStatus::Read),
            Some(ReceiptStatus::Sent)
        );
        assert_eq!(audience_size(&store), Some(2));
        assert_eq!(
            hear(&store, ALICE, ReceiptStatus::Read),
            Some(ReceiptStatus::Read)
        );
    }

    #[test]
    fn someone_who_joins_after_the_send_is_neither_counted_nor_listed() {
        let store = group_message();
        sent_to(&store, &[(ALICE, None), (BOB, None)]);
        set_roster(&store, &[ALICE, BOB, CAROL]);
        hear(&store, ALICE, ReceiptStatus::Delivered);
        assert_eq!(
            hear(&store, CAROL, ReceiptStatus::Read),
            Some(ReceiptStatus::Sent)
        );
        assert_eq!(audience_size(&store), Some(2));
        let recipients: Vec<_> = listed(&store)
            .into_iter()
            .map(|receipt| receipt.recipient)
            .collect();
        assert_eq!(recipients, [ChatId::from(ALICE)]);
    }

    #[test]
    fn a_member_heard_under_both_addresses_counts_once() {
        let store = group_message();
        sent_to(&store, &[(ALICE_LID, Some(ALICE)), (BOB, None)]);
        hear(&store, ALICE, ReceiptStatus::Delivered);
        assert_eq!(
            hear(&store, ALICE_LID, ReceiptStatus::Read),
            Some(ReceiptStatus::Sent)
        );
        let receipts = listed(&store);
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0].recipient, ChatId::from(ALICE_LID));
        assert!(receipts[0].delivered_at.is_some() && receipts[0].read_at.is_some());
        assert_eq!(
            hear(&store, BOB, ReceiptStatus::Read),
            Some(ReceiptStatus::Read)
        );
    }

    #[test]
    fn deleting_a_message_forgets_who_it_went_to() {
        let store = group_message();
        sent_to(&store, &[(ALICE, None)]);
        store
            .delete_message(&ChatId::from(GROUP), "m1")
            .expect("delete");
        assert_eq!(audience_size(&store), None);
    }
}
