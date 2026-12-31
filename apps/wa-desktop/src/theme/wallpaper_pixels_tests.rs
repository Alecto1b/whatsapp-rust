use super::*;
use iced::advanced::renderer::{Headless, Style};
use iced_test::runtime::{UserInterface, user_interface::Cache};

const WIDTH: u32 = 224;
const HEIGHT: u32 = 148;

fn pixels<'a>(
    renderer: &mut Renderer,
    cache: &mut Cache,
    element: impl Into<iced::Element<'a, ()>>,
    mode: ThemeMode,
) -> Vec<u8> {
    pixels_at(renderer, cache, element, mode, Size::new(WIDTH, HEIGHT))
}
fn pixels_at<'a>(
    renderer: &mut Renderer,
    cache: &mut Cache,
    element: impl Into<iced::Element<'a, ()>>,
    mode: ThemeMode,
    size: Size<u32>,
) -> Vec<u8> {
    let mut ui = UserInterface::build(
        element,
        Size::new(size.width as f32, size.height as f32),
        std::mem::take(cache),
        renderer,
    );
    let theme = if mode == ThemeMode::Dark {
        Theme::Dark
    } else {
        Theme::Light
    };
    ui.draw(
        renderer,
        &theme,
        &Style {
            text_color: Color::BLACK,
        },
        mouse::Cursor::Unavailable,
    );
    let out = renderer.screenshot(size, 1., Color::from_rgb8(255, 0, 255));
    *cache = ui.into_cache();
    out
}
fn shot(
    renderer: &mut Renderer,
    cache: &mut Cache,
    mode: ThemeMode,
    preset: WallpaperPreset,
    doodles: bool,
) -> Vec<u8> {
    pixels(
        renderer,
        cache,
        view::<()>(mode, WallpaperPrefs { preset, doodles }),
        mode,
    )
}
fn rgba_rows(bytes: &[u8]) -> &[[u8; 4]] {
    let (rows, remainder) = bytes.as_chunks::<4>();
    assert!(
        remainder.is_empty(),
        "headless screenshot not whole RGBA pixels"
    );
    rows
}

fn contrast(foreground: Color, background: Color) -> f32 {
    fn linear(v: f32) -> f32 {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    }
    let luminance = |r, g, b| 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
    let blended = |v, b| foreground.a * v + (1. - foreground.a) * b;
    let a = luminance(
        blended(foreground.r, background.r),
        blended(foreground.g, background.g),
        blended(foreground.b, background.b),
    );
    let b = luminance(background.r, background.g, background.b);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn wallpaper_pixels_retained_canvas_tracks_color_pattern_theme_and_restores_legacy_bytes() {
    let mut renderer = futures::executor::block_on(<Renderer as Headless>::new(
        iced::Font::DEFAULT,
        iced::Pixels(16.),
        Some("tiny-skia"),
    ))
    .unwrap();
    // This same retained tree and renderer survive EVERY following value/size/theme sequence.
    let mut held = Cache::default();
    let mut last: Option<Vec<u8>> = None;
    for mode in [ThemeMode::Dark, ThemeMode::Light, ThemeMode::Dark] {
        let mut separate = Cache::default();
        let legacy = pixels(
            &mut renderer,
            &mut separate,
            iced::widget::canvas(Legacy(mode))
                .width(Length::Fill)
                .height(Length::Fill),
            mode,
        );
        assert_eq!(
            shot(
                &mut renderer,
                &mut held,
                mode,
                WallpaperPreset::Default,
                true
            ),
            legacy
        );
        for preset in WallpaperPreset::ALL {
            let bg = background(mode, preset);
            let off = shot(&mut renderer, &mut held, mode, preset, false);
            assert!(rgba_rows(&off).iter().all(|px| *px == bg.into_rgba8()));
            if let Some(prev) = &last {
                assert_ne!(prev, &off, "different preset or theme remained cached");
            }
            let on = shot(&mut renderer, &mut held, mode, preset, true);
            let different = rgba_rows(&on)
                .iter()
                .zip(rgba_rows(&off))
                .filter(|(a, b)| a != b)
                .count();
            let count = (WIDTH * HEIGHT) as usize;
            assert!(
                different > count / 200 && different < count / 2,
                "pattern painted {different} / {count} pixels for {mode:?}/{preset:?}"
            );
            // Check both normal and secondary text over every actual ink/antialias sample,
            // not only the declared background color or the original default.
            let colors = rgba_rows(&on)
                .iter()
                .map(|px| [px[0], px[1], px[2]])
                .collect::<std::collections::BTreeSet<_>>();
            let mut worst = [f32::INFINITY; 2];
            for [r, g, b] in colors {
                let actual = Color::from_rgb8(r, g, b);
                for (i, foreground) in [palette(mode).text_primary, palette(mode).text_secondary]
                    .into_iter()
                    .enumerate()
                {
                    worst[i] = worst[i].min(contrast(foreground, actual));
                }
            }
            eprintln!(
                "Sampled {mode:?}/{preset:?} min primary/secondary contrast: {:.3}/{:.3}",
                worst[0], worst[1]
            );
            // The original pattern is separately required to be byte-identical above.
            // Report its measured baseline; enforce the new contrast gate on *new* colors.
            if preset != WallpaperPreset::Default {
                assert!(
                    worst.iter().all(|ratio| *ratio >= 4.5),
                    "unreadable added {mode:?}/{preset:?}: {worst:?}"
                );
            }
            assert_eq!(shot(&mut renderer, &mut held, mode, preset, false), off);
            last = Some(off);
        }
        assert_eq!(
            shot(
                &mut renderer,
                &mut held,
                mode,
                WallpaperPreset::Default,
                true
            ),
            legacy,
            "reset did not restore the original canvas"
        );
        for size in [
            Size::new(336, 112),
            Size::new(116, 200),
            Size::new(WIDTH, HEIGHT),
        ] {
            let actual = pixels_at(
                &mut renderer,
                &mut held,
                view::<()>(mode, WallpaperPrefs::default()),
                mode,
                size,
            );
            let expected = pixels_at(
                &mut renderer,
                &mut Cache::default(),
                iced::widget::canvas(Legacy(mode))
                    .width(Length::Fill)
                    .height(Length::Fill),
                mode,
                size,
            );
            assert_eq!(actual.len(), 4 * (size.width * size.height) as usize);
            assert_eq!(
                actual, expected,
                "resizing retained geometry altered the original default"
            );
        }
    }
}

// Freeze the pre-#271 wallpaper composition on c9d1980. Render it as a separate tree
// through the same software backend. This compares native RGBA, not just palette fields.
struct Legacy(ThemeMode);
impl canvas::Program<()> for Legacy {
    type State = canvas::Cache;
    fn draw(
        &self,
        cache: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mode = self.0;
        let geometry = cache.draw(renderer, bounds.size(), |frame| {
            let p = palette(mode);
            frame.fill_rectangle(Point::ORIGIN, bounds.size(), p.wallpaper_bg);
            let (cell_size, jitter, stroke_width) = doodle_metrics(mode);
            let (cols, rows) = grid_counts(bounds.size(), cell_size);
            let stroke = Stroke::default()
                .with_color(p.wallpaper_doodle)
                .with_width(stroke_width)
                .with_line_cap(LineCap::Round)
                .with_line_join(LineJoin::Round);
            for r in 0..rows {
                for c in 0..cols {
                    let at = placement(c, r, cell_size, jitter);
                    frame.with_save(|frame| {
                        frame.translate(Vector::new(at.center.x, at.center.y));
                        frame.rotate(at.rotation);
                        frame.scale(at.scale);
                        draw_motif(frame, at.motif, stroke, p.wallpaper_doodle);
                    });
                }
            }
        });
        vec![geometry]
    }
}
