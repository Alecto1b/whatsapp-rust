use crate::model::{
    ACTIVE_MESSAGE_WINDOW_LIMIT, ChatId, ClearScope, MediaDownloadState, MessageContent,
    ReactionSummary, ReceiptStatus, UiMessage,
};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

pub const fn receipt_rank(status: ReceiptStatus) -> u8 {
    match status {
        ReceiptStatus::Failed => 0,
        ReceiptStatus::Pending => 1,
        ReceiptStatus::Sent => 2,
        ReceiptStatus::Delivered => 3,
        ReceiptStatus::Read => 4,
        ReceiptStatus::Played => 5,
    }
}

pub const fn upgrade_receipt(current: ReceiptStatus, incoming: ReceiptStatus) -> ReceiptStatus {
    match (current, incoming) {
        (ReceiptStatus::Pending, ReceiptStatus::Failed) => ReceiptStatus::Failed,
        (ReceiptStatus::Failed, ReceiptStatus::Failed) => ReceiptStatus::Failed,
        (ReceiptStatus::Failed, next)
            if receipt_rank(next) >= receipt_rank(ReceiptStatus::Sent) =>
        {
            next
        }
        (cur, next) if receipt_rank(next) > receipt_rank(cur) => next,
        (cur, _) => cur,
    }
}

#[derive(Debug, Clone)]
pub struct ChatWindow {
    chat_id: Option<ChatId>,
    messages: Vec<UiMessage>,
    has_more_local: bool,
    loading_older: bool,
    has_newer: bool,
    limit: usize,
}

impl Default for ChatWindow {
    fn default() -> Self {
        Self::new(ACTIVE_MESSAGE_WINDOW_LIMIT)
    }
}

impl ChatWindow {
    pub fn new(limit: usize) -> Self {
        Self {
            chat_id: None,
            messages: Vec::new(),
            has_more_local: false,
            loading_older: false,
            has_newer: false,
            limit: limit.max(1),
        }
    }

    pub fn with_newer(self, has_newer: bool) -> Self {
        Self { has_newer, ..self }
    }

    /// Whether messages newer than the last one held exist outside the window.
    pub const fn has_newer(&self) -> bool {
        self.has_newer
    }

    pub fn from_parts(
        chat_id: Option<ChatId>,
        messages: Vec<UiMessage>,
        has_more_local: bool,
        loading_older: bool,
    ) -> Self {
        Self {
            chat_id,
            messages,
            has_more_local,
            loading_older,
            has_newer: false,
            limit: ACTIVE_MESSAGE_WINDOW_LIMIT,
        }
    }

    pub fn into_parts(self) -> (Option<ChatId>, Vec<UiMessage>, bool, bool) {
        (
            self.chat_id,
            self.messages,
            self.has_more_local,
            self.loading_older,
        )
    }

    pub fn chat_id(&self) -> Option<&ChatId> {
        self.chat_id.as_ref()
    }

    pub fn messages(&self) -> &[UiMessage] {
        &self.messages
    }

    pub fn len(&self) -> usize {
        self.messages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    pub fn capacity(&self) -> usize {
        self.messages.capacity()
    }

    pub const fn limit(&self) -> usize {
        self.limit
    }

    pub const fn has_more_local(&self) -> bool {
        self.has_more_local
    }

    pub const fn is_loading_older(&self) -> bool {
        self.loading_older
    }

    pub fn set_loading_older(&mut self, loading: bool) {
        self.loading_older = loading;
    }

    pub fn oldest_message(&self) -> Option<&UiMessage> {
        self.messages.first()
    }

    pub fn newest_message(&self) -> Option<&UiMessage> {
        self.messages.last()
    }

    pub fn find_message(&self, message_id: &str) -> Option<&UiMessage> {
        self.messages
            .iter()
            .find(|msg| msg.id.as_ref() == message_id)
    }

    /// Drops all cached messages and releases their heap capacity immediately.
    pub fn clear(&mut self) {
        self.messages.clear();
        self.messages.shrink_to_fit();
        self.has_more_local = false;
        self.loading_older = false;
        self.has_newer = false;
    }

    pub fn drop_cleared(&mut self, scope: ClearScope) {
        self.messages.retain(|msg| !scope.takes(msg));
        self.has_more_local = false;
        self.loading_older = false;
        self.has_newer = false;
    }

    /// Switches to `next_chat_id`, immediately releasing the previous chat's messages from RAM.
    pub fn switch_chat(&mut self, next_chat_id: Option<ChatId>) {
        if self.chat_id == next_chat_id {
            return;
        }
        self.clear();
        self.chat_id = next_chat_id;
    }

    /// Loads either an initial/latest page (`prepend == false`) or an older page (`prepend == true`),
    /// enforcing the bounded `self.limit` cap.
    pub fn load_page(
        &mut self,
        chat_id: &ChatId,
        incoming: Vec<UiMessage>,
        has_more_local: bool,
        prepend: bool,
    ) -> bool {
        if self.chat_id.as_ref() != Some(chat_id) {
            return false;
        }
        self.loading_older = false;

        if !prepend {
            let mut merged = deduplicate_sorted(incoming);
            let mut more = has_more_local;
            if merged.len() > self.limit {
                let excess = merged.len() - self.limit;
                merged.drain(..excess);
                more = true;
            }
            merged.shrink_to_fit();
            self.messages = merged;
            self.has_more_local = more;
            self.has_newer = false;
            return true;
        }

        let mut combined = Vec::with_capacity(incoming.len().saturating_add(self.messages.len()));
        combined.extend(incoming);
        combined.extend(std::mem::take(&mut self.messages));
        let mut merged = deduplicate_sorted(combined);
        if merged.len() > self.limit {
            merged.truncate(self.limit);
            self.has_newer = true;
        }
        merged.shrink_to_fit();
        self.messages = merged;
        self.has_more_local = has_more_local;
        true
    }

    /// Inserts or updates a single message in the active chat window while preserving order,
    /// deduplicating by ID, and enforcing the bounded window cap.
    pub fn upsert_message(&mut self, message: UiMessage) -> bool {
        if self.chat_id.as_ref() != Some(&message.chat_id) {
            return false;
        }

        if let Some(existing) = self.messages.iter_mut().find(|m| m.id == message.id) {
            let merged_receipt = upgrade_receipt(existing.receipt, message.receipt);
            *existing = message;
            existing.receipt = merged_receipt;
            self.sort_if_needed();
            return true;
        }

        let append_at_end = self.messages.last().is_none_or(|last| {
            (last.timestamp, last.id.as_ref()) <= (message.timestamp, message.id.as_ref())
        });
        if append_at_end && self.has_newer {
            return false;
        }
        if append_at_end {
            self.messages.push(message);
        } else {
            let idx = self.messages.partition_point(|m| {
                (m.timestamp, m.id.as_ref()) <= (message.timestamp, message.id.as_ref())
            });
            self.messages.insert(idx, message);
        }

        if self.messages.len() > self.limit {
            let excess = self.messages.len() - self.limit;
            self.messages.drain(..excess);
            self.has_more_local = true;
        }
        true
    }

    /// Reconciles an optimistic `temp_id` with the server-assigned `server_id`.
    /// Handles the race where `MessageUpserted(server_id)` arrived before confirmation.
    pub fn reconcile_optimistic(
        &mut self,
        chat_id: &ChatId,
        temp_id: &str,
        server_id: Arc<str>,
        receipt: ReceiptStatus,
    ) -> bool {
        if self.chat_id.as_ref() != Some(chat_id) {
            return false;
        }

        let temp_idx = self.messages.iter().position(|m| m.id.as_ref() == temp_id);
        let server_idx = self
            .messages
            .iter()
            .position(|m| m.id.as_ref() == server_id.as_ref());

        match (temp_idx, server_idx) {
            (Some(t_idx), Some(s_idx)) if t_idx != s_idx => {
                let temp_receipt = self.messages[t_idx].receipt;
                if let Some(server_msg) = self.messages.get_mut(s_idx) {
                    server_msg.receipt =
                        upgrade_receipt(upgrade_receipt(server_msg.receipt, temp_receipt), receipt);
                }
                self.messages.remove(t_idx);
                true
            }
            (Some(t_idx), _) => {
                if let Some(msg) = self.messages.get_mut(t_idx) {
                    msg.id = server_id;
                    msg.receipt = upgrade_receipt(msg.receipt, receipt);
                }
                true
            }
            (None, Some(s_idx)) => {
                if let Some(msg) = self.messages.get_mut(s_idx) {
                    msg.receipt = upgrade_receipt(msg.receipt, receipt);
                }
                true
            }
            (None, None) => false,
        }
    }

    pub fn mark_send_failed(&mut self, chat_id: &ChatId, temp_id: &str) -> bool {
        if self.chat_id.as_ref() != Some(chat_id) {
            return false;
        }
        if let Some(msg) = self.messages.iter_mut().find(|m| m.id.as_ref() == temp_id) {
            msg.receipt = upgrade_receipt(msg.receipt, ReceiptStatus::Failed);
            return true;
        }
        false
    }

    pub fn mark_resending(&mut self, message_id: &str) -> bool {
        let Some(msg) = self
            .messages
            .iter_mut()
            .find(|m| m.id.as_ref() == message_id && m.receipt == ReceiptStatus::Failed)
        else {
            return false;
        };
        msg.receipt = ReceiptStatus::Pending;
        true
    }

    pub fn patch_receipt(
        &mut self,
        chat_id: &ChatId,
        message_id: &str,
        receipt: ReceiptStatus,
    ) -> bool {
        if self.chat_id.as_ref() != Some(chat_id) {
            return false;
        }
        if let Some(msg) = self
            .messages
            .iter_mut()
            .find(|m| m.id.as_ref() == message_id)
        {
            msg.receipt = upgrade_receipt(msg.receipt, receipt);
            return true;
        }
        false
    }

    pub fn patch_edit(&mut self, chat_id: &ChatId, message_id: &str, new_text: String) -> bool {
        if self.chat_id.as_ref() != Some(chat_id) {
            return false;
        }
        let Some(msg) = self
            .messages
            .iter_mut()
            .find(|m| m.id.as_ref() == message_id)
        else {
            return false;
        };

        match &mut msg.content {
            MessageContent::Text(body) => {
                *body = new_text;
                msg.is_edited = true;
                true
            }
            MessageContent::Media { caption, .. } => {
                *caption = if new_text.is_empty() {
                    None
                } else {
                    Some(new_text)
                };
                msg.is_edited = true;
                true
            }
            _ => false,
        }
    }

    pub fn patch_revoke(&mut self, chat_id: &ChatId, message_id: &str) -> bool {
        if self.chat_id.as_ref() != Some(chat_id) {
            return false;
        }
        let Some(msg) = self
            .messages
            .iter_mut()
            .find(|m| m.id.as_ref() == message_id)
        else {
            return false;
        };
        msg.content = MessageContent::Revoked;
        msg.reactions.clear();
        msg.quoted = None;
        msg.is_edited = false;
        msg.is_starred = false;
        true
    }

    pub fn remove_message(&mut self, chat_id: &ChatId, message_id: &str) -> bool {
        if self.chat_id.as_ref() != Some(chat_id) {
            return false;
        }
        let before = self.messages.len();
        self.messages.retain(|m| m.id.as_ref() != message_id);
        self.messages.len() != before
    }

    pub fn patch_star(&mut self, chat_id: &ChatId, message_id: &str, starred: bool) -> bool {
        if self.chat_id.as_ref() != Some(chat_id) {
            return false;
        }
        let Some(msg) = self
            .messages
            .iter_mut()
            .find(|m| m.id.as_ref() == message_id)
        else {
            return false;
        };
        msg.is_starred = starred;
        true
    }

    pub fn set_reactions(
        &mut self,
        chat_id: &ChatId,
        message_id: &str,
        reactions: Vec<ReactionSummary>,
    ) -> bool {
        if self.chat_id.as_ref() != Some(chat_id) {
            return false;
        }
        let Some(msg) = self
            .messages
            .iter_mut()
            .find(|m| m.id.as_ref() == message_id)
        else {
            return false;
        };
        msg.reactions = reactions;
        true
    }

    /// Applies WhatsApp's single-reaction-per-user toggle for the local user:
    /// clicking the same emoji removes it, clicking a different emoji switches to it,
    /// and passing an empty string removes the current reaction.
    pub fn toggle_local_reaction(
        &mut self,
        chat_id: &ChatId,
        message_id: &str,
        emoji: &str,
    ) -> bool {
        if self.chat_id.as_ref() != Some(chat_id) {
            return false;
        }
        let Some(msg) = self
            .messages
            .iter_mut()
            .find(|m| m.id.as_ref() == message_id)
        else {
            return false;
        };
        apply_local_reaction(&mut msg.reactions, emoji);
        true
    }

    pub fn patch_media_downloading(&mut self, chat_id: &ChatId, message_id: &str) -> bool {
        if self.chat_id.as_ref() != Some(chat_id) {
            return false;
        }
        if let Some(msg) = self
            .messages
            .iter_mut()
            .find(|m| m.id.as_ref() == message_id)
            && let MessageContent::Media { attachment, .. } = &mut msg.content
        {
            attachment.download_state = MediaDownloadState::Downloading;
            return true;
        }
        false
    }

    pub fn patch_media_ready(
        &mut self,
        chat_id: &ChatId,
        message_id: &str,
        local_path: PathBuf,
        thumb_path: Option<PathBuf>,
    ) -> bool {
        if self.chat_id.as_ref() != Some(chat_id) {
            return false;
        }
        if let Some(msg) = self
            .messages
            .iter_mut()
            .find(|m| m.id.as_ref() == message_id)
            && let MessageContent::Media { attachment, .. } = &mut msg.content
        {
            attachment.local_path = Some(local_path);
            if thumb_path.is_some() {
                attachment.thumb_path = thumb_path;
            }
            attachment.download_state = MediaDownloadState::Ready;
            return true;
        }
        false
    }

    pub fn patch_media_failed(
        &mut self,
        chat_id: &ChatId,
        message_id: &str,
        error: String,
    ) -> bool {
        if self.chat_id.as_ref() != Some(chat_id) {
            return false;
        }
        if let Some(msg) = self
            .messages
            .iter_mut()
            .find(|m| m.id.as_ref() == message_id)
            && let MessageContent::Media { attachment, .. } = &mut msg.content
        {
            attachment.download_state = MediaDownloadState::Failed(error);
            return true;
        }
        false
    }

    fn sort_if_needed(&mut self) {
        let is_sorted = self.messages.windows(2).all(|pair| {
            (pair[0].timestamp, pair[0].id.as_ref()) <= (pair[1].timestamp, pair[1].id.as_ref())
        });
        if !is_sorted {
            self.messages
                .sort_by(|a, b| a.timestamp.cmp(&b.timestamp).then_with(|| a.id.cmp(&b.id)));
        }
    }
}

pub fn apply_local_reaction(reactions: &mut Vec<ReactionSummary>, emoji: &str) {
    let existing_same = reactions.iter().position(|r| r.from_me && r.emoji == emoji);

    if let Some(idx) = existing_same {
        if reactions[idx].count <= 1 {
            reactions.remove(idx);
        } else {
            reactions[idx].count -= 1;
            reactions[idx].from_me = false;
        }
        return;
    }

    if let Some(prev_idx) = reactions.iter().position(|r| r.from_me) {
        if reactions[prev_idx].count <= 1 {
            reactions.remove(prev_idx);
        } else {
            reactions[prev_idx].count -= 1;
            reactions[prev_idx].from_me = false;
        }
    }

    if emoji.is_empty() {
        return;
    }

    if let Some(existing) = reactions.iter_mut().find(|r| r.emoji == emoji) {
        existing.count = existing.count.saturating_add(1);
        existing.from_me = true;
    } else {
        reactions.push(ReactionSummary {
            emoji: emoji.to_string(),
            count: 1,
            from_me: true,
        });
    }
}

fn deduplicate_sorted(messages: Vec<UiMessage>) -> Vec<UiMessage> {
    let mut seen: HashSet<Arc<str>> = HashSet::with_capacity(messages.len());
    let mut unique: Vec<UiMessage> = Vec::with_capacity(messages.len());

    // Keep the last occurrence for a duplicate ID so newer updates overwrite stale entries.
    for msg in messages.into_iter().rev() {
        if seen.insert(Arc::clone(&msg.id)) {
            unique.push(msg);
        }
    }
    unique.reverse();
    unique.sort_by(|a, b| a.timestamp.cmp(&b.timestamp).then_with(|| a.id.cmp(&b.id)));
    unique
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_msg(chat: &str, id: &str, ts: i64, text: &str, receipt: ReceiptStatus) -> UiMessage {
        UiMessage {
            id: Arc::from(id),
            chat_id: ChatId::from(chat),
            sender_jid: Arc::from("15550000100@s.whatsapp.net"),
            sender_name: Arc::from("Alex Rivera"),
            sender_color_idx: 1,
            from_me: true,
            timestamp: ts,
            content: MessageContent::Text(text.to_string()),
            receipt,
            is_edited: false,
            is_starred: false,
            is_forwarded: false,
            quoted: None,
            reactions: Vec::new(),
        }
    }

    #[test]
    fn enforces_120_message_cap_on_initial_load_and_upsert() {
        let chat = ChatId::from("15550000101@s.whatsapp.net");
        let mut window = ChatWindow::default();
        window.switch_chat(Some(chat.clone()));

        let batch: Vec<UiMessage> = (0..150)
            .map(|i| {
                sample_msg(
                    chat.as_str(),
                    &format!("msg-{i:04}"),
                    1_700_000_000 + i64::from(i),
                    &format!("message {i}"),
                    ReceiptStatus::Read,
                )
            })
            .collect();

        assert!(window.load_page(&chat, batch, false, false));
        assert_eq!(window.len(), ACTIVE_MESSAGE_WINDOW_LIMIT);
        assert!(window.has_more_local());
        assert_eq!(
            window.oldest_message().map(|m| m.id.as_ref()),
            Some("msg-0030")
        );
        assert_eq!(
            window.newest_message().map(|m| m.id.as_ref()),
            Some("msg-0149")
        );

        let newer = sample_msg(
            chat.as_str(),
            "msg-0150",
            1_700_000_150,
            "newest",
            ReceiptStatus::Sent,
        );
        assert!(window.upsert_message(newer));
        assert_eq!(window.len(), ACTIVE_MESSAGE_WINDOW_LIMIT);
        assert_eq!(
            window.oldest_message().map(|m| m.id.as_ref()),
            Some("msg-0031")
        );
        assert_eq!(
            window.newest_message().map(|m| m.id.as_ref()),
            Some("msg-0150")
        );
    }

    #[test]
    fn prepend_older_page_keeps_loaded_older_messages_within_cap() {
        let chat = ChatId::from("15550000102@s.whatsapp.net");
        let mut window = ChatWindow::new(10);
        window.switch_chat(Some(chat.clone()));

        let latest: Vec<UiMessage> = (10..18)
            .map(|i| {
                sample_msg(
                    chat.as_str(),
                    &format!("m-{i:02}"),
                    1_000 + i64::from(i),
                    "latest",
                    ReceiptStatus::Delivered,
                )
            })
            .collect();
        window.load_page(&chat, latest, true, false);
        assert_eq!(window.len(), 8);

        let older: Vec<UiMessage> = (5..12)
            .map(|i| {
                sample_msg(
                    chat.as_str(),
                    &format!("m-{i:02}"),
                    1_000 + i64::from(i),
                    "older",
                    ReceiptStatus::Read,
                )
            })
            .collect();
        window.load_page(&chat, older, false, true);

        assert_eq!(window.len(), 10);
        assert!(!window.has_more_local());
        assert_eq!(window.oldest_message().map(|m| m.id.as_ref()), Some("m-05"));
        assert_eq!(window.newest_message().map(|m| m.id.as_ref()), Some("m-14"));
    }

    #[test]
    fn paging_back_past_the_cap_stops_new_messages_landing_after_a_gap() {
        let chat = ChatId::from("15550000107@s.whatsapp.net");
        let message = |n: i64| {
            sample_msg(
                chat.as_str(),
                &format!("m-{n:02}"),
                1_000 + n,
                "hi",
                ReceiptStatus::Delivered,
            )
        };
        let mut window = ChatWindow::new(4);
        window.switch_chat(Some(chat.clone()));
        window.load_page(&chat, (5..9).map(message).collect(), true, false);

        window.load_page(&chat, (3..5).map(message).collect(), true, true);

        assert!(window.has_newer());
        assert!(!window.upsert_message(message(20)));
        assert_eq!(window.newest_message().map(|m| m.id.as_ref()), Some("m-06"));
    }

    #[test]
    fn switching_chat_clears_and_releases_ram_immediately() {
        let chat_a = ChatId::from("15550000103@s.whatsapp.net");
        let chat_b = ChatId::from("15550000104@s.whatsapp.net");
        let mut window = ChatWindow::default();
        window.switch_chat(Some(chat_a.clone()));
        for i in 0..40 {
            window.upsert_message(sample_msg(
                chat_a.as_str(),
                &format!("a-{i}"),
                1_000 + i64::from(i),
                "hello",
                ReceiptStatus::Sent,
            ));
        }
        assert_eq!(window.len(), 40);

        window.switch_chat(Some(chat_b.clone()));
        assert!(window.is_empty());
        assert_eq!(window.capacity(), 0);
        assert_eq!(window.chat_id(), Some(&chat_b));
        assert!(!window.has_more_local());
    }

    #[test]
    fn reconciles_optimistic_id_including_out_of_order_server_upsert() {
        let chat = ChatId::from("15550000105@s.whatsapp.net");
        let mut window = ChatWindow::default();
        window.switch_chat(Some(chat.clone()));

        // Normal reconciliation path.
        window.upsert_message(sample_msg(
            chat.as_str(),
            "tmp-1",
            2_000,
            "first",
            ReceiptStatus::Pending,
        ));
        assert!(window.reconcile_optimistic(
            &chat,
            "tmp-1",
            Arc::from("srv-1"),
            ReceiptStatus::Sent
        ));
        assert_eq!(window.len(), 1);
        assert_eq!(window.messages()[0].id.as_ref(), "srv-1");
        assert_eq!(window.messages()[0].receipt, ReceiptStatus::Sent);

        // Race path: server message arrives before confirmation.
        window.upsert_message(sample_msg(
            chat.as_str(),
            "tmp-2",
            2_010,
            "second",
            ReceiptStatus::Pending,
        ));
        window.upsert_message(sample_msg(
            chat.as_str(),
            "srv-2",
            2_010,
            "second",
            ReceiptStatus::Delivered,
        ));
        assert_eq!(window.len(), 3);
        assert!(window.reconcile_optimistic(
            &chat,
            "tmp-2",
            Arc::from("srv-2"),
            ReceiptStatus::Sent
        ));
        assert_eq!(window.len(), 2);
        let srv2 = window.find_message("srv-2").expect("srv-2 kept");
        assert_eq!(srv2.receipt, ReceiptStatus::Delivered);
    }

    #[test]
    fn patches_edit_revoke_receipt_star_and_reactions() {
        let chat = ChatId::from("15550000106@s.whatsapp.net");
        let mut window = ChatWindow::default();
        window.switch_chat(Some(chat.clone()));

        window.upsert_message(sample_msg(
            chat.as_str(),
            "m-1",
            3_000,
            "original",
            ReceiptStatus::Pending,
        ));

        // Receipt upgrades monotonically and never downgrades.
        assert!(window.patch_receipt(&chat, "m-1", ReceiptStatus::Sent));
        assert!(window.patch_receipt(&chat, "m-1", ReceiptStatus::Read));
        assert!(window.patch_receipt(&chat, "m-1", ReceiptStatus::Delivered));
        assert_eq!(
            window.find_message("m-1").map(|m| m.receipt),
            Some(ReceiptStatus::Read)
        );
        assert!(window.patch_receipt(&chat, "m-1", ReceiptStatus::Played));
        assert_eq!(
            window.find_message("m-1").map(|m| m.receipt),
            Some(ReceiptStatus::Played)
        );

        // Edit & star.
        assert!(window.patch_edit(&chat, "m-1", "edited body".to_string()));
        assert!(window.patch_star(&chat, "m-1", true));
        let edited = window.find_message("m-1").expect("message present");
        assert!(edited.is_edited);
        assert!(edited.is_starred);
        assert_eq!(edited.content, MessageContent::Text("edited body".into()));

        // Reactions: add -> switch -> remove.
        assert!(window.toggle_local_reaction(&chat, "m-1", "🔥"));
        assert_eq!(window.find_message("m-1").expect("msg").reactions.len(), 1);
        assert!(window.toggle_local_reaction(&chat, "m-1", "❤️"));
        let reactions = &window.find_message("m-1").expect("msg").reactions;
        assert_eq!(reactions.len(), 1);
        assert_eq!(reactions[0].emoji, "❤️");
        assert!(window.toggle_local_reaction(&chat, "m-1", "❤️"));
        assert!(
            window
                .find_message("m-1")
                .expect("msg")
                .reactions
                .is_empty()
        );

        // Revoke clears reactions, edited, starred.
        assert!(window.toggle_local_reaction(&chat, "m-1", "👍"));
        assert!(window.patch_revoke(&chat, "m-1"));
        let revoked = window.find_message("m-1").expect("msg");
        assert_eq!(revoked.content, MessageContent::Revoked);
        assert!(!revoked.is_edited);
        assert!(!revoked.is_starred);
        assert!(revoked.reactions.is_empty());
    }
}
