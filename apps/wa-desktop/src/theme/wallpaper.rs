use crate::model::{ThemeMode, WallpaperPrefs, WallpaperPreset};
use crate::theme::palette;
use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry, LineCap, LineJoin, Path, Stroke};
use iced::{Color, Length, Point, Radians, Rectangle, Renderer, Size, Theme, Vector};
use std::cell::Cell;

const DARK_CELL_SIZE: f32 = 42.0;
const LIGHT_CELL_SIZE: f32 = 26.0;

fn doodle_metrics(mode: ThemeMode) -> (f32, f32, f32) {
    // Adjust light density against the browser reference; dark is still unmeasured.
    if mode == ThemeMode::Light {
        (LIGHT_CELL_SIZE, 5.0, 1.5)
    } else {
        (DARK_CELL_SIZE, 9.0, 1.2)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wallpaper {
    mode: ThemeMode,
    prefs: WallpaperPrefs,
}

impl Wallpaper {
    pub const fn new(mode: ThemeMode, prefs: WallpaperPrefs) -> Self {
        Self { mode, prefs }
    }
}

#[derive(Debug, Default)]
pub struct WallpaperState {
    cache: canvas::Cache,
    cached_key: Cell<Option<Wallpaper>>,
}

pub fn view<'a, Message: 'a>(
    mode: ThemeMode,
    prefs: WallpaperPrefs,
) -> iced::widget::Canvas<Wallpaper, Message> {
    iced::widget::canvas(Wallpaper::new(mode, prefs))
        .width(Length::Fill)
        .height(Length::Fill)
}

#[derive(Debug, Clone, Copy)]
enum Motif {
    Bubble,
    Plane,
    Smile,
    Sparkle,
    Lock,
    Note,
    Heart,
    Cup,
    Leaf,
    Camera,
    Moon,
    Ring,
}

const MOTIFS: [Motif; 12] = [
    Motif::Bubble,
    Motif::Plane,
    Motif::Smile,
    Motif::Sparkle,
    Motif::Lock,
    Motif::Note,
    Motif::Heart,
    Motif::Cup,
    Motif::Leaf,
    Motif::Camera,
    Motif::Moon,
    Motif::Ring,
];

#[derive(Debug, Clone, Copy)]
struct Placement {
    motif: Motif,
    center: Point,
    rotation: Radians,
    scale: f32,
}

const fn cell_hash(col: usize, row: usize) -> u32 {
    let seed = (col as u32).wrapping_mul(0x9E37_79B1) ^ (row as u32).wrapping_mul(0x85EB_CA77);
    let mixed = (seed ^ (seed >> 15)).wrapping_mul(0x2C1B_3C6D);
    mixed ^ (mixed >> 13)
}

fn unit(hash: u32, shift: u32) -> f32 {
    f32::from(((hash >> shift) & 0xFF) as u8) / 255.0 - 0.5
}

fn placement(col: usize, row: usize, cell_size: f32, jitter: f32) -> Placement {
    let hash = cell_hash(col, row);
    let stagger = if row % 2 == 1 { cell_size * 0.5 } else { 0.0 };
    Placement {
        motif: MOTIFS[hash as usize % MOTIFS.len()],
        center: Point::new(
            col as f32 * cell_size - stagger + unit(hash, 8) * jitter,
            row as f32 * cell_size + unit(hash, 16) * jitter,
        ),
        rotation: Radians(unit(hash, 24) * 1.4),
        scale: 1.0 + unit(hash, 4) * 0.35,
    }
}

fn grid_counts(size: Size, cell_size: f32) -> (usize, usize) {
    if !size.width.is_finite()
        || !size.height.is_finite()
        || size.width <= 0.0
        || size.height <= 0.0
    {
        return (0, 0);
    }
    let cols = (size.width / cell_size).ceil() as usize + 2;
    let rows = (size.height / cell_size).ceil() as usize + 1;
    (cols, rows)
}

fn polyline(points: &[(f32, f32)], closed: bool) -> Path {
    Path::new(|path| {
        for (index, &(x, y)) in points.iter().enumerate() {
            if index == 0 {
                path.move_to(Point::new(x, y));
            } else {
                path.line_to(Point::new(x, y));
            }
        }
        if closed {
            path.close();
        }
    })
}

type ControlThenEnd = ((f32, f32), (f32, f32));

fn curves(start: (f32, f32), segments: &[ControlThenEnd]) -> Path {
    Path::new(|path| {
        path.move_to(Point::new(start.0, start.1));
        for &((cx, cy), (x, y)) in segments {
            path.quadratic_curve_to(Point::new(cx, cy), Point::new(x, y));
        }
    })
}

fn draw_motif(frame: &mut Frame, motif: Motif, stroke: Stroke<'_>, fill: Color) {
    let dot = |x: f32, y: f32| Path::circle(Point::new(x, y), 1.1);
    match motif {
        Motif::Bubble => {
            frame.stroke(
                &curves(
                    (-6.0, 6.0),
                    &[
                        ((-11.0, 2.0), (-9.0, -4.0)),
                        ((-5.0, -10.0), (3.0, -8.0)),
                        ((11.0, -5.0), (8.0, 2.0)),
                        ((5.0, 8.0), (-2.0, 7.0)),
                        ((-6.0, 10.0), (-10.0, 10.0)),
                        ((-7.0, 8.0), (-6.0, 6.0)),
                    ],
                ),
                stroke,
            );
            frame.fill(&dot(-3.0, -1.0), fill);
            frame.fill(&dot(1.0, -1.0), fill);
        }
        Motif::Plane => {
            frame.stroke(
                &polyline(
                    &[(-10.0, -2.0), (10.0, -9.0), (2.0, 9.0), (-1.0, 1.0)],
                    true,
                ),
                stroke,
            );
            frame.stroke(&polyline(&[(-1.0, 1.0), (10.0, -9.0)], false), stroke);
        }
        Motif::Smile => {
            frame.stroke(&Path::circle(Point::ORIGIN, 9.0), stroke);
            frame.stroke(&curves((-4.0, 2.0), &[((0.0, 7.0), (4.0, 2.0))]), stroke);
            frame.fill(&dot(-3.0, -2.5), fill);
            frame.fill(&dot(3.0, -2.5), fill);
        }
        Motif::Sparkle => {
            frame.stroke(
                &curves(
                    (0.0, -9.0),
                    &[
                        ((0.0, 0.0), (9.0, 0.0)),
                        ((0.0, 0.0), (0.0, 9.0)),
                        ((0.0, 0.0), (-9.0, 0.0)),
                        ((0.0, 0.0), (0.0, -9.0)),
                    ],
                ),
                stroke,
            );
            frame.fill(&dot(8.0, -8.0), fill);
        }
        Motif::Lock => {
            frame.stroke(
                &Path::rounded_rectangle(Point::new(-7.0, -1.0), Size::new(14.0, 10.0), 2.5.into()),
                stroke,
            );
            frame.stroke(
                &curves(
                    (-4.0, -1.0),
                    &[((-4.0, -9.0), (0.0, -9.0)), ((4.0, -9.0), (4.0, -1.0))],
                ),
                stroke,
            );
        }
        Motif::Note => {
            frame.stroke(
                &polyline(&[(-4.0, 6.0), (-4.0, -7.0), (6.0, -9.0), (6.0, 4.0)], false),
                stroke,
            );
            frame.stroke(&Path::circle(Point::new(-6.5, 6.5), 2.6), stroke);
            frame.stroke(&Path::circle(Point::new(3.5, 4.5), 2.6), stroke);
        }
        Motif::Heart => frame.stroke(
            &curves(
                (0.0, 8.0),
                &[
                    ((-11.0, 0.0), (-8.0, -5.0)),
                    ((-4.0, -10.0), (0.0, -3.0)),
                    ((4.0, -10.0), (8.0, -5.0)),
                    ((11.0, 0.0), (0.0, 8.0)),
                ],
            ),
            stroke,
        ),
        Motif::Cup => {
            frame.stroke(
                &polyline(&[(-8.0, -3.0), (-6.0, 8.0), (4.0, 8.0), (6.0, -3.0)], true),
                stroke,
            );
            frame.stroke(&curves((5.5, 0.0), &[((12.0, 1.0), (4.8, 5.0))]), stroke);
            frame.stroke(
                &curves((-2.0, -6.0), &[((1.0, -8.0), (-1.0, -11.0))]),
                stroke,
            );
        }
        Motif::Leaf => {
            frame.stroke(
                &curves(
                    (-8.0, 8.0),
                    &[((-9.0, -7.0), (9.0, -9.0)), ((7.0, 9.0), (-8.0, 8.0))],
                ),
                stroke,
            );
            frame.stroke(&polyline(&[(-9.0, 9.0), (3.0, -3.0)], false), stroke);
        }
        Motif::Camera => {
            frame.stroke(
                &Path::rounded_rectangle(Point::new(-9.0, -5.0), Size::new(18.0, 13.0), 3.0.into()),
                stroke,
            );
            frame.stroke(
                &polyline(
                    &[(-4.0, -5.0), (-2.0, -8.0), (2.0, -8.0), (4.0, -5.0)],
                    false,
                ),
                stroke,
            );
            frame.stroke(&Path::circle(Point::new(0.0, 1.5), 3.5), stroke);
        }
        Motif::Moon => frame.stroke(
            &curves(
                (3.0, -9.0),
                &[
                    ((-10.0, -8.0), (-8.0, 2.0)),
                    ((-4.0, 12.0), (8.0, 5.0)),
                    ((-4.0, 4.0), (3.0, -9.0)),
                ],
            ),
            stroke,
        ),
        Motif::Ring => {
            frame.stroke(&Path::circle(Point::ORIGIN, 4.5), stroke);
            frame.fill(&dot(9.0, 5.0), fill);
            frame.fill(&dot(-8.0, -7.0), fill);
        }
    }
}

/// Locally designed soft hues; foreground, bubble, system badges, and theme are untouched.
pub const fn background(mode: ThemeMode, preset: WallpaperPreset) -> Color {
    use WallpaperPreset::{Default, Ocean, Rose, Sage};
    match (mode, preset) {
        (_, Default) => palette(mode).wallpaper_bg,
        (ThemeMode::Light, Sage) => super::rgb(0xE4F1EA),
        (ThemeMode::Light, Ocean) => super::rgb(0xE6EFF8),
        (ThemeMode::Light, Rose) => super::rgb(0xF5E8EC),
        (ThemeMode::Dark, Sage) => super::rgb(0x12251D),
        (ThemeMode::Dark, Ocean) => super::rgb(0x142430),
        (ThemeMode::Dark, Rose) => super::rgb(0x292025),
    }
}
const fn ink(mode: ThemeMode, preset: WallpaperPreset) -> Color {
    match (mode, preset) {
        (_, WallpaperPreset::Default) => palette(mode).wallpaper_doodle,
        (ThemeMode::Light, _) => super::rgba(0x000000, 0.045),
        // Slightly softer than legacy white ink to retain secondary-text contrast
        // where several existing strokes overlap on a tinted dark background.
        (ThemeMode::Dark, _) => super::rgba(0xFFFFFF, 0.035),
    }
}

impl<Message> canvas::Program<Message> for Wallpaper {
    type State = WallpaperState;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        if state.cached_key.get() != Some(*self) {
            state.cache.clear();
            state.cached_key.set(Some(*self));
        }

        let geometry = state.cache.draw(renderer, bounds.size(), |frame| {
            frame.fill_rectangle(
                Point::ORIGIN,
                bounds.size(),
                background(self.mode, self.prefs.preset),
            );
            if !self.prefs.doodles {
                return;
            }
            let doodle = ink(self.mode, self.prefs.preset);

            let (cell_size, jitter, stroke_width) = doodle_metrics(self.mode);
            let (cols, rows) = grid_counts(bounds.size(), cell_size);
            let stroke = Stroke::default()
                .with_color(doodle)
                .with_width(stroke_width)
                .with_line_cap(LineCap::Round)
                .with_line_join(LineJoin::Round);

            for row in 0..rows {
                for col in 0..cols {
                    let at = placement(col, row, cell_size, jitter);
                    frame.with_save(|frame| {
                        frame.translate(Vector::new(at.center.x, at.center.y));
                        frame.rotate(at.rotation);
                        frame.scale(at.scale);
                        draw_motif(frame, at.motif, stroke, doodle);
                    });
                }
            }
        });

        vec![geometry]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_handles_empty_and_non_finite_sizes() {
        for size in [
            Size::new(0.0, 0.0),
            Size::new(-10.0, 200.0),
            Size::new(f32::NAN, 100.0),
            Size::new(f32::INFINITY, 100.0),
        ] {
            assert_eq!(grid_counts(size, LIGHT_CELL_SIZE), (0, 0));
        }
    }

    #[test]
    fn grid_covers_viewport_bounds() {
        for cell_size in [LIGHT_CELL_SIZE, DARK_CELL_SIZE] {
            let (cols, rows) = grid_counts(Size::new(800.0, 600.0), cell_size);
            assert!(cols as f32 * cell_size >= 800.0);
            assert!(rows as f32 * cell_size >= 600.0);
        }
    }

    #[test]
    fn light_density_increases_without_changing_the_dark_grid() {
        let (dark_cell, dark_jitter, dark_stroke) = doodle_metrics(ThemeMode::Dark);
        assert_eq!((dark_cell, dark_jitter, dark_stroke), (42.0, 9.0, 1.2));
        let (light_cell, _, _) = doodle_metrics(ThemeMode::Light);
        let size = Size::new(800.0, 600.0);
        let (light_cols, light_rows) = grid_counts(size, light_cell);
        let (dark_cols, dark_rows) = grid_counts(size, dark_cell);
        assert!(light_cols * light_rows > 2 * dark_cols * dark_rows);
    }

    #[test]
    fn wallpaper_tracks_theme_mode() {
        assert_eq!(
            Wallpaper::new(ThemeMode::Dark, WallpaperPrefs::default()).mode,
            ThemeMode::Dark
        );
        assert_eq!(
            Wallpaper::new(ThemeMode::Light, WallpaperPrefs::default()).mode,
            ThemeMode::Light
        );
    }
}

#[cfg(test)]
#[path = "wallpaper_pixels_tests.rs"]
mod pixel_tests;
