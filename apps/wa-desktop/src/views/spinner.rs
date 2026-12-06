use crate::model::ThemeMode;
use crate::theme::{layout, palette};
use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry, LineCap, Path, Stroke, path};
use iced::{Color, Length, Point, Radians, Rectangle, Renderer, Theme};
use std::f32::consts::TAU;

const FRAMES_PER_TURN: f32 = 12.0;
const SWEEP: f32 = TAU * 0.75;
const STROKE_WIDTH: f32 = 3.0;

#[derive(Debug, Clone, Copy)]
pub struct Spinner {
    color: Color,
    frame: u8,
}

pub fn spinner<'a, Message: 'a>(
    mode: ThemeMode,
    frame: u8,
) -> iced::widget::Canvas<Spinner, Message> {
    ring(palette(mode).spinner, layout::HISTORY_SPINNER, frame)
}

pub fn ring<'a, Message: 'a>(
    color: Color,
    size: f32,
    frame: u8,
) -> iced::widget::Canvas<Spinner, Message> {
    iced::widget::canvas(Spinner { color, frame })
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
}

impl<Message> canvas::Program<Message> for Spinner {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let radius = (bounds.width.min(bounds.height) - STROKE_WIDTH) / 2.0;
        let start = f32::from(self.frame) / FRAMES_PER_TURN * TAU;
        let arc = Path::new(|builder| {
            builder.arc(path::Arc {
                center: Point::new(bounds.width / 2.0, bounds.height / 2.0),
                radius,
                start_angle: Radians(start),
                end_angle: Radians(start + SWEEP),
            });
        });
        frame.stroke(
            &arc,
            Stroke::default()
                .with_color(self.color)
                .with_width(STROKE_WIDTH)
                .with_line_cap(LineCap::Round),
        );
        vec![frame.into_geometry()]
    }
}
