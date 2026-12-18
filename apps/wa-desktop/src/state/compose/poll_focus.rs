//! Keep the active field inside the poll's own viewport. Measured widget
//! bounds honor font size, density and resized windows; no fixed row heights.
use iced::advanced::widget::{
    Operation,
    operation::{self, Focusable, Outcome, Scrollable},
};
use iced::widget::Id;
use iced::{Rectangle, Vector};
pub(crate) const POLL_SCROLL_ID: &str = "poll-draft-fields-scroll";

pub(crate) struct PollFieldFocus {
    target: Id,
    field: Option<Rectangle>,
    viewport: Option<(Rectangle, f32)>,
}
impl PollFieldFocus {
    pub(crate) fn new(target: Id) -> Self {
        Self {
            target,
            field: None,
            viewport: None,
        }
    }
}
impl<T: Send + 'static> Operation<T> for PollFieldFocus {
    fn traverse(&mut self, next: &mut dyn FnMut(&mut dyn Operation<T>)) {
        next(self);
    }
    fn focusable(&mut self, id: Option<&Id>, bounds: Rectangle, state: &mut dyn Focusable) {
        if id == Some(&self.target) {
            state.focus();
            self.field = Some(bounds);
        } else {
            state.unfocus();
        }
    }
    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        _: Rectangle,
        translation: Vector,
        _: &mut dyn Scrollable,
    ) {
        if id == Some(&Id::new(POLL_SCROLL_ID)) {
            self.viewport = Some((bounds, translation.y));
        }
    }
    fn finish(&self) -> Outcome<T> {
        let (Some(field), Some((view, offset))) = (self.field, self.viewport) else {
            return Outcome::None;
        };
        let y = field.y - view.y;
        let bottom = y + field.height;
        let target = if y < offset {
            y
        } else if bottom > offset + view.height {
            bottom - view.height
        } else {
            return Outcome::None;
        };
        Outcome::Chain(Box::new(operation::scrollable::scroll_to(
            Id::new(POLL_SCROLL_ID),
            operation::scrollable::AbsoluteOffset {
                x: None,
                y: Some(target.max(0.)),
            },
        )))
    }
}
