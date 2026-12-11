use super::UiCacheStore;
use crate::backend::api::ParticipantLabels;
use crate::model::{AppError, ChatId};
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::{BigInt, Text};
use std::collections::HashMap;
use std::sync::Arc;

/// Group metadata carries no member tags, so they are kept as they are heard. A removed
/// one stays as an empty label, so that older history cannot bring it back.
pub(super) const MEMBER_LABEL_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS group_member_labels (
    group_jid TEXT NOT NULL,
    participant_jid TEXT NOT NULL,
    label TEXT NOT NULL,
    labelled_at INTEGER NOT NULL,
    PRIMARY KEY (group_jid, participant_jid)
);
";

#[derive(QueryableByName)]
struct LabelRow {
    #[diesel(sql_type = Text)]
    participant_jid: String,
    #[diesel(sql_type = Text)]
    label: String,
}

/// The newest tag wins, whatever order live messages and history arrive in.
pub(super) fn save_member_label_tx(
    conn: &mut SqliteConnection,
    group: &str,
    member: &str,
    label: &str,
    labelled_at: i64,
) -> QueryResult<()> {
    sql_query(
        "INSERT INTO group_member_labels (group_jid, participant_jid, label, labelled_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(group_jid, participant_jid) DO UPDATE SET
            label = excluded.label,
            labelled_at = excluded.labelled_at
         WHERE excluded.labelled_at >= group_member_labels.labelled_at",
    )
    .bind::<Text, _>(group)
    .bind::<Text, _>(member)
    .bind::<Text, _>(label)
    .bind::<BigInt, _>(labelled_at)
    .execute(conn)
    .map(|_| ())
}

impl UiCacheStore {
    pub fn save_member_label(
        &self,
        group: &ChatId,
        member: &str,
        label: &str,
        labelled_at: i64,
    ) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        save_member_label_tx(&mut conn, group.as_str(), member, label, labelled_at)
            .map_err(|e| AppError::Database(format!("save_member_label: {e}")))
    }

    /// This account's own edit, just accepted by the server. It is stamped after whatever
    /// is kept for them, since a tag from another device may run ahead of this clock.
    pub fn save_own_member_label(
        &self,
        group: &ChatId,
        member: &str,
        label: &str,
        now: i64,
    ) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        sql_query(
            "INSERT INTO group_member_labels (group_jid, participant_jid, label, labelled_at)
             VALUES (?1, ?2, ?3, MAX(?4, COALESCE((
                SELECT MAX(labelled_at) + 1 FROM group_member_labels
                WHERE group_jid = ?1 AND (
                    participant_jid = ?2
                    OR participant_jid IN (SELECT pn_jid FROM lid_numbers WHERE lid_jid = ?2)
                    OR participant_jid IN (SELECT lid_jid FROM lid_numbers WHERE pn_jid = ?2))
             ), ?4)))
             ON CONFLICT(group_jid, participant_jid) DO UPDATE SET
                label = excluded.label,
                labelled_at = excluded.labelled_at",
        )
        .bind::<Text, _>(group.as_str())
        .bind::<Text, _>(member)
        .bind::<Text, _>(label)
        .bind::<BigInt, _>(now)
        .execute(&mut conn)
        .map(|_| ())
        .map_err(|e| AppError::Database(format!("save_own_member_label: {e}")))
    }

    /// The tags of the current participants, by the address the member list uses. A tag
    /// heard under a member's other address still counts.
    pub fn member_labels(&self, group: &ChatId) -> Result<ParticipantLabels, AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<LabelRow> = sql_query(
            "SELECT p.participant_jid, l.label
             FROM group_participants p
             JOIN group_member_labels l ON l.group_jid = p.group_jid AND (
                l.participant_jid = p.participant_jid
                OR l.participant_jid IN
                    (SELECT pn_jid FROM lid_numbers WHERE lid_jid = p.participant_jid)
                OR l.participant_jid IN
                    (SELECT lid_jid FROM lid_numbers WHERE pn_jid = p.participant_jid))
             WHERE p.group_jid = ?1
             ORDER BY l.labelled_at",
        )
        .bind::<Text, _>(group.as_str())
        .load(&mut conn)
        .map_err(|e| AppError::Database(format!("member_labels: {e}")))?;
        let newest: HashMap<String, String> = rows
            .into_iter()
            .map(|row| (row.participant_jid, row.label))
            .collect();
        Ok(newest
            .into_iter()
            .filter(|(_, label)| !label.is_empty())
            .map(|(member, label)| (Arc::from(member), Arc::from(label)))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use waproto::protobuf::MessageField;
    use waproto::whatsapp as wa;

    const GROUP: &str = "120363000000000001@g.us";
    const LID: &str = "100000000000001@lid";
    const PN: &str = "15550100001@s.whatsapp.net";

    fn store_with_member(member: &str) -> UiCacheStore {
        let store = UiCacheStore::open_in_memory().expect("store");
        let mut member_label = wa::MemberLabel::default();
        member_label.label = Some("Treasurer".to_string());
        member_label.label_timestamp = Some(100);
        let mut participant = wa::GroupParticipant::default();
        participant.user_jid = member.to_string();
        participant.member_label = MessageField::some(member_label);
        let mut conversation = wa::Conversation::default();
        conversation.id = GROUP.to_string();
        conversation.participant.push(participant);
        store
            .ingest_single_conversation(&conversation, None, super::super::HistoryScope::Snapshot)
            .expect("history");
        store
    }

    fn labels(store: &UiCacheStore) -> Vec<(Arc<str>, Arc<str>)> {
        store.member_labels(&ChatId::new(GROUP)).expect("labels")
    }

    fn tagged(member: &str, label: &str) -> Vec<(Arc<str>, Arc<str>)> {
        vec![(Arc::from(member), Arc::from(label))]
    }

    #[test]
    fn history_brings_tags_and_only_newer_ones_replace_them() {
        let store = store_with_member(LID);
        let group = ChatId::new(GROUP);
        assert_eq!(labels(&store), tagged(LID, "Treasurer"));

        store
            .save_member_label(&group, LID, "Chair", 200)
            .expect("newer");
        store
            .save_member_label(&group, LID, "Old tag", 150)
            .expect("older");
        assert_eq!(labels(&store), tagged(LID, "Chair"));

        store
            .save_member_label(&group, LID, "", 300)
            .expect("removed");
        store
            .save_member_label(&group, LID, "Chair", 200)
            .expect("late");
        assert!(labels(&store).is_empty());
    }

    #[test]
    fn your_own_edit_replaces_a_tag_stamped_ahead_of_this_clock() {
        let store = store_with_member(LID);
        let group = ChatId::new(GROUP);
        store
            .save_own_member_label(&group, LID, "Chair", 50)
            .expect("clock behind");
        assert_eq!(labels(&store), tagged(LID, "Chair"));

        store
            .save_lid_numbers(&[(LID.to_string(), PN.to_string())])
            .expect("mapping");
        store
            .save_member_label(&group, PN, "From the phone", 500)
            .expect("by number");
        store
            .save_own_member_label(&group, LID, "", 60)
            .expect("removed here");
        assert!(labels(&store).is_empty());
    }

    #[test]
    fn a_tag_heard_by_number_shows_on_the_hidden_id_member() {
        let store = store_with_member(LID);
        store
            .save_lid_numbers(&[(LID.to_string(), PN.to_string())])
            .expect("mapping");
        store
            .save_member_label(&ChatId::new(GROUP), PN, "Chair", 200)
            .expect("by number");

        assert_eq!(labels(&store), tagged(LID, "Chair"));
    }
}
