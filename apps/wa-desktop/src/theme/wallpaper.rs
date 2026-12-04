use crate::model::ThemeMode;
use crate::theme::palette;
use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry, LineCap, LineJoin, Path, Stroke};
use iced::{Color, Length, Point, Rectangle, Renderer, Size, Theme};
use std::cell::Cell;

pub const TILE_SIZE: f32 = 128.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wallpaper {
    pub mode: ThemeMode,
}

impl Wallpaper {
    pub const fn new(mode: ThemeMode) -> Self {
        Self { mode }
    }
}

#[derive(Debug, Default)]
pub struct WallpaperState {
    cache: canvas::Cache,
    cached_mode: Cell<Option<ThemeMode>>,
}

pub fn view<'a, Message: 'a>(mode: ThemeMode) -> iced::widget::Canvas<Wallpaper, Message> {
    iced::widget::canvas(Wallpaper::new(mode))
        .width(Length::Fill)
        .height(Length::Fill)
}

fn tile_grid_counts(size: Size) -> (usize, usize) {
    if !size.width.is_finite()
        || !size.height.is_finite()
        || size.width <= 0.0
        || size.height <= 0.0
    {
        return (0, 0);
    }
    let cols = (size.width / TILE_SIZE).ceil() as usize + 1;
    let rows = (size.height / TILE_SIZE).ceil() as usize + 1;
    (cols, rows)
}

fn draw_speech_bubble(frame: &mut Frame, origin: Point, stroke: Stroke<'_>) {
    let (x, y) = (origin.x, origin.y);
    let bubble = Path::new(|b| {
        b.move_to(Point::new(x + 18.0, y + 14.0));
        b.line_to(Point::new(x + 36.0, y + 14.0));
        b.quadratic_curve_to(
            Point::new(x + 42.0, y + 14.0),
            Point::new(x + 42.0, y + 20.0),
        );
        b.line_to(Point::new(x + 42.0, y + 28.0));
        b.quadratic_curve_to(
            Point::new(x + 42.0, y + 34.0),
            Point::new(x + 36.0, y + 34.0),
        );
        b.line_to(Point::new(x + 22.0, y + 34.0));
        b.line_to(Point::new(x + 15.0, y + 39.0));
        b.line_to(Point::new(x + 17.0, y + 32.0));
        b.quadratic_curve_to(
            Point::new(x + 13.0, y + 30.0),
            Point::new(x + 13.0, y + 25.0),
        );
        b.line_to(Point::new(x + 13.0, y + 20.0));
        b.quadratic_curve_to(
            Point::new(x + 13.0, y + 14.0),
            Point::new(x + 18.0, y + 14.0),
        );
        b.close();
    });
    frame.stroke(&bubble, stroke);
}

fn draw_paper_plane(frame: &mut Frame, origin: Point, stroke: Stroke<'_>) {
    let (x, y) = (origin.x, origin.y);
    let plane = Path::new(|b| {
        b.move_to(Point::new(x + 80.0, y + 24.0));
        b.line_to(Point::new(x + 106.0, y + 15.0));
        b.line_to(Point::new(x + 95.0, y + 38.0));
        b.line_to(Point::new(x + 90.0, y + 28.0));
        b.close();
    });
    frame.stroke(&plane, stroke);
}

fn draw_smile(frame: &mut Frame, origin: Point, stroke: Stroke<'_>, fill: Color) {
    let center = Point::new(origin.x + 28.0, origin.y + 84.0);
    frame.stroke(&Path::circle(center, 11.0), stroke);
    let smile = Path::new(|b| {
        b.move_to(Point::new(center.x - 4.5, center.y + 1.5));
        b.quadratic_curve_to(
            Point::new(center.x, center.y + 6.5),
            Point::new(center.x + 4.5, center.y + 1.5),
        );
    });
    frame.stroke(&smile, stroke);
    frame.fill(
        &Path::circle(Point::new(center.x - 3.5, center.y - 2.5), 1.3),
        fill,
    );
    frame.fill(
        &Path::circle(Point::new(center.x + 3.5, center.y - 2.5), 1.3),
        fill,
    );
}

fn draw_sparkle(frame: &mut Frame, origin: Point, stroke: Stroke<'_>) {
    let cx = origin.x + 64.0;
    let cy = origin.y + 58.0;
    let star = Path::new(|b| {
        b.move_to(Point::new(cx, cy - 9.0));
        b.quadratic_curve_to(Point::new(cx, cy), Point::new(cx + 9.0, cy));
        b.quadratic_curve_to(Point::new(cx, cy), Point::new(cx, cy + 9.0));
        b.quadratic_curve_to(Point::new(cx, cy), Point::new(cx - 9.0, cy));
        b.quadratic_curve_to(Point::new(cx, cy), Point::new(cx, cy - 9.0));
        b.close();
    });
    frame.stroke(&star, stroke);
}

fn draw_lock(frame: &mut Frame, origin: Point, stroke: Stroke<'_>) {
    let (x, y) = (origin.x, origin.y);
    let body = Path::rounded_rectangle(
        Point::new(x + 86.0, y + 82.0),
        Size::new(18.0, 14.0),
        3.0.into(),
    );
    frame.stroke(&body, stroke);
    let shackle = Path::new(|b| {
        b.move_to(Point::new(x + 90.5, y + 82.0));
        b.line_to(Point::new(x + 90.5, y + 77.0));
        b.quadratic_curve_to(
            Point::new(x + 95.0, y + 71.0),
            Point::new(x + 99.5, y + 77.0),
        );
        b.line_to(Point::new(x + 99.5, y + 82.0));
    });
    frame.stroke(&shackle, stroke);
}

fn draw_music_note(frame: &mut Frame, origin: Point, stroke: Stroke<'_>, fill: Color) {
    let (x, y) = (origin.x, origin.y);
    let stem = Path::new(|b| {
        b.move_to(Point::new(x + 62.0, y + 112.0));
        b.line_to(Point::new(x + 62.0, y + 98.0));
        b.line_to(Point::new(x + 71.0, y + 95.0));
        b.line_to(Point::new(x + 71.0, y + 109.0));
    });
    frame.stroke(&stem, stroke);
    frame.fill(&Path::circle(Point::new(x + 59.5, y + 112.5), 2.2), fill);
    frame.fill(&Path::circle(Point::new(x + 68.5, y + 109.5), 2.2), fill);
}

fn draw_scatter_dots(frame: &mut Frame, origin: Point, fill: Color) {
    let (x, y) = (origin.x, origin.y);
    frame.fill(&Path::circle(Point::new(x + 60.0, y + 20.0), 1.6), fill);
    frame.fill(&Path::circle(Point::new(x + 116.0, y + 56.0), 1.6), fill);
    frame.fill(&Path::circle(Point::new(x + 12.0, y + 58.0), 1.5), fill);
    frame.fill(&Path::circle(Point::new(x + 42.0, y + 116.0), 1.5), fill);
}

fn draw_doodle_tile(frame: &mut Frame, origin: Point, stroke: Stroke<'_>, fill: Color) {
    draw_speech_bubble(frame, origin, stroke);
    draw_paper_plane(frame, origin, stroke);
    draw_smile(frame, origin, stroke, fill);
    draw_sparkle(frame, origin, stroke);
    draw_lock(frame, origin, stroke);
    draw_music_note(frame, origin, stroke, fill);
    draw_scatter_dots(frame, origin, fill);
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
        if state.cached_mode.get() != Some(self.mode) {
            state.cache.clear();
            state.cached_mode.set(Some(self.mode));
        }

        let geometry = state.cache.draw(renderer, bounds.size(), |frame| {
            let p = palette(self.mode);
            frame.fill_rectangle(Point::ORIGIN, bounds.size(), p.wallpaper_bg);

            let (cols, rows) = tile_grid_counts(bounds.size());
            if cols == 0 || rows == 0 {
                return;
            }

            let stroke = Stroke::default()
                .with_color(p.wallpaper_doodle)
                .with_width(1.25)
                .with_line_cap(LineCap::Round)
                .with_line_join(LineJoin::Round);

            for row in 0..rows {
                let row_offset = if row % 2 == 1 { TILE_SIZE * 0.5 } else { 0.0 };
                let y = row as f32 * TILE_SIZE;
                for col in 0..=cols {
                    let x = col as f32 * TILE_SIZE - row_offset;
                    draw_doodle_tile(frame, Point::new(x, y), stroke, p.wallpaper_doodle);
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
    fn tile_grid_handles_empty_and_non_finite_sizes() {
        assert_eq!(tile_grid_counts(Size::new(0.0, 0.0)), (0, 0));
        assert_eq!(tile_grid_counts(Size::new(-10.0, 200.0)), (0, 0));
        assert_eq!(tile_grid_counts(Size::new(f32::NAN, 100.0)), (0, 0));
        assert_eq!(tile_grid_counts(Size::new(f32::INFINITY, 100.0)), (0, 0));
    }

    #[test]
    fn tile_grid_covers_viewport_bounds() {
        let (cols, rows) = tile_grid_counts(Size::new(800.0, 600.0));
        assert!(cols as f32 * TILE_SIZE >= 800.0);
        assert!(rows as f32 * TILE_SIZE >= 600.0);
    }

    #[test]
    fn wallpaper_tracks_theme_mode() {
        assert_eq!(Wallpaper::new(ThemeMode::Dark).mode, ThemeMode::Dark);
        assert_eq!(Wallpaper::new(ThemeMode::Light).mode, ThemeMode::Light);
    }
}
