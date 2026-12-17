use super::{UiCacheStore, identity, refresh_chat_last_message_tx};
use crate::model::{AppError, ChatId};
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::{Integer, Text};
use wacore_binary::{Jid, JidExt};

#[derive(QueryableByName)]
struct CachedAuthor {
    #[diesel(sql_type = Text)]
    sender_jid: String,
    #[diesel(sql_type = Integer)]
    from_me: i32,
}

fn same_author(conn: &mut SqliteConnection, expected: &Jid, stored: &str) -> QueryResult<bool> {
    let Ok(stored) = stored.parse::<Jid>() else {
        return Ok(false);
    };
    let expected = expected.to_non_ad_string();
    let stored = stored.to_non_ad_string();
    if expected == stored {
        return Ok(true);
    }
    let expected_phone = identity::phone_jid_tx(conn, &expected)?;
    let stored_phone = identity::phone_jid_tx(conn, &stored)?;
    Ok(expected_phone
        .as_ref()
        .is_some_and(|phone| Some(phone) == stored_phone.as_ref()))
}

impl UiCacheStore {
    pub(crate) fn delete_linked_message(
        &self,
        chat: &Jid,
        message_id: &str,
        from_me: bool,
        participant: Option<&Jid>,
    ) -> Result<Vec<ChatId>, AppError> {
        if chat.is_group() && !from_me && participant.is_none() {
            return Ok(Vec::new());
        }
        let named = chat.to_non_ad_string();
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            // Resolve aliases in the same transaction that checks and removes each row.
            let mut addresses = match identity::phone_jid_tx(conn, &named)? {
                Some(phone) if !chat.is_group() => identity::chats_of_contact_tx(conn, &phone)?,
                _ => Vec::new(),
            };
            if !addresses.contains(&named) {
                addresses.push(named);
            }
            let mut removed = Vec::new();
            for address in addresses {
                let author: Option<CachedAuthor> = sql_query(
                    "SELECT sender_jid, from_me FROM messages WHERE chat_jid = ?1 AND id = ?2",
                )
                .bind::<Text, _>(&address)
                .bind::<Text, _>(message_id)
                .get_result(conn)
                .optional()?;
                let Some(author) = author else {
                    continue;
                };
                if author.from_me != i32::from(from_me) {
                    continue;
                }
                if let Some(participant) = participant
                    && !same_author(conn, participant, &author.sender_jid)?
                {
                    continue;
                }
                let affected = sql_query("DELETE FROM messages WHERE chat_jid = ?1 AND id = ?2")
                    .bind::<Text, _>(&address)
                    .bind::<Text, _>(message_id)
                    .execute(conn)?;
                if affected == 0 {
                    continue;
                }
                sql_query("DELETE FROM reactions WHERE chat_jid = ?1 AND message_id = ?2")
                    .bind::<Text, _>(&address)
                    .bind::<Text, _>(message_id)
                    .execute(conn)?;
                refresh_chat_last_message_tx(conn, &address)?;
                removed.push(ChatId::new(address));
            }
            Ok(removed)
        })
        .map_err(|err| AppError::Database(format!("delete_linked_message: {err}")))
    }
}
