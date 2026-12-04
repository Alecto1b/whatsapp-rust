use crate::model::{AppConfig, AppError, BackendCommand, BackendEvent, MemoryStats};
use std::num::NonZeroUsize;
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

#[derive(Clone)]
pub struct BackendHandle {
    cmd_tx: async_channel::Sender<BackendCommand>,
    evt_rx: async_channel::Receiver<BackendEvent>,
}

impl BackendHandle {
    pub fn spawn(_config: AppConfig) -> Result<Self, AppError> {
        let (cmd_tx, _cmd_rx) = async_channel::bounded(256);
        let (_evt_tx, evt_rx) = async_channel::bounded(512);
        Ok(Self { cmd_tx, evt_rx })
    }

    pub fn send(&self, cmd: BackendCommand) {
        if let Err(err) = self.cmd_tx.try_send(cmd) {
            log::warn!("backend command channel dropped/full: {err}");
        }
    }

    pub fn event_receiver(&self) -> async_channel::Receiver<BackendEvent> {
        self.evt_rx.clone()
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
