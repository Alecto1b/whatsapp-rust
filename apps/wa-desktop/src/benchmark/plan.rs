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
    use super::Plan;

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
        let result = serde_json::to_value(Plan::ZEUS).unwrap();
        assert_eq!(result["dataset"]["photo_chat_rows"], 445);
        assert_eq!(result["dataset"]["distinct_jpeg_paths"], 480);
        assert_eq!(result["sample_interval_ms"], 2_000);
        assert_eq!(result["core_includes_video_playback"], false);
        assert!(result.get("peak_mb").is_none());
    }
}
