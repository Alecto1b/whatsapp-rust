//! Deterministic synthetic core tour fixtures adapted from Zeus
//! src/demo/tour/bench.rs. See LICENSE-ZEUS-MIT and the pinned commit in Plan.

use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

/// Relative to the pinned reference checkout's `assets/demo`, never to a
/// live profile. See the reference's SOURCES.md for media provenance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StockAsset {
    pub path: &'static str,
    pub pixels: [u32; 2],
}

pub const STOCK_PHOTOS: [StockAsset; 5] = [
    StockAsset {
        path: "photos/launch.jpg",
        pixels: [1024, 683],
    },
    StockAsset {
        path: "photos/engine.jpg",
        pixels: [900, 1200],
    },
    StockAsset {
        path: "photos/venue.jpg",
        pixels: [1024, 683],
    },
    StockAsset {
        path: "photos/dusk.jpg",
        pixels: [1200, 800],
    },
    StockAsset {
        path: "photos/spacewalk.jpg",
        pixels: [900, 1200],
    },
];
pub const STOCK_CLIP: StockAsset = StockAsset {
    path: "videos/launch.mp4",
    pixels: [640, 360],
};
pub const STOCK_ANIMATED: StockAsset = StockAsset {
    path: "stickers/astronaut-float.webp",
    pixels: [256, 256],
};
pub const VIDEO_MESSAGE_PIXELS: [u32; 2] = [1280, 720];
pub const VIDEO_CACHE_FILE: &str = "bench-clip.mp4";

const PINNED_HASHES: [&str; 7] = [
    "e31aa4df8456dd6f221efdc89be6c94bbe2614c96e231eaf54e618bdeceedc10",
    "efdfdcc46cc43a20a795b46c4a1649784e7cfc09c0274854979deecd0ea7cb78",
    "ab56c4f57df3e53ee3711a1ca3fc39435a288f2dec49e892603942d355272c5d",
    "ec0b0d9ea0518c834012b64125e6feb1b8e1b1e86e6b9a617d9f0bc9014103a4",
    "b09f0ee04b6374f5a6dfdf540abe0e5c089b2f8733396ef89a23d204a9b0fa22",
    "72be0d260a4a0882c4f24ecd5627e877975507be7a9aa13d34d5a7ec91a99d2c",
    "bdaf0b90713f019eef468aace994c8d81bbea9bac3156006efd05bc5a102f603",
];
const MAX_SOURCE_BYTES: u64 = 512 * 1024;

/// Materialize only the generated core media into a new directory under a
/// disposable benchmark profile. This does not install the stock chats or
/// their picker packs. Never pass the production profile as `output`.
///
/// All seven inputs are checked before creating the output directory. An I/O
/// failure during writing invalidates the run; discard its disposable profile.
pub fn materialize_core_media(reference_demo: &Path, output: &Path) -> io::Result<Vec<PathBuf>> {
    let assets = STOCK_PHOTOS.into_iter().chain([STOCK_CLIP, STOCK_ANIMATED]);
    let inputs = assets
        .zip(PINNED_HASHES)
        .map(|(asset, digest)| read_verified_asset(reference_demo, asset, digest))
        .collect::<io::Result<Vec<_>>>()?;
    write_core_media(output, &inputs)
}

fn read_verified_asset(root: &Path, asset: StockAsset, digest: &str) -> io::Result<Vec<u8>> {
    let path = root.join(asset.path);
    if !fs::symlink_metadata(&path)?.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, asset.path));
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_SOURCE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    let hash = Sha256::digest(&bytes);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let matches = hash
        .iter()
        .flat_map(|byte| [HEX[(byte >> 4) as usize], HEX[(byte & 0xf) as usize]])
        .eq(digest.bytes());
    if bytes.len() as u64 > MAX_SOURCE_BYTES || !matches {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("fixture bytes do not match pinned source: {}", asset.path),
        ));
    }
    Ok(bytes)
}

fn write_core_media(output: &Path, inputs: &[Vec<u8>]) -> io::Result<Vec<PathBuf>> {
    fs::create_dir(output)?;
    let mut files = Vec::new();
    let mut write = |file: &str, bytes: &[u8]| -> io::Result<()> {
        let path = output.join(file);
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?
            .write_all(bytes)?;
        files.push(path);
        Ok(())
    };
    let clip = STOCK_PHOTOS.len();
    let sticker = clip + 1;
    write(VIDEO_CACHE_FILE, &inputs[clip])?;
    for row in core_chats().into_iter().flat_map(|chat| chat.rows) {
        match row.content {
            Content::Photo {
                stock_index, file, ..
            } => write(&file, &inputs[stock_index])?,
            Content::AnimatedSticker { index } => {
                write(&format!("sticker-{index}.webp"), &inputs[sticker])?;
            }
            _ => {}
        }
    }
    for index in 0..ANIMATED {
        write(&format!("picker-animated-{index}.webp"), &inputs[sticker])?;
    }
    Ok(files)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Content {
    Text(&'static str),
    Photo {
        stock_index: usize,
        file: String,
        caption: Option<String>,
    },
    Video {
        thumbnail_stock_index: usize,
    },
    AnimatedSticker {
        index: usize,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    /// Relative to the chat's last activity, in seconds.
    pub offset: i64,
    pub from_me: bool,
    pub content: Content,
}

impl Content {
    pub fn source_asset(&self) -> Option<StockAsset> {
        match *self {
            Self::Text(_) => None,
            Self::Photo { stock_index, .. } => STOCK_PHOTOS.get(stock_index).copied(),
            Self::Video { .. } => Some(STOCK_CLIP),
            Self::AnimatedSticker { .. } => Some(STOCK_ANIMATED),
        }
    }

    pub fn thumbnail_asset(&self) -> Option<StockAsset> {
        match *self {
            Self::Video {
                thumbnail_stock_index,
            } => STOCK_PHOTOS.get(thumbnail_stock_index).copied(),
            Self::Photo { .. } => self.source_asset(),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub struct Chat {
    pub id: String,
    pub title: Cow<'static, str>,
    pub last_activity_offset: i64,
    pub pinned: bool,
    pub rows: Vec<Row>,
}

const PHOTOS: usize = 360;
const ANIMATED: usize = 12;
const FRIENDS: usize = 60;

/// Core benchmark additions only; the drivers also have to install the same
/// ten stock chats and sticker shelves before a run qualifies for comparison.
pub fn core_chats() -> Vec<Chat> {
    let mut chats = Vec::with_capacity(FRIENDS + 1);
    chats.push(photo_chat());
    chats.extend((0..FRIENDS).map(friend_chat));
    chats
}

fn photo_chat() -> Chat {
    let mut rows = Vec::with_capacity(445);
    let mut sticker = 0;
    for i in 0..PHOTOS {
        let t = (i as i64 - PHOTOS as i64) * 60 - 120;
        let from_me = i % 3 == 0;
        rows.push(Row {
            id: format!("bench-photo-{i:03}"),
            offset: t,
            from_me,
            content: Content::Photo {
                stock_index: i % STOCK_PHOTOS.len(),
                file: format!("photo-{i:03}.jpg"),
                caption: (i % 7 == 3).then(|| format!("Picture {}", i + 1)),
            },
        });
        if i % 6 == 5 {
            rows.push(Row {
                id: format!("bench-text-{i:03}"),
                offset: t + 20,
                from_me: !from_me,
                content: Content::Text("More from the launch, the light was unreal"),
            });
        }
        if sticker < ANIMATED && i == (sticker + 1) * PHOTOS / ANIMATED - 3 {
            rows.push(Row {
                id: format!("bench-sticker-{sticker}"),
                offset: t + 30,
                from_me: !from_me,
                content: Content::AnimatedSticker { index: sticker },
            });
            sticker += 1;
        }
        if i % 30 == 29 {
            rows.push(Row {
                id: format!("bench-video-{i:03}"),
                offset: t + 40,
                from_me: !from_me,
                content: Content::Video {
                    thumbnail_stock_index: i % STOCK_PHOTOS.len(),
                },
            });
        }
    }
    rows.push(Row {
        id: "bench-last".to_owned(),
        offset: 0,
        from_me: true,
        content: Content::Text("That is all of them!"),
    });
    Chat {
        id: "15550002000@s.whatsapp.net".to_owned(),
        title: Cow::Borrowed("Photo dump"),
        last_activity_offset: -30,
        pinned: true,
        rows,
    }
}

fn friend_chat(i: usize) -> Chat {
    let texts = [
        "Are you coming on Saturday?",
        "Yes, I will bring the snacks",
        "Perfect, see you there",
    ];
    let mut rows = Vec::with_capacity(6);
    for (step, body) in texts.into_iter().enumerate() {
        rows.push(Row {
            id: format!("bench-{i}-text-{step}"),
            offset: -600 + step as i64 * 120,
            from_me: step == 1,
            content: Content::Text(body),
        });
    }
    for picture in 0..2 {
        rows.push(Row {
            id: format!("bench-{i}-photo-{picture}"),
            offset: -60 + picture as i64 * 60,
            from_me: picture == 1,
            content: Content::Photo {
                stock_index: (i + picture) % STOCK_PHOTOS.len(),
                file: format!("friend-{i:02}-{picture}.jpg"),
                caption: None,
            },
        });
    }
    rows.push(Row {
        id: format!("bench-{i}-video"),
        offset: -30,
        from_me: i.is_multiple_of(2),
        content: Content::Video {
            thumbnail_stock_index: (i + 2) % STOCK_PHOTOS.len(),
        },
    });
    // WA's message pagination requires ascending timestamps.
    rows.sort_by_key(|row| row.offset);
    Chat {
        id: format!("1555010{i:04}@s.whatsapp.net"),
        title: Cow::Owned(format!("Bench friend {:02}", i + 1)),
        last_activity_offset: -60 - i as i64,
        pinned: false,
        rows,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            static SERIAL: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let i = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("wa-fixture-{}-{i}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn bad_reference_aborts_before_creating_output() {
        let dir = TestDir::new();
        fs::create_dir(dir.0.join("photos")).unwrap();
        fs::write(dir.0.join(STOCK_PHOTOS[0].path), b"not the photo").unwrap();
        let out = dir.0.join("generated");
        assert_eq!(
            materialize_core_media(&dir.0, &out).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(!out.exists());
    }

    #[test]
    fn materialization_keeps_one_clip_and_independent_cache_files() {
        let dir = TestDir::new();
        let out = dir.0.join("generated");
        let inputs: Vec<_> = (0..7).map(|value| vec![value]).collect();
        let files = write_core_media(&out, &inputs).unwrap();
        assert_eq!(files.len(), 505);
        assert_eq!(fs::read(out.join(VIDEO_CACHE_FILE)).unwrap(), [5]);
        assert_eq!(fs::read(out.join("friend-00-1.jpg")).unwrap(), [1]);
        fs::write(out.join("photo-000.jpg"), [42]).unwrap();
        assert_eq!(fs::read(out.join("photo-005.jpg")).unwrap(), [0]);
        fs::write(out.join("sticker-0.webp"), [42]).unwrap();
        assert_eq!(fs::read(out.join("picker-animated-0.webp")).unwrap(), [6]);
        assert_eq!(
            write_core_media(&out, &inputs).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(out.join("photo-000.jpg")).unwrap(), [42]);
    }

    #[test]
    fn stock_mapping_preserves_photo_order_and_individual_video_thumbnails() {
        let chats = core_chats();
        let row = |chat: usize, id: &str| {
            &chats[chat]
                .rows
                .iter()
                .find(|row| row.id == id)
                .unwrap()
                .content
        };
        assert_eq!(
            row(0, "bench-photo-001").source_asset().unwrap().path,
            "photos/engine.jpg"
        );
        let video = row(0, "bench-video-029");
        assert_eq!(video.source_asset(), Some(STOCK_CLIP));
        assert_eq!(video.thumbnail_asset(), Some(STOCK_PHOTOS[4]));
        assert_eq!(
            row(1, "bench-0-video").thumbnail_asset(),
            Some(STOCK_PHOTOS[2])
        );
        assert_eq!(STOCK_CLIP.pixels, [640, 360]);
        assert_eq!(VIDEO_MESSAGE_PIXELS, [1280, 720]);
        assert_eq!(VIDEO_CACHE_FILE, "bench-clip.mp4");
        assert_eq!(
            row(0, "bench-sticker-0").source_asset(),
            Some(STOCK_ANIMATED)
        );
    }

    #[test]
    fn core_fixture_contains_both_scroll_anchors_and_query_messages() {
        let chats = core_chats();
        let rows = &chats[0].rows;
        assert_eq!(rows.first().unwrap().id, "bench-photo-000");
        assert_eq!(rows.last().unwrap().id, "bench-last");

        // Fixture coverage only: these are not counts returned by either app's
        // search UI. Stock chats, result limits, and indexing are separate.
        let counts = super::super::Plan::ZEUS.search_queries.map(|query| {
            chats
                .iter()
                .flat_map(|chat| &chat.rows)
                .filter(|row| match row.content {
                    Content::Text(body) => body.to_ascii_lowercase().contains(query),
                    _ => false,
                })
                .count()
        });
        assert_eq!(counts, [181, 120, 60]);
    }

    #[test]
    fn core_fixture_matches_plan_and_keeps_separate_textures() {
        let plan = super::super::Plan::ZEUS.dataset;
        let chats = core_chats();
        let rows = &chats[0].rows;
        assert_eq!(chats.len(), usize::try_from(plan.friend_chats + 1).unwrap());
        assert_eq!(rows.len(), plan.photo_chat_rows as usize);
        assert_eq!(
            rows.iter()
                .filter(|r| matches!(r.content, Content::Photo { .. }))
                .count(),
            plan.photo_chat_images as usize
        );
        assert_eq!(
            rows.iter()
                .filter(|r| matches!(r.content, Content::Video { .. }))
                .count(),
            plan.photo_chat_videos as usize
        );
        assert_eq!(
            rows.iter()
                .filter(|r| matches!(r.content, Content::AnimatedSticker { .. }))
                .count(),
            plan.photo_chat_stickers as usize
        );
        assert!(
            chats[1..]
                .iter()
                .all(|c| c.rows.len() == plan.rows_per_friend_chat as usize)
        );
        let files: HashSet<_> = chats
            .iter()
            .flat_map(|chat| &chat.rows)
            .filter_map(|row| {
                if let Content::Photo { file, .. } = &row.content {
                    Some(file)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(files.len(), plan.distinct_jpeg_paths as usize);
        assert!(
            chats
                .iter()
                .all(|chat| chat.rows.windows(2).all(|x| x[0].offset < x[1].offset))
        );
    }
}
