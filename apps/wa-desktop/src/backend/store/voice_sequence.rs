//! Confirm the adjacent rows using their retained payloads, not just their UI kind:
//! old cache entries and wrapper-flattened View Once audio can look like normal PTT.
use super::*;
use crate::backend::api::VoicePair;
use crate::model::AppError;
use diesel::sql_types::Binary;

#[derive(QueryableByName)]
struct VoiceRow {
    #[diesel(sql_type = Text)]
    id: String,
    #[diesel(sql_type = Text)]
    sender_jid: String,
    #[diesel(sql_type = Nullable<Text>)]
    content_json: Option<String>,
    #[diesel(sql_type = Nullable<Binary>)]
    proto: Option<Vec<u8>>,
    #[diesel(sql_type = Integer)]
    eligible: i32,
}

const PAIR_SQL: &str = "
SELECT m.id, m.sender_jid, m.content_json, p.proto,
       (m.from_me = 0 AND m.content_kind = 'media' AND c.is_locked = 0
        AND (?3 = 1 OR c.is_blocked = 0) AND COALESCE(l.view_once,0) = 0 AND l.expires_at IS NULL) AS eligible
FROM messages m JOIN chats c ON c.jid = m.chat_jid
JOIN messages anchor ON anchor.chat_jid = m.chat_jid AND anchor.id = ?2
LEFT JOIN message_limits l ON l.chat_jid = m.chat_jid AND l.id = m.id
LEFT JOIN message_payloads p ON p.chat_jid = m.chat_jid AND p.id = m.id
WHERE m.chat_jid = ?1 AND (m.timestamp,m.id) >= (anchor.timestamp,anchor.id)
ORDER BY m.timestamp,m.id LIMIT 2";

impl UiCacheStore {
    pub(crate) fn retained_voice_pair_matches(
        &self,
        pair: &VoicePair,
        files: &Path,
    ) -> Result<bool, AppError> {
        let mut conn = self.conn()?;
        let rows = sql_query(PAIR_SQL)
            .bind::<Text, _>(pair.chat.as_str())
            .bind::<Text, _>(pair.ids[0].as_ref())
            // The live bridge must separately prove blocklist membership; for
            // groups/offline mode a positive legacy chat flag remains a veto.
            .bind::<Integer, _>(i32::from(
                pair.account.is_some() && !pair.chat.is_group() && !pair.chat.is_newsletter(),
            ))
            .load::<VoiceRow>(&mut conn)
            .map_err(|e| AppError::Database(format!("check voice sequence: {e}")))?;
        Ok(rows.len() == 2
            && rows.iter().enumerate().all(|(index, row)| {
                row.sender_jid == pair.senders[index].as_ref()
                    && row.matches(&pair.chat, &pair.ids[index], &pair.paths[index], files)
            }))
    }
}

impl VoiceRow {
    fn matches(&self, chat: &ChatId, id: &str, path: &Path, files: &Path) -> bool {
        if self.eligible != 1 || self.id != id || path.parent() != Some(files) {
            return false;
        }
        let Some(proto) = self
            .proto
            .as_deref()
            .and_then(|p| waproto::codec::message_decode(p).ok())
        else {
            return false;
        };
        // Only ordinary, directly recorded PTT is eligible. Unknown wrappers fail closed.
        let Some(audio) = proto.audio_message.as_option() else {
            return false;
        };
        if proto.is_view_once() || audio.ptt != Some(true) {
            return false;
        }
        let Some(hash) = audio.file_sha256.as_deref().filter(|h| h.len() == 32) else {
            return false;
        };
        let Some(MessageContent::Media { attachment, .. }) = self
            .content_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
        else {
            return false;
        };
        let stem =
            crate::backend::media_cache::attachment_stem(chat, id, MediaKind::VoiceNote, hash);
        attachment.kind == MediaKind::VoiceNote
            && attachment.download_state == MediaDownloadState::Ready
            && attachment.file_sha256.as_deref() == Some(hash)
            && attachment.local_path.as_deref() == Some(path)
            && path.file_stem().and_then(|s| s.to_str()) == Some(stem.as_str())
            && path.symlink_metadata().is_ok_and(|m| m.is_file())
    }
}
