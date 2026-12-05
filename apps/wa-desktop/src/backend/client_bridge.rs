use crate::backend::bounded_cache_config;
use crate::backend::calls::{self, CallController};
use crate::backend::media_cache::MediaCache;
use crate::backend::sample_process_memory;
use crate::backend::store::{
    ExtractedProtoAction, HistoryScope, ProtoMessageMeta, UiCacheStore, extract_proto_message,
    fallback_display_name, media_status_preview, phone_display_from_jid, revoked_message_id,
};
use crate::model::{
    ACTIVE_MESSAGE_WINDOW_LIMIT, AppConfig, AppError, AuthState, BackendCommand, BackendEvent,
    CHAT_PAGE_SIZE, ChatFilter, ChatId, ChatSummary, CommunitySummary, GroupParticipantInfo,
    MediaKind, MemoryStats, MessageContent, MessagePage, PresenceState, QuotedMessage,
    ReceiptStatus, StatusItem, UiMessage, avatar_color_index_for,
};
use std::path::PathBuf;
use std::sync::Arc;
use wacore::proto_helpers::{MessageBuilderExt, MessageExt};
use wacore::time::Instant;
use wacore::types::events::{Event, EventHandler, EventInterest, EventKind};
use wacore::types::presence::{ChatActivity, PresenceStatus, ReceiptType};
use wacore_binary::{Jid, JidExt};
use waproto::protobuf::MessageField;
use waproto::whatsapp as wa;
use whatsapp_rust::bot::{Bot, BotHandle};
use whatsapp_rust::download::MediaType;
use whatsapp_rust::http::UreqHttpClient;
use whatsapp_rust::pair_code::PairCodeOptions;
use whatsapp_rust::store::SqliteStore;
use whatsapp_rust::transport::TokioWebSocketTransportFactory;
use whatsapp_rust::{
    ClearChatOptions, Client, EditRequest, MessageId, MessageRef, SendRequest, TextStatusExpiry,
    UploadOptions,
};

mod account;
mod avatars;
mod dispatch;
mod inbound;
mod names;
mod older_history;
mod send;
mod session_end;
mod social;

use older_history::{
    HistorySyncKind, PendingOlderHistories, PendingOlderHistory, history_sync_kind,
};

const STATUS_LIFETIME_SECS: i64 = 24 * 60 * 60;

const BRIDGE_INTEREST_KINDS: &[EventKind] = &[
    EventKind::FavoriteStickerUpdate,
    EventKind::RemoveRecentStickerUpdate,
    EventKind::LabelEditUpdate,
    EventKind::LabelAssociationUpdate,
    EventKind::Connected,
    EventKind::Disconnected,
    EventKind::PairSuccess,
    EventKind::PairError,
    EventKind::LoggedOut,
    EventKind::PairingQrCode,
    EventKind::PairingQrCodesExhausted,
    EventKind::PairingCode,
    EventKind::PairingCodeRefresh,
    EventKind::PairingCodeError,
    EventKind::QrScannedWithoutMultidevice,
    EventKind::ClientOutdated,
    EventKind::StreamReplaced,
    EventKind::TemporaryBan,
    EventKind::ConnectFailure,
    EventKind::Messages,
    EventKind::UndecryptableMessage,
    EventKind::Receipt,
    EventKind::ServerAck,
    EventKind::ChatPresence,
    EventKind::Presence,
    EventKind::PictureUpdate,
    EventKind::UserAboutUpdate,
    EventKind::GroupUpdate,
    EventKind::ContactUpdate,
    EventKind::ContactRemoved,
    EventKind::SelfPushNameUpdated,
    EventKind::PinUpdate,
    EventKind::MuteUpdate,
    EventKind::ArchiveUpdate,
    EventKind::LockChatUpdate,
    EventKind::StarUpdate,
    EventKind::MarkChatAsReadUpdate,
    EventKind::DeleteChatUpdate,
    EventKind::ClearChatUpdate,
    EventKind::DeleteMessageForMeUpdate,
    EventKind::FavoritesUpdate,
    EventKind::HistorySync,
    EventKind::OfflineSyncPreview,
    EventKind::OfflineSyncCompleted,
    EventKind::NewsletterLiveUpdate,
    EventKind::IncomingCall,
    EventKind::MissedCall,
    EventKind::CallEndedElsewhere,
    EventKind::CallLogSync,
    EventKind::CallLogHistory,
];

pub fn bridge_event_interest() -> EventInterest {
    EventInterest::of(BRIDGE_INTEREST_KINDS)
}

struct BridgeEventHandler {
    tx: async_channel::Sender<Arc<Event>>,
}

impl EventHandler for BridgeEventHandler {
    fn handle_event(&self, event: Arc<Event>) {
        if let Err(err) = self.tx.try_send(event) {
            log::warn!("bridge sdk event queue full/closed: {err}");
        }
    }

    fn interest(&self) -> EventInterest {
        bridge_event_interest()
    }
}

struct PairingUiState {
    qr_code: Option<String>,
    qr_expires_in_secs: Option<u64>,
    qr_exhausted: bool,
    pairing_code: Option<String>,
    pairing_code_expires_in_secs: Option<u64>,
    phone_error: Option<String>,
    stay_logged_in: bool,
}

impl Default for PairingUiState {
    fn default() -> Self {
        Self {
            qr_code: None,
            qr_expires_in_secs: None,
            qr_exhausted: false,
            pairing_code: None,
            pairing_code_expires_in_secs: None,
            phone_error: None,
            stay_logged_in: true,
        }
    }
}

impl PairingUiState {
    fn to_auth_state(&self) -> AuthState {
        AuthState::NeedsPairing {
            qr_code: self.qr_code.clone(),
            qr_expires_in_secs: self.qr_expires_in_secs,
            qr_exhausted: self.qr_exhausted,
            pairing_code: self.pairing_code.clone(),
            pairing_code_expires_in_secs: self.pairing_code_expires_in_secs,
            phone_error: self.phone_error.clone(),
            stay_logged_in: self.stay_logged_in,
        }
    }
}

struct BridgeContext {
    config: AppConfig,
    store: UiCacheStore,
    media_cache: MediaCache,
    http_client: Arc<UreqHttpClient>,
    evt_tx: async_channel::Sender<BackendEvent>,
    sdk_evt_tx: async_channel::Sender<Arc<Event>>,
    bot_handle: Option<BotHandle>,
    client: Option<Arc<Client>>,
    pairing: PairingUiState,
    self_about: String,
    active_filter: ChatFilter,
    active_search: String,
    active_archived: bool,
    calls: Option<CallController>,
    requested_avatars: avatars::RequestedAvatars,
    pending_older_history: PendingOlderHistories,
}

impl BridgeContext {
    fn new(
        config: AppConfig,
        store: UiCacheStore,
        media_cache: MediaCache,
        evt_tx: async_channel::Sender<BackendEvent>,
        sdk_evt_tx: async_channel::Sender<Arc<Event>>,
    ) -> Self {
        Self {
            config,
            store,
            media_cache,
            http_client: Arc::new(UreqHttpClient::new()),
            evt_tx,
            sdk_evt_tx,
            bot_handle: None,
            client: None,
            pairing: PairingUiState::default(),
            self_about: String::new(),
            active_filter: ChatFilter::All,
            active_search: String::new(),
            active_archived: false,
            calls: None,
            requested_avatars: Default::default(),
            pending_older_history: Default::default(),
        }
    }

    fn emit(&self, event: BackendEvent) {
        if let Err(err) = self.evt_tx.try_send(event) {
            log::warn!("backend event queue full/closed: {err}");
        }
    }

    fn emit_error(&self, err: AppError) {
        self.emit(BackendEvent::ToastError(err));
    }

    fn own_jid_string(&self) -> Option<String> {
        let client = self.client.as_ref()?;
        client
            .pn()
            .or_else(|| client.lid())
            .map(|j| j.to_non_ad_string())
    }

    fn connected_auth_state(&self) -> AuthState {
        let self_jid = self
            .own_jid_string()
            .map(Arc::<str>::from)
            .unwrap_or_else(|| Arc::from("me"));
        let self_name = self
            .client
            .as_ref()
            .map(|c| c.push_name())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "WhatsApp User".to_string());
        AuthState::Connected {
            self_jid,
            self_name,
            self_about: self.self_about.clone(),
        }
    }

    async fn emit_current_chats_page(&self) {
        if let Err(err) = self.learn_lid_numbers().await {
            log::warn!("could not resolve chat names: {err}");
        }
        if let Err(err) = self.learn_business_names().await {
            log::warn!("could not look up business names: {err}");
        }
        let store = self.store.clone();
        let filter = self.active_filter;
        let search = self.active_search.clone();
        let include_archived = self.active_archived;
        match tokio::task::spawn_blocking(move || {
            store.query_chats(filter, &search, include_archived, CHAT_PAGE_SIZE, 0)
        })
        .await
        {
            Ok(Ok(page)) => {
                self.queue_avatars(&page.chats);
                self.emit(BackendEvent::ChatsLoaded {
                    chats: page.chats,
                    archived_count: page.archived_count,
                    total_unread: page.total_unread,
                });
            }
            Ok(Err(err)) => self.emit_error(err),
            Err(err) => self.emit_error(AppError::Backend(format!("load chats join: {err}"))),
        }
    }

    async fn remove_status(&self, status_id: &str, author: &Jid) {
        let (id, author) = (status_id.to_string(), author.to_non_ad_string());
        let removed_id: Arc<str> = Arc::from(status_id);
        match self
            .with_store(move |store| store.delete_status(&id, &author))
            .await
        {
            Ok(true) => self.emit(BackendEvent::StatusRemoved(removed_id)),
            Ok(false) => {}
            Err(err) => self.emit_error(err),
        }
    }

    async fn emit_statuses_loaded(&self) {
        let oldest = wacore::time::now_secs() - STATUS_LIFETIME_SECS;
        match self
            .with_store(move |store| store.load_statuses(oldest))
            .await
        {
            Ok(statuses) => self.emit(BackendEvent::StatusesLoaded(statuses)),
            Err(err) => self.emit_error(err),
        }
    }

    async fn start_session(&mut self) {
        if self.bot_handle.is_some() {
            return;
        }
        self.emit(BackendEvent::AuthChanged(AuthState::Connecting));
        self.emit_current_chats_page().await;
        self.emit_statuses_loaded().await;

        let wa_db_path = self.config.data_dir.join("whatsapp.db");
        let sqlite_store = match SqliteStore::open(wa_db_path.to_string_lossy().as_ref()).await {
            Ok(store) => store,
            Err(err) => {
                self.emit_error(AppError::Database(format!("open whatsapp.db: {err}")));
                self.emit(BackendEvent::AuthChanged(AuthState::Disconnected {
                    reason: format!("Storage error: {err}"),
                }));
                return;
            }
        };

        let mut builder = Bot::builder()
            .with_backend(sqlite_store)
            .with_transport_factory(TokioWebSocketTransportFactory::new())
            .with_http_client_arc(self.http_client.clone())
            .with_cache_config(bounded_cache_config())
            .with_event_handler(BridgeEventHandler {
                tx: self.sdk_evt_tx.clone(),
            });

        if let Some(ref phone) = self.config.phone_pair {
            builder = builder.with_pair_code(PairCodeOptions {
                phone_number: phone.clone(),
                ..Default::default()
            });
        }

        match builder.build().await {
            Ok(bot) => {
                let client = bot.client();
                let handle = bot.spawn();
                let events = self.evt_tx.clone();
                self.calls = Some(calls::live_controller(
                    client.clone(),
                    &self.config.data_dir,
                    move |event| {
                        if let Err(err) = events.try_send(BackendEvent::Call(Box::new(event))) {
                            log::warn!("call event dropped: {err}");
                        }
                    },
                ));
                self.client = Some(client);
                self.bot_handle = Some(handle);
            }
            Err(err) => {
                self.emit_error(AppError::Backend(format!("build whatsapp bot: {err}")));
                self.emit(BackendEvent::AuthChanged(AuthState::Disconnected {
                    reason: format!("Init failed: {err}"),
                }));
            }
        }
    }

    async fn shutdown_bot(&mut self) {
        if let Some(calls) = self.calls.take() {
            calls.shutdown().await;
        }
        self.client = None;
        if let Some(handle) = self.bot_handle.take() {
            let report = handle.shutdown().await;
            log::info!("whatsapp-rust backend shutdown outcome: {report:?}");
        }
    }

    async fn handle_sdk_event(&mut self, event: Arc<Event>) {
        if let Some(calls) = &self.calls {
            calls.sdk_event(&event);
        }
        match event.as_ref() {
            Event::PairingQrCode(qr) => {
                self.pairing.qr_code = Some(qr.code.clone());
                self.pairing.qr_expires_in_secs = Some(qr.timeout.as_secs());
                self.pairing.qr_exhausted = false;
                self.emit(BackendEvent::AuthChanged(self.pairing.to_auth_state()));
            }
            Event::PairingQrCodesExhausted(_) => {
                self.pairing.qr_exhausted = true;
                self.emit(BackendEvent::AuthChanged(self.pairing.to_auth_state()));
            }
            Event::PairingCode(code) => {
                self.pairing.pairing_code = Some(code.code.clone());
                self.pairing.pairing_code_expires_in_secs = Some(code.timeout.as_secs());
                self.pairing.phone_error = None;
                self.emit(BackendEvent::AuthChanged(self.pairing.to_auth_state()));
            }
            Event::PairingCodeRefresh(_) => {
                self.pairing.pairing_code = None;
                self.pairing.pairing_code_expires_in_secs = None;
                self.emit(BackendEvent::AuthChanged(self.pairing.to_auth_state()));
            }
            Event::PairingCodeError(err) => {
                self.pairing.pairing_code = None;
                self.pairing.phone_error = Some(err.error.clone());
                self.emit(BackendEvent::AuthChanged(self.pairing.to_auth_state()));
            }
            Event::PairSuccess(_) => {
                self.pairing = PairingUiState::default();
                self.emit(BackendEvent::AuthChanged(AuthState::Syncing {
                    progress: 10,
                    label: "Device linked, syncing chats...".to_string(),
                }));
            }
            Event::PairError(err) => {
                self.pairing.phone_error = Some(err.error.clone());
                self.emit(BackendEvent::AuthChanged(self.pairing.to_auth_state()));
                self.emit_error(AppError::Pairing(err.error.clone()));
            }
            Event::QrScannedWithoutMultidevice(_) => {
                self.emit_error(AppError::Pairing(
                    "Phone scanned QR without multi-device enabled".to_string(),
                ));
            }
            Event::Connected(_) => {
                self.pairing = PairingUiState::default();
                self.emit(BackendEvent::AuthChanged(self.connected_auth_state()));
                self.emit_current_chats_page().await;
            }
            Event::Disconnected(disc) => {
                self.emit(BackendEvent::AuthChanged(AuthState::Disconnected {
                    reason: format!("{:?}", disc.reason),
                }));
            }
            Event::LoggedOut(info) => {
                self.end_session(format!("{:?}", info.reason)).await;
            }
            Event::StreamReplaced(_) => {
                self.emit(BackendEvent::AuthChanged(AuthState::Disconnected {
                    reason: "Session replaced by another connection".to_string(),
                }));
            }
            Event::ConnectFailure(fail) => {
                self.emit(BackendEvent::AuthChanged(AuthState::Disconnected {
                    reason: fail
                        .message
                        .clone()
                        .unwrap_or_else(|| format!("{:?}", fail.reason)),
                }));
            }
            Event::TemporaryBan(ban) => {
                self.shutdown_bot().await;
                self.emit(BackendEvent::AuthChanged(AuthState::LoggedOut {
                    reason: format!("Temporarily banned: {}", ban.code),
                }));
            }
            Event::ClientOutdated(_) => {
                self.emit_error(AppError::Protocol(
                    "WhatsApp Web client version is outdated".to_string(),
                ));
            }
            Event::SelfPushNameUpdated(_) => {
                self.emit(BackendEvent::AuthChanged(self.connected_auth_state()));
            }
            Event::OfflineSyncPreview(preview) => {
                if preview.total > 0 {
                    self.emit(BackendEvent::AuthChanged(AuthState::Syncing {
                        progress: 35,
                        label: format!("Syncing {} offline updates...", preview.total),
                    }));
                }
            }
            Event::OfflineSyncCompleted(_) => {
                self.emit(BackendEvent::AuthChanged(self.connected_auth_state()));
                self.emit_current_chats_page().await;
            }
            Event::HistorySync(lazy_sync) => {
                let kind = history_sync_kind(lazy_sync.sync_type());
                let session_id = lazy_sync.peer_data_request_session_id().map(str::to_owned);
                let progress = lazy_sync.progress().unwrap_or(50).min(100) as u8;
                if kind == HistorySyncKind::Bootstrap {
                    self.emit(BackendEvent::AuthChanged(AuthState::Syncing {
                        progress,
                        label: format!("Importing message history ({progress}%)..."),
                    }));
                }
                let store = self.store.clone();
                let sync_clone = (**lazy_sync).clone();
                let own_jid = self.own_jid_string();
                let scope = match kind {
                    HistorySyncKind::Bootstrap => HistoryScope::Snapshot,
                    HistorySyncKind::OnDemand => HistoryScope::Backfill,
                };
                match tokio::task::spawn_blocking(move || {
                    store.ingest_history_sync(&sync_clone, own_jid.as_deref(), scope)
                })
                .await
                {
                    Ok(Ok(summary)) => {
                        log::info!(
                            "history sync chunk ingested: {} conversations, {} messages, {} contacts, {} statuses",
                            summary.conversations_ingested,
                            summary.messages_ingested,
                            summary.contacts_updated,
                            summary.statuses_ingested
                        );
                        self.emit_current_chats_page().await;
                        if summary.statuses_ingested > 0 {
                            self.emit_statuses_loaded().await;
                        }
                        match kind {
                            HistorySyncKind::Bootstrap if progress >= 100 => {
                                self.emit(BackendEvent::AuthChanged(self.connected_auth_state()));
                            }
                            HistorySyncKind::Bootstrap => {}
                            HistorySyncKind::OnDemand => {
                                self.release_older_history(
                                    session_id.as_deref(),
                                    &summary.chats_with_messages,
                                )
                                .await;
                            }
                        }
                    }
                    Ok(Err(err)) => {
                        log::warn!("history sync ingest failed: {err}");
                        self.emit_error(err);
                        if kind == HistorySyncKind::OnDemand {
                            self.release_older_history(session_id.as_deref(), &[]).await;
                        }
                    }
                    Err(err) => {
                        log::warn!("history sync join error: {err}");
                        if kind == HistorySyncKind::OnDemand {
                            self.release_older_history(session_id.as_deref(), &[]).await;
                        }
                    }
                }
            }
            Event::UndecryptableMessage(undecryptable) => {
                self.apply_undecryptable(undecryptable).await;
            }
            Event::Messages(batch) => {
                let mut refreshed_chats = false;
                for inbound in batch.iter() {
                    let chat_str = inbound.info.source.chat.to_non_ad_string();
                    if chat_str == "status@broadcast" {
                        if let Some(id) = revoked_message_id(inbound.message.get_base_message()) {
                            self.remove_status(id, &inbound.info.source.sender).await;
                        } else if let Some(status) = inbound_to_status(inbound) {
                            let stored = status.clone();
                            match self
                                .with_store(move |store| store.upsert_status(&stored))
                                .await
                            {
                                Ok(()) => {
                                    self.emit(BackendEvent::StatusUpserted(Box::new(status)));
                                }
                                Err(err) => self.emit_error(err),
                            }
                        }
                        continue;
                    }

                    let chat_id = ChatId::new(chat_str);
                    if inbound
                        .message
                        .get_base_message()
                        .poll_update_message
                        .is_set()
                    {
                        self.apply_poll_vote(chat_id, inbound).await;
                        continue;
                    }
                    let sender_jid: Arc<str> =
                        Arc::from(inbound.info.source.sender.to_non_ad_string());
                    let sender_name: Arc<str> = if inbound.info.source.is_from_me {
                        Arc::from("You")
                    } else if !inbound.info.push_name.is_empty() {
                        Arc::from(inbound.info.push_name.as_str())
                    } else {
                        Arc::from(fallback_display_name(&sender_jid))
                    };
                    let ts = inbound.info.timestamp.as_secs();
                    let action = extract_proto_message(
                        ProtoMessageMeta {
                            chat_id: chat_id.clone(),
                            message_id: Arc::from(inbound.info.id.as_str()),
                            sender_jid: Arc::clone(&sender_jid),
                            sender_name: Arc::clone(&sender_name),
                            from_me: inbound.info.source.is_from_me,
                            timestamp: ts,
                            receipt: ReceiptStatus::Delivered,
                            is_starred: false,
                        },
                        &inbound.message,
                    );

                    match action {
                        ExtractedProtoAction::Message(ui_msg) => {
                            let store = self.store.clone();
                            let msg_clone = (*ui_msg).clone();
                            let payload = inbound.message.clone();
                            let push_name_update = (!inbound.info.source.is_from_me
                                && !inbound.info.push_name.is_empty())
                            .then(|| (sender_jid.to_string(), inbound.info.push_name.to_string()));
                            let business_name = inbound
                                .info
                                .verified_name
                                .as_deref()
                                .and_then(|verified| verified.name.clone())
                                .filter(|name| {
                                    !name.is_empty()
                                        && !inbound.info.source.is_from_me
                                        && !inbound.info.source.is_group
                                })
                                .map(|name| (msg_clone.chat_id.as_str().to_string(), name));
                            if let Ok(Ok(summary)) = tokio::task::spawn_blocking(move || {
                                if let Some(pair) = business_name {
                                    store.save_business_names(&[pair])?;
                                }
                                if let Some((jid, pn)) = push_name_update {
                                    let _ = store.upsert_contact(&jid, None, None, Some(&pn));
                                }
                                let summary =
                                    store.upsert_message(&msg_clone, !msg_clone.from_me)?;
                                store.save_payload(&msg_clone.chat_id, &msg_clone.id, &payload)?;
                                Ok::<_, AppError>(summary)
                            })
                            .await
                            {
                                let labelled = self.labelled(ui_msg).await;
                                let alert =
                                    inbound::alerts_user(&inbound.info).then(|| labelled.clone());
                                self.emit(BackendEvent::MessageUpserted(labelled));
                                self.emit(BackendEvent::ChatUpserted(Box::new(summary)));
                                if let Some(message) = alert {
                                    self.emit(BackendEvent::LiveMessageReceived(message));
                                }
                                refreshed_chats = true;
                            }
                        }
                        ExtractedProtoAction::Edit {
                            chat_id,
                            target_id,
                            new_text,
                        } => {
                            let store = self.store.clone();
                            let cid = chat_id.clone();
                            let tid = Arc::clone(&target_id);
                            let text_copy = new_text.clone();
                            if let Ok(Ok(true)) = tokio::task::spawn_blocking(move || {
                                store.edit_message(&cid, tid.as_ref(), &text_copy)
                            })
                            .await
                            {
                                self.emit(BackendEvent::MessageEdited {
                                    chat_id,
                                    message_id: target_id,
                                    new_text,
                                });
                            }
                        }
                        ExtractedProtoAction::Revoke { chat_id, target_id } => {
                            let store = self.store.clone();
                            let cid = chat_id.clone();
                            let tid = Arc::clone(&target_id);
                            if let Ok(Ok(true)) = tokio::task::spawn_blocking(move || {
                                store.revoke_message(&cid, tid.as_ref())
                            })
                            .await
                            {
                                self.emit(BackendEvent::MessageRevoked {
                                    chat_id,
                                    message_id: target_id,
                                });
                            }
                        }
                        ExtractedProtoAction::Reaction {
                            chat_id,
                            target_id,
                            sender_jid,
                            emoji,
                            from_me,
                            timestamp,
                        } => {
                            let store = self.store.clone();
                            let cid = chat_id.clone();
                            let tid = Arc::clone(&target_id);
                            if let Ok(Ok(reactions)) = tokio::task::spawn_blocking(move || {
                                store.upsert_reaction(
                                    &cid,
                                    tid.as_ref(),
                                    sender_jid.as_ref(),
                                    &emoji,
                                    from_me,
                                    timestamp,
                                )
                            })
                            .await
                            {
                                self.emit(BackendEvent::MessageReactionUpdated {
                                    chat_id,
                                    message_id: target_id,
                                    reactions,
                                });
                            }
                        }
                        ExtractedProtoAction::Ignore => {}
                    }
                }
                if refreshed_chats {
                    self.emit_current_chats_page().await;
                }
            }
            Event::Receipt(receipt) => {
                let status = match receipt.r#type {
                    ReceiptType::Sent => ReceiptStatus::Sent,
                    ReceiptType::Delivered | ReceiptType::Sender => ReceiptStatus::Delivered,
                    ReceiptType::Read | ReceiptType::ReadSelf => ReceiptStatus::Read,
                    ReceiptType::Played | ReceiptType::PlayedSelf => ReceiptStatus::Played,
                    _ => return,
                };
                let chat_id = ChatId::new(receipt.source.chat.to_non_ad_string());
                for msg_id in &receipt.message_ids {
                    let store = self.store.clone();
                    let cid = chat_id.clone();
                    let mid: Arc<str> = Arc::from(msg_id.as_str());
                    let mid_clone = Arc::clone(&mid);
                    if let Ok(Ok(true)) = tokio::task::spawn_blocking(move || {
                        store.update_receipt(&cid, mid_clone.as_ref(), status)
                    })
                    .await
                    {
                        self.emit(BackendEvent::MessageReceiptUpdated {
                            chat_id: chat_id.clone(),
                            message_id: mid,
                            receipt: status,
                        });
                    }
                }
            }
            Event::ServerAck(ack) => {
                if ack.class.as_deref() == Some("message")
                    && let Some(ref from) = ack.from
                {
                    let status = if ack.error.is_some() {
                        ReceiptStatus::Failed
                    } else {
                        ReceiptStatus::Sent
                    };
                    let chat_id = ChatId::new(from.to_non_ad_string());
                    let mid: Arc<str> = Arc::from(ack.id.as_str());
                    let store = self.store.clone();
                    let cid = chat_id.clone();
                    let mid_clone = Arc::clone(&mid);
                    if let Ok(Ok(true)) = tokio::task::spawn_blocking(move || {
                        store.update_receipt(&cid, mid_clone.as_ref(), status)
                    })
                    .await
                    {
                        self.emit(BackendEvent::MessageReceiptUpdated {
                            chat_id,
                            message_id: mid,
                            receipt: status,
                        });
                    }
                }
            }
            Event::Presence(pres) => {
                let chat_id = ChatId::new(pres.from.to_non_ad_string());
                let presence = match pres.status {
                    PresenceStatus::Available => PresenceState::Online,
                    PresenceStatus::Unavailable => match pres.last_seen {
                        Some(ts) => PresenceState::LastSeen(ts.as_secs()),
                        None => PresenceState::Unknown,
                    },
                    _ => PresenceState::Unknown,
                };
                self.emit(BackendEvent::PresenceUpdated { chat_id, presence });
            }
            Event::ChatPresence(cp) => {
                let chat_id = ChatId::new(cp.source.chat.to_non_ad_string());
                let sender = cp.source.is_group.then(|| {
                    Arc::from(fallback_display_name(&cp.source.sender.to_non_ad_string()))
                });
                let presence = match cp.state {
                    ChatActivity::Typing => PresenceState::Typing { sender },
                    ChatActivity::RecordingAudio => PresenceState::RecordingAudio { sender },
                    ChatActivity::Idle | _ => PresenceState::Online,
                };
                self.emit(BackendEvent::PresenceUpdated { chat_id, presence });
            }
            Event::ArchiveUpdate(upd) => {
                let chat_id = ChatId::new(upd.jid.to_non_ad_string());
                let archived = upd.action.archived.unwrap_or(false);
                let store = self.store.clone();
                let cid = chat_id.clone();
                if tokio::task::spawn_blocking(move || store.update_chat_archive(&cid, archived))
                    .await
                    .is_ok()
                {
                    self.emit_chat_upserted(&chat_id).await;
                    self.emit_current_chats_page().await;
                }
            }
            Event::PinUpdate(upd) => {
                let chat_id = ChatId::new(upd.jid.to_non_ad_string());
                let pinned = upd.action.pinned.unwrap_or(false);
                let store = self.store.clone();
                let cid = chat_id.clone();
                if tokio::task::spawn_blocking(move || store.update_chat_pin(&cid, pinned))
                    .await
                    .is_ok()
                {
                    self.emit_chat_upserted(&chat_id).await;
                    self.emit_current_chats_page().await;
                }
            }
            Event::MuteUpdate(upd) => {
                let chat_id = ChatId::new(upd.jid.to_non_ad_string());
                let muted = upd.action.muted.unwrap_or(false);
                let mute_until = upd.action.mute_end_timestamp.filter(|&v| v > 0);
                let store = self.store.clone();
                let cid = chat_id.clone();
                if tokio::task::spawn_blocking(move || {
                    store.update_chat_mute(&cid, muted, mute_until)
                })
                .await
                .is_ok()
                {
                    self.emit_chat_upserted(&chat_id).await;
                }
            }
            Event::LockChatUpdate(upd) => {
                let chat_id = ChatId::new(upd.jid.to_non_ad_string());
                let locked = upd.action.locked.unwrap_or(false);
                let store = self.store.clone();
                let cid = chat_id.clone();
                if tokio::task::spawn_blocking(move || store.update_chat_lock(&cid, locked))
                    .await
                    .is_ok()
                {
                    self.emit_chat_upserted(&chat_id).await;
                }
            }
            Event::StarUpdate(upd) => {
                let chat_id = ChatId::new(upd.chat_jid.to_non_ad_string());
                let starred = upd.action.starred.unwrap_or(false);
                let mid: Arc<str> = Arc::from(upd.message_id.as_str());
                let store = self.store.clone();
                let cid = chat_id.clone();
                let mid_clone = Arc::clone(&mid);
                if tokio::task::spawn_blocking(move || {
                    store.set_message_starred(&cid, mid_clone.as_ref(), starred)
                })
                .await
                .is_ok()
                {
                    self.emit(BackendEvent::MessageStarred {
                        chat_id,
                        message_id: mid,
                        starred,
                    });
                }
            }
            Event::MarkChatAsReadUpdate(upd) => {
                let chat_id = ChatId::new(upd.jid.to_non_ad_string());
                let read = upd.action.read.unwrap_or(true);
                let store = self.store.clone();
                let cid = chat_id.clone();
                if tokio::task::spawn_blocking(move || store.update_chat_read(&cid, read))
                    .await
                    .is_ok()
                {
                    self.emit_chat_upserted(&chat_id).await;
                    self.emit_current_chats_page().await;
                }
            }
            Event::DeleteChatUpdate(upd) => {
                let chat_id = ChatId::new(upd.jid.to_non_ad_string());
                let store = self.store.clone();
                let cid = chat_id.clone();
                if tokio::task::spawn_blocking(move || store.delete_chat(&cid))
                    .await
                    .is_ok()
                {
                    self.emit(BackendEvent::ChatRemoved(chat_id));
                    self.emit_current_chats_page().await;
                }
            }
            Event::ClearChatUpdate(upd) => {
                let chat_id = ChatId::new(upd.jid.to_non_ad_string());
                let delete_starred = upd.delete_starred;
                let store = self.store.clone();
                let cid = chat_id.clone();
                if tokio::task::spawn_blocking(move || store.clear_chat(&cid, delete_starred))
                    .await
                    .is_ok()
                {
                    self.emit_chat_upserted(&chat_id).await;
                }
            }
            Event::DeleteMessageForMeUpdate(upd) => {
                let chat_id = ChatId::new(upd.chat_jid.to_non_ad_string());
                let mid = upd.message_id.clone();
                let store = self.store.clone();
                let cid = chat_id.clone();
                if tokio::task::spawn_blocking(move || store.delete_message(&cid, &mid))
                    .await
                    .is_ok()
                {
                    self.emit_chat_upserted(&chat_id).await;
                }
            }
            Event::FavoritesUpdate(upd) => {
                let jids: Vec<String> = upd
                    .action
                    .favorites
                    .iter()
                    .filter_map(|f| f.id.clone())
                    .collect();
                let store = self.store.clone();
                if tokio::task::spawn_blocking(move || store.replace_favorites(&jids))
                    .await
                    .is_ok()
                {
                    self.emit_current_chats_page().await;
                }
            }
            Event::ContactUpdate(upd) => {
                let jid = upd.jid.to_non_ad_string();
                let full_name = upd.action.full_name.clone();
                let first_name = upd.action.first_name.clone();
                let hidden = upd.action.lid_jid.clone();
                let key = jid.clone();
                let renamed = self
                    .with_store(move |store| {
                        if let Some(lid) = hidden {
                            store.save_lid_numbers(&[(lid, key.clone())])?;
                        }
                        store.upsert_contact(
                            &key,
                            full_name.as_deref(),
                            first_name.as_deref(),
                            None,
                        )
                    })
                    .await;
                let shown = match renamed {
                    Ok(()) => self.emit_contact_chats(&jid).await,
                    Err(err) => Err(err),
                };
                if let Err(err) = shown {
                    log::warn!("contact update failed: {err}");
                }
            }
            Event::ContactRemoved(upd) => {
                let jid = upd.jid.to_non_ad_string();
                let key = jid.clone();
                let removed = self
                    .with_store(move |store| store.remove_contact(&key))
                    .await;
                let shown = match removed {
                    Ok(()) => self.emit_contact_chats(&jid).await,
                    Err(err) => Err(err),
                };
                if let Err(err) = shown {
                    log::warn!("contact removal failed: {err}");
                }
            }
            Event::UserAboutUpdate(upd) => {
                let jid = upd.jid.to_non_ad_string();
                let status = upd.status.clone();
                let store = self.store.clone();
                let _ = tokio::task::spawn_blocking(move || store.update_user_about(&jid, &status))
                    .await;
            }
            Event::PictureUpdate(upd) => {
                self.apply_picture_change(&upd.jid.to_non_ad_string(), upd.removed)
                    .await;
            }
            Event::GroupUpdate(upd) => {
                let chat_id = ChatId::new(upd.group_jid.to_non_ad_string());
                self.refresh_group_metadata(&upd.group_jid, &chat_id).await;
            }
            Event::NewsletterLiveUpdate(_) => {}
            Event::FavoriteStickerUpdate(upd) => self.apply_favorite_sticker(upd).await,
            Event::RemoveRecentStickerUpdate(upd) => self.apply_removed_recent_sticker(upd).await,
            Event::LabelEditUpdate(_) | Event::LabelAssociationUpdate(_) => {
                if let Err(err) = self.emit_lists().await {
                    log::warn!("could not refresh chat lists: {err}");
                }
            }
            _ => {}
        }
    }

    async fn emit_chat_upserted(&self, chat_id: &ChatId) {
        let store = self.store.clone();
        let cid = chat_id.clone();
        if let Ok(Ok(Some(summary))) =
            tokio::task::spawn_blocking(move || store.get_chat_summary(&cid)).await
        {
            self.emit(BackendEvent::ChatUpserted(Box::new(summary)));
        }
    }

    async fn refresh_group_metadata(&self, group_jid: &Jid, chat_id: &ChatId) {
        let Some(ref client) = self.client else {
            return;
        };
        let Ok(meta) = client.groups().fetch_metadata(group_jid).await else {
            return;
        };
        let participants: Vec<GroupParticipantInfo> = meta
            .participants
            .iter()
            .map(|p| {
                let jid_str = p.jid.to_non_ad_string();
                let phone_display = p
                    .phone_number
                    .as_ref()
                    .and_then(|pn| phone_display_from_jid(&pn.to_non_ad_string()))
                    .or_else(|| phone_display_from_jid(&jid_str));
                let display_name = p
                    .username
                    .as_deref()
                    .map(|u| format!("@{u}"))
                    .or_else(|| phone_display.clone())
                    .unwrap_or_else(|| fallback_display_name(&jid_str));
                GroupParticipantInfo {
                    avatar_color_idx: avatar_color_index_for(&jid_str),
                    jid: Arc::from(jid_str),
                    display_name: Arc::from(display_name),
                    phone_display,
                    is_admin: p.is_admin(),
                    is_super_admin: p.is_super_admin(),
                }
            })
            .collect();
        let subject = meta.subject.as_ref().map(|s| s.as_str().to_string());
        let description = meta.description.clone();
        let ephemeral_secs = meta.ephemeral.as_ref().and_then(|e| e.expiration);

        let store = self.store.clone();
        let cid = chat_id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            store.upsert_group_metadata(
                &cid,
                subject.as_deref(),
                description.as_deref(),
                ephemeral_secs,
                &participants,
            )
        })
        .await;
    }

    async fn handle_command(&mut self, cmd: BackendCommand) -> bool {
        match cmd {
            BackendCommand::StartSession => {
                self.start_session().await;
            }
            BackendCommand::Reconnect => {
                self.shutdown_bot().await;
                self.start_session().await;
            }
            BackendCommand::RequestPairCode { phone_number } => {
                let Some(client) = self.client.clone() else {
                    self.emit_error(AppError::Pairing("Session not started yet".to_string()));
                    return true;
                };
                self.pairing.phone_error = None;
                let options = PairCodeOptions {
                    phone_number,
                    ..Default::default()
                };
                if let Err(err) = client.pair_with_code(options).await {
                    self.pairing.phone_error = Some(err.to_string());
                    self.emit(BackendEvent::AuthChanged(self.pairing.to_auth_state()));
                }
            }
            BackendCommand::CancelPairCode => {
                if let Some(ref client) = self.client {
                    client.cancel_pair_code().await;
                }
                self.pairing.pairing_code = None;
                self.pairing.pairing_code_expires_in_secs = None;
                self.pairing.phone_error = None;
                self.emit(BackendEvent::AuthChanged(self.pairing.to_auth_state()));
            }
            BackendCommand::LoadChats {
                filter,
                search,
                include_archived,
                limit,
                offset,
            } => {
                self.active_filter = filter;
                self.active_search = search.clone();
                self.active_archived = include_archived;
                let store = self.store.clone();
                match tokio::task::spawn_blocking(move || {
                    store.query_chats(filter, &search, include_archived, limit, offset)
                })
                .await
                {
                    Ok(Ok(page)) => {
                        self.queue_avatars(&page.chats);
                        self.emit(BackendEvent::ChatsLoaded {
                            chats: page.chats,
                            archived_count: page.archived_count,
                            total_unread: page.total_unread,
                        });
                    }
                    Ok(Err(err)) => self.emit_error(err),
                    Err(err) => self.emit_error(AppError::Backend(err.to_string())),
                }
            }
            BackendCommand::LoadMessages {
                chat_id,
                before_ts,
                limit,
            } => {
                if before_ts.is_none() {
                    self.media_cache.clear_chat_previews(None);
                }
                let store = self.store.clone();
                let cid = chat_id.clone();
                match tokio::task::spawn_blocking(move || {
                    store.query_messages(&cid, before_ts, limit)
                })
                .await
                {
                    Ok(Ok((messages, has_more_local))) => {
                        self.emit(BackendEvent::MessagesLoaded {
                            chat_id,
                            messages,
                            has_more_local,
                            prepend: before_ts.is_some(),
                        });
                    }
                    Ok(Err(err)) => self.emit_error(err),
                    Err(err) => self.emit_error(AppError::Backend(err.to_string())),
                }
            }
            BackendCommand::PreloadMessages { chat_ids } => {
                let pages = self
                    .with_store(move |store| {
                        chat_ids
                            .into_iter()
                            .map(|chat_id| {
                                store
                                    .query_messages(&chat_id, None, ACTIVE_MESSAGE_WINDOW_LIMIT)
                                    .map(|(messages, has_more_local)| MessagePage {
                                        chat_id,
                                        messages,
                                        has_more_local,
                                    })
                            })
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .await;
                match pages {
                    Ok(pages) => self.emit(BackendEvent::MessagesPreloaded(pages)),
                    Err(err) => log::warn!("messages not preloaded: {err}"),
                }
            }
            BackendCommand::FetchOlderHistory {
                chat_id,
                oldest_msg_id,
                oldest_ts,
                count,
            } => {
                let Some(client) = self.client.clone() else {
                    return true;
                };
                let Ok(jid) = chat_id.as_str().parse::<Jid>() else {
                    return true;
                };
                let store = self.store.clone();
                let cid = chat_id.clone();
                let mid = oldest_msg_id.to_string();
                let from_me = tokio::task::spawn_blocking(move || {
                    store.get_message_from_me(&cid, &mid).ok().flatten()
                })
                .await
                .ok()
                .flatten()
                .unwrap_or(false);
                let count = count.min(100);
                let request_id = client.generate_message_id();
                self.pending_older_history.insert(
                    request_id.as_str().to_owned(),
                    PendingOlderHistory {
                        chat_id: chat_id.clone(),
                        before_ts: oldest_ts,
                        limit: count as usize,
                        requested_at: Instant::now(),
                    },
                );
                if let Err(err) = client
                    .fetch_message_history_with_id(
                        &jid,
                        oldest_msg_id.as_ref(),
                        from_me,
                        oldest_ts.saturating_mul(1000),
                        count as i32,
                        &request_id,
                    )
                    .await
                {
                    self.pending_older_history.remove(request_id.as_str());
                    self.emit_error(AppError::Protocol(format!("fetch older history: {err}")));
                    self.emit(BackendEvent::MessagesLoaded {
                        chat_id,
                        messages: Vec::new(),
                        has_more_local: false,
                        prepend: true,
                    });
                }
            }
            BackendCommand::SearchMessagesInChat {
                chat_id,
                query,
                limit,
            } => {
                let store = self.store.clone();
                let cid = chat_id.clone();
                let q = query.clone();
                match tokio::task::spawn_blocking(move || {
                    store.search_messages_in_chat(&cid, &q, limit)
                })
                .await
                {
                    Ok(Ok(results)) => {
                        self.emit(BackendEvent::SearchResults {
                            chat_id,
                            query,
                            results,
                        });
                    }
                    Ok(Err(err)) => self.emit_error(err),
                    Err(err) => self.emit_error(AppError::Backend(err.to_string())),
                }
            }
            BackendCommand::LoadChatDetails { chat_id } => {
                let store = self.store.clone();
                let cid = chat_id.clone();
                if let Ok(Ok(Some(details))) =
                    tokio::task::spawn_blocking(move || store.load_chat_details(&cid)).await
                {
                    self.emit(BackendEvent::ChatDetailsLoaded(Box::new(details)));
                }
                if let Some(ref client) = self.client
                    && let Ok(jid) = chat_id.as_str().parse::<Jid>()
                {
                    if jid.is_group() {
                        self.refresh_group_metadata(&jid, &chat_id).await;
                    } else {
                        if let Ok(info_map) = client
                            .contacts()
                            .get_user_info(std::slice::from_ref(&jid))
                            .await
                            && let Some(info) = info_map.get(&jid)
                            && let Some(ref status) = info.status
                        {
                            let store = self.store.clone();
                            let j = chat_id.as_str().to_string();
                            let s = status.clone();
                            let _ = tokio::task::spawn_blocking(move || {
                                store.update_user_about(&j, &s)
                            })
                            .await;
                        }
                        if let Ok(blocked) = client.blocking().is_blocked(&jid).await {
                            let store = self.store.clone();
                            let cid = chat_id.clone();
                            let _ = tokio::task::spawn_blocking(move || {
                                store.update_chat_blocked(&cid, blocked)
                            })
                            .await;
                        }
                    }
                    self.refresh_avatar(chat_id.clone());
                    let store = self.store.clone();
                    let cid = chat_id.clone();
                    if let Ok(Ok(Some(details))) =
                        tokio::task::spawn_blocking(move || store.load_chat_details(&cid)).await
                    {
                        self.emit(BackendEvent::ChatDetailsLoaded(Box::new(details)));
                    }
                }
            }
            BackendCommand::LoadStarredMessages => {
                let store = self.store.clone();
                match tokio::task::spawn_blocking(move || store.query_starred_messages()).await {
                    Ok(Ok(items)) => self.emit(BackendEvent::StarredMessagesLoaded(items)),
                    Ok(Err(err)) => self.emit_error(err),
                    Err(err) => self.emit_error(AppError::Backend(err.to_string())),
                }
            }
            BackendCommand::LoadChannels => {
                let store = self.store.clone();
                if let Ok(Ok(cached)) =
                    tokio::task::spawn_blocking(move || store.load_channels()).await
                {
                    self.emit(BackendEvent::ChannelsLoaded(cached));
                }
                if self.client.is_some()
                    && let Err(err) = self.refresh_channels().await
                {
                    log::warn!("could not refresh channels: {err}");
                }
            }
            BackendCommand::LoadCommunities => {
                let store = self.store.clone();
                if let Ok(Ok(cached)) =
                    tokio::task::spawn_blocking(move || store.load_communities()).await
                {
                    self.emit(BackendEvent::CommunitiesLoaded(cached));
                }
                if let Some(ref client) = self.client
                    && let Ok(overviews) = client.community().list_participating().await
                {
                    let mut communities = Vec::with_capacity(overviews.len());
                    for ov in overviews {
                        let subgroups_raw = client
                            .community()
                            .get_subgroups(&ov.id)
                            .await
                            .unwrap_or_default();
                        let subgroups: Vec<ChatSummary> = subgroups_raw
                            .into_iter()
                            .map(|sg| ChatSummary {
                                id: ChatId::new(sg.id.to_non_ad_string()),
                                title: Arc::from(sg.subject),
                                is_group: true,
                                is_archived: false,
                                is_pinned: false,
                                is_muted: false,
                                mute_until_ts: None,
                                is_favorite: false,
                                is_locked: false,
                                unread_count: 0,
                                last_message_preview: String::new(),
                                last_message_ts: sg.creation.unwrap_or(0) as i64,
                                last_message_from_me: false,
                                last_message_receipt: None,
                                last_message_media_tag: None,
                                presence: PresenceState::Unknown,
                                avatar_path: None,
                                avatar_id: None,
                                identity: Default::default(),
                            })
                            .collect();
                        let jid_str = ov.id.to_non_ad_string();
                        communities.push(CommunitySummary {
                            avatar_color_idx: avatar_color_index_for(&jid_str),
                            id: ChatId::new(jid_str),
                            name: Arc::from(
                                ov.subject
                                    .unwrap_or_else(|| fallback_display_name(&ov.id.to_string())),
                            ),
                            description: String::new(),
                            subgroup_count: subgroups.len() as u32,
                            subgroups,
                        });
                    }
                    let store = self.store.clone();
                    let to_save = communities.clone();
                    let _ = tokio::task::spawn_blocking(move || store.upsert_communities(&to_save))
                        .await;
                    self.emit(BackendEvent::CommunitiesLoaded(communities));
                }
            }
            BackendCommand::SendText {
                chat_id,
                text,
                reply_to,
                temp_id,
            } => {
                let Some(ref client) = self.client else {
                    self.emit(BackendEvent::MessageSendFailed {
                        chat_id,
                        temp_id,
                        error: "Not connected".to_string(),
                    });
                    return true;
                };
                let Ok(jid) = chat_id.as_str().parse::<Jid>() else {
                    self.emit(BackendEvent::MessageSendFailed {
                        chat_id,
                        temp_id,
                        error: "Invalid chat JID".to_string(),
                    });
                    return true;
                };
                let own_jid: Arc<str> =
                    Arc::from(self.own_jid_string().unwrap_or_else(|| "me".to_string()));
                let now_ts = wacore::time::now_secs();
                let optimistic = UiMessage {
                    id: Arc::clone(&temp_id),
                    chat_id: chat_id.clone(),
                    sender_jid: Arc::clone(&own_jid),
                    sender_name: Arc::from("You"),
                    sender_color_idx: avatar_color_index_for(&own_jid),
                    from_me: true,
                    timestamp: now_ts,
                    content: MessageContent::Text(text.clone()),
                    receipt: ReceiptStatus::Pending,
                    is_edited: false,
                    is_starred: false,
                    is_forwarded: false,
                    quoted: reply_to.clone(),
                    reactions: Vec::new(),
                };
                let store = self.store.clone();
                let opt_clone = optimistic.clone();
                let _ =
                    tokio::task::spawn_blocking(move || store.upsert_message(&opt_clone, false))
                        .await;

                let proto = build_outbound_text_proto(&text, reply_to.as_ref(), &jid);
                match client.send(SendRequest::new(&jid, proto)).await {
                    Ok(sent) => {
                        let server_id: Arc<str> = Arc::from(sent.message_id.as_str());
                        let store = self.store.clone();
                        let cid = chat_id.clone();
                        let tid = Arc::clone(&temp_id);
                        let sid = Arc::clone(&server_id);
                        let _ = tokio::task::spawn_blocking(move || {
                            store.confirm_sent_message(
                                &cid,
                                tid.as_ref(),
                                sid.as_ref(),
                                ReceiptStatus::Sent,
                            )
                        })
                        .await;
                        self.emit(BackendEvent::MessageSentConfirmed {
                            chat_id: chat_id.clone(),
                            temp_id,
                            server_id,
                            receipt: ReceiptStatus::Sent,
                        });
                        self.emit_chat_upserted(&chat_id).await;
                    }
                    Err(err) => {
                        let store = self.store.clone();
                        let cid = chat_id.clone();
                        let tid = Arc::clone(&temp_id);
                        let _ = tokio::task::spawn_blocking(move || {
                            store.update_receipt(&cid, tid.as_ref(), ReceiptStatus::Failed)
                        })
                        .await;
                        self.emit(BackendEvent::MessageSendFailed {
                            chat_id,
                            temp_id,
                            error: err.to_string(),
                        });
                    }
                }
            }
            BackendCommand::EditMessage {
                chat_id,
                message_id,
                new_text,
            } => {
                let Some(ref client) = self.client else {
                    self.emit_error(AppError::Send("Not connected".to_string()));
                    return true;
                };
                let Ok(jid) = chat_id.as_str().parse::<Jid>() else {
                    self.emit_error(AppError::Send("Invalid chat JID".to_string()));
                    return true;
                };
                let Ok(mid) = MessageId::new(message_id.as_ref()) else {
                    self.emit_error(AppError::Send("Invalid message ID".to_string()));
                    return true;
                };
                let Ok(target) = MessageRef::new(&jid, mid, None, true) else {
                    self.emit_error(AppError::Send("Invalid edit target".to_string()));
                    return true;
                };
                match client
                    .edit_message(EditRequest::new(target, wa::Message::text(&new_text)))
                    .await
                {
                    Ok(_) => {
                        let store = self.store.clone();
                        let cid = chat_id.clone();
                        let mid_str = Arc::clone(&message_id);
                        let text_clone = new_text.clone();
                        let _ = tokio::task::spawn_blocking(move || {
                            store.edit_message(&cid, mid_str.as_ref(), &text_clone)
                        })
                        .await;
                        self.emit(BackendEvent::MessageEdited {
                            chat_id: chat_id.clone(),
                            message_id,
                            new_text,
                        });
                        self.emit_chat_upserted(&chat_id).await;
                    }
                    Err(err) => self.emit_error(AppError::Send(format!("edit failed: {err}"))),
                }
            }
            BackendCommand::RevokeMessage {
                chat_id,
                message_id,
                sender_jid,
                from_me,
            } => {
                let Some(ref client) = self.client else {
                    self.emit_error(AppError::Send("Not connected".to_string()));
                    return true;
                };
                let Ok(jid) = chat_id.as_str().parse::<Jid>() else {
                    return true;
                };
                let Ok(mid) = MessageId::new(message_id.as_ref()) else {
                    return true;
                };
                let sender = sender_jid.as_ref().parse::<Jid>().ok();
                let Ok(target) = MessageRef::new(&jid, mid, sender.as_ref(), from_me) else {
                    self.emit_error(AppError::Send("Invalid revoke target".to_string()));
                    return true;
                };
                match client.revoke_message(&target).await {
                    Ok(_) => {
                        let store = self.store.clone();
                        let cid = chat_id.clone();
                        let mid_str = Arc::clone(&message_id);
                        let _ = tokio::task::spawn_blocking(move || {
                            store.revoke_message(&cid, mid_str.as_ref())
                        })
                        .await;
                        self.emit(BackendEvent::MessageRevoked {
                            chat_id: chat_id.clone(),
                            message_id,
                        });
                        self.emit_chat_upserted(&chat_id).await;
                    }
                    Err(err) => self.emit_error(AppError::Send(format!("revoke failed: {err}"))),
                }
            }
            BackendCommand::DeleteMessageForMe {
                chat_id,
                message_id,
                from_me,
                sender_jid,
            } => {
                if let Some(ref client) = self.client
                    && let Ok(jid) = chat_id.as_str().parse::<Jid>()
                    && let Ok(mid) = MessageId::new(message_id.as_ref())
                {
                    let sender = participant_for_delete(&jid, &sender_jid, from_me);
                    let result = match MessageRef::new(&jid, mid, sender.as_ref(), from_me) {
                        Ok(target) => client
                            .chat_actions()
                            .delete_message_for_me(&target, false, None)
                            .await
                            .map_err(|e| e.to_string()),
                        Err(err) => Err(err.to_string()),
                    };
                    if let Err(err) = result {
                        self.emit_error(AppError::Protocol(format!("delete for me: {err}")));
                    }
                }
                let store = self.store.clone();
                let cid = chat_id.clone();
                let mid = message_id.to_string();
                let _ = tokio::task::spawn_blocking(move || store.delete_message(&cid, &mid)).await;
                self.emit_chat_upserted(&chat_id).await;
            }
            BackendCommand::SendReaction {
                chat_id,
                message_id,
                sender_jid,
                from_me,
                emoji,
            } => {
                let Some(ref client) = self.client else {
                    self.emit_error(AppError::Send("Not connected".to_string()));
                    return true;
                };
                let Ok(jid) = chat_id.as_str().parse::<Jid>() else {
                    return true;
                };
                let Ok(mid) = MessageId::new(message_id.as_ref()) else {
                    return true;
                };
                let sender = sender_jid.as_ref().parse::<Jid>().ok();
                let Ok(target) = MessageRef::new(&jid, mid, sender.as_ref(), from_me) else {
                    self.emit_error(AppError::Send("Invalid reaction target".to_string()));
                    return true;
                };
                match client.send_reaction(&target, &emoji).await {
                    Ok(_) => {
                        let own = self.own_jid_string().unwrap_or_else(|| "me".to_string());
                        let now_ms = wacore::time::now_millis();
                        let store = self.store.clone();
                        let cid = chat_id.clone();
                        let mid_str = Arc::clone(&message_id);
                        if let Ok(Ok(reactions)) = tokio::task::spawn_blocking(move || {
                            store.upsert_reaction(
                                &cid,
                                mid_str.as_ref(),
                                &own,
                                &emoji,
                                true,
                                now_ms,
                            )
                        })
                        .await
                        {
                            self.emit(BackendEvent::MessageReactionUpdated {
                                chat_id,
                                message_id,
                                reactions,
                            });
                        }
                    }
                    Err(err) => self.emit_error(AppError::Send(format!("reaction failed: {err}"))),
                }
            }
            BackendCommand::SendMediaFile {
                chat_id,
                path,
                caption,
            } => {
                self.handle_send_media_file(chat_id, path, caption).await;
            }
            BackendCommand::DownloadMedia {
                chat_id,
                message_id,
            } => {
                let Some(ref client) = self.client else {
                    self.emit(BackendEvent::MediaFailed {
                        chat_id,
                        message_id,
                        error: "Not connected".to_string(),
                    });
                    return true;
                };
                let store = self.store.clone();
                let cid = chat_id.clone();
                let mid = message_id.to_string();
                let attachment = match tokio::task::spawn_blocking(move || {
                    store.get_message_media_attachment(&cid, &mid)
                })
                .await
                {
                    Ok(Ok(Some(att))) => att,
                    Ok(Ok(None)) => {
                        self.emit(BackendEvent::MediaFailed {
                            chat_id,
                            message_id,
                            error: "Attachment metadata not found".to_string(),
                        });
                        return true;
                    }
                    Ok(Err(err)) => {
                        self.emit(BackendEvent::MediaFailed {
                            chat_id,
                            message_id,
                            error: err.to_string(),
                        });
                        return true;
                    }
                    Err(err) => {
                        self.emit(BackendEvent::MediaFailed {
                            chat_id,
                            message_id,
                            error: err.to_string(),
                        });
                        return true;
                    }
                };

                match self
                    .media_cache
                    .download_attachment(client, &chat_id, message_id.as_ref(), &attachment)
                    .await
                {
                    Ok(downloaded) => {
                        let store = self.store.clone();
                        let cid = chat_id.clone();
                        let mid = Arc::clone(&message_id);
                        let lp = downloaded.local_path.clone();
                        let tp = downloaded.thumb_path.clone();
                        let _ = tokio::task::spawn_blocking(move || {
                            store.update_message_media_paths(&cid, mid.as_ref(), &lp, tp.as_deref())
                        })
                        .await;
                        self.emit(BackendEvent::MediaReady {
                            chat_id,
                            message_id,
                            local_path: downloaded.local_path,
                            thumb_path: downloaded.thumb_path,
                        });
                    }
                    Err(err) => {
                        self.emit(BackendEvent::MediaFailed {
                            chat_id,
                            message_id,
                            error: err.to_string(),
                        });
                    }
                }
            }
            BackendCommand::MarkChatRead {
                chat_id,
                message_ids,
            } => {
                if let Some(ref client) = self.client
                    && let Ok(jid) = chat_id.as_str().parse::<Jid>()
                {
                    if !message_ids.is_empty() {
                        let id_refs: Vec<&str> = message_ids.iter().map(Arc::as_ref).collect();
                        let _ = client.mark_as_read(&jid, None, &id_refs).await;
                    }
                    let _ = client
                        .chat_actions()
                        .mark_chat_as_read(&jid, true, None)
                        .await;
                }
                let store = self.store.clone();
                let cid = chat_id.clone();
                let _ =
                    tokio::task::spawn_blocking(move || store.update_chat_read(&cid, true)).await;
                self.emit_chat_upserted(&chat_id).await;
                self.emit_current_chats_page().await;
            }
            BackendCommand::MarkStatusSeen {
                status_id,
                author_jid,
            } => {
                let receipted = match (&self.client, author_jid.parse::<Jid>()) {
                    (Some(client), Ok(author)) => match client
                        .mark_as_read(
                            &Jid::status_broadcast(),
                            Some(&author),
                            &[status_id.as_ref()],
                        )
                        .await
                    {
                        Ok(()) => true,
                        Err(err) => {
                            log::warn!("status seen receipt for {status_id} failed: {err}");
                            false
                        }
                    },
                    _ => false,
                };
                if receipted {
                    let persisted = status_id.clone();
                    if let Err(err) = self
                        .with_store(move |store| store.mark_status_seen(&persisted))
                        .await
                    {
                        self.emit_error(err);
                    }
                }
            }
            BackendCommand::SendChatState { chat_id, composing } => {
                if let Some(ref client) = self.client
                    && let Ok(jid) = chat_id.as_str().parse::<Jid>()
                {
                    if composing {
                        let _ = client.chatstate().send_composing(&jid).await;
                    } else {
                        let _ = client.chatstate().send_paused(&jid).await;
                    }
                }
            }
            BackendCommand::SubscribePresence { chat_id } => {
                if !chat_id.is_group()
                    && let Some(ref client) = self.client
                    && let Ok(jid) = chat_id.as_str().parse::<Jid>()
                {
                    let _ = client.presence().subscribe(jid).await;
                }
            }
            BackendCommand::TogglePin { chat_id, pinned } => {
                if let Some(ref client) = self.client
                    && let Ok(jid) = chat_id.as_str().parse::<Jid>()
                {
                    let res = if pinned {
                        client.chat_actions().pin_chat(&jid).await
                    } else {
                        client.chat_actions().unpin_chat(&jid).await
                    };
                    if let Err(err) = res {
                        self.emit_error(AppError::Protocol(format!("pin chat: {err}")));
                        return true;
                    }
                }
                let store = self.store.clone();
                let cid = chat_id.clone();
                let _ =
                    tokio::task::spawn_blocking(move || store.update_chat_pin(&cid, pinned)).await;
                self.emit_chat_upserted(&chat_id).await;
                self.emit_current_chats_page().await;
            }
            BackendCommand::ToggleMute { chat_id, muted } => {
                if let Some(ref client) = self.client
                    && let Ok(jid) = chat_id.as_str().parse::<Jid>()
                {
                    let res = if muted {
                        client.chat_actions().mute_chat(&jid).await
                    } else {
                        client.chat_actions().unmute_chat(&jid).await
                    };
                    if let Err(err) = res {
                        self.emit_error(AppError::Protocol(format!("mute chat: {err}")));
                        return true;
                    }
                }
                let store = self.store.clone();
                let cid = chat_id.clone();
                let _ =
                    tokio::task::spawn_blocking(move || store.update_chat_mute(&cid, muted, None))
                        .await;
                self.emit_chat_upserted(&chat_id).await;
            }
            BackendCommand::ToggleArchive { chat_id, archived } => {
                if let Some(ref client) = self.client
                    && let Ok(jid) = chat_id.as_str().parse::<Jid>()
                {
                    let res = if archived {
                        client.chat_actions().archive_chat(&jid, None).await
                    } else {
                        client.chat_actions().unarchive_chat(&jid, None).await
                    };
                    if let Err(err) = res {
                        self.emit_error(AppError::Protocol(format!("archive chat: {err}")));
                        return true;
                    }
                }
                let store = self.store.clone();
                let cid = chat_id.clone();
                let _ =
                    tokio::task::spawn_blocking(move || store.update_chat_archive(&cid, archived))
                        .await;
                self.emit_chat_upserted(&chat_id).await;
                self.emit_current_chats_page().await;
            }
            BackendCommand::ToggleStar {
                chat_id,
                message_id,
                sender_jid,
                from_me,
                starred,
            } => {
                if let Some(ref client) = self.client
                    && let Ok(jid) = chat_id.as_str().parse::<Jid>()
                    && let Ok(mid) = MessageId::new(message_id.as_ref())
                {
                    let sender = sender_jid.as_ref().parse::<Jid>().ok();
                    if let Ok(target) = MessageRef::new(&jid, mid, sender.as_ref(), from_me) {
                        let res = if starred {
                            client.chat_actions().star_message(&target).await
                        } else {
                            client.chat_actions().unstar_message(&target).await
                        };
                        if let Err(err) = res {
                            self.emit_error(AppError::Protocol(format!("star message: {err}")));
                            return true;
                        }
                    }
                }
                let store = self.store.clone();
                let cid = chat_id.clone();
                let mid = Arc::clone(&message_id);
                let _ = tokio::task::spawn_blocking(move || {
                    store.set_message_starred(&cid, mid.as_ref(), starred)
                })
                .await;
                self.emit(BackendEvent::MessageStarred {
                    chat_id,
                    message_id,
                    starred,
                });
            }
            BackendCommand::ToggleBlock { chat_id, blocked } => {
                if let Some(ref client) = self.client
                    && let Ok(jid) = chat_id.as_str().parse::<Jid>()
                {
                    let res = if blocked {
                        client.blocking().block(&jid).await
                    } else {
                        client.blocking().unblock(&jid).await
                    };
                    if let Err(err) = res {
                        self.emit_error(AppError::Protocol(format!("block user: {err}")));
                        return true;
                    }
                }
                let store = self.store.clone();
                let cid = chat_id.clone();
                let _ =
                    tokio::task::spawn_blocking(move || store.update_chat_blocked(&cid, blocked))
                        .await;
                let store = self.store.clone();
                let cid = chat_id.clone();
                if let Ok(Ok(Some(details))) =
                    tokio::task::spawn_blocking(move || store.load_chat_details(&cid)).await
                {
                    self.emit(BackendEvent::ChatDetailsLoaded(Box::new(details)));
                }
            }
            BackendCommand::ClearChat { chat_id } => {
                if let Some(ref client) = self.client
                    && let Ok(jid) = chat_id.as_str().parse::<Jid>()
                    && let Err(err) = client
                        .chat_actions()
                        .clear_chat_with_options(&jid, ClearChatOptions::default(), None)
                        .await
                {
                    self.emit_error(AppError::Protocol(format!("clear chat: {err}")));
                    return true;
                }
                let store = self.store.clone();
                let cid = chat_id.clone();
                let _ = tokio::task::spawn_blocking(move || store.clear_chat(&cid, false)).await;
                self.media_cache.clear_chat_previews(Some(&chat_id));
                self.emit(BackendEvent::MessagesLoaded {
                    chat_id: chat_id.clone(),
                    messages: Vec::new(),
                    has_more_local: false,
                    prepend: false,
                });
                self.emit_chat_upserted(&chat_id).await;
            }
            BackendCommand::DeleteChat { chat_id } => {
                if let Some(ref client) = self.client
                    && let Ok(jid) = chat_id.as_str().parse::<Jid>()
                    && let Err(err) = client.chat_actions().delete_chat(&jid, false, None).await
                {
                    self.emit_error(AppError::Protocol(format!("delete chat: {err}")));
                    return true;
                }
                let store = self.store.clone();
                let cid = chat_id.clone();
                let _ = tokio::task::spawn_blocking(move || store.delete_chat(&cid)).await;
                self.media_cache.clear_chat_previews(Some(&chat_id));
                self.emit(BackendEvent::ChatRemoved(chat_id));
                self.emit_current_chats_page().await;
            }
            BackendCommand::LeaveGroup { chat_id } => {
                if let Some(ref client) = self.client
                    && let Ok(jid) = chat_id.as_str().parse::<Jid>()
                    && let Err(err) = client.groups().leave(jid).await
                {
                    self.emit_error(AppError::Protocol(format!("leave group: {err}")));
                }
            }
            BackendCommand::UpdatePushName { name } => {
                if let Some(ref client) = self.client {
                    match client.profile().set_push_name(&name).await {
                        Ok(_) => {
                            self.emit(BackendEvent::AuthChanged(self.connected_auth_state()));
                        }
                        Err(err) => {
                            self.emit_error(AppError::Protocol(format!("update push name: {err}")));
                        }
                    }
                }
            }
            BackendCommand::UpdateAboutText { text } => {
                if let Some(ref client) = self.client {
                    let profile = client.profile();
                    let result = if text.is_empty() {
                        profile.clear_text_status().await
                    } else {
                        profile
                            .set_text_status(&text, None, TextStatusExpiry::Never)
                            .await
                    };
                    match result {
                        Ok(_) => {
                            self.self_about = text;
                            self.emit(BackendEvent::AuthChanged(self.connected_auth_state()));
                        }
                        Err(err) => {
                            self.emit_error(AppError::Protocol(format!("update about: {err}")));
                        }
                    }
                }
            }
            BackendCommand::RequestMemoryStats => {
                let stats = self.sample_memory_stats().await;
                self.emit(BackendEvent::MemoryStatsUpdated(stats));
            }
            BackendCommand::Logout => self.log_out().await,
            BackendCommand::Shutdown => {
                self.shutdown_bot().await;
                return false;
            }
            BackendCommand::Feature(command) => self.handle_feature(*command).await,
            BackendCommand::Call(command) => match &self.calls {
                Some(calls) => calls.command(*command),
                None => log::warn!("call command ignored: no active session"),
            },
        }
        true
    }

    async fn handle_send_media_file(
        &self,
        chat_id: ChatId,
        path: PathBuf,
        caption: Option<String>,
    ) {
        let Some(ref client) = self.client else {
            self.emit_error(AppError::Send("Not connected".to_string()));
            return;
        };
        let Ok(jid) = chat_id.as_str().parse::<Jid>() else {
            self.emit_error(AppError::Send("Invalid chat JID".to_string()));
            return;
        };

        let path_for_read = path.clone();
        let bytes = match tokio::task::spawn_blocking(move || std::fs::read(&path_for_read)).await {
            Ok(Ok(data)) => data,
            Ok(Err(err)) => {
                self.emit_error(AppError::Io(format!("read media file: {err}")));
                return;
            }
            Err(err) => {
                self.emit_error(AppError::Io(format!("read media join: {err}")));
                return;
            }
        };

        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "attachment".to_string());
        let (kind, media_type, mime_type) = classify_local_file(&path);

        let upload = match client
            .upload(bytes, media_type, UploadOptions::default())
            .await
        {
            Ok(resp) => resp,
            Err(err) => {
                self.emit_error(AppError::Media(format!("upload failed: {err}")));
                return;
            }
        };

        let proto =
            build_outbound_media_proto(kind, &mime_type, &file_name, caption.as_deref(), &upload);
        match client.send(SendRequest::new(&jid, proto)).await {
            Ok(sent) => {
                let own_jid: Arc<str> =
                    Arc::from(self.own_jid_string().unwrap_or_else(|| "me".to_string()));
                let attachment = send::uploaded_attachment(kind, &mime_type, &upload, path);
                let ui_msg = UiMessage {
                    id: Arc::from(sent.message_id.as_str()),
                    chat_id: chat_id.clone(),
                    sender_jid: Arc::clone(&own_jid),
                    sender_name: Arc::from("You"),
                    sender_color_idx: avatar_color_index_for(&own_jid),
                    from_me: true,
                    timestamp: wacore::time::now_secs(),
                    content: MessageContent::Media {
                        attachment: Box::new(attachment),
                        caption,
                    },
                    receipt: ReceiptStatus::Sent,
                    is_edited: false,
                    is_starred: false,
                    is_forwarded: false,
                    quoted: None,
                    reactions: Vec::new(),
                };
                let store = self.store.clone();
                let msg_clone = ui_msg.clone();
                if let Ok(Ok(summary)) = tokio::task::spawn_blocking(move || {
                    let summary = store.upsert_message(&msg_clone, false)?;
                    store.save_payload(&msg_clone.chat_id, &msg_clone.id, &sent.message)?;
                    Ok::<_, AppError>(summary)
                })
                .await
                {
                    self.emit(BackendEvent::MessageUpserted(Box::new(ui_msg)));
                    self.emit(BackendEvent::ChatUpserted(Box::new(summary)));
                }
            }
            Err(err) => self.emit_error(AppError::Send(format!("send media failed: {err}"))),
        }
    }

    async fn sample_memory_stats(&self) -> MemoryStats {
        let (vm_rss_kib, rss_anon_kib, rss_file_kib) = sample_process_memory();
        let sdk_estimated_bytes = match self.client {
            Some(ref client) => client.resource_report().await.total_estimated_bytes(),
            None => 0,
        };
        let lru = self.media_cache.lru_stats();
        let db_size_bytes = self.store.db_size_bytes();

        MemoryStats {
            vm_rss_kib,
            rss_anon_kib,
            rss_file_kib,
            sdk_estimated_bytes,
            ui_cached_messages: 0,
            ui_cached_chats: 0,
            media_lru_bytes: lru.used_bytes,
            media_lru_budget_bytes: lru.budget_bytes,
            media_lru_entries: lru.entries,
            db_size_bytes,
        }
    }
}

pub async fn run_bridge(
    config: AppConfig,
    store: UiCacheStore,
    media_cache: MediaCache,
    cmd_rx: async_channel::Receiver<BackendCommand>,
    evt_tx: async_channel::Sender<BackendEvent>,
) {
    let (sdk_evt_tx, sdk_evt_rx) = async_channel::bounded::<Arc<Event>>(256);
    let mut ctx = BridgeContext::new(config, store, media_cache, evt_tx, sdk_evt_tx);

    loop {
        tokio::select! {
            cmd = cmd_rx.recv() => {
                match cmd {
                    Ok(command) => {
                        if !ctx.handle_command(command).await {
                            break;
                        }
                    }
                    Err(_) => {
                        ctx.shutdown_bot().await;
                        break;
                    }
                }
            }
            sdk_evt = sdk_evt_rx.recv() => {
                if let Ok(event) = sdk_evt {
                    ctx.handle_sdk_event(event).await;
                }
            }
        }
    }
}

fn build_outbound_text_proto(
    text: &str,
    reply_to: Option<&QuotedMessage>,
    chat_jid: &Jid,
) -> wa::Message {
    let Some(quoted) = reply_to else {
        return wa::Message::text(text);
    };
    let mut ctx = wa::ContextInfo::default();
    ctx.stanza_id = Some(quoted.message_id.to_string());
    ctx.remote_jid = Some(chat_jid.to_non_ad_string());
    ctx.quoted_message = MessageField::some(wa::Message::text(&quoted.preview));
    wa::Message::text_with_context(text, ctx)
}

pub(crate) fn local_file_kind(path: &std::path::Path) -> (MediaKind, String) {
    let (kind, _, mime_type) = classify_local_file(path);
    (kind, mime_type)
}

fn classify_local_file(path: &std::path::Path) -> (MediaKind, MediaType, String) {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" => (MediaKind::Image, MediaType::Image, "image/jpeg".to_string()),
        "png" => (MediaKind::Image, MediaType::Image, "image/png".to_string()),
        "gif" => (MediaKind::Image, MediaType::Image, "image/gif".to_string()),
        "webp" => (MediaKind::Image, MediaType::Image, "image/webp".to_string()),
        "mp4" => (MediaKind::Video, MediaType::Video, "video/mp4".to_string()),
        "webm" => (MediaKind::Video, MediaType::Video, "video/webm".to_string()),
        "ogg" | "opus" => (
            MediaKind::Audio,
            MediaType::Audio,
            "audio/ogg; codecs=opus".to_string(),
        ),
        "mp3" => (MediaKind::Audio, MediaType::Audio, "audio/mpeg".to_string()),
        "m4a" => (MediaKind::Audio, MediaType::Audio, "audio/mp4".to_string()),
        "pdf" => (
            MediaKind::Document,
            MediaType::Document,
            "application/pdf".to_string(),
        ),
        "txt" => (
            MediaKind::Document,
            MediaType::Document,
            "text/plain".to_string(),
        ),
        _ => (
            MediaKind::Document,
            MediaType::Document,
            "application/octet-stream".to_string(),
        ),
    }
}

fn build_outbound_media_proto(
    kind: MediaKind,
    mime_type: &str,
    file_name: &str,
    caption: Option<&str>,
    upload: &whatsapp_rust::upload::UploadResponse,
) -> wa::Message {
    let mut msg = wa::Message::default();
    match kind {
        MediaKind::Sticker => {
            let mut sticker = wa::message::StickerMessage::default();
            sticker.url = Some(upload.url.clone());
            sticker.direct_path = Some(upload.direct_path.clone());
            sticker.media_key = Some(upload.media_key.to_vec());
            sticker.file_enc_sha256 = Some(upload.file_enc_sha256.to_vec());
            sticker.file_sha256 = Some(upload.file_sha256.to_vec());
            sticker.file_length = Some(upload.file_length);
            sticker.media_key_timestamp = Some(upload.media_key_timestamp);
            sticker.mimetype = Some(mime_type.to_string());
            msg.sticker_message = MessageField::some(sticker);
        }
        MediaKind::Image => {
            let mut img = wa::message::ImageMessage::default();
            img.url = Some(upload.url.clone());
            img.direct_path = Some(upload.direct_path.clone());
            img.media_key = Some(upload.media_key.to_vec());
            img.file_enc_sha256 = Some(upload.file_enc_sha256.to_vec());
            img.file_sha256 = Some(upload.file_sha256.to_vec());
            img.file_length = Some(upload.file_length);
            img.media_key_timestamp = Some(upload.media_key_timestamp);
            img.mimetype = Some(mime_type.to_string());
            img.caption = caption.map(ToOwned::to_owned);
            msg.image_message = MessageField::some(img);
        }
        MediaKind::Video => {
            let mut vid = wa::message::VideoMessage::default();
            vid.url = Some(upload.url.clone());
            vid.direct_path = Some(upload.direct_path.clone());
            vid.media_key = Some(upload.media_key.to_vec());
            vid.file_enc_sha256 = Some(upload.file_enc_sha256.to_vec());
            vid.file_sha256 = Some(upload.file_sha256.to_vec());
            vid.file_length = Some(upload.file_length);
            vid.media_key_timestamp = Some(upload.media_key_timestamp);
            vid.mimetype = Some(mime_type.to_string());
            vid.caption = caption.map(ToOwned::to_owned);
            vid.streaming_sidecar = upload.streaming_sidecar.clone();
            msg.video_message = MessageField::some(vid);
        }
        MediaKind::Audio | MediaKind::VoiceNote => {
            let mut aud = wa::message::AudioMessage::default();
            aud.url = Some(upload.url.clone());
            aud.direct_path = Some(upload.direct_path.clone());
            aud.media_key = Some(upload.media_key.to_vec());
            aud.file_enc_sha256 = Some(upload.file_enc_sha256.to_vec());
            aud.file_sha256 = Some(upload.file_sha256.to_vec());
            aud.file_length = Some(upload.file_length);
            aud.media_key_timestamp = Some(upload.media_key_timestamp);
            aud.mimetype = Some(mime_type.to_string());
            aud.ptt = Some(kind == MediaKind::VoiceNote);
            aud.streaming_sidecar = upload.streaming_sidecar.clone();
            msg.audio_message = MessageField::some(aud);
        }
        MediaKind::Document => {
            let mut doc = wa::message::DocumentMessage::default();
            doc.url = Some(upload.url.clone());
            doc.direct_path = Some(upload.direct_path.clone());
            doc.media_key = Some(upload.media_key.to_vec());
            doc.file_enc_sha256 = Some(upload.file_enc_sha256.to_vec());
            doc.file_sha256 = Some(upload.file_sha256.to_vec());
            doc.file_length = Some(upload.file_length);
            doc.media_key_timestamp = Some(upload.media_key_timestamp);
            doc.mimetype = Some(mime_type.to_string());
            doc.file_name = Some(file_name.to_string());
            doc.title = Some(file_name.to_string());
            doc.caption = caption.map(ToOwned::to_owned);
            msg.document_message = MessageField::some(doc);
        }
    }
    msg
}

/// Only someone else's message in a group is addressed with its author.
fn participant_for_delete(chat: &Jid, sender_jid: &str, from_me: bool) -> Option<Jid> {
    (chat.is_group() && !from_me)
        .then(|| sender_jid.parse().ok())
        .flatten()
}

fn inbound_to_status(inbound: &wacore::types::events::InboundMessage) -> Option<StatusItem> {
    let base = inbound.message.get_base_message();
    let media_preview = media_status_preview(base);
    let has_media = media_preview.is_some();
    let text_preview = base
        .text_content()
        .map(ToOwned::to_owned)
        .or(media_preview)?;
    let bg_color_hex = base
        .extended_text_message
        .as_option()
        .and_then(|e| e.background_argb)
        .unwrap_or(0xFF1F_2C34);
    let author_jid = inbound.info.source.sender.to_non_ad_string();
    let author_name = if !inbound.info.push_name.is_empty() {
        inbound.info.push_name.to_string()
    } else {
        fallback_display_name(&author_jid)
    };
    Some(StatusItem {
        avatar_color_idx: avatar_color_index_for(&author_jid),
        id: Arc::from(inbound.info.id.as_str()),
        author_jid: Arc::from(author_jid),
        author_name: Arc::from(author_name),
        timestamp: inbound.info.timestamp.as_secs(),
        text_preview,
        bg_color_hex,
        seen: inbound.info.source.is_from_me,
        has_media,
    })
}

#[cfg(test)]
mod tests {
    use super::session_end::tests::{linked_account, run};
    use super::*;
    use wacore::types::events::{BatchOrigin, InboundMessage, MessageBatch};
    use wacore::types::message::{MessageInfo, MessageSource};

    fn status_revoke(id: &str, sender: &str) -> Arc<Event> {
        let mut key = wa::MessageKey::default();
        key.id = Some(id.to_string());
        let mut revoke = wa::message::ProtocolMessage::default();
        revoke.r#type = Some(wa::message::protocol_message::Type::REVOKE);
        revoke.key = MessageField::some(key);
        let mut message = wa::Message::default();
        message.protocol_message = MessageField::some(revoke);
        let info = MessageInfo {
            id: "revoke-1".into(),
            source: MessageSource {
                chat: "status@broadcast".parse().expect("chat"),
                sender: sender.parse().expect("sender"),
                ..Default::default()
            },
            ..Default::default()
        };
        let inbound = InboundMessage::builder()
            .message(Arc::new(message))
            .info(Arc::new(info))
            .build();
        Arc::new(Event::Messages(
            MessageBatch::builder()
                .messages(Arc::from(vec![inbound]))
                .origin(BatchOrigin::Live)
                .build(),
        ))
    }

    #[test]
    fn a_voice_status_is_kept_and_flagged_as_media() {
        let mut message = wa::Message::default();
        message.audio_message = MessageField::some(wa::message::AudioMessage::default());
        let inbound = InboundMessage::builder()
            .message(Arc::new(message))
            .info(Arc::new(MessageInfo::default()))
            .build();

        let status = inbound_to_status(&inbound).expect("status");

        assert!(status.has_media);
        assert_eq!(status.text_preview, "Voice status");
    }

    #[test]
    fn a_status_its_author_deleted_disappears() {
        let mut account = linked_account("status_revoked");

        run(account
            .ctx
            .handle_sdk_event(status_revoke("s-1", "15550100999@s.whatsapp.net")));
        assert_eq!(account.ctx.store.load_statuses(0).expect("load").len(), 1);

        run(account
            .ctx
            .handle_sdk_event(status_revoke("s-1", "15550100001@s.whatsapp.net")));

        assert!(account.ctx.store.load_statuses(0).expect("load").is_empty());
        assert!(
            account
                .drain()
                .iter()
                .any(|e| matches!(e, BackendEvent::StatusRemoved(id) if id.as_ref() == "s-1"))
        );
    }

    #[test]
    fn deleting_someone_elses_group_message_names_its_author() {
        let group: Jid = "120363000000000001@g.us".parse().expect("group");
        let direct: Jid = "15550100201@s.whatsapp.net".parse().expect("direct");
        let author = "15550100202@s.whatsapp.net";

        let participant = participant_for_delete(&group, author, false).expect("participant");
        assert_eq!(participant.to_non_ad_string(), author);
        let id = MessageId::new("3EB0AAAA").expect("id");
        assert!(MessageRef::new(&group, id, Some(&participant), false).is_ok());
        assert_eq!(participant_for_delete(&group, author, true), None);
        assert_eq!(participant_for_delete(&direct, author, false), None);
    }
}
