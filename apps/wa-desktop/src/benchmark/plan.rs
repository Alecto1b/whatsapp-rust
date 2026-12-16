use serde::Serialize;

const REFERENCE: &str = "e2d891dae31529761701bbf7aa117daa915411b0";
const SCROLL_START: u64 = 10_000;
const SWEEP_MS: u64 = 8_000;
const SWEEP_PAUSE_MS: u64 = 500;
const SWEEPS: u64 = 4;
const CHURN_START: u64 = SCROLL_START + SWEEPS * (SWEEP_MS + SWEEP_PAUSE_MS);
const CHURN_COUNT: u64 = 50;
const CHURN_STEP_MS: u64 = 600;
const PICKER_START: u64 = CHURN_START + (CHURN_COUNT + 1) * CHURN_STEP_MS;
const PICKER_ROUNDS: u64 = 8;
const PICKER_STEP_MS: u64 = 2_200;
const SEARCH_START: u64 = PICKER_START + PICKER_ROUNDS * PICKER_STEP_MS;
const SEARCH_QUERIES: [&str; 3] = ["the", "you", "are"];
const SEARCH_STEP_MS: u64 = 6_500;
const MINIMIZE_START: u64 = SEARCH_START + SEARCH_QUERIES.len() as u64 * SEARCH_STEP_MS;
const RESTORE: u64 = MINIMIZE_START + 10_000;
// Zeus marks the next phase a second before it restores the window. Its
// end cue uses Duration::from_secs, truncating the fractional second.
const SETTLE_AGAIN_START: u64 = RESTORE - 1_000;
const END: u64 = (RESTORE + 40_000) / 1_000 * 1_000;

pub(crate) const SETTLE_CHECK: &str = "settle: newest message shown";
pub(crate) const SWEEP_CHECKS: [&str; 4] = [
    "scroll 1: reached the oldest message",
    "scroll 1: back at the newest message",
    "scroll 2: reached the oldest message",
    "scroll 2: back at the newest message",
];
pub(crate) const SEARCH_CHECK: &str = "search: results listed";
pub(crate) const MINIMIZED_CHECK: &str = "minimized: window reports minimized";

pub(crate) const EXPECTED_CHECKS: [(&str, &str, usize); 7] = [
    ("settle", SETTLE_CHECK, 1),
    ("scroll", SWEEP_CHECKS[0], 1),
    ("scroll", SWEEP_CHECKS[1], 1),
    ("scroll", SWEEP_CHECKS[2], 1),
    ("scroll", SWEEP_CHECKS[3], 1),
    ("search", SEARCH_CHECK, SEARCH_QUERIES.len()),
    ("minimized", MINIMIZED_CHECK, 1),
];

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Phase {
    pub name: &'static str,
    pub from_ms: u64,
    pub until_ms: u64,
    pub record_frames: bool,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Dataset {
    pub photo_chat_rows: u32,
    pub photo_chat_images: u32,
    pub photo_chat_videos: u32,
    pub photo_chat_stickers: u32,
    pub friend_chats: u32,
    pub rows_per_friend_chat: u32,
    pub picker_animated_stickers: u32,
    pub distinct_jpeg_paths: u32,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Plan {
    pub reference_commit: &'static str,
    pub window_logical: [u32; 2],
    pub sample_interval_ms: u64,
    pub timeout_ms: u64,
    pub duration_ms: u64,
    pub window_minimize_ms: u64,
    pub window_restore_ms: u64,
    pub phases: [Phase; 7],
    pub dataset: Dataset,
    pub scroll_sweeps: u64,
    pub sweep_ms: u64,
    pub sweep_pause_ms: u64,
    pub scroll_points_per_second: u32,
    pub chat_switches: u64,
    pub chat_switch_step_ms: u64,
    pub picker_rounds: u64,
    pub picker_step_ms: u64,
    pub search_queries: [&'static str; 3],
    pub search_step_ms: u64,
    pub core_includes_video_playback: bool,
}

/// Nominal reference cues, never measurements. The eventual desktop driver
/// records observed action and phase times separately from this schedule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
struct Cue {
    at_ms: u64,
    #[serde(flatten)]
    action: CueAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum CueAction {
    Phase {
        name: &'static str,
    },
    CheckNewest {
        name: &'static str,
    },
    CheckOldest {
        name: &'static str,
    },
    TranscriptScroll {
        until_ms: u64,
        points_per_second: i32,
    },
    NextChat,
    MoveToPicker,
    OpenPicker,
    MoveToStickers,
    OpenStickers,
    DismissPicker,
    FocusSearch,
    SearchCharacter {
        character: char,
    },
    CheckSearchHits {
        name: &'static str,
    },
    MoveToSearchResults,
    SearchWheel {
        points: i32,
    },
    SelectSearchText,
    ClearSearchText,
    DismissSearch,
    Minimize,
    CheckMinimized {
        name: &'static str,
    },
    Restore,
    End,
}

#[derive(Serialize)]
pub struct PlanExport {
    #[serde(flatten)]
    plan: Plan,
    nominal_cues: Vec<Cue>,
}

impl Plan {
    pub fn export(self) -> PlanExport {
        use CueAction::*;
        let mut nominal_cues = Vec::new();
        let mut add = |at_ms, action| nominal_cues.push(Cue { at_ms, action });
        for phase in self.phases {
            add(phase.from_ms, Phase { name: phase.name });
        }
        add(SCROLL_START - 1_000, CheckNewest { name: SETTLE_CHECK });
        for (sweep, name) in SWEEP_CHECKS.into_iter().enumerate() {
            let at = SCROLL_START + sweep as u64 * (self.sweep_ms + self.sweep_pause_ms);
            let until_ms = at + self.sweep_ms;
            let up = sweep % 2 == 0;
            let speed = self.scroll_points_per_second as i32;
            add(
                at,
                TranscriptScroll {
                    until_ms,
                    points_per_second: if up { speed } else { -speed },
                },
            );
            add(
                until_ms + self.sweep_pause_ms / 2,
                if up {
                    CheckOldest { name }
                } else {
                    CheckNewest { name }
                },
            );
        }
        for step in 1..=self.chat_switches {
            add(CHURN_START + step * self.chat_switch_step_ms, NextChat);
        }
        for round in 0..self.picker_rounds {
            let at = PICKER_START + round * self.picker_step_ms;
            add(at + 100, MoveToPicker);
            add(at + 500, OpenPicker);
            add(at + 1_000, MoveToStickers);
            add(at + 1_400, OpenStickers);
            add(at + 1_800, DismissPicker);
        }
        for (round, query) in self.search_queries.iter().enumerate() {
            let at = SEARCH_START + round as u64 * self.search_step_ms;
            add(at + 100, FocusSearch);
            for (index, character) in query.chars().enumerate() {
                add(at + 400 + index as u64 * 120, SearchCharacter { character });
            }
            add(at + 1_600, CheckSearchHits { name: SEARCH_CHECK });
            add(at + 1_700, MoveToSearchResults);
            // 125 events per direction at 16ms, normalized to the reference's
            // 1500 effective points/second (before adapter-specific scaling).
            for (start, points) in [(2_100, -24), (4_200, 24)] {
                for step in 0..125 {
                    add(at + start + step * 16, SearchWheel { points });
                }
            }
            add(at + 6_000, SelectSearchText);
            add(at + 6_050, ClearSearchText);
            add(at + 6_200, DismissSearch);
        }
        add(self.window_minimize_ms, Minimize);
        add(
            MINIMIZE_START + 1_500,
            CheckMinimized {
                name: MINIMIZED_CHECK,
            },
        );
        add(self.window_restore_ms, Restore);
        add(self.duration_ms, End);
        // Stable sort preserves the phase marker before a same-time action.
        nominal_cues.sort_by_key(|cue| cue.at_ms);
        PlanExport {
            plan: self,
            nominal_cues,
        }
    }
}

const fn phase(name: &'static str, from_ms: u64, until_ms: u64, record_frames: bool) -> Phase {
    Phase {
        name,
        from_ms,
        until_ms,
        record_frames,
    }
}

impl Plan {
    pub const ZEUS: Self = Self {
        reference_commit: REFERENCE,
        window_logical: [1280, 800],
        sample_interval_ms: 2_000,
        timeout_ms: 300_000,
        duration_ms: END,
        window_minimize_ms: MINIMIZE_START + 100,
        window_restore_ms: RESTORE,
        phases: [
            phase("settle", 0, SCROLL_START, false),
            phase("scroll", SCROLL_START, CHURN_START, true),
            phase("churn", CHURN_START, PICKER_START, true),
            phase("picker", PICKER_START, SEARCH_START, true),
            phase("search", SEARCH_START, MINIMIZE_START, true),
            phase("minimized", MINIMIZE_START, SETTLE_AGAIN_START, false),
            phase("settle-again", SETTLE_AGAIN_START, END, false),
        ],
        dataset: Dataset {
            photo_chat_rows: 445,
            photo_chat_images: 360,
            photo_chat_videos: 12,
            photo_chat_stickers: 12,
            friend_chats: 60,
            rows_per_friend_chat: 6,
            picker_animated_stickers: 12,
            distinct_jpeg_paths: 480,
        },
        scroll_sweeps: SWEEPS,
        sweep_ms: SWEEP_MS,
        sweep_pause_ms: SWEEP_PAUSE_MS,
        scroll_points_per_second: 21_600,
        chat_switches: CHURN_COUNT,
        chat_switch_step_ms: CHURN_STEP_MS,
        picker_rounds: PICKER_ROUNDS,
        picker_step_ms: PICKER_STEP_MS,
        search_queries: SEARCH_QUERIES,
        search_step_ms: SEARCH_STEP_MS,
        core_includes_video_playback: false,
    };
}

#[cfg(test)]
mod tests {
    use super::{CueAction, MINIMIZED_CHECK, Plan, SEARCH_CHECK, SWEEP_CHECKS};

    #[test]
    fn phase_boundaries_match_pinned_tour() {
        let p = Plan::ZEUS;
        assert_eq!(
            p.phases.map(|phase| phase.from_ms),
            [0, 10_000, 44_000, 74_600, 92_200, 111_700, 120_700,]
        );
        for adjacent in p.phases.windows(2) {
            assert_eq!(adjacent[0].until_ms, adjacent[1].from_ms);
        }
        assert_eq!(p.phases[6].until_ms, 161_000);
        assert_eq!(p.duration_ms, p.phases[6].until_ms);
        assert_eq!(p.window_minimize_ms, 111_800);
        assert_eq!(p.window_restore_ms, 121_700);
        assert_eq!(
            p.phases.map(|phase| phase.record_frames),
            [false, true, true, true, true, false, false,]
        );
    }

    #[test]
    fn exported_plan_does_not_present_configuration_as_measurements() {
        let result = serde_json::to_value(Plan::ZEUS.export()).unwrap();
        assert_eq!(result["dataset"]["photo_chat_rows"], 445);
        assert_eq!(result["dataset"]["distinct_jpeg_paths"], 480);
        assert_eq!(result["sample_interval_ms"], 2_000);
        assert_eq!(result["core_includes_video_playback"], false);
        assert!(result.get("peak_mb").is_none());
        assert_eq!(result["nominal_cues"][0]["action"], "phase");
    }

    #[test]
    fn nominal_cues_preserve_reference_workload_order_and_counts() {
        let cues = Plan::ZEUS.export().nominal_cues;
        let at = |action| {
            cues.iter()
                .filter(|cue| cue.action == action)
                .map(|cue| cue.at_ms)
                .collect::<Vec<_>>()
        };
        assert!(cues.windows(2).all(|pair| pair[0].at_ms <= pair[1].at_ms));
        let churn = at(CueAction::NextChat);
        assert_eq!(churn.len(), 50);
        assert_eq!((churn[0], churn[49]), (44_600, 74_000));
        assert_eq!(at(CueAction::OpenStickers).len(), 8);
        assert_eq!(
            at(CueAction::CheckOldest {
                name: SWEEP_CHECKS[0],
            }),
            [18_250]
        );
        assert_eq!(
            at(CueAction::CheckOldest {
                name: SWEEP_CHECKS[2],
            }),
            [35_250]
        );
        assert_eq!(
            at(CueAction::CheckSearchHits { name: SEARCH_CHECK }),
            [93_800, 100_300, 106_800]
        );
        let down = at(CueAction::SearchWheel { points: -24 });
        let up = at(CueAction::SearchWheel { points: 24 });
        assert_eq!((down.len(), up.len()), (375, 375));
        assert_eq!((down[0], up[0]), (94_300, 96_400));
        assert_eq!(at(CueAction::Minimize), [111_800]);
        assert_eq!(
            at(CueAction::CheckMinimized {
                name: MINIMIZED_CHECK,
            }),
            [113_200]
        );
        assert_eq!(at(CueAction::Restore), [121_700]);
        assert_eq!(at(CueAction::End), [161_000]);
    }
}
