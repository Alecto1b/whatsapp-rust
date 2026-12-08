//! Motion timings and curves taken from WhatsApp Web's `WAWebTransitions` presets and
//! component styles (`research/whatsapp-web/INTERACTION_SPEC.md` section 1).

use iced::animation::{Animation, Easing};
use iced::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transition {
    pub duration: Duration,
    pub easing: Easing,
    pub delay: Duration,
}

impl Transition {
    const fn new(millis: u64, easing: Easing) -> Self {
        Self {
            duration: Duration::from_millis(millis),
            easing,
            delay: Duration::ZERO,
        }
    }

    const fn after(self, millis: u64) -> Self {
        self.delayed(Duration::from_millis(millis))
    }

    pub const fn delayed(self, delay: Duration) -> Self {
        Self { delay, ..self }
    }

    /// An entrance that has not started yet.
    pub fn animation(self) -> Animation<bool> {
        Animation::new(false)
            .duration(self.duration)
            .easing(self.easing)
            .delay(self.delay)
    }
}

/// Dropdowns (message, chat, chat-row, attach and header menus). WhatsApp Web runs them as
/// linear 300 ms keyframes and eases each segment itself, see [`dropdown`].
pub const MENU: Transition = Transition::new(300, Easing::Linear);
/// `drawer-left` / `slide-left`: the info drawer slides in over the chat.
pub const DRAWER_SLIDE: Transition = Transition::new(300, Easing::Custom(decelerate));
/// `WAWebMain` right drawer width settle when the drawer sits beside the chat.
pub const DRAWER_PUSH: Transition = Transition::new(200, Easing::EaseOutCubic);
/// `modal` backdrop `opacity 0 -> 1`.
pub const MODAL_BACKDROP: Transition = Transition::new(300, Easing::Custom(modal_enter));
/// `modal` popup `scale 0 -> 1`, starting after the backdrop has begun.
pub const MODAL_CARD: Transition = Transition::new(200, Easing::Custom(modal_enter)).after(180);
/// `typing-indicator`: height `0 -> 24px` while it rises from below.
pub const TYPING_INDICATOR: Transition = Transition::new(400, Easing::Custom(decelerate));
pub const TYPING_INDICATOR_RISE: f32 = 24.0;
/// `WAWebAddOnBubble` reaction pill pop.
pub const REACTION_PILL: Transition = Transition::new(520, Easing::Custom(reaction_pop));
/// `WAWebSendReactionsTrayV2` per-emoji pop.
pub const REACTION_TRAY: Transition = Transition::new(551, Easing::Custom(tray_pop));
pub const REACTION_TRAY_STAGGER: Duration = Duration::from_millis(33);
/// Multi-select checkbox gutter `0 -> 40px`, and the `slide-up` selection bar.
pub const SELECTION: Transition = Transition::new(300, Easing::Custom(decelerate));
/// `compose-panel-down` reply banner: `maxHeight 0 -> 200px, translateY 24px -> 0`. Velocity's
/// default curve is `swing`, which is `EaseInOut`.
pub const REPLY_BANNER: Transition = Transition::new(300, Easing::EaseInOut);
pub const REPLY_BANNER_RISE: f32 = 24.0;

fn decelerate(t: f32) -> f32 {
    cubic_bezier((0.1, 0.82), (0.25, 1.0), t)
}

/// How far a dropdown has to travel to its resting place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DropdownFrame {
    pub scale: f32,
    /// Share of [`DROPDOWN_RISE`] still left to cover.
    pub rise_left: f32,
    pub opacity: f32,
}

pub const DROPDOWN_RISE: f32 = 8.0;

/// WhatsApp Web's dropdown keyframes, read from the live page: `translateY(8px) scale(.95)`,
/// then `scale(1.01)` at the halfway mark, then `scale(1)`, each leg eased by
/// `cubic-bezier(.17, .17, 0, 1)`. Opacity runs 0 to 1 over the whole animation on the same
/// curve, which the recorded 60 fps frames of the attach menu match.
pub fn dropdown(t: f32) -> DropdownFrame {
    let ease = |s: f32| cubic_bezier((0.17, 0.17), (0.0, 1.0), s);
    let t = t.clamp(0.0, 1.0);
    let opacity = ease(t);
    if t < 0.5 {
        let e = ease(t * 2.0);
        return DropdownFrame {
            scale: 0.95 + 0.06 * e,
            rise_left: 1.0 - e,
            opacity,
        };
    }
    DropdownFrame {
        scale: 1.01 - 0.01 * ease(t * 2.0 - 1.0),
        rise_left: 0.0,
        opacity,
    }
}

fn modal_enter(t: f32) -> f32 {
    cubic_bezier((0.19, 0.73), (0.28, 1.0), t)
}

fn reaction_pop(t: f32) -> f32 {
    cubic_bezier((0.83, 0.0), (0.17, 1.0), t)
}

fn tray_pop(t: f32) -> f32 {
    cubic_bezier((0.33, 0.0), (0.0, 1.0), t)
}

/// CSS `cubic-bezier(x1, y1, x2, y2)` evaluated at time `t`.
pub fn cubic_bezier((x1, y1): (f32, f32), (x2, y2): (f32, f32), t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let at = |a: f32, b: f32, s: f32| {
        let inv = 1.0 - s;
        3.0 * inv * inv * s * a + 3.0 * inv * s * s * b + s * s * s
    };
    let slope = |a: f32, b: f32, s: f32| {
        let inv = 1.0 - s;
        3.0 * inv * inv * a + 6.0 * inv * s * (b - a) + 3.0 * s * s * (1.0 - b)
    };
    let newton = (0..8).try_fold(t, |s, _| {
        let error = at(x1, x2, s) - t;
        let d = slope(x1, x2, s);
        if error.abs() < 1e-5 {
            return Err(s);
        }
        if d.abs() < 1e-6 {
            return Ok(f32::NAN);
        }
        Ok((s - error / d).clamp(0.0, 1.0))
    });
    let s = match newton {
        Err(s) => s,
        Ok(s) if s.is_finite() && (at(x1, x2, s) - t).abs() < 1e-4 => s,
        Ok(_) => bisect(|s| at(x1, x2, s), t),
    };
    at(y1, y2, s)
}

fn bisect(x_of: impl Fn(f32) -> f32, t: f32) -> f32 {
    let (lo, hi) = (0..32).fold((0.0_f32, 1.0_f32), |(lo, hi), _| {
        let mid = (lo + hi) / 2.0;
        if x_of(mid) < t { (mid, hi) } else { (lo, mid) }
    });
    (lo + hi) / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cubic_bezier_matches_css_reference_values() {
        // CSS `ease` is cubic-bezier(.25, .1, .25, 1); browsers report 0.8024 at t = 0.5.
        assert!((cubic_bezier((0.25, 0.1), (0.25, 1.0), 0.5) - 0.8024).abs() < 1e-3);
        assert!((cubic_bezier((0.42, 0.0), (0.58, 1.0), 0.5) - 0.5).abs() < 1e-4);
        for curve in [decelerate, modal_enter, reaction_pop, tray_pop] {
            assert!(curve(0.0).abs() < 1e-4);
            assert!((curve(1.0) - 1.0).abs() < 1e-4);
            let samples: Vec<f32> = (0..=20).map(|i| curve(i as f32 / 20.0)).collect();
            assert!(samples.windows(2).all(|pair| pair[1] >= pair[0] - 1e-4));
        }
    }

    #[test]
    fn a_dropdown_starts_nearly_full_size_overshoots_and_settles() {
        let start = dropdown(0.0);
        assert!((start.scale - 0.95).abs() < 1e-4 && (start.rise_left - 1.0).abs() < 1e-4);
        let half = dropdown(0.5);
        assert!((half.scale - 1.01).abs() < 1e-4 && half.rise_left == 0.0);
        let end = dropdown(1.0);
        assert!((end.scale - 1.0).abs() < 1e-4);
        assert!(
            dropdown(0.25).scale > 0.99,
            "each leg front-loads its motion"
        );
    }

    #[test]
    fn a_dropdown_fades_in_as_fast_as_the_recorded_attach_menu() {
        // Panel opacity read from the attach menu recorded in WA Electron at 60 fps on
        // 2026-12-07; one 8-bit step of that panel is worth about 0.14.
        for (ms, recorded) in [(16.7, 0.14), (50.0, 0.57), (83.3, 0.71), (166.6, 1.0)] {
            let opacity = dropdown(ms / 300.0).opacity;
            assert!((opacity - recorded).abs() < 0.15, "{ms} ms: {opacity}");
        }
        assert!(dropdown(0.0).opacity.abs() < 1e-4);
        assert!((dropdown(1.0).opacity - 1.0).abs() < 1e-4);
    }

    #[test]
    fn decelerate_covers_most_of_the_way_in_the_first_third() {
        let third = decelerate(1.0 / 3.0);
        assert!(third > 0.8, "{third}");
    }
}
