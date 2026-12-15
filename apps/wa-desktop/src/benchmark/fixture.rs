//! Deterministic synthetic core tour fixtures adapted from Zeus
//! src/demo/tour/bench.rs. See LICENSE-ZEUS-MIT and the pinned commit in Plan.

use std::borrow::Cow;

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
