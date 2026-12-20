pub(crate) mod account_session;
pub mod api;
pub mod audio_devices;
pub mod calls;
pub mod capture;
pub mod client_bridge;
pub mod inline_thumbnail;
pub mod media_cache;
pub mod media_prep;
pub mod notifier;
pub mod outbound;
pub mod playback;
pub mod store;
pub mod video;

#[cfg(test)]
pub mod test_support {
    use std::path::PathBuf;

    pub fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "wa_desktop_{label}_{}_{}",
            std::process::id(),
            wacore::time::now_millis()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }
}

use crate::backend::media_cache::MediaCache;
use crate::backend::store::UiCacheStore;
use crate::model::{AppConfig, AppError, BackendCommand, BackendEvent, MemoryStats};
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use whatsapp_rust::{AppStateDownloadConfig, CacheConfig, CacheEntryConfig};

pub fn bounded_cache_config() -> CacheConfig {
    let one_hour = Some(Duration::from_secs(3600));
    let mut cfg = CacheConfig::default()
        .with_group_cache(CacheEntryConfig::new(one_hour, 128))
        .with_device_registry_cache(CacheEntryConfig::new(one_hour, 2_000))
        .with_recent_messages(CacheEntryConfig::new(Some(Duration::from_secs(300)), 0));
    cfg.app_state_downloads = AppStateDownloadConfig::new(
        8 * 1024 * 1024,
        NonZeroUsize::new(2).unwrap_or(NonZeroUsize::MIN),
    );
    cfg.session_locks_capacity = 1_024;
    cfg.chat_lanes_capacity = 512;
    cfg.group_devices_memo_capacity = 128;
    cfg.dm_devices_memo_capacity = 128;
    cfg
}

struct RuntimeGuard {
    cmd_tx: async_channel::Sender<BackendCommand>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for RuntimeGuard {
    fn drop(&mut self) {
        let _ = self.cmd_tx.try_send(BackendCommand::Shutdown);
        self.cmd_tx.close();
        if let Ok(mut guard) = self.worker.lock()
            && let Some(handle) = guard.take()
        {
            let _ = handle.join();
        }
    }
}

#[derive(Clone)]
pub struct BackendHandle {
    cmd_tx: async_channel::Sender<BackendCommand>,
    evt_rx: async_channel::Receiver<BackendEvent>,
    media_cache: MediaCache,
    pub(crate) account_session: account_session::LiveAccount,
    _guard: Arc<RuntimeGuard>,
}

impl BackendHandle {
    pub fn spawn(config: AppConfig, audio: audio_devices::AudioRouter) -> Result<Self, AppError> {
        std::fs::create_dir_all(&config.data_dir)
            .map_err(|e| AppError::Io(format!("create data_dir: {e}")))?;

        let ui_db_path = config.data_dir.join("ui_cache.db");
        let store = UiCacheStore::open(&ui_db_path)?;
        let media_cache = MediaCache::new(&config.data_dir)?;

        let (cmd_tx, cmd_rx) = async_channel::bounded(256);
        let (evt_tx, evt_rx) = async_channel::bounded(512);

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("wa-backend")
            .enable_all()
            .build()
            .map_err(|e| AppError::Backend(format!("build tokio runtime: {e}")))?;

        let account_session = account_session::LiveAccount::default();
        let live = account_session.clone();
        let media_for_bridge = media_cache.clone();
        let worker = std::thread::Builder::new()
            .name("wa-backend-driver".to_string())
            .spawn(move || {
                rt.block_on(client_bridge::run_bridge(
                    config,
                    audio,
                    store,
                    media_for_bridge,
                    live,
                    cmd_rx,
                    evt_tx,
                ));
                rt.shutdown_timeout(Duration::from_secs(2));
            })
            .map_err(|e| AppError::Backend(format!("spawn backend driver thread: {e}")))?;

        let guard = Arc::new(RuntimeGuard {
            cmd_tx: cmd_tx.clone(),
            worker: Mutex::new(Some(worker)),
        });

        Ok(Self {
            cmd_tx,
            evt_rx,
            media_cache,
            account_session,
            _guard: guard,
        })
    }

    pub fn send(&self, cmd: BackendCommand) {
        self.try_send(cmd);
    }

    pub(crate) fn try_send(&self, cmd: BackendCommand) -> bool {
        match self.cmd_tx.try_send(cmd) {
            Ok(()) => true,
            Err(err) => {
                log::warn!("backend command channel dropped/full: {err}");
                false
            }
        }
    }

    #[cfg(test)]
    pub fn with_command_receiver(
        data_dir: &std::path::Path,
    ) -> Result<(Self, async_channel::Receiver<BackendCommand>), AppError> {
        let (cmd_tx, cmd_rx) = async_channel::bounded(256);
        let (_evt_tx, evt_rx) = async_channel::bounded(1);
        let guard = Arc::new(RuntimeGuard {
            cmd_tx: cmd_tx.clone(),
            worker: Mutex::new(None),
        });
        let handle = Self {
            cmd_tx,
            evt_rx,
            media_cache: MediaCache::new(data_dir)?,
            account_session: Default::default(),
            _guard: guard,
        };
        Ok((handle, cmd_rx))
    }

    pub fn event_receiver(&self) -> async_channel::Receiver<BackendEvent> {
        self.evt_rx.clone()
    }

    pub fn media_cache(&self) -> &MediaCache {
        &self.media_cache
    }

    pub fn shutdown(&self) {
        let _ = self.cmd_tx.try_send(BackendCommand::Shutdown);
        self.cmd_tx.close();
    }
}

#[cfg(target_os = "linux")]
pub fn sample_process_memory() -> (u64, u64, u64) {
    let Ok(status) = std::fs::read_to_string("/proc/self/status") else {
        return (0, 0, 0);
    };
    let parse_kib = |key: &str| -> u64 {
        status
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .and_then(|rest| rest.trim().strip_suffix("kB"))
            .and_then(|num| num.trim().parse::<u64>().ok())
            .unwrap_or(0)
    };
    (
        parse_kib("VmRSS:"),
        parse_kib("RssAnon:"),
        parse_kib("RssFile:"),
    )
}

#[cfg(not(target_os = "linux"))]
pub fn sample_process_memory() -> (u64, u64, u64) {
    (0, 0, 0)
}

pub fn baseline_memory_stats(ui_cached_messages: usize, ui_cached_chats: usize) -> MemoryStats {
    let (vm_rss_kib, rss_anon_kib, rss_file_kib) = sample_process_memory();
    MemoryStats {
        vm_rss_kib,
        rss_anon_kib,
        rss_file_kib,
        sdk_estimated_bytes: 0,
        ui_cached_messages,
        ui_cached_chats,
        media_lru_bytes: 0,
        media_lru_budget_bytes: crate::model::MEDIA_LRU_BUDGET_BYTES,
        media_lru_entries: 0,
        db_size_bytes: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DemoMode, ThemeMode};

    #[test]
    fn backend_handle_spawns_samples_memory_and_shuts_down_cleanly() {
        let dir = std::env::temp_dir().join(format!(
            "wa_desktop_backend_test_{}_{}",
            std::process::id(),
            wacore::time::now_millis()
        ));
        let cfg = AppConfig {
            data_dir: dir.clone(),
            cache_dir: dir.join("cache"),
            demo_mode: DemoMode::Live,
            initial_theme: ThemeMode::Dark,
            phone_pair: None,
        };
        let audio = audio_devices::AudioRouter::new(Arc::new(audio_devices::system::SystemCatalog));
        let handle = BackendHandle::spawn(cfg, audio).unwrap();
        handle.send(BackendCommand::RequestMemoryStats);

        let evt = handle.event_receiver().recv_blocking().unwrap();
        match evt {
            BackendEvent::MemoryStatsUpdated(stats) => {
                assert_eq!(
                    stats.media_lru_budget_bytes,
                    crate::model::MEDIA_LRU_BUDGET_BYTES
                );
                #[cfg(target_os = "linux")]
                assert!(stats.vm_rss_kib > 0);
            }
            other => panic!("unexpected backend event: {other:?}"),
        }

        handle.shutdown();
        drop(handle);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
