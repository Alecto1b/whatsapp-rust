//! Several picked photos and videos go out as one album when WA Web would
//! send them that way (`WAWebAlbumsSendEligibility`, `WAWebAlbumsSendAlbumParent`):
//! an `albumMessage` parent first, then every photo and video pointing at it.

use super::BridgeContext;
use super::dispatch::{parse_jid, send_options};
use super::media_job::{MediaSendDeps, MediaSendJob, send_media_job};
use super::media_send::classify;
use crate::model::{BackendEvent, ChatId, MediaKind, QueuedMedia, SendAs};
use futures::future::join_all;
use wacore::iq::abprops::web::{
    ALBUM_V2_MIN_ITEMS_TO_SEND_ALBUM_WITH_CAPTION, ALBUM_V2_MIN_ITEMS_TO_SEND_AS_ALBUM_ENABLED,
    ALBUM_V2_SENDER_ENABLED,
};
use wacore::iq::abprops::{AbDefault, AbProp};
use wacore_binary::{Jid, JidExt};
use waproto::protobuf::MessageField;
use waproto::whatsapp as wa;
use whatsapp_rust::{Client, MessageId};

/// Read by [`AlbumRules::read`], so the client has to watch them.
pub(super) const ALBUM_PROPS: [AbProp; 3] = [
    ALBUM_V2_SENDER_ENABLED,
    ALBUM_V2_MIN_ITEMS_TO_SEND_AS_ALBUM_ENABLED,
    ALBUM_V2_MIN_ITEMS_TO_SEND_ALBUM_WITH_CAPTION,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct AlbumRules {
    pub sender_enabled: bool,
    pub min_items: i64,
    pub min_items_with_caption: i64,
}

impl AlbumRules {
    /// A prop the server never sent falls back to its registry default, as in WA Web.
    pub(super) async fn read(client: &Client) -> Self {
        let int = |prop: AbProp| match prop.default {
            AbDefault::Int(value) => value,
            _ => i64::MAX,
        };
        Self {
            sender_enabled: client
                .ab_prop_enabled(ALBUM_V2_SENDER_ENABLED)
                .await
                .unwrap_or(matches!(
                    ALBUM_V2_SENDER_ENABLED.default,
                    AbDefault::Bool(true)
                )),
            min_items: client
                .ab_prop_int(ALBUM_V2_MIN_ITEMS_TO_SEND_AS_ALBUM_ENABLED)
                .await
                .unwrap_or(int(ALBUM_V2_MIN_ITEMS_TO_SEND_AS_ALBUM_ENABLED)),
            min_items_with_caption: client
                .ab_prop_int(ALBUM_V2_MIN_ITEMS_TO_SEND_ALBUM_WITH_CAPTION)
                .await
                .unwrap_or(int(ALBUM_V2_MIN_ITEMS_TO_SEND_ALBUM_WITH_CAPTION)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct AlbumCounts {
    pub images: u32,
    pub videos: u32,
}

/// `files` is each file's kind and whether it has a caption, in send order.
pub(super) fn album_counts(
    rules: AlbumRules,
    chat: &Jid,
    files: &[(MediaKind, bool)],
) -> Option<AlbumCounts> {
    let chat_takes_albums = chat.is_group() || ((chat.is_pn() || chat.is_lid()) && !chat.is_psa());
    let caption_only_first = files.iter().skip(1).all(|(_, captioned)| !captioned);
    if !rules.sender_enabled || !chat_takes_albums || !caption_only_first {
        return None;
    }
    let images = count(files, MediaKind::Image);
    let videos = count(files, MediaKind::Video);
    let needed = if files.iter().any(|(_, captioned)| *captioned) {
        rules.min_items_with_caption
    } else {
        rules.min_items
    };
    // A server rollout may change the threshold, but an album needs two visual items.
    (i64::from(images) + i64::from(videos) >= needed.max(2))
        .then_some(AlbumCounts { images, videos })
}

fn count(files: &[(MediaKind, bool)], kind: MediaKind) -> u32 {
    let matching = files.iter().filter(|(file_kind, _)| *file_kind == kind);
    u32::try_from(matching.count()).unwrap_or(u32::MAX)
}

fn is_album_item(kind: MediaKind) -> bool {
    matches!(kind, MediaKind::Image | MediaKind::Video)
}

impl BridgeContext {
    pub(super) fn start_media_files(
        &mut self,
        chat_id: ChatId,
        send_as: SendAs,
        files: Vec<QueuedMedia>,
    ) {
        let jobs: Vec<MediaSendJob> = files
            .into_iter()
            .map(|file| MediaSendJob {
                chat_id: chat_id.clone(),
                temp_id: file.temp_id,
                path: file.path,
                caption: file.caption,
                send_as,
                quality: file.quality,
                view_once: file.view_once,
                album: None,
            })
            .collect();
        let Some(deps) = self.media_send_deps() else {
            for job in jobs {
                self.emit(BackendEvent::MessageSendFailed {
                    chat_id: job.chat_id,
                    temp_id: job.temp_id,
                    error: "Not connected".to_string(),
                });
            }
            return;
        };
        self.spawn_media_files(jobs, deps);
    }

    pub(super) fn spawn_media_files(&mut self, jobs: Vec<MediaSendJob>, deps: MediaSendDeps) {
        while self.media_sends.try_join_next().is_some() {}
        self.media_sends.spawn(send_media_files(jobs, deps));
    }
}

/// When the parent cannot be sent the files still go out, each on its own,
/// which is what WA Web does too.
async fn send_media_files(jobs: Vec<MediaSendJob>, deps: MediaSendDeps) {
    let album = album_parent(&jobs, &deps).await;
    let sends = jobs.into_iter().map(|job| {
        let (kind, _, _) = classify(&job.path, job.send_as);
        let job = MediaSendJob {
            album: album.clone().filter(|_| is_album_item(kind)),
            ..job
        };
        send_media_job(job, deps.clone())
    });
    join_all(sends).await;
}

async fn album_parent(jobs: &[MediaSendJob], deps: &MediaSendDeps) -> Option<wa::MessageKey> {
    if jobs.iter().any(|job| job.view_once) {
        return None;
    }
    let first = jobs.first()?;
    let jid = parse_jid(&first.chat_id).ok()?;
    let files: Vec<(MediaKind, bool)> = jobs
        .iter()
        .map(|job| {
            let (kind, _, _) = classify(&job.path, job.send_as);
            (kind, job.caption.as_deref().is_some_and(|c| !c.is_empty()))
        })
        .collect();
    let counts = album_counts(deps.uploader.album_rules().await, &jid, &files)?;
    let parent_id = deps.uploader.new_message_id();
    let options = send_options(&deps.store, &first.chat_id)
        .await
        .with_message_id(MessageId::try_from(parent_id.as_ref()).ok()?);
    let message = {
        let mut album = wa::message::AlbumMessage::default();
        album.expected_image_count = Some(counts.images);
        album.expected_video_count = Some(counts.videos);
        let mut message = wa::Message::default();
        message.album_message = MessageField::some(album);
        message
    };
    if let Err(err) = deps
        .uploader
        .send_message(jid.clone(), options, message)
        .await
    {
        log::warn!("album parent not sent, sending the files on their own: {err}");
        return None;
    }
    let mut key = wa::MessageKey::default();
    key.remote_jid = Some(jid.to_string());
    key.from_me = Some(true);
    key.id = Some(parent_id.to_string());
    Some(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULES: AlbumRules = AlbumRules {
        sender_enabled: true,
        min_items: 4,
        min_items_with_caption: 2,
    };

    fn jid(raw: &str) -> Jid {
        raw.parse().expect("jid")
    }

    fn photos(count: usize) -> Vec<(MediaKind, bool)> {
        vec![(MediaKind::Image, false); count]
    }

    #[test]
    fn four_photos_make_an_album_and_a_caption_lowers_the_bar_to_two() {
        let person = jid("15550100001@s.whatsapp.net");
        assert_eq!(album_counts(RULES, &person, &photos(3)), None);
        assert_eq!(
            album_counts(RULES, &person, &photos(4)),
            Some(AlbumCounts {
                images: 4,
                videos: 0
            })
        );
        let captioned = [(MediaKind::Image, true), (MediaKind::Video, false)];
        assert_eq!(
            album_counts(RULES, &person, &captioned),
            Some(AlbumCounts {
                images: 1,
                videos: 1
            })
        );
    }

    #[test]
    fn album_thresholds_never_allow_fewer_than_two_photos_or_videos() {
        let person = jid("15550100001@s.whatsapp.net");
        for threshold in [-1, 0, 1] {
            let rules = AlbumRules {
                min_items: threshold,
                min_items_with_caption: threshold,
                ..RULES
            };
            let docs = [(MediaKind::Document, false); 2];
            let one_visual = [(MediaKind::Image, false), (MediaKind::Document, false)];
            let one_captioned = [(MediaKind::Video, true), (MediaKind::Audio, false)];
            assert_eq!(album_counts(rules, &person, &docs), None);
            assert_eq!(album_counts(rules, &person, &one_visual), None);
            assert_eq!(album_counts(rules, &person, &one_captioned), None);
            let mixed = [(MediaKind::Image, true), (MediaKind::Video, false)];
            assert_eq!(
                album_counts(rules, &person, &mixed),
                Some(AlbumCounts {
                    images: 1,
                    videos: 1
                })
            );
        }
    }

    #[test]
    fn no_album_with_a_later_caption_a_channel_or_albums_turned_off() {
        let person = jid("15550100001@s.whatsapp.net");
        let later_caption = [
            (MediaKind::Image, false),
            (MediaKind::Image, true),
            (MediaKind::Image, false),
            (MediaKind::Image, false),
        ];
        assert_eq!(album_counts(RULES, &person, &later_caption), None);
        assert_eq!(
            album_counts(RULES, &jid("120363000000000001@newsletter"), &photos(4)),
            None
        );
        let off = AlbumRules {
            sender_enabled: false,
            ..RULES
        };
        assert_eq!(album_counts(off, &person, &photos(4)), None);
        assert!(
            album_counts(RULES, &jid("120363000000000002@g.us"), &photos(4)).is_some(),
            "groups take albums"
        );
    }
}
