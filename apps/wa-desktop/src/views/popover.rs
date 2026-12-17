//! Anchored popup. It replaces off-the-shelf dropdowns because those cap the popup height
//! to the room below the anchor, which squashes menus opened near the bottom of the window.

use super::motion::scale_about;
use crate::state::Message;
use crate::theme::motion;
use iced::advanced::Renderer as _;
use iced::advanced::widget::{Operation, Tree, Widget, tree};
use iced::advanced::{Clipboard, Layout, Shell, layout, overlay, renderer};
use iced::{
    Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Transformation, Vector,
};
use iced::{keyboard, mouse};

const GAP: f32 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    /// Under the underlay with the right edges aligned.
    BelowRight,
    /// Under the underlay with the left edges aligned.
    BelowLeft,
    /// Over the underlay, centred on it.
    Above,
    /// Where the underlay was last pressed.
    Cursor,
}

fn place(
    anchor: Anchor,
    underlay: Rectangle,
    press: Vector,
    content: Size,
    viewport: Size,
) -> Point {
    let preferred = match anchor {
        Anchor::BelowRight => Point::new(
            underlay.x + underlay.width - content.width,
            underlay.y + underlay.height + GAP,
        ),
        Anchor::BelowLeft => Point::new(underlay.x, underlay.y + underlay.height + GAP),
        Anchor::Above => Point::new(
            underlay.center_x() - content.width / 2.0,
            underlay.y - content.height - GAP,
        ),
        Anchor::Cursor => {
            let cursor = underlay.position() + press;
            let flip = |at: f32, extent: f32, limit: f32| {
                if at + extent > limit { at - extent } else { at }
            };
            Point::new(
                flip(cursor.x, content.width, viewport.width),
                flip(cursor.y, content.height, viewport.height),
            )
        }
    };
    Point::new(
        preferred.x.min(viewport.width - content.width).max(0.0),
        preferred.y.min(viewport.height - content.height).max(0.0),
    )
}

pub struct Popover<'a> {
    underlay: Element<'a, Message>,
    popup: Option<Element<'a, Message>>,
    anchor: Anchor,
    width: f32,
    on_right_click: Option<Message>,
    on_escape: Option<Message>,
    reveal: f32,
}

/// `popup` is `Some` while the popup is open.
pub fn popover<'a>(
    underlay: impl Into<Element<'a, Message>>,
    popup: Option<Element<'a, Message>>,
    anchor: Anchor,
    width: f32,
) -> Popover<'a> {
    Popover {
        underlay: underlay.into(),
        popup,
        anchor,
        width,
        on_right_click: None,
        on_escape: None,
        reveal: 1.0,
    }
}

/// The popup grows out of the point nearest to what opened it.
fn scale_origin(anchor: Anchor, underlay: Rectangle, press: Vector, popup: Rectangle) -> Point {
    let source = match anchor {
        Anchor::Cursor => underlay.position() + press,
        Anchor::BelowRight | Anchor::BelowLeft | Anchor::Above => underlay.center(),
    };
    Point::new(
        source.x.clamp(popup.x, popup.x + popup.width),
        source.y.clamp(popup.y, popup.y + popup.height),
    )
}

impl Popover<'_> {
    /// How far the popup's entrance has got, from `0.0` to `1.0`.
    pub fn reveal(self, progress: f32) -> Self {
        Self {
            reveal: progress,
            ..self
        }
    }

    pub fn on_right_click(self, message: Message) -> Self {
        Self {
            on_right_click: Some(message),
            ..self
        }
    }

    pub fn on_escape(self, message: Message) -> Self {
        Self {
            on_escape: Some(message),
            ..self
        }
    }
}

#[derive(Debug, Default)]
struct State {
    press: Vector,
}

impl Widget<Message, Theme, Renderer> for Popover<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        std::iter::once(Tree::new(&self.underlay))
            .chain(self.popup.iter().map(Tree::new))
            .collect()
    }

    fn diff(&self, tree: &mut Tree) {
        match &self.popup {
            Some(popup) => tree.diff_children(&[&self.underlay, popup]),
            None => tree.diff_children(std::slice::from_ref(&self.underlay)),
        }
    }

    fn size(&self) -> Size<Length> {
        self.underlay.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.underlay
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.underlay
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if let Event::Mouse(mouse::Event::ButtonPressed(button)) = event
            && let Some(position) = cursor.position_over(layout.bounds())
        {
            tree.state.downcast_mut::<State>().press = position - layout.position();
            if *button == mouse::Button::Right
                && let Some(message) = &self.on_right_click
            {
                shell.publish(message.clone());
                shell.capture_event();
                return;
            }
        }

        self.underlay.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.underlay.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.underlay.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let press = tree.state.downcast_ref::<State>().press;
        match (&mut self.popup, tree.children.as_mut_slice()) {
            (Some(popup), [_, popup_tree]) => Some(overlay::Element::new(Box::new(PopupOverlay {
                popup,
                tree: popup_tree,
                anchor: self.anchor,
                width: self.width,
                underlay: layout.bounds() + translation,
                press,
                on_escape: self.on_escape.clone(),
                reveal: self.reveal,
            }))),
            (_, [underlay_tree, ..]) => self.underlay.as_widget_mut().overlay(
                underlay_tree,
                layout,
                renderer,
                viewport,
                translation,
            ),
            (_, []) => None,
        }
    }
}

impl<'a> From<Popover<'a>> for Element<'a, Message> {
    fn from(popover: Popover<'a>) -> Self {
        Element::new(popover)
    }
}

struct PopupOverlay<'a, 'b> {
    popup: &'b mut Element<'a, Message>,
    tree: &'b mut Tree,
    anchor: Anchor,
    width: f32,
    underlay: Rectangle,
    press: Vector,
    on_escape: Option<Message>,
    reveal: f32,
}

impl overlay::Overlay<Message, Theme, Renderer> for PopupOverlay<'_, '_> {
    fn layout(&mut self, renderer: &Renderer, bounds: Size) -> layout::Node {
        let limits = layout::Limits::new(Size::ZERO, bounds).max_width(self.width);
        let node = self
            .popup
            .as_widget_mut()
            .layout(self.tree, renderer, &limits);
        let position = place(self.anchor, self.underlay, self.press, node.size(), bounds);
        node.move_to(position)
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        let draw = |renderer: &mut Renderer| {
            self.popup.as_widget().draw(
                self.tree,
                renderer,
                theme,
                style,
                layout,
                cursor,
                &layout.bounds(),
            );
        };
        if self.reveal >= 1.0 {
            return draw(renderer);
        }
        if self.reveal <= 0.0 {
            return;
        }
        let bounds = layout.bounds();
        let origin = scale_origin(self.anchor, self.underlay, self.press, bounds);
        let frame = motion::dropdown(self.reveal);
        let opens_upward = bounds.center_y() < self.underlay.center_y();
        let rise = if opens_upward { 1.0 } else { -1.0 } * motion::DROPDOWN_RISE;
        renderer.with_transformation(
            Transformation::translate(0.0, rise * frame.rise_left)
                * scale_about(origin, frame.scale),
            draw,
        );
    }

    fn operate(&mut self, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        self.popup
            .as_widget_mut()
            .operate(self.tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        let over_popup = cursor.is_over(layout.bounds());
        match event {
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Escape),
                ..
            }) => {
                shell.publish(self.on_escape.clone().unwrap_or(Message::ClosePopup));
                shell.capture_event();
                return;
            }
            Event::Mouse(mouse::Event::ButtonPressed(_)) if !over_popup => {
                let toggles_itself = self.anchor != Anchor::Cursor && cursor.is_over(self.underlay);
                if !toggles_itself {
                    shell.publish(Message::ClosePopup);
                }
                return;
            }
            _ => {}
        }

        self.popup.as_widget_mut().update(
            self.tree,
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            &layout.bounds(),
        );
        if over_popup && matches!(event, Event::Mouse(_)) {
            shell.capture_event();
        }
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.popup.as_widget().mouse_interaction(
            self.tree,
            layout,
            cursor,
            &layout.bounds(),
            renderer,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEWPORT: Size = Size::new(1000.0, 800.0);
    const MENU: Size = Size::new(230.0, 300.0);

    #[test]
    fn menu_opened_near_the_bottom_right_corner_stays_whole_and_on_screen() {
        let row = Rectangle::new(Point::new(700.0, 740.0), Size::new(280.0, 60.0));
        let at = place(
            Anchor::Cursor,
            row,
            Vector::new(200.0, 30.0),
            MENU,
            VIEWPORT,
        );
        assert_eq!(at, Point::new(670.0, 470.0));
    }

    #[test]
    fn button_menus_open_beside_their_button() {
        let button = Rectangle::new(Point::new(900.0, 10.0), Size::new(40.0, 40.0));
        let below = place(Anchor::BelowRight, button, Vector::ZERO, MENU, VIEWPORT);
        assert_eq!(below, Point::new(710.0, 50.0 + GAP));

        let left = Rectangle::new(Point::new(10.0, 10.0), Size::new(40.0, 40.0));
        let below_left = place(Anchor::BelowLeft, left, Vector::ZERO, MENU, VIEWPORT);
        assert_eq!(below_left, Point::new(10.0, 50.0 + GAP));

        let middle = Rectangle::new(Point::new(500.0, 750.0), Size::new(40.0, 40.0));
        let centred = place(Anchor::Above, middle, Vector::ZERO, MENU, VIEWPORT);
        assert_eq!(centred, Point::new(405.0, 450.0 - GAP));
    }

    #[test]
    fn popups_grow_from_the_corner_nearest_their_opener() {
        let menu = Rectangle::new(Point::new(710.0, 56.0), MENU);
        let button = Rectangle::new(Point::new(900.0, 10.0), Size::new(40.0, 40.0));
        assert_eq!(
            scale_origin(Anchor::BelowRight, button, Vector::ZERO, menu),
            Point::new(920.0, 56.0)
        );
        let row = Rectangle::new(Point::new(700.0, 740.0), Size::new(280.0, 60.0));
        let opened = Rectangle::new(Point::new(670.0, 470.0), MENU);
        assert_eq!(
            scale_origin(Anchor::Cursor, row, Vector::new(200.0, 30.0), opened),
            Point::new(900.0, 770.0)
        );
    }

    fn interact(
        open: bool,
        pointer: Point,
        events: impl IntoIterator<Item = Event>,
    ) -> Vec<Message> {
        let underlay = iced::widget::button("underlay")
            .width(300.0)
            .height(60.0)
            .on_press(Message::CloseActiveChat);
        let popup = open.then(|| {
            iced::widget::button("item")
                .width(Length::Fill)
                .height(30.0)
                .on_press(Message::MarkAllRead)
                .into()
        });
        let element: Element<'_, Message> = popover(underlay, popup, Anchor::Cursor, 120.0)
            .on_right_click(Message::JumpToBottom)
            .into();
        let mut ui = iced_test::simulator(element);
        ui.point_at(pointer);
        let _ = ui.simulate(events);
        ui.into_messages().collect()
    }

    fn press(button: mouse::Button) -> [Event; 2] {
        [
            Event::Mouse(mouse::Event::ButtonPressed(button)),
            Event::Mouse(mouse::Event::ButtonReleased(button)),
        ]
    }

    #[test]
    fn right_click_asks_to_open_and_left_click_reaches_the_underlay() {
        let at = Point::new(200.0, 40.0);
        let right = interact(false, at, press(mouse::Button::Right));
        assert!(
            matches!(right.as_slice(), [Message::JumpToBottom]),
            "{right:?}"
        );

        let left = interact(false, at, press(mouse::Button::Left));
        assert!(
            matches!(left.as_slice(), [Message::CloseActiveChat]),
            "{left:?}"
        );
    }

    #[test]
    fn open_popup_takes_its_own_clicks_and_closes_on_outside_click_or_escape() {
        let item = interact(true, Point::new(60.0, 15.0), press(mouse::Button::Left));
        assert!(
            matches!(item.as_slice(), [Message::MarkAllRead]),
            "{item:?}"
        );

        let outside = interact(true, Point::new(600.0, 500.0), press(mouse::Button::Left));
        assert!(
            matches!(outside.as_slice(), [Message::ClosePopup]),
            "{outside:?}"
        );

        let escape = interact(
            true,
            Point::new(600.0, 500.0),
            iced_test::simulator::tap_key(keyboard::key::Named::Escape, None),
        );
        assert!(
            matches!(escape.as_slice(), [Message::ClosePopup]),
            "{escape:?}"
        );
    }

    #[test]
    fn popup_larger_than_the_window_is_pinned_to_the_origin() {
        let button = Rectangle::new(Point::new(5.0, 5.0), Size::new(40.0, 40.0));
        let at = place(
            Anchor::BelowRight,
            button,
            Vector::ZERO,
            MENU,
            Size::new(200.0, 200.0),
        );
        assert_eq!(at, Point::ORIGIN);
    }
}
