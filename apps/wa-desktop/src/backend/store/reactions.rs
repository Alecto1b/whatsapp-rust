use super::{UiCacheStore, fallback_display_name, resolve_contact_name_tx};
use crate::backend::api::Reactor;
use crate::model::{AppError, ChatId};
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::{BigInt, Integer, Text};
use std::cmp::Reverse;
use std::sync::Arc;

#[derive(QueryableByName)]
struct ReactorRow {
    #[diesel(sql_type = Text)]
    sender_jid: String,
    #[diesel(sql_type = Text)]
    emoji: String,
    #[diesel(sql_type = Integer)]
    from_me: i32,
    #[diesel(sql_type = BigInt)]
    timestamp: i64,
}

impl UiCacheStore {
    /// Everyone who reacted to a message, your own reaction first and then newest first.
    pub fn reactors(&self, chat_id: &ChatId, message_id: &str) -> Result<Vec<Reactor>, AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<ReactorRow> = sql_query(
            "SELECT sender_jid, emoji, from_me, timestamp FROM reactions
             WHERE chat_jid = ?1 AND message_id = ?2",
        )
        .bind::<Text, _>(chat_id.as_str())
        .bind::<Text, _>(message_id)
        .load(&mut conn)
        .map_err(|e| AppError::Database(format!("reactors: {e}")))?;
        let mut reactors: Vec<Reactor> = rows
            .into_iter()
            .map(|row| Reactor {
                name: resolve_contact_name_tx(&mut conn, &row.sender_jid)
                    .unwrap_or_else(|| fallback_display_name(&row.sender_jid)),
                sender_jid: Arc::from(row.sender_jid),
                emoji: row.emoji,
                from_me: row.from_me != 0,
                timestamp: row.timestamp,
            })
            .collect();
        reactors.sort_by_key(|reactor| (!reactor.from_me, Reverse(reactor.timestamp)));
        Ok(reactors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reactors_name_each_person_and_put_your_reaction_first() {
        let store = UiCacheStore::open_in_memory().expect("store");
        let chat = ChatId::new("120363000000000001@g.us");
        store
            .upsert_contact("15550100001@s.whatsapp.net", Some("Ana Test"), None, None)
            .expect("contact");
        for (sender, emoji, from_me, ts) in [
            ("15550100001@s.whatsapp.net", "👍", false, 10),
            ("15550100002@s.whatsapp.net", "❤️", false, 30),
            ("15550100009@s.whatsapp.net", "👍", true, 5),
            ("15550100003@s.whatsapp.net", "😂", false, 20),
        ] {
            store
                .upsert_reaction(&chat, "m1", sender, emoji, from_me, ts)
                .expect("reaction");
        }
        store
            .upsert_reaction(&chat, "m1", "15550100003@s.whatsapp.net", "", false, 40)
            .expect("removal");
        store
            .upsert_reaction(&chat, "m2", "15550100004@s.whatsapp.net", "🙏", false, 50)
            .expect("other message");

        let reactors = store.reactors(&chat, "m1").expect("reactors");

        let listed: Vec<(&str, &str, bool)> = reactors
            .iter()
            .map(|r| (r.sender_jid.as_ref(), r.emoji.as_str(), r.from_me))
            .collect();
        assert_eq!(
            listed,
            [
                ("15550100009@s.whatsapp.net", "👍", true),
                ("15550100002@s.whatsapp.net", "❤️", false),
                ("15550100001@s.whatsapp.net", "👍", false),
            ]
        );
        assert_eq!(reactors[2].name, "Ana Test");
        assert_eq!(
            reactors[1].name,
            fallback_display_name("15550100002@s.whatsapp.net")
        );
    }
}
