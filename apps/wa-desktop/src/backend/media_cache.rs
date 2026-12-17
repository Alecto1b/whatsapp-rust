use crate::model::{AppError, ChatId, MEDIA_LRU_BUDGET_BYTES, MediaAttachment, MediaKind};
use iced::widget::image::Handle;
use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use whatsapp_rust::Client;
use whatsapp_rust::download::{DownloadLimits, DownloadParams, MediaType};

pub const AVATAR_MAX_DIM: u32 = 96;
pub const PREVIEW_MAX_WIDTH: u32 = 480;
pub const PREVIEW_MAX_HEIGHT: u32 = 960;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MediaCacheKey {
    Avatar(ChatId),
    ChatPreview {
        chat_id: ChatId,
        message_id: Arc<str>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaLruStats {
    pub used_bytes: usize,
    pub budget_bytes: usize,
    pub entries: usize,
}

struct LruEntry {
    handle: Handle,
    byte_size: usize,
    tick: u64,
}

pub struct MediaImageLru {
    budget_bytes: usize,
    used_bytes: usize,
    next_tick: u64,
    entries: HashMap<MediaCacheKey, LruEntry>,
    order: BTreeMap<u64, MediaCacheKey>,
}

impl MediaImageLru {
    pub fn new(budget_bytes: usize) -> Self {
        Self {
            budget_bytes,
            used_bytes: 0,
            next_tick: 1,
            entries: HashMap::new(),
            order: BTreeMap::new(),
        }
    }

    pub fn stats(&self) -> MediaLruStats {
        MediaLruStats {
            used_bytes: self.used_bytes,
            budget_bytes: self.budget_bytes,
            entries: self.entries.len(),
        }
    }

    pub fn get(&mut self, key: &MediaCacheKey) -> Option<Handle> {
        let new_tick = self.next_tick;
        let entry = self.entries.get_mut(key)?;
        self.next_tick = new_tick.wrapping_add(1);
        let old_tick = entry.tick;
        entry.tick = new_tick;
        let handle = entry.handle.clone();
        self.order.remove(&old_tick);
        self.order.insert(new_tick, key.clone());
        Some(handle)
    }

    pub fn insert_rgba(
        &mut self,
        key: MediaCacheKey,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    ) -> Handle {
        let byte_size = rgba.len();
        let handle = Handle::from_rgba(width, height, rgba);
        self.insert_handle(key, handle.clone(), byte_size);
        handle
    }

    pub fn insert_handle(&mut self, key: MediaCacheKey, handle: Handle, byte_size: usize) -> bool {
        self.remove(&key);
        if byte_size > self.budget_bytes {
            return false;
        }
        let target = self.budget_bytes.saturating_sub(byte_size);
        self.evict_to_budget(target);

        let tick = self.alloc_tick();
        self.used_bytes = self.used_bytes.saturating_add(byte_size);
        self.order.insert(tick, key.clone());
        self.entries.insert(
            key,
            LruEntry {
                handle,
                byte_size,
                tick,
            },
        );
        true
    }

    pub fn remove(&mut self, key: &MediaCacheKey) -> bool {
        let Some(entry) = self.entries.remove(key) else {
            return false;
        };
        self.order.remove(&entry.tick);
        self.used_bytes = self.used_bytes.saturating_sub(entry.byte_size);
        true
    }

    pub fn evict_to_budget(&mut self, target_bytes: usize) {
        while self.used_bytes > target_bytes {
            let Some((&oldest_tick, _)) = self.order.iter().next() else {
                break;
            };
            let Some(key) = self.order.remove(&oldest_tick) else {
                break;
            };
            if let Some(entry) = self.entries.remove(&key) {
                self.used_bytes = self.used_bytes.saturating_sub(entry.byte_size);
            }
        }
    }

    pub fn clear_chat_previews(&mut self, chat_id: Option<&ChatId>) {
        let keys_to_remove: Vec<MediaCacheKey> = self
            .entries
            .keys()
            .filter(|key| match (key, chat_id) {
                (MediaCacheKey::ChatPreview { chat_id: c, .. }, Some(target)) => c == target,
                (MediaCacheKey::ChatPreview { .. }, None) => true,
                (MediaCacheKey::Avatar(_), _) => false,
            })
            .cloned()
            .collect();
        for key in keys_to_remove {
            self.remove(&key);
        }
    }

    fn alloc_tick(&mut self) -> u64 {
        let tick = self.next_tick;
        self.next_tick = self.next_tick.wrapping_add(1);
        tick
    }
}

#[derive(Clone)]
pub struct MediaCache {
    files_dir: PathBuf,
    thumbs_dir: PathBuf,
    avatars_dir: PathBuf,
    avatar_turns: AvatarTurns,
    lru: Arc<Mutex<MediaImageLru>>,
    attachment_writer: Arc<tokio::sync::Mutex<()>>,
}

/// Taken when a chat's photo is asked for. Only the newest one may store it.
pub struct AvatarTicket {
    chat_id: ChatId,
    turn: u64,
}

/// The latest ticket of each chat, locked while a photo is written or removed.
type AvatarTurns = Arc<Mutex<HashMap<ChatId, u64>>>;

fn next_turn(turns: &mut HashMap<ChatId, u64>, chat_id: &ChatId) -> u64 {
    let turn = turns.entry(chat_id.clone()).or_default();
    *turn += 1;
    *turn
}

#[derive(Debug, Clone)]
pub struct DownloadedMedia {
    pub local_path: PathBuf,
    pub thumb_path: Option<PathBuf>,
}

impl MediaCache {
    pub fn new(data_dir: &Path) -> Result<Self, AppError> {
        let media_root = data_dir.join("media");
        let files_dir = media_root.join("files");
        let thumbs_dir = media_root.join("thumbs");
        let avatars_dir = media_root.join("avatars");

        std::fs::create_dir_all(&files_dir)
            .map_err(|e| AppError::Io(format!("create media/files dir: {e}")))?;
        std::fs::create_dir_all(&thumbs_dir)
            .map_err(|e| AppError::Io(format!("create media/thumbs dir: {e}")))?;
        std::fs::create_dir_all(&avatars_dir)
            .map_err(|e| AppError::Io(format!("create media/avatars dir: {e}")))?;

        Ok(Self {
            files_dir,
            thumbs_dir,
            avatars_dir,
            avatar_turns: AvatarTurns::default(),
            lru: Arc::new(Mutex::new(MediaImageLru::new(MEDIA_LRU_BUDGET_BYTES))),
            attachment_writer: Default::default(),
        })
    }

    pub fn lru_stats(&self) -> MediaLruStats {
        self.lru
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .stats()
    }

    pub fn get_cached_handle(&self, key: &MediaCacheKey) -> Option<Handle> {
        self.lru
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(key)
    }

    pub fn erase(&self) -> Result<(), AppError> {
        *self
            .lru
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            MediaImageLru::new(MEDIA_LRU_BUDGET_BYTES);
        [&self.files_dir, &self.thumbs_dir, &self.avatars_dir]
            .into_iter()
            .try_for_each(|dir| {
                std::fs::read_dir(dir)?.try_for_each(|entry| std::fs::remove_file(entry?.path()))
            })
            .map_err(|e: std::io::Error| AppError::Io(format!("erase media: {e}")))
    }

    pub fn clear_chat_previews(&self, chat_id: Option<&ChatId>) {
        self.lru
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear_chat_previews(chat_id);
    }

    pub fn evict_to_budget(&self, target_bytes: usize) {
        self.lru
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .evict_to_budget(target_bytes);
    }

    pub async fn download_attachment(
        &self,
        client: &Client,
        chat_id: &ChatId,
        message_id: &str,
        attachment: &MediaAttachment,
    ) -> Result<DownloadedMedia, AppError> {
        // Manual Downloads and Forward share the same final and partial
        // filenames. Serialize them before testing or updating the cache.
        let _writer = self.attachment_writer.lock().await;
        let ext = extension_for_mime(&attachment.mime_type, attachment.kind);
        let hash = attachment
            .file_sha256
            .as_deref()
            .filter(|hash| hash.len() == 32)
            .ok_or_else(|| AppError::Media("Invalid attachment SHA-256".into()))?;
        let safe_stem = attachment_stem(chat_id, message_id, attachment.kind, hash);
        let final_path = self.files_dir.join(format!("{safe_stem}.{ext}"));

        if !final_path.exists() {
            let params = build_download_params(attachment)?;
            let part_path = self.files_dir.join(format!("{safe_stem}.{ext}.part"));
            let file = std::fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .read(true)
                .write(true)
                .open(&part_path)
                .map_err(|e| AppError::Io(format!("open media part file: {e}")))?;

            let download_result = client
                .download_to_writer(&params, file, DownloadLimits::default())
                .await;

            match download_result {
                Ok(mut file) => {
                    use std::io::Write;
                    if let Err(err) = file.flush() {
                        let _ = std::fs::remove_file(&part_path);
                        return Err(AppError::Io(format!("flush media file: {err}")));
                    }
                    drop(file);
                    std::fs::rename(&part_path, &final_path)
                        .map_err(|e| AppError::Io(format!("finalize media file: {e}")))?;
                }
                Err(err) => {
                    let _ = std::fs::remove_file(&part_path);
                    return Err(AppError::Media(format!("download media failed: {err}")));
                }
            }
        }

        let thumb_path = if matches!(attachment.kind, MediaKind::Image | MediaKind::Sticker) {
            let thumb_dest = self.thumbs_dir.join(format!("{safe_stem}_480.png"));
            let src = final_path.clone();
            let dst = thumb_dest.clone();
            let key = MediaCacheKey::ChatPreview {
                chat_id: chat_id.clone(),
                message_id: Arc::from(safe_stem.as_str()),
            };
            let lru = Arc::clone(&self.lru);
            match tokio::task::spawn_blocking(move || {
                generate_preview_thumbnail(&src, &dst, PREVIEW_MAX_WIDTH, PREVIEW_MAX_HEIGHT)
            })
            .await
            {
                Ok(Ok((width, height, rgba))) => {
                    lru.lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .insert_rgba(key, width, height, rgba);
                    Some(thumb_dest)
                }
                Ok(Err(err)) => {
                    log::debug!("preview thumbnail skipped for {message_id}: {err}");
                    None
                }
                Err(err) => {
                    log::debug!("preview thumbnail task panicked for {message_id}: {err}");
                    None
                }
            }
        } else {
            None
        };

        Ok(DownloadedMedia {
            local_path: final_path,
            thumb_path,
        })
    }

    /// Named after the picture as well as the chat, because the renderer caches
    /// images by path and would keep showing a replaced photo.
    fn avatar_path(&self, chat_id: &ChatId, picture_id: &str) -> PathBuf {
        self.avatars_dir.join(format!(
            "{}.{}.png",
            sanitize_key(chat_id.as_str()),
            sanitize_key(picture_id)
        ))
    }

    /// The photo kept for each of `ids`, reading the folder once.
    pub fn cached_avatars(&self, ids: Vec<ChatId>) -> Vec<(ChatId, Option<PathBuf>)> {
        let kept: HashMap<String, PathBuf> = std::fs::read_dir(&self.avatars_dir)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let path = entry.path();
                Some((avatar_stem(&path)?.to_string(), path))
            })
            .collect();
        ids.into_iter()
            .map(|id| {
                let path = kept.get(&sanitize_key(id.as_str())).cloned();
                (id, path)
            })
            .collect()
    }

    pub fn forget_avatar(&self, chat_id: &ChatId) {
        let mut turns = self
            .avatar_turns
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        next_turn(&mut turns, chat_id);
        remove_pictures(&self.avatars_dir, &sanitize_key(chat_id.as_str()), None);
    }

    pub fn avatar_ticket(&self, chat_id: &ChatId) -> AvatarTicket {
        let mut turns = self
            .avatar_turns
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        AvatarTicket {
            chat_id: chat_id.clone(),
            turn: next_turn(&mut turns, chat_id),
        }
    }

    /// `None` for a ticket that a newer one or a removal has replaced. `record` runs
    /// with the stored file, and nothing newer can slip in before it ends.
    pub async fn store_avatar_bytes(
        &self,
        ticket: AvatarTicket,
        picture_id: &str,
        raw_bytes: Vec<u8>,
        record: impl FnOnce(&Path) -> Result<(), AppError> + Send + 'static,
    ) -> Result<Option<PathBuf>, AppError> {
        let AvatarTicket { chat_id, turn } = ticket;
        let dest = self.avatar_path(&chat_id, picture_id);
        let dest_clone = dest.clone();
        let stem = sanitize_key(chat_id.as_str());
        let dir = self.avatars_dir.clone();
        let lru = Arc::clone(&self.lru);
        let turns = Arc::clone(&self.avatar_turns);

        let stored = tokio::task::spawn_blocking(move || {
            let turns = turns
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if turns.get(&chat_id) != Some(&turn) {
                return Ok(false);
            }
            let (width, height, rgba) =
                downscale_bytes_to_png(&raw_bytes, &dest_clone, AVATAR_MAX_DIM, AVATAR_MAX_DIM)?;
            remove_pictures(&dir, &stem, Some(&dest_clone));
            record(&dest_clone)?;
            lru.lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert_rgba(MediaCacheKey::Avatar(chat_id), width, height, rgba);
            Ok::<_, AppError>(true)
        })
        .await
        .map_err(|e| AppError::Media(format!("avatar resize join error: {e}")))??;

        Ok(stored.then_some(dest))
    }

    pub async fn load_image_into_lru(
        &self,
        key: MediaCacheKey,
        path: PathBuf,
        max_width: u32,
        max_height: u32,
    ) -> Result<Handle, AppError> {
        if let Some(handle) = self.get_cached_handle(&key) {
            return Ok(handle);
        }
        let (width, height, rgba) = tokio::task::spawn_blocking(move || {
            decode_and_downscale_path(&path, max_width, max_height)
        })
        .await
        .map_err(|e| AppError::Media(format!("image decode join error: {e}")))??;

        let handle = self
            .lru
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert_rgba(key, width, height, rgba);
        Ok(handle)
    }
}

fn build_download_params(attachment: &MediaAttachment) -> Result<DownloadParams, AppError> {
    let direct_path = attachment
        .direct_path
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Media("attachment missing direct_path".to_string()))?;
    let file_sha256 = attachment
        .file_sha256
        .as_deref()
        .ok_or_else(|| AppError::Media("attachment missing file_sha256".to_string()))?;
    let file_length = attachment.file_size_bytes.unwrap_or(0);
    let media_type = match attachment.kind {
        MediaKind::Image => MediaType::Image,
        MediaKind::Video => MediaType::Video,
        MediaKind::Audio => MediaType::Audio,
        MediaKind::VoiceNote => MediaType::Ptt,
        MediaKind::Document => MediaType::Document,
        MediaKind::Sticker => MediaType::Sticker,
    };

    if let Some(media_key) = attachment.media_key.as_deref() {
        if let Some(file_enc_sha256) = attachment.file_enc_sha256.as_deref() {
            DownloadParams::encrypted(
                direct_path,
                media_key,
                file_sha256,
                file_enc_sha256,
                file_length,
                media_type,
            )
            .map_err(|e| AppError::Media(format!("invalid encrypted download params: {e}")))
        } else {
            DownloadParams::reupload(direct_path, media_key, file_sha256, file_length, media_type)
                .map_err(|e| AppError::Media(format!("invalid reupload download params: {e}")))
        }
    } else {
        DownloadParams::plaintext(direct_path, file_sha256, file_length, media_type)
            .map_err(|e| AppError::Media(format!("invalid plaintext download params: {e}")))
    }
}

pub fn downscale_image(img: DynamicImage, max_width: u32, max_height: u32) -> DynamicImage {
    let (w, h) = img.dimensions();
    if w <= max_width && h <= max_height {
        img
    } else {
        img.resize(max_width, max_height, FilterType::Triangle)
    }
}

fn decode_and_downscale_path(
    path: &Path,
    max_width: u32,
    max_height: u32,
) -> Result<(u32, u32, Vec<u8>), AppError> {
    let img = image::open(path).map_err(|e| AppError::Media(format!("open image: {e}")))?;
    let resized = downscale_image(img, max_width, max_height);
    let rgba = resized.to_rgba8();
    let (w, h) = rgba.dimensions();
    Ok((w, h, rgba.into_raw()))
}

fn generate_preview_thumbnail(
    source_path: &Path,
    thumb_path: &Path,
    max_width: u32,
    max_height: u32,
) -> Result<(u32, u32, Vec<u8>), AppError> {
    let img = image::open(source_path).map_err(|e| AppError::Media(format!("open source: {e}")))?;
    let resized = downscale_image(img, max_width, max_height);
    if !thumb_path.exists() {
        resized
            .save_with_format(thumb_path, image::ImageFormat::Png)
            .map_err(|e| AppError::Io(format!("save thumbnail: {e}")))?;
    }
    let rgba = resized.to_rgba8();
    let (w, h) = rgba.dimensions();
    Ok((w, h, rgba.into_raw()))
}

fn downscale_bytes_to_png(
    raw_bytes: &[u8],
    dest_path: &Path,
    max_width: u32,
    max_height: u32,
) -> Result<(u32, u32, Vec<u8>), AppError> {
    let img = image::load_from_memory(raw_bytes)
        .map_err(|e| AppError::Media(format!("decode avatar image: {e}")))?;
    let resized = downscale_image(img, max_width, max_height);
    resized
        .save_with_format(dest_path, image::ImageFormat::Png)
        .map_err(|e| AppError::Io(format!("save avatar png: {e}")))?;
    let rgba = resized.to_rgba8();
    let (w, h) = rgba.dimensions();
    Ok((w, h, rgba.into_raw()))
}

/// The chat part of an avatar file name.
fn avatar_stem(path: &Path) -> Option<&str> {
    path.file_name()?.to_str()?.split('.').next()
}

fn remove_pictures(dir: &Path, stem: &str, keep: Option<&Path>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| Some(path.as_path()) != keep && avatar_stem(path) == Some(stem))
        .for_each(|path| {
            if let Err(err) = std::fs::remove_file(&path) {
                log::debug!("old avatar not removed: {err}");
            }
        });
}

/// Originals, partial files and previews must not alias a replacement that
/// reused a message ID. The store checks this same identity before publishing.
pub(super) fn attachment_stem(
    chat_id: &ChatId,
    message_id: &str,
    kind: MediaKind,
    hash: &[u8],
) -> String {
    use base64::Engine as _;
    use sha2::{Digest, Sha256};

    let mut digest = Sha256::new();
    digest.update(chat_id.as_str().as_bytes());
    digest.update([0]);
    digest.update(message_id.as_bytes());
    digest.update([0]);
    digest.update(kind.label().as_bytes());
    digest.update(hash);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest.finalize())
}

fn sanitize_key(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(96)
        .collect()
}

fn extension_for_mime(mime: &str, kind: MediaKind) -> &'static str {
    let base = mime.split(';').next().unwrap_or(mime).trim();
    match base {
        "image/jpeg" | "image/jpg" => "jpg",
        "image/png" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "audio/ogg" => "ogg",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/mp4" | "audio/aac" => "m4a",
        "application/pdf" => "pdf",
        "text/plain" => "txt",
        _ => match kind {
            MediaKind::Image => "jpg",
            MediaKind::Video => "mp4",
            MediaKind::Audio | MediaKind::VoiceNote => "ogg",
            MediaKind::Sticker => "webp",
            MediaKind::Document => "bin",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lru_enforces_eight_mib_budget_and_evicts_oldest() {
        let mut lru = MediaImageLru::new(MEDIA_LRU_BUDGET_BYTES);
        assert_eq!(lru.stats().budget_bytes, 8 * 1024 * 1024);

        let chat_a = ChatId::new("15550001111@s.whatsapp.net");
        let chat_b = ChatId::new("15550002222@s.whatsapp.net");

        // Each 512x512 RGBA image is exactly 1 MiB.
        let one_mib_rgba = vec![0u8; 512 * 512 * 4];
        for i in 0..8 {
            let key = MediaCacheKey::ChatPreview {
                chat_id: chat_a.clone(),
                message_id: Arc::from(format!("m-{i}")),
            };
            lru.insert_rgba(key, 512, 512, one_mib_rgba.clone());
        }
        assert_eq!(lru.stats().entries, 8);
        assert_eq!(lru.stats().used_bytes, MEDIA_LRU_BUDGET_BYTES);

        // Touch m-0 so m-1 becomes the least recently used entry.
        let k0 = MediaCacheKey::ChatPreview {
            chat_id: chat_a.clone(),
            message_id: Arc::from("m-0"),
        };
        let k1 = MediaCacheKey::ChatPreview {
            chat_id: chat_a.clone(),
            message_id: Arc::from("m-1"),
        };
        assert!(lru.get(&k0).is_some());

        // Inserting a 9th 1 MiB image must evict m-1, keeping m-0 and staying <= 8 MiB.
        let k8 = MediaCacheKey::ChatPreview {
            chat_id: chat_b.clone(),
            message_id: Arc::from("m-8"),
        };
        lru.insert_rgba(k8.clone(), 512, 512, one_mib_rgba.clone());
        assert_eq!(lru.stats().used_bytes, MEDIA_LRU_BUDGET_BYTES);
        assert!(lru.get(&k0).is_some());
        assert!(lru.get(&k1).is_none());
        assert!(lru.get(&k8).is_some());

        // Add an avatar and verify clear_chat_previews(Some(&chat_a)) keeps avatars & chat_b.
        let avatar_key = MediaCacheKey::Avatar(chat_a.clone());
        let avatar_bytes = vec![255u8; 96 * 96 * 4];
        lru.insert_rgba(avatar_key.clone(), 96, 96, avatar_bytes);
        assert!(lru.stats().used_bytes <= MEDIA_LRU_BUDGET_BYTES);

        lru.clear_chat_previews(Some(&chat_a));
        assert!(lru.get(&avatar_key).is_some());
        assert!(lru.get(&k8).is_some());
        assert!(lru.get(&k0).is_none());

        // Explicit evict_to_budget shrinks down to the requested target.
        lru.evict_to_budget(64 * 1024);
        assert!(lru.stats().used_bytes <= 64 * 1024);

        // Oversized single entry (> budget) is rejected rather than overflowing budget.
        let oversized = lru.insert_handle(
            MediaCacheKey::Avatar(chat_b),
            Handle::from_rgba(1, 1, vec![0, 0, 0, 255]),
            MEDIA_LRU_BUDGET_BYTES + 4,
        );
        assert!(!oversized);
        assert!(lru.stats().used_bytes <= 64 * 1024);
    }

    #[tokio::test]
    async fn a_replaced_avatar_gets_a_new_path_and_leaves_no_old_file() {
        let cache = MediaCache::new(&crate::backend::test_support::temp_dir("avatar-replace"))
            .expect("cache");
        let group = ChatId::new("120363000000000001@g.us");
        let other = ChatId::new("120363000000000002@g.us");
        let png = || {
            let mut bytes = std::io::Cursor::new(Vec::new());
            DynamicImage::new_rgba8(4, 4)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .expect("png");
            bytes.into_inner()
        };
        let kept = |id: &ChatId| cache.cached_avatars(vec![id.clone()]).remove(0).1;

        let store = |id: &ChatId, picture: &'static str| {
            cache.store_avatar_bytes(cache.avatar_ticket(id), picture, png(), |_| Ok(()))
        };
        let first = store(&group, "111").await.expect("first").expect("kept");
        let neighbour = store(&other, "111").await.expect("other").expect("kept");
        let second = store(&group, "222").await.expect("second").expect("kept");

        assert_ne!(first, second);
        assert!(!first.exists());
        assert_eq!(kept(&group), Some(second));
        cache.forget_avatar(&group);
        assert_eq!(kept(&group), None);
        assert_eq!(kept(&other), Some(neighbour));
    }

    #[tokio::test]
    async fn a_photo_asked_for_before_a_newer_one_or_a_removal_is_dropped() {
        let cache = MediaCache::new(&crate::backend::test_support::temp_dir("avatar-stale"))
            .expect("cache");
        let group = ChatId::new("120363000000000001@g.us");
        let png = || {
            let mut bytes = std::io::Cursor::new(Vec::new());
            DynamicImage::new_rgba8(4, 4)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .expect("png");
            bytes.into_inner()
        };
        let kept = || cache.cached_avatars(vec![group.clone()]).remove(0).1;
        let slow = cache.avatar_ticket(&group);
        let quick = cache.avatar_ticket(&group);

        let newer = cache
            .store_avatar_bytes(quick, "222", png(), |_| Ok(()))
            .await
            .expect("newer");
        let late = cache
            .store_avatar_bytes(slow, "111", png(), |_| {
                Err(AppError::Media("a stale photo was recorded".to_string()))
            })
            .await
            .expect("late");

        assert_eq!(late, None);
        assert_eq!(kept(), newer);

        let before_removal = cache.avatar_ticket(&group);
        cache.forget_avatar(&group);
        let after_removal = cache
            .store_avatar_bytes(before_removal, "111", png(), |_| Ok(()))
            .await
            .expect("removed");

        assert_eq!(after_removal, None);
        assert_eq!(kept(), None);
    }

    #[test]
    fn downscale_respects_avatar_and_preview_bounds() {
        let large = DynamicImage::new_rgba8(1600, 900);
        let preview = downscale_image(large.clone(), PREVIEW_MAX_WIDTH, PREVIEW_MAX_HEIGHT);
        assert_eq!(preview.width(), PREVIEW_MAX_WIDTH);
        assert_eq!(preview.height(), 270);

        let avatar = downscale_image(large, AVATAR_MAX_DIM, AVATAR_MAX_DIM);
        assert!(avatar.width() <= AVATAR_MAX_DIM);
        assert!(avatar.height() <= AVATAR_MAX_DIM);
    }
}
