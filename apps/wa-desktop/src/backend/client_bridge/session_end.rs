use super::{BridgeContext, PairingUiState};
use crate::backend::media_cache::MediaCache;
use crate::backend::store::UiCacheStore;
use crate::model::{AppError, AuthState, BackendEvent};
use std::path::Path;
use wacore::iq::devices::RemoveCompanionDeviceSpec;

const SESSION_FILES: [&str; 4] = [
    "whatsapp.db",
    "whatsapp.db-wal",
    "whatsapp.db-shm",
    "call_log.json",
];
const ACCOUNT_CACHE_DIRS: [&str; 3] = ["stickers", "capture", super::own_photo::PROFILE_DIR];

impl BridgeContext {
    pub(super) async fn log_out(&mut self) {
        let reason = "Logged out by user".to_string();
        match self.client.clone().map(|client| (client.pn(), client)) {
            // No account is linked, so the server has nothing to remove and no
            // connection would ever change that.
            Some((None, _)) => self.end_session(reason).await,
            Some((Some(jid), client)) if client.is_logged_in() => {
                match client.execute(RemoveCompanionDeviceSpec::new(&jid)).await {
                    Ok(()) => self.end_session(reason).await,
                    Err(err) => self.emit_error(AppError::Protocol(format!("log out: {err}"))),
                }
            }
            _ => self.emit_error(AppError::Protocol(
                "Connect to the internet before logging out".to_string(),
            )),
        }
    }

    pub(super) async fn end_session(&mut self, reason: String) {
        self.media_sends.abort_all();
        while self.media_sends.join_next().await.is_some() {}
        self.photo_tasks.stop_all().await;
        self.shutdown_bot().await;
        self.pairing = PairingUiState::default();
        self.self_about.clear();
        self.requested_avatars = Default::default();
        self.pending_older_history = Default::default();

        let store = self.store.clone();
        let media = self.media_cache.clone();
        let data_dir = self.config.data_dir.clone();
        let cache_dir = self.config.cache_dir.clone();
        let erased = tokio::task::spawn_blocking(move || {
            erase_account_data(&store, &media, &data_dir, &cache_dir)
        })
        .await
        .unwrap_or_else(|err| Err(AppError::Io(format!("erase account data: {err}"))));
        if let Err(err) = erased {
            self.emit_error(err);
        }

        self.emit(BackendEvent::AccountRemoved);
        self.emit(BackendEvent::AuthChanged(AuthState::LoggedOut { reason }));
    }
}

/// Every step runs even if an earlier one fails, so as little as possible is left behind.
fn erase_account_data(
    store: &UiCacheStore,
    media: &MediaCache,
    data_dir: &Path,
    cache_dir: &Path,
) -> Result<(), AppError> {
    let files = SESSION_FILES.map(|name| removed(std::fs::remove_file(data_dir.join(name))));
    let dirs =
        ACCOUNT_CACHE_DIRS.map(|name| removed(std::fs::remove_dir_all(cache_dir.join(name))));
    let stores = [store.wipe_account_data(), media.erase()];
    files.into_iter().chain(dirs).chain(stores).collect()
}

fn removed(result: std::io::Result<()>) -> Result<(), AppError> {
    match result {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
            Err(AppError::Io(format!("erase account data: {err}")))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::BridgeContext;
    use crate::backend::audio_devices::{AudioRouter, system::SystemCatalog};
    use crate::backend::media_cache::MediaCache;
    use crate::backend::store::UiCacheStore;
    use crate::backend::test_support::temp_dir;
    use crate::model::{
        AppConfig, AuthState, BackendCommand, BackendEvent, ChatFilter, ChatId, DemoMode,
        MessageContent, ReceiptStatus, StatusItem, ThemeMode, UiMessage,
    };
    use std::path::PathBuf;
    use std::sync::Arc;
    use wacore::store::DeviceCommand;
    use wacore::types::events::{ConnectFailureReason, Event, LoggedOut};
    use wacore_binary::Jid;
    use whatsapp_rust::Client;
    use whatsapp_rust::bot::Bot;
    use whatsapp_rust::http::UreqHttpClient;
    use whatsapp_rust::store::SqliteStore;
    use whatsapp_rust::transport::TokioWebSocketTransportFactory;

    pub(in crate::backend::client_bridge) struct Account {
        pub(in crate::backend::client_bridge) ctx: BridgeContext,
        events: async_channel::Receiver<BackendEvent>,
        data: PathBuf,
        cache: PathBuf,
    }

    impl Account {
        fn account_files(&self) -> [PathBuf; 6] {
            [
                self.data.join("whatsapp.db"),
                self.data.join("whatsapp.db-wal"),
                self.data.join("call_log.json"),
                self.data.join("media/files/photo.jpg"),
                self.cache.join("stickers/sticker.webp"),
                self.cache.join("profile/profile_1700000001.jpg"),
            ]
        }

        fn cached_rows(&self) -> (usize, usize) {
            let chats = self
                .ctx
                .store
                .query_chats(ChatFilter::All, "", false, 50, 0)
                .expect("chats");
            let statuses = self.ctx.store.load_statuses(0).expect("statuses");
            (chats.chats.len(), statuses.len())
        }

        pub(in crate::backend::client_bridge) fn drain(&self) -> Vec<BackendEvent> {
            std::iter::from_fn(|| self.events.try_recv().ok()).collect()
        }
    }

    pub(in crate::backend::client_bridge) fn linked_account(label: &str) -> Account {
        let root = temp_dir(label);
        let (data, cache) = (root.join("data"), root.join("cache"));
        std::fs::create_dir_all(cache.join("stickers")).expect("cache dir");
        std::fs::create_dir_all(cache.join("profile")).expect("cache dir");
        let media = MediaCache::new(&data).expect("media cache");
        let store = UiCacheStore::open(&data.join("ui_cache.db")).expect("store");
        let chat_id = ChatId::from("15550100001@s.whatsapp.net");
        store
            .upsert_message(
                &UiMessage {
                    id: Arc::from("m-1"),
                    chat_id,
                    sender_jid: Arc::from("15550100001@s.whatsapp.net"),
                    sender_name: Arc::from("Maya Chen"),
                    sender_color_idx: 0,
                    from_me: false,
                    timestamp: 1_800_000_000,
                    content: MessageContent::Text("hi".to_string()),
                    receipt: ReceiptStatus::Delivered,
                    is_edited: false,
                    is_starred: false,
                    is_forwarded: false,
                    quoted: None,
                    reactions: Vec::new(),
                },
                true,
            )
            .expect("message");
        store
            .upsert_status(&StatusItem {
                id: Arc::from("s-1"),
                author_jid: Arc::from("15550100001@s.whatsapp.net"),
                author_name: Arc::from("Maya Chen"),
                timestamp: 1_800_000_000,
                text_preview: "at the beach".to_string(),
                bg_color_hex: 0,
                seen: false,
                avatar_color_idx: 0,
                has_media: false,
            })
            .expect("status");

        let (evt_tx, events) = async_channel::unbounded();
        let (sdk_evt_tx, _sdk_events) = async_channel::bounded(1);
        let config = AppConfig {
            data_dir: data.clone(),
            cache_dir: cache.clone(),
            demo_mode: DemoMode::Live,
            initial_theme: ThemeMode::Dark,
            phone_pair: None,
        };
        let account = Account {
            ctx: BridgeContext::new(
                config,
                AudioRouter::new(Arc::new(SystemCatalog)),
                store,
                media,
                evt_tx,
                sdk_evt_tx,
            ),
            events,
            data,
            cache,
        };
        for file in account.account_files() {
            std::fs::write(file, b"account data").expect("account file");
        }
        std::fs::write(account.data.join("preferences.json"), b"{}").expect("preferences");
        account
    }

    pub(in crate::backend::client_bridge) fn run<F: Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime")
            .block_on(future)
    }

    fn unlinked_by_the_server() -> Arc<Event> {
        Arc::new(Event::LoggedOut(Box::new(
            LoggedOut::builder()
                .on_connect(true)
                .reason(ConnectFailureReason::LoggedOut)
                .build(),
        )))
    }

    #[test]
    fn being_unlinked_removes_the_account_from_this_computer() {
        let mut account = linked_account("unlinked");

        run(account.ctx.handle_sdk_event(unlinked_by_the_server()));

        assert_eq!(account.cached_rows(), (0, 0));
        for file in account.account_files() {
            assert!(!file.exists(), "{} survived", file.display());
        }
        assert!(account.data.join("preferences.json").exists());
        let events = account.drain();
        let removed = events
            .iter()
            .position(|e| matches!(e, BackendEvent::AccountRemoved))
            .expect("account removed");
        assert!(
            events[removed..]
                .iter()
                .any(|e| matches!(e, BackendEvent::AuthChanged(AuthState::LoggedOut { .. })))
        );
    }

    /// A client over its own store that never connects, like one started offline.
    async fn offline_client(label: &str, number: Option<Jid>) -> Arc<Client> {
        let path = temp_dir(label).join("device.db");
        let store = SqliteStore::open(path.to_string_lossy().as_ref())
            .await
            .expect("device store");
        let bot = Bot::builder()
            .with_backend(store)
            .with_transport_factory(TokioWebSocketTransportFactory::new())
            .with_http_client(UreqHttpClient::new())
            .build()
            .await
            .expect("bot");
        let client = bot.client();
        if let Some(number) = number {
            client
                .persistence_manager()
                .process_command(DeviceCommand::SetId(Some(number)))
                .await;
        }
        client
    }

    #[test]
    fn logging_out_with_no_linked_account_ends_the_session_here() {
        let mut account = linked_account("logout_unlinked");

        run(async {
            account.ctx.client = Some(offline_client("logout_unlinked_device", None).await);
            account.ctx.handle_command(BackendCommand::Logout).await;
        });

        assert_eq!(account.cached_rows(), (0, 0));
        for file in account.account_files() {
            assert!(!file.exists(), "{} survived", file.display());
        }
        let events = account.drain();
        assert!(
            events
                .iter()
                .any(|e| matches!(e, BackendEvent::AccountRemoved))
        );
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, BackendEvent::ToastError(_)))
        );
    }

    #[test]
    fn a_linked_account_that_is_offline_is_not_removed() {
        let mut account = linked_account("logout_linked_offline");
        let number: Jid = "15550100001@s.whatsapp.net".parse().expect("jid");

        run(async {
            account.ctx.client =
                Some(offline_client("logout_linked_offline_device", Some(number)).await);
            account.ctx.handle_command(BackendCommand::Logout).await;
        });

        assert_eq!(account.cached_rows(), (1, 1));
        assert!(
            account
                .drain()
                .iter()
                .any(|e| matches!(e, BackendEvent::ToastError(_)))
        );
    }

    #[test]
    fn logging_out_without_a_connection_keeps_the_account_and_says_why() {
        let mut account = linked_account("logout_offline");

        run(account.ctx.handle_command(BackendCommand::Logout));

        assert_eq!(account.cached_rows(), (1, 1));
        for file in account.account_files() {
            assert!(file.exists(), "{} was deleted", file.display());
        }
        let events = account.drain();
        assert!(
            events
                .iter()
                .any(|e| matches!(e, BackendEvent::ToastError(_)))
        );
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, BackendEvent::AuthChanged(_)))
        );
    }
}
