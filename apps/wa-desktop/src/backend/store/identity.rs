use super::{
    ContactInfoRow, IntRow, TextRow, UiCacheStore, fallback_display_name, phone_display_from_jid,
};
use crate::model::{AccountKind, AppError, ChatId, PeerIdentity, UiMessage};
use crate::phone::is_phone_number;
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::{Integer, Text};
use std::sync::Arc;

/// WhatsApp addresses chats by hidden identifier (LID) while the address book
/// is keyed by phone number, so names only resolve through `lid_numbers`.
pub(super) const IDENTITY_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS lid_numbers (lid_jid TEXT PRIMARY KEY NOT NULL, pn_jid TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS idx_lid_numbers_pn ON lid_numbers (pn_jid);
CREATE TABLE IF NOT EXISTS business_names (jid TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS business_lookups (jid TEXT PRIMARY KEY NOT NULL);
CREATE TABLE IF NOT EXISTS account_kind (is_business INTEGER NOT NULL);
";

pub(super) fn save_business_name_tx(
    conn: &mut SqliteConnection,
    jid: &str,
    name: &str,
) -> QueryResult<()> {
    sql_query(
        "INSERT INTO business_names (jid, name) VALUES (?1, ?2)
         ON CONFLICT(jid) DO UPDATE SET name = excluded.name",
    )
    .bind::<Text, _>(jid)
    .bind::<Text, _>(name)
    .execute(conn)?;
    retitle_contact_chats_tx(conn, jid)
}

#[derive(QueryableByName)]
struct TitleRow {
    #[diesel(sql_type = Text)]
    jid: String,
    #[diesel(sql_type = Text)]
    title: String,
}

pub struct Requester {
    pub jid: String,
    /// The phone-number address the server sent beside a hidden id.
    pub number: Option<String>,
    pub username: Option<String>,
}

pub(super) struct Peer {
    pub(super) identity: PeerIdentity,
    /// The name that stands as a title: saved, or else verified business.
    pub(super) name: Option<String>,
    pub(super) phone: Option<String>,
}

impl Peer {
    pub(super) fn title(&self) -> Option<&str> {
        self.name.as_deref().or(self.phone.as_deref())
    }
}

/// The phone-number contact comes first, then the row keyed by `jid` itself.
pub(super) fn contact_rows_tx(
    conn: &mut SqliteConnection,
    jid: &str,
) -> QueryResult<Vec<ContactInfoRow>> {
    sql_query(
        "SELECT full_name, first_name, push_name, about, is_blocked
         FROM contacts
         WHERE jid = ?1 OR jid = (SELECT pn_jid FROM lid_numbers WHERE lid_jid = ?1)
         ORDER BY jid = ?1",
    )
    .bind::<Text, _>(jid)
    .load(conn)
}

fn first_filled(
    rows: &[ContactInfoRow],
    pick: fn(&ContactInfoRow) -> Option<&str>,
) -> Option<String> {
    rows.iter()
        .find_map(|row| pick(row).filter(|name| !name.is_empty()))
        .map(ToOwned::to_owned)
}

fn saved_name(rows: &[ContactInfoRow]) -> Option<String> {
    first_filled(rows, |row| row.full_name.as_deref())
        .or_else(|| first_filled(rows, |row| row.first_name.as_deref()))
}

fn push_name(rows: &[ContactInfoRow]) -> Option<String> {
    first_filled(rows, |row| row.push_name.as_deref())
}

fn business_name_tx(conn: &mut SqliteConnection, jid: &str) -> QueryResult<Option<String>> {
    let row: Option<TextRow> = sql_query(
        "SELECT name AS val FROM business_names
         WHERE jid = ?1 OR jid = (SELECT pn_jid FROM lid_numbers WHERE lid_jid = ?1)
         ORDER BY jid = ?1 DESC LIMIT 1",
    )
    .bind::<Text, _>(jid)
    .get_result(conn)
    .optional()?;
    Ok(row.map(|row| row.val))
}

pub(super) fn phone_for_tx(conn: &mut SqliteConnection, jid: &str) -> QueryResult<Option<String>> {
    if let Some(phone) = phone_display_from_jid(jid) {
        return Ok(Some(phone));
    }
    let mapped: Option<TextRow> =
        sql_query("SELECT pn_jid AS val FROM lid_numbers WHERE lid_jid = ?1")
            .bind::<Text, _>(jid)
            .get_result(conn)
            .optional()?;
    Ok(mapped.and_then(|row| phone_display_from_jid(&row.val)))
}

pub(super) fn peer_tx(conn: &mut SqliteConnection, jid: &str) -> QueryResult<Peer> {
    let rows = contact_rows_tx(conn, jid)?;
    let phone = phone_for_tx(conn, jid)?;
    if let Some(name) = saved_name(&rows) {
        return Ok(Peer {
            identity: PeerIdentity::Saved,
            name: Some(name),
            phone,
        });
    }
    if let Some(name) = business_name_tx(conn, jid)? {
        return Ok(Peer {
            identity: PeerIdentity::Business,
            name: Some(name),
            phone,
        });
    }
    let push_name: Option<Arc<str>> = push_name(&rows).map(Arc::from);
    let identity = if push_name.is_some() || phone.is_some() {
        PeerIdentity::Unsaved { push_name }
    } else {
        PeerIdentity::Unresolved
    };
    Ok(Peer {
        identity,
        name: None,
        phone,
    })
}

/// How a group member is named above their messages. `heard` is the profile
/// name that came with the message, for members not in the contact table.
fn member_label_tx(conn: &mut SqliteConnection, jid: &str, heard: &str) -> QueryResult<String> {
    let peer = peer_tx(conn, jid)?;
    if let Some(name) = peer.name {
        return Ok(name);
    }
    let is_name =
        !heard.is_empty() && !is_phone_number(heard) && !heard.chars().all(|c| c.is_ascii_digit());
    let profile = peer.identity.tilde_name().or(is_name.then_some(heard));
    Ok(match (profile, peer.phone.as_deref()) {
        (Some(profile), Some(phone)) => format!("~ {profile} · {phone}"),
        (Some(profile), None) => format!("~ {profile}"),
        (None, Some(phone)) => phone.to_string(),
        (None, None) => heard.to_string(),
    })
}

pub(super) fn label_group_sender_tx(
    conn: &mut SqliteConnection,
    message: UiMessage,
) -> QueryResult<UiMessage> {
    if message.from_me || !message.chat_id.is_group() {
        return Ok(message);
    }
    let label = member_label_tx(conn, &message.sender_jid, &message.sender_name)?;
    Ok(UiMessage {
        sender_name: Arc::from(label),
        ..message
    })
}

/// Any human name for `jid`, for places that name a person rather than a chat.
pub(super) fn resolve_contact_name_tx(conn: &mut SqliteConnection, jid: &str) -> Option<String> {
    let rows = contact_rows_tx(conn, jid).ok()?;
    saved_name(&rows)
        .or_else(|| business_name_tx(conn, jid).ok().flatten())
        .or_else(|| push_name(&rows))
}

/// A saved or business name always wins. A phone number only replaces a
/// placeholder or the profile name, never a name that arrived with history.
fn retitle_tx(conn: &mut SqliteConnection, chat: &TitleRow) -> QueryResult<()> {
    let peer = peer_tx(conn, &chat.jid)?;
    let is_profile_name = matches!(
        &peer.identity,
        PeerIdentity::Unsaved { push_name: Some(name) } if name.as_ref() == chat.title
    );
    let is_placeholder = is_profile_name
        || is_phone_number(&chat.title)
        || chat.title.is_empty()
        || chat.title == chat.jid
        || chat.title == fallback_display_name(&chat.jid);
    let title = match peer.name {
        Some(name) => Some(name),
        None if is_placeholder => peer.phone,
        None => None,
    };
    let Some(title) = title.filter(|title| *title != chat.title) else {
        return Ok(());
    };
    sql_query("UPDATE chats SET title = ?2 WHERE jid = ?1")
        .bind::<Text, _>(&chat.jid)
        .bind::<Text, _>(title)
        .execute(conn)?;
    Ok(())
}

pub(super) fn retitle_all_tx(conn: &mut SqliteConnection) -> QueryResult<()> {
    let chats: Vec<TitleRow> =
        sql_query("SELECT jid, title FROM chats WHERE is_group = 0").load(conn)?;
    chats.iter().try_for_each(|chat| retitle_tx(conn, chat))
}

fn chats_of_contact_tx(conn: &mut SqliteConnection, jid: &str) -> QueryResult<Vec<String>> {
    let lids: Vec<TextRow> =
        sql_query("SELECT lid_jid AS val FROM lid_numbers WHERE pn_jid = ?1 ORDER BY lid_jid")
            .bind::<Text, _>(jid)
            .load(conn)?;
    Ok(std::iter::once(jid.to_string())
        .chain(lids.into_iter().map(|row| row.val))
        .collect())
}

pub(super) fn retitle_contact_chats_tx(conn: &mut SqliteConnection, jid: &str) -> QueryResult<()> {
    chats_of_contact_tx(conn, jid)?
        .iter()
        .try_for_each(|chat_jid| {
            let chat: Option<TitleRow> =
                sql_query("SELECT jid, title FROM chats WHERE jid = ?1 AND is_group = 0")
                    .bind::<Text, _>(chat_jid)
                    .get_result(conn)
                    .optional()?;
            chat.map_or(Ok(()), |chat| retitle_tx(conn, &chat))
        })
}

fn phone_jid_tx(conn: &mut SqliteConnection, jid: &str) -> QueryResult<Option<String>> {
    if phone_display_from_jid(jid).is_some() {
        return Ok(Some(jid.to_string()));
    }
    let mapped: Option<TextRow> =
        sql_query("SELECT pn_jid AS val FROM lid_numbers WHERE lid_jid = ?1")
            .bind::<Text, _>(jid)
            .get_result(conn)
            .optional()?;
    Ok(mapped.map(|row| row.val))
}

/// The address to open for a phone contact: an existing phone-number chat, or
/// the hidden identifier its messages arrive under.
pub(super) fn chat_for_contact_tx(conn: &mut SqliteConnection, pn: &str) -> QueryResult<String> {
    let existing: Option<TextRow> = sql_query("SELECT jid AS val FROM chats WHERE jid = ?1")
        .bind::<Text, _>(pn)
        .get_result(conn)
        .optional()?;
    if existing.is_some() {
        return Ok(pn.to_string());
    }
    let hidden: Option<TextRow> = sql_query(
        "SELECT lid_jid AS val FROM lid_numbers WHERE pn_jid = ?1 ORDER BY lid_jid LIMIT 1",
    )
    .bind::<Text, _>(pn)
    .get_result(conn)
    .optional()?;
    Ok(hidden.map_or_else(|| pn.to_string(), |row| row.val))
}

/// Drops the saved name but keeps the profile name, so the chat shows
/// `number` and `~Name` again.
pub(super) fn forget_saved_name_tx(conn: &mut SqliteConnection, pn: &str) -> QueryResult<()> {
    sql_query("UPDATE contacts SET full_name = NULL, first_name = NULL WHERE jid = ?1")
        .bind::<Text, _>(pn)
        .execute(conn)?;
    chats_of_contact_tx(conn, pn)?.iter().try_for_each(|chat| {
        sql_query("UPDATE chats SET title = '' WHERE jid = ?1 AND is_group = 0")
            .bind::<Text, _>(chat)
            .execute(conn)
            .map(drop)
    })?;
    retitle_contact_chats_tx(conn, pn)
}

impl UiCacheStore {
    pub fn phone_jid_of(&self, jid: &str) -> Result<Option<String>, AppError> {
        let mut conn = self.conn()?;
        phone_jid_tx(&mut conn, jid).map_err(|e| AppError::Database(format!("phone_jid_of: {e}")))
    }

    /// Each person as a list names them: the saved or business name, else the number,
    /// with the profile name of someone who has neither.
    /// Who asked to join, as `(name, push name)`, keeping the numbers that came with
    /// hidden ids. A hidden id is never shown as if it were a number.
    pub fn name_requesters(
        &self,
        requesters: &[Requester],
    ) -> Result<Vec<(String, Option<String>)>, AppError> {
        let numbers: Vec<(String, String)> = requesters
            .iter()
            .filter_map(|requester| Some((requester.jid.clone(), requester.number.clone()?)))
            .collect();
        if !numbers.is_empty() {
            self.save_lid_numbers(&numbers)?;
        }
        let mut conn = self.conn()?;
        requesters
            .iter()
            .map(|requester| {
                let jid = &requester.jid;
                let peer = peer_tx(&mut conn, jid)?;
                let push_name = peer.identity.tilde_name().map(str::to_string);
                let name = peer
                    .name
                    .or(peer.phone)
                    .or_else(|| requester.username.as_ref().map(|name| format!("@{name}")))
                    .unwrap_or_else(|| "Unknown user".to_string());
                Ok((name, push_name))
            })
            .collect::<QueryResult<Vec<_>>>()
            .map_err(|e| AppError::Database(format!("name_requesters: {e}")))
    }

    pub fn label_group_sender(&self, message: UiMessage) -> Result<UiMessage, AppError> {
        let mut conn = self.conn()?;
        label_group_sender_tx(&mut conn, message)
            .map_err(|e| AppError::Database(format!("label_group_sender: {e}")))
    }

    /// Takes `(jid, verified_name)` pairs and renames the chats they identify.
    pub fn save_business_names(&self, names: &[(String, String)]) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            names
                .iter()
                .try_for_each(|(jid, name)| save_business_name_tx(conn, jid, name))
        })
        .map_err(|e| AppError::Database(format!("save_business_names: {e}")))
    }

    /// `None` until WhatsApp has said whether the linked number is a Business account.
    pub fn account_kind(&self) -> Result<Option<AccountKind>, AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<IntRow> = sql_query("SELECT is_business AS val FROM account_kind LIMIT 1")
            .load(&mut conn)
            .map_err(|e| AppError::Database(format!("account_kind: {e}")))?;
        Ok(rows
            .first()
            .map(|row| AccountKind::from_is_business(row.val != 0)))
    }

    pub fn save_account_kind(&self, kind: AccountKind) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            sql_query("DELETE FROM account_kind").execute(conn)?;
            sql_query("INSERT INTO account_kind (is_business) VALUES (?1)")
                .bind::<Integer, _>(i32::from(kind == AccountKind::Business))
                .execute(conn)
                .map(drop)
        })
        .map_err(|e| AppError::Database(format!("save_account_kind: {e}")))
    }

    /// One-to-one chats without a saved name that WhatsApp was never asked about.
    pub fn chats_to_look_up(&self) -> Result<Vec<String>, AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<TextRow> = sql_query(
            "SELECT jid AS val FROM chats
             WHERE (jid LIKE '%@lid' OR jid LIKE '%@s.whatsapp.net')
               AND jid NOT IN (SELECT jid FROM business_lookups)
             ORDER BY jid",
        )
        .load(&mut conn)
        .map_err(|e| AppError::Database(format!("chats_to_look_up: {e}")))?;
        rows.into_iter()
            .filter_map(|row| match peer_tx(&mut conn, &row.val) {
                Ok(peer) if peer.identity == PeerIdentity::Saved => None,
                Ok(_) => Some(Ok(row.val)),
                Err(e) => Some(Err(AppError::Database(format!("chats_to_look_up: {e}")))),
            })
            .collect()
    }

    pub fn mark_looked_up(&self, jids: &[String]) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            jids.iter().try_for_each(|jid| {
                sql_query("INSERT OR IGNORE INTO business_lookups (jid) VALUES (?1)")
                    .bind::<Text, _>(jid)
                    .execute(conn)
                    .map(drop)
            })
        })
        .map_err(|e| AppError::Database(format!("mark_looked_up: {e}")))
    }

    /// Every address the chat of a contact can be filed under.
    pub fn chats_of_contact(&self, jid: &str) -> Result<Vec<String>, AppError> {
        let mut conn = self.conn()?;
        chats_of_contact_tx(&mut conn, jid)
            .map_err(|e| AppError::Database(format!("chats_of_contact: {e}")))
    }

    pub fn unmapped_lid_jids(&self) -> Result<Vec<String>, AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<TextRow> = sql_query(
            "SELECT jid AS val FROM (
                 SELECT jid FROM chats
                 UNION SELECT sender_jid FROM messages
                 UNION SELECT participant_jid FROM group_participants
             )
             WHERE jid LIKE '%@lid' AND jid NOT IN (SELECT lid_jid FROM lid_numbers)
             ORDER BY jid",
        )
        .load(&mut conn)
        .map_err(|e| AppError::Database(format!("unmapped_lid_jids: {e}")))?;
        Ok(rows.into_iter().map(|row| row.val).collect())
    }

    /// Takes `(lid_jid, pn_jid)` pairs and renames the chats they identify.
    pub fn save_lid_numbers(&self, pairs: &[(String, String)]) -> Result<(), AppError> {
        let mut conn = self.conn()?;
        conn.immediate_transaction::<_, diesel::result::Error, _>(|conn| {
            pairs.iter().try_for_each(|(lid, pn)| {
                sql_query(
                    "INSERT INTO lid_numbers (lid_jid, pn_jid) VALUES (?1, ?2)
                     ON CONFLICT(lid_jid) DO UPDATE SET pn_jid = excluded.pn_jid",
                )
                .bind::<Text, _>(lid)
                .bind::<Text, _>(pn)
                .execute(conn)
                .map(drop)
            })?;
            retitle_all_tx(conn)
        })
        .map_err(|e| AppError::Database(format!("save_lid_numbers: {e}")))
    }

    /// See [`chat_for_contact_tx`].
    pub fn chat_for_number(&self, pn: &str) -> Result<ChatId, AppError> {
        let mut conn = self.conn()?;
        chat_for_contact_tx(&mut conn, pn)
            .map(ChatId::new)
            .map_err(|e| AppError::Database(format!("chat_for_number: {e}")))
    }

    /// For each person with a one-to-one chat, their other address and that chat, preferring
    /// the phone number chat when both exist as `chat_for_contact_tx` does.
    pub fn person_chats(&self) -> Result<Vec<(String, ChatId)>, AppError> {
        let mut conn = self.conn()?;
        let rows: Vec<PersonChatRow> = sql_query(
            "SELECT l.pn_jid AS alias, l.lid_jid AS chat FROM lid_numbers l
               JOIN chats c ON c.jid = l.lid_jid AND c.is_group = 0
              WHERE NOT EXISTS (SELECT 1 FROM chats p WHERE p.jid = l.pn_jid)
             UNION ALL
             SELECT l.lid_jid AS alias, l.pn_jid AS chat FROM lid_numbers l
               JOIN chats c ON c.jid = l.pn_jid AND c.is_group = 0",
        )
        .load(&mut conn)
        .map_err(|e| AppError::Database(format!("person_chats: {e}")))?;
        Ok(rows
            .into_iter()
            .map(|row| (row.alias, ChatId::new(row.chat)))
            .collect())
    }
}

#[derive(QueryableByName)]
struct PersonChatRow {
    #[diesel(sql_type = Text)]
    alias: String,
    #[diesel(sql_type = Text)]
    chat: String,
}

#[cfg(test)]
mod tests {
    use crate::backend::store::{Requester, UiCacheStore, phone_display_from_jid};
    use crate::model::{
        AccountKind, ChatFilter, ChatId, MessageContent, PeerIdentity, ReceiptStatus, UiMessage,
    };
    use std::sync::Arc;
    use wacore::proto_helpers::MessageBuilderExt;
    use waproto::protobuf::MessageField;
    use waproto::whatsapp as wa;

    const LID: &str = "100000000000001@lid";
    const PN: &str = "15550100201@s.whatsapp.net";
    const GROUP: &str = "120363000000000001@g.us";

    fn message(chat: &str, sender_name: &str, from_me: bool) -> UiMessage {
        UiMessage {
            id: Arc::from("m-1"),
            chat_id: ChatId::new(chat),
            sender_jid: Arc::from(chat),
            sender_name: Arc::from(sender_name),
            sender_color_idx: 0,
            from_me,
            timestamp: 100,
            content: MessageContent::Text("hello".to_string()),
            receipt: ReceiptStatus::Delivered,
            is_edited: false,
            is_starred: false,
            is_forwarded: false,
            quoted: None,
            reactions: Vec::new(),
        }
    }

    fn store_with_chat(chat: &str, sender_name: &str, from_me: bool) -> UiCacheStore {
        let store = UiCacheStore::open_in_memory().expect("store");
        store
            .upsert_message(&message(chat, sender_name, from_me), false)
            .expect("message");
        store
    }

    fn summary(store: &UiCacheStore, chat: &str) -> (String, PeerIdentity) {
        let summary = store
            .get_chat_summary(&ChatId::new(chat))
            .expect("summary")
            .expect("chat");
        (summary.title.to_string(), summary.identity)
    }

    fn title(store: &UiCacheStore, chat: &str) -> String {
        summary(store, chat).0
    }

    fn subtitle(store: &UiCacheStore, chat: &str) -> String {
        store
            .load_chat_details(&ChatId::new(chat))
            .expect("details")
            .expect("chat")
            .subtitle
    }

    fn number() -> String {
        phone_display_from_jid(PN).expect("number")
    }

    fn map(store: &UiCacheStore) {
        store
            .save_lid_numbers(&[(LID.to_string(), PN.to_string())])
            .expect("mapping");
    }

    fn save_name(store: &UiCacheStore, full: Option<&str>, push: Option<&str>) {
        store.upsert_contact(PN, full, None, push).expect("contact");
    }

    #[test]
    fn people_are_listed_by_saved_name_else_number_with_the_profile_name() {
        let store = UiCacheStore::open_in_memory().expect("store");
        let lids = [requester(None, None)];
        map(&store);
        save_name(&store, None, Some("Ally"));
        assert_eq!(
            store.name_requesters(&lids).expect("names"),
            [(number(), Some("Ally".to_string()))]
        );

        save_name(&store, Some("Alice Example"), Some("Ally"));
        assert_eq!(
            store.name_requesters(&lids).expect("names"),
            [("Alice Example".to_string(), None)]
        );
    }

    #[test]
    fn a_hidden_id_is_never_listed_as_a_number() {
        let named = |number: Option<&str>, username: Option<&str>| {
            let store = UiCacheStore::open_in_memory().expect("store");
            let mut names = store
                .name_requesters(&[requester(number, username)])
                .expect("names");
            names.remove(0).0
        };

        assert_eq!(named(None, None), "Unknown user");
        assert_eq!(named(None, Some("alice.example")), "@alice.example");
        assert_eq!(named(Some(PN), Some("alice.example")), number());
    }

    fn requester(number: Option<&str>, username: Option<&str>) -> Requester {
        Requester {
            jid: LID.to_string(),
            number: number.map(str::to_string),
            username: username.map(str::to_string),
        }
    }

    #[test]
    fn lid_chat_takes_the_name_and_number_of_its_phone_contact() {
        let store = store_with_chat(LID, "", true);
        save_name(&store, Some("Alice Example"), None);
        assert_eq!(subtitle(&store, LID), "");
        assert_eq!(store.unmapped_lid_jids().expect("unmapped"), [LID]);

        map(&store);

        assert_eq!(
            summary(&store, LID),
            ("Alice Example".to_string(), PeerIdentity::Saved)
        );
        assert_eq!(subtitle(&store, LID), number());
        assert!(store.unmapped_lid_jids().expect("unmapped").is_empty());
    }

    #[test]
    fn contact_saved_after_the_mapping_renames_the_lid_chat() {
        let store = store_with_chat(LID, "", true);
        map(&store);
        assert_eq!(title(&store, LID), number());

        save_name(&store, Some("Alice Example"), None);

        assert_eq!(title(&store, LID), "Alice Example");
        assert_eq!(store.chats_of_contact(PN).expect("chats"), [PN, LID]);
    }

    #[test]
    fn unsaved_contact_is_titled_by_number_with_the_profile_name_aside() {
        let store = store_with_chat(LID, "Ally", false);
        store
            .upsert_contact(LID, None, None, Some("Ally"))
            .expect("contact");

        map(&store);

        let tilde = PeerIdentity::Unsaved {
            push_name: Some(Arc::from("Ally")),
        };
        assert_eq!(summary(&store, LID), (number(), tilde));
    }

    #[test]
    fn a_name_that_is_not_the_profile_name_is_kept_over_the_number() {
        let store = store_with_chat(LID, "From History", false);

        map(&store);

        assert_eq!(title(&store, LID), "From History");
    }

    // libphonenumber INTERNATIONAL format for Indonesia, checked 2026-12-04.
    #[test]
    fn numbers_are_grouped_the_way_their_country_writes_them() {
        assert_eq!(
            phone_display_from_jid("6281234567890@s.whatsapp.net"),
            Some("+62 812-3456-7890".to_string())
        );
    }

    #[test]
    fn an_ungrouped_number_title_is_regrouped() {
        const ID_LID: &str = "100000000000002@lid";
        const ID_PN: &str = "6281234567890@s.whatsapp.net";
        let store = store_with_chat(ID_LID, "+6281234567890", false);

        store
            .save_lid_numbers(&[(ID_LID.to_string(), ID_PN.to_string())])
            .expect("mapping");

        assert_eq!(title(&store, ID_LID), "+62 812-3456-7890");
    }

    #[test]
    fn a_lid_chat_is_found_by_typing_its_number() {
        let store = store_with_chat(LID, "", true);
        save_name(&store, Some("Alice Example"), None);
        map(&store);

        let page = store
            .query_chats(ChatFilter::All, "15550100201", false, 10, 0)
            .expect("search");

        assert_eq!(page.chats.len(), 1);
    }

    #[test]
    fn the_account_kind_is_unknown_until_learned_and_survives_a_restart() {
        let path = crate::backend::test_support::temp_dir("account_kind").join("ui_cache.db");
        let store = UiCacheStore::open(&path).expect("store");
        assert_eq!(store.account_kind().expect("read"), None);

        store
            .save_account_kind(AccountKind::Business)
            .expect("save");
        drop(store);

        let reopened = UiCacheStore::open(&path).expect("reopen");
        assert_eq!(
            reopened.account_kind().expect("read"),
            Some(AccountKind::Business)
        );
        reopened
            .save_account_kind(AccountKind::Consumer)
            .expect("save");
        assert_eq!(
            reopened.account_kind().expect("read"),
            Some(AccountKind::Consumer)
        );
        reopened.wipe_account_data().expect("wipe");
        assert_eq!(reopened.account_kind().expect("read"), None);
    }

    fn business(store: &UiCacheStore, jid: &str, name: &str) {
        store
            .save_business_names(&[(jid.to_string(), name.to_string())])
            .expect("business name");
    }

    #[test]
    fn verified_business_name_titles_an_unsaved_chat() {
        let store = store_with_chat(LID, "", true);
        map(&store);

        business(&store, PN, "Example Bank");

        assert_eq!(
            summary(&store, LID),
            ("Example Bank".to_string(), PeerIdentity::Business)
        );
    }

    #[test]
    fn saved_name_wins_over_the_business_name() {
        let store = store_with_chat(PN, "", true);
        save_name(&store, Some("My Bank"), None);

        business(&store, PN, "Example Bank");

        assert_eq!(title(&store, PN), "My Bank");
    }

    #[test]
    fn history_carries_the_verified_business_name() {
        let store = UiCacheStore::open_in_memory().expect("store");
        let mut key = wa::MessageKey::default();
        key.id = Some("h-1".to_string());
        let mut info = wa::WebMessageInfo::default();
        info.key = MessageField::some(key);
        info.verified_biz_name = Some("Example Bank".to_string());
        info.message = MessageField::some(wa::Message::text("welcome"));
        let mut entry = wa::HistorySyncMsg::default();
        entry.message = MessageField::some(info);
        let mut conversation = wa::Conversation::default();
        conversation.id = PN.to_string();
        conversation.messages = vec![entry];

        store
            .ingest_single_conversation(
                &conversation,
                None,
                crate::backend::store::HistoryScope::Snapshot,
            )
            .expect("ingest");

        assert_eq!(title(&store, PN), "Example Bank");
    }

    #[test]
    fn each_unsaved_chat_is_looked_up_only_once() {
        let store = store_with_chat(LID, "", true);
        assert_eq!(store.chats_to_look_up().expect("pending"), [LID]);

        store.mark_looked_up(&[LID.to_string()]).expect("mark");

        assert!(store.chats_to_look_up().expect("pending").is_empty());
    }

    #[test]
    fn saved_contacts_are_never_looked_up() {
        let store = store_with_chat(PN, "", true);
        save_name(&store, Some("Alice Example"), None);

        assert!(store.chats_to_look_up().expect("pending").is_empty());
    }

    fn group_sender_name(store: &UiCacheStore) -> String {
        let (messages, _) = store
            .query_messages(&ChatId::new(GROUP), None, 10)
            .expect("messages");
        messages[0].sender_name.to_string()
    }

    fn store_with_group_message() -> UiCacheStore {
        let store = UiCacheStore::open_in_memory().expect("store");
        let incoming = UiMessage {
            sender_jid: Arc::from(PN),
            ..message(GROUP, "Ally", false)
        };
        store.upsert_message(&incoming, false).expect("message");
        store
    }

    #[test]
    fn unsaved_group_member_is_named_with_a_tilde_and_number() {
        let store = store_with_group_message();

        assert_eq!(group_sender_name(&store), format!("~ Ally · {}", number()));
    }

    #[test]
    fn saved_group_member_is_named_as_saved() {
        let store = store_with_group_message();

        save_name(&store, Some("Alice Example"), None);

        assert_eq!(group_sender_name(&store), "Alice Example");
    }

    #[test]
    fn a_person_resolves_to_the_chat_they_have_under_either_address() {
        let by_hidden_id = store_with_chat(LID, "", true);
        map(&by_hidden_id);
        assert_eq!(
            by_hidden_id.person_chats().expect("pairs"),
            vec![(PN.to_string(), ChatId::new(LID))]
        );

        let by_number = store_with_chat(PN, "", true);
        map(&by_number);
        assert_eq!(
            by_number.person_chats().expect("pairs"),
            vec![(LID.to_string(), ChatId::new(PN))]
        );

        by_number
            .upsert_message(&message(LID, "", true), false)
            .expect("second chat");
        assert_eq!(
            by_number.person_chats().expect("pairs"),
            vec![(LID.to_string(), ChatId::new(PN))],
            "with both chats present the number chat wins, as chat_for_number picks it"
        );
    }

    #[test]
    fn contact_of_a_lid_chat_opens_that_chat_instead_of_a_second_one() {
        let store = store_with_chat(LID, "", true);
        save_name(&store, Some("Alice Example"), None);
        map(&store);

        let contacts = store.contacts().expect("contacts");

        assert_eq!(contacts[0].jid, ChatId::new(LID));
        assert_eq!(
            store.phone_jid_of(LID).expect("phone"),
            Some(PN.to_string())
        );
    }

    #[test]
    fn removing_a_contact_turns_its_chat_back_into_a_number() {
        let store = store_with_chat(LID, "", true);
        save_name(&store, Some("Alice Example"), Some("Ally"));
        map(&store);

        store.remove_contact(PN).expect("remove");

        let tilde = PeerIdentity::Unsaved {
            push_name: Some(Arc::from("Ally")),
        };
        assert_eq!(summary(&store, LID), (number(), tilde));
    }

    #[test]
    fn push_name_never_overrides_a_saved_name() {
        let store = store_with_chat(PN, "", true);
        save_name(&store, Some("Alice Example"), None);

        save_name(&store, None, Some("Ally"));

        assert_eq!(title(&store, PN), "Alice Example");
    }
}
