use crate::theme::{layout, spacing};
use iced::Padding;

pub const DIVIDER_WIDTH: f32 = 1.0;
pub const BUBBLE_TAIL_WIDTH: f32 = 8.0;
pub const BUBBLE_TAIL_HEIGHT: f32 = 13.0;
pub const TIMELINE_MAX_WIDTH: f32 = 1600.0;

const TIMELINE_INSET_LEFT: f32 = 62.0;
const TIMELINE_INSET_RIGHT: f32 = 57.0;
const TIMELINE_SCROLLBAR_GUTTER: f32 = 10.0;
const NARROW_DRAWER_WIDTH: f32 = 340.0;
const PUSHING_DRAWER_MAX_WIDTH: f32 = 566.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellBreakpoint {
    Wide,
    Medium,
    Compact,
    Narrow,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Drawer {
    /// Takes room away from the conversation.
    Pushing(f32),
    /// Floats over the conversation.
    Overlaying(f32),
}

impl Drawer {
    pub const fn width(self) -> f32 {
        match self {
            Self::Pushing(width) | Self::Overlaying(width) => width,
        }
    }
}

pub fn breakpoint_for_width(window: f32) -> ShellBreakpoint {
    if window >= layout::BREAKPOINT_WIDE {
        ShellBreakpoint::Wide
    } else if window > layout::BREAKPOINT_COMPACT {
        ShellBreakpoint::Medium
    } else if window > layout::BREAKPOINT_NARROW {
        ShellBreakpoint::Compact
    } else {
        ShellBreakpoint::Narrow
    }
}

/// `None` in the single-pane layout, where the list fills whatever the rail leaves.
pub fn chat_list_width(window: f32) -> Option<f32> {
    if breakpoint_for_width(window) == ShellBreakpoint::Narrow {
        return None;
    }
    let share = if window >= layout::BREAKPOINT_WIDE {
        0.30
    } else if window >= layout::BREAKPOINT_COMPACT {
        0.40
    } else {
        0.45
    };
    Some(window * share)
}

pub fn drawer(window: f32) -> Drawer {
    match breakpoint_for_width(window) {
        ShellBreakpoint::Wide => Drawer::Pushing((window * 0.30).min(PUSHING_DRAWER_MAX_WIDTH)),
        ShellBreakpoint::Medium => Drawer::Overlaying(window * 0.60 - 64.0),
        ShellBreakpoint::Compact => Drawer::Overlaying(window * 0.55 - 64.0),
        ShellBreakpoint::Narrow => Drawer::Overlaying(NARROW_DRAWER_WIDTH),
    }
}

pub fn conversation_width(window: f32, drawer_open: bool) -> f32 {
    let Some(list) = chat_list_width(window) else {
        return window - layout::NAV_RAIL_COMPACT_WIDTH - DIVIDER_WIDTH;
    };
    let pushed = match drawer(window) {
        Drawer::Pushing(width) if drawer_open => width + DIVIDER_WIDTH,
        Drawer::Pushing(_) | Drawer::Overlaying(_) => 0.0,
    };
    window - layout::NAV_RAIL_WIDTH - list - 2.0 * DIVIDER_WIDTH - pushed
}

pub fn bubble_max_width(window: f32, drawer_open: bool) -> f32 {
    let cap = if window <= 900.0 {
        0.95
    } else if window <= 1024.0 {
        0.85
    } else if window <= 1300.0 {
        0.75
    } else {
        0.65
    };
    let timeline = (conversation_width(window, drawer_open) - TIMELINE_SCROLLBAR_GUTTER)
        .min(TIMELINE_MAX_WIDTH);
    ((timeline - TIMELINE_INSET_LEFT - TIMELINE_INSET_RIGHT) * cap).max(0.0)
}

/// The insets locate the bubble edges; the tail hangs inside them.
pub fn timeline_padding(window: f32) -> Padding {
    let vertical = Padding::from([spacing::MD, spacing::MD]);
    if breakpoint_for_width(window) == ShellBreakpoint::Narrow {
        return vertical;
    }
    vertical
        .left(TIMELINE_INSET_LEFT - BUBBLE_TAIL_WIDTH)
        .right(TIMELINE_INSET_RIGHT - BUBBLE_TAIL_WIDTH)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 0.01,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn shell_breakpoints_match_whatsapp_web_spec() {
        assert_eq!(breakpoint_for_width(1440.0), ShellBreakpoint::Wide);
        assert_eq!(breakpoint_for_width(1301.0), ShellBreakpoint::Wide);
        assert_eq!(breakpoint_for_width(1300.0), ShellBreakpoint::Medium);
        assert_eq!(breakpoint_for_width(901.0), ShellBreakpoint::Medium);
        assert_eq!(breakpoint_for_width(900.0), ShellBreakpoint::Compact);
        assert_eq!(breakpoint_for_width(749.0), ShellBreakpoint::Compact);
        assert_eq!(breakpoint_for_width(748.0), ShellBreakpoint::Narrow);
        assert_eq!(breakpoint_for_width(480.0), ShellBreakpoint::Narrow);
    }

    #[test]
    fn chat_list_takes_a_window_share_until_single_pane() {
        for (window, expected) in [
            (1440.0, 432.0),
            (1301.0, 390.3),
            (1300.0, 520.0),
            (900.0, 360.0),
            (899.0, 404.55),
            (749.0, 337.05),
        ] {
            assert_close(chat_list_width(window).unwrap_or_default(), expected);
        }
        assert_eq!(chat_list_width(748.0), None);
    }

    #[test]
    fn drawer_pushes_only_on_wide_windows() {
        for (window, pushing, width) in [
            (2560.0, true, 566.0),
            (1440.0, true, 432.0),
            (1300.0, false, 716.0),
            (901.0, false, 476.6),
            (900.0, false, 431.0),
            (749.0, false, 347.95),
            (748.0, false, 340.0),
        ] {
            let found = drawer(window);
            assert_eq!(matches!(found, Drawer::Pushing(_)), pushing, "at {window}");
            assert_close(found.width(), width);
        }
    }

    #[test]
    fn only_a_pushing_drawer_narrows_the_conversation() {
        assert_close(conversation_width(1440.0, false), 942.0);
        assert_close(conversation_width(1440.0, true), 509.0);
        assert_close(
            conversation_width(1200.0, true),
            conversation_width(1200.0, false),
        );
        assert_close(conversation_width(600.0, true), 543.0);
    }

    #[test]
    fn bubble_width_follows_the_conversation_and_window_cap() {
        for (window, drawer_open, expected) in [
            (1440.0, false, 528.45),
            (1440.0, true, 247.0),
            (3000.0, false, 962.65),
            (1300.0, false, 438.75),
            (1024.0, false, 356.49),
            (900.0, false, 327.75),
        ] {
            assert_close(bubble_max_width(window, drawer_open), expected);
        }
        assert_close(bubble_max_width(100.0, false), 0.0);
    }

    #[test]
    fn narrow_windows_keep_a_small_timeline_padding() {
        assert!(timeline_padding(600.0).left < timeline_padding(1440.0).left);
        assert_close(timeline_padding(1440.0).left + BUBBLE_TAIL_WIDTH, 62.0);
        assert_close(timeline_padding(1440.0).right + BUBBLE_TAIL_WIDTH, 57.0);
    }
}
