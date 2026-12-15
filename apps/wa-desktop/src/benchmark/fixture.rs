//! Deterministic synthetic core tour fixtures adapted from Zeus
//! src/demo/tour/bench.rs. See LICENSE-ZEUS-MIT and the pinned commit in Plan.

use std::borrow::Cow;

#[derive(Debug, PartialEq, Eq)]
pub enum Content {
    Text(&'static str),
    Photo {
        stock_index: usize,
        file: String,
        caption: Option<String>,
    },
    Video,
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
                stock_index: i % 5,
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
                content: Content::Video,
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
                stock_index: (i + picture) % 5,
                file: format!("friend-{i:02}-{picture}.jpg"),
                caption: None,
            },
        });
    }
    rows.push(Row {
        id: format!("bench-{i}-video"),
        offset: -30,
        from_me: i.is_multiple_of(2),
        content: Content::Video,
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
            rows.iter().filter(|r| r.content == Content::Video).count(),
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
