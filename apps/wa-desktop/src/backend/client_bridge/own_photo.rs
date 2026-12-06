use super::BridgeContext;
use super::dispatch::off_thread;
use crate::backend::api::FeatureEvent;
use crate::model::{AppError, BackendEvent};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use whatsapp_rust::http::{HttpClient, HttpRequest, UreqHttpClient};
use whatsapp_rust::{
    Client, ProfilePictureLookup, ProfilePictureRequest, ProfilePictureTarget, ProfilePictureType,
};

pub(super) const PROFILE_DIR: &str = "profile";
const PREFIX: &str = "profile_";

/// The file is named after the server's picture id, so a new picture gets a
/// new path and the renderer, which caches images by path, shows it.
fn photo_path(dir: &Path, picture_id: &str) -> PathBuf {
    let id: String = picture_id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    dir.join(format!("{PREFIX}{id}.jpg"))
}

fn picture_id(path: &Path) -> Option<&str> {
    path.file_name()?
        .to_str()?
        .strip_prefix(PREFIX)?
        .strip_suffix(".jpg")
}

fn saved_photo(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| picture_id(path).is_some())
}

fn remove_photos(dir: &Path, keep: Option<&Path>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| picture_id(path).is_some() && Some(path.as_path()) != keep)
        .for_each(|path| {
            if let Err(err) = std::fs::remove_file(&path) {
                log::debug!("old profile photo not removed: {err}");
            }
        });
}

pub(super) fn save_photo(dir: &Path, picture_id: &str, jpeg: &[u8]) -> Result<PathBuf, AppError> {
    let target = photo_path(dir, picture_id);
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&target, jpeg))
        .map_err(|e| AppError::Io(format!("save profile photo: {e}")))?;
    remove_photos(dir, Some(&target));
    Ok(target)
}

#[derive(Clone)]
struct OwnPhotoFetch {
    client: Arc<Client>,
    http_client: Arc<UreqHttpClient>,
    dir: PathBuf,
    events: async_channel::Sender<BackendEvent>,
}

impl OwnPhotoFetch {
    async fn run(self) {
        match self.refresh().await {
            Ok(Some(change)) => {
                let event =
                    BackendEvent::Feature(Box::new(FeatureEvent::ProfilePhotoChanged(change)));
                if let Err(err) = self.events.try_send(event) {
                    log::debug!("profile photo event dropped: {err}");
                }
            }
            Ok(None) => {}
            Err(reason) => log::debug!("own profile photo not loaded: {reason}"),
        }
    }

    /// `Ok(None)` means the copy on disk is still current.
    async fn refresh(&self) -> Result<Option<Option<PathBuf>>, String> {
        let own = self.client.pn().ok_or("no phone number yet")?.to_non_ad();
        let dir = self.dir.clone();
        let saved = off_thread(move || Ok(saved_photo(&dir)))
            .await
            .map_err(|err| err.to_string())?;
        let known_id = saved.as_deref().and_then(picture_id);
        let lookup = self
            .client
            .pictures()
            .lookup(
                ProfilePictureRequest::new(
                    ProfilePictureTarget::Contact(&own),
                    ProfilePictureType::Full,
                )
                .existing_id(known_id),
            )
            .await
            .map_err(|err| err.to_string())?;
        let picture = match lookup {
            ProfilePictureLookup::Found(picture) => picture,
            ProfilePictureLookup::NotFound => {
                let dir = self.dir.clone();
                off_thread(move || {
                    remove_photos(&dir, None);
                    Ok(())
                })
                .await
                .map_err(|err| err.to_string())?;
                return Ok(saved.map(|_| None));
            }
            _ => return Ok(None),
        };
        let response = self
            .http_client
            .execute(HttpRequest::get(&picture.url))
            .await
            .map_err(|err| err.to_string())?;
        if response.status_code >= 400 || response.body.is_empty() {
            return Err(format!("download status {}", response.status_code));
        }
        let dir = self.dir.clone();
        let path = off_thread(move || save_photo(&dir, &picture.id, &response.body))
            .await
            .map_err(|err| err.to_string())?;
        Ok(Some(Some(path)))
    }
}

impl BridgeContext {
    pub(super) fn own_photo_dir(&self) -> PathBuf {
        self.config.cache_dir.join(PROFILE_DIR)
    }

    /// Shows the photo kept from the last run before the connection is up.
    pub(super) async fn restore_own_photo(&self) {
        let dir = self.own_photo_dir();
        let legacy = self.config.cache_dir.clone();
        let saved = off_thread(move || {
            remove_photos(&legacy, None);
            Ok(saved_photo(&dir))
        })
        .await;
        if let Ok(Some(path)) = saved {
            self.emit_feature(FeatureEvent::ProfilePhotoChanged(Some(path)));
        }
    }

    pub(super) fn refresh_own_photo(&self) {
        let Some(client) = self.client.clone().filter(|client| client.is_logged_in()) else {
            return;
        };
        let fetch = OwnPhotoFetch {
            client,
            http_client: Arc::clone(&self.http_client),
            dir: self.own_photo_dir(),
            events: self.evt_tx.clone(),
        };
        self.photo_tasks.spawn(fetch.run());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::client_bridge::session_end::tests::{linked_account, run};
    use crate::backend::test_support::temp_dir;

    #[test]
    fn the_photo_from_the_last_run_shows_before_connecting_and_old_copies_go() {
        let account = linked_account("own_photo_restore");
        let cache = account.ctx.config.cache_dir.clone();
        let saved = save_photo(&account.ctx.own_photo_dir(), "42", b"jpeg").expect("save");
        std::fs::write(cache.join("profile_1699.jpg"), b"legacy").expect("legacy");

        run(account.ctx.restore_own_photo());

        let shown = account.drain().into_iter().find_map(|event| match event {
            BackendEvent::Feature(feature) => match *feature {
                FeatureEvent::ProfilePhotoChanged(path) => Some(path),
                _ => None,
            },
            _ => None,
        });
        assert_eq!(shown, Some(Some(saved)));
        assert!(!cache.join("profile_1699.jpg").exists());
    }

    #[test]
    fn a_new_picture_replaces_the_old_file_under_a_new_name() {
        let dir = temp_dir("own_photo_replace").join(PROFILE_DIR);
        let first = save_photo(&dir, "1700000001", b"first").expect("save");
        let second = save_photo(&dir, "1700000002", b"second").expect("save");

        assert_ne!(first, second);
        assert!(!first.exists());
        assert_eq!(std::fs::read(&second).expect("read"), b"second");
        assert_eq!(saved_photo(&dir), Some(second.clone()));
        assert_eq!(picture_id(&second), Some("1700000002"));
    }

    #[test]
    fn a_picture_id_cannot_leave_the_profile_folder() {
        let dir = temp_dir("own_photo_escape").join(PROFILE_DIR);
        let saved = save_photo(&dir, "../../etc/passwd", b"x").expect("save");

        assert_eq!(saved.parent(), Some(dir.as_path()));
    }

    #[test]
    fn removing_photos_leaves_other_cache_files_alone() {
        let dir = temp_dir("own_photo_remove");
        std::fs::write(dir.join("profile_1699.jpg"), b"legacy").expect("write");
        std::fs::write(dir.join("notes.txt"), b"keep").expect("write");

        remove_photos(&dir, None);

        assert!(!dir.join("profile_1699.jpg").exists());
        assert!(dir.join("notes.txt").exists());
    }
}
