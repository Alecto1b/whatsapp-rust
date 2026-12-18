//! Keep the active field inside the poll's own viewport. Measured widget
//! bounds honor font size, density and resized windows; no fixed row heights.
use super::{POLL_QUESTION_ID, poll_option_id};
use crate::backend::api::MAX_POLL_OPTIONS;
use iced::advanced::widget::{
    Operation,
    operation::{self, Focusable, Outcome, Scrollable},
};
use iced::widget::Id;
use iced::{Rectangle, Vector};
use std::mem;
use std::sync::LazyLock;

static POLL_OPTION_FIELD_IDS: LazyLock<[Id; MAX_POLL_OPTIONS]> =
    LazyLock::new(|| std::array::from_fn(poll_option_id));

pub(crate) struct PollFieldFocus {
    owner: Id,
    target: Id,
    applying: bool,
    enter_viewport: bool,
    in_viewport: bool,
    field: Option<Rectangle>,
    viewport: Option<(Rectangle, f32)>,
}
impl PollFieldFocus {
    pub(crate) fn new(owner: Id, target: Id) -> Self {
        Self {
            owner,
            target,
            applying: false,
            enter_viewport: false,
            in_viewport: false,
            field: None,
            viewport: None,
        }
    }
}
impl<T: Send + 'static> Operation<T> for PollFieldFocus {
    fn traverse(&mut self, next: &mut dyn FnMut(&mut dyn Operation<T>)) {
        let outer = self.in_viewport;
        self.in_viewport |= mem::take(&mut self.enter_viewport);
        next(self);
        self.in_viewport = outer;
    }
    fn focusable(&mut self, id: Option<&Id>, bounds: Rectangle, state: &mut dyn Focusable) {
        if !self.in_viewport {
            return;
        }

        if id == Some(&self.target) {
            self.field = Some(bounds);
            if self.applying {
                state.focus();
            }
        } else if self.applying
            && id.is_some_and(|id| {
                id == &Id::new(POLL_QUESTION_ID) || POLL_OPTION_FIELD_IDS.contains(id)
            })
        {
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
        if id == Some(&self.owner) {
            self.viewport = Some((bounds, translation.y));
            // Scrollable::operate next traverses this viewport's children.
            self.enter_viewport = true;
        }
    }
    fn finish(&self) -> Outcome<T> {
        let (Some(field), Some((view, offset))) = (self.field, self.viewport) else {
            return Outcome::None;
        };
        // Probe the rendered owner and target without changing focus. Iced runs
        // the chained operation on the same UI before processing another update.
        if !self.applying {
            return Outcome::Chain(Box::new(Self {
                applying: true,
                ..Self::new(self.owner.clone(), self.target.clone())
            }));
        }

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
            self.owner.clone(),
            operation::scrollable::AbsoluteOffset {
                x: None,
                y: Some(target.max(0.)),
            },
        )))
    }
}
