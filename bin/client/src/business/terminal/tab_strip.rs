use iced::{
    Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, overlay,
        renderer::{self, Renderer as _},
        widget::{Operation, Tree, tree},
    },
    keyboard, mouse, window,
};

use super::{Message, PaneSide};
use crate::style::ACCENT;

const DRAG_THRESHOLD: f32 = 6.0;
const PANE_GAP: f32 = 6.0;

pub(super) fn view<'a>(
    content: impl Into<Element<'a, Message>>,
    ids: Vec<u64>,
) -> Element<'a, Message> {
    Element::new(TabStrip {
        content: content.into(),
        ids,
        pane: None,
    })
}

pub(super) fn view_in_pane<'a>(
    content: impl Into<Element<'a, Message>>,
    ids: Vec<u64>,
    pane: PaneSide,
) -> Element<'a, Message> {
    Element::new(TabStrip {
        content: content.into(),
        ids,
        pane: Some(pane),
    })
}

struct TabStrip<'a> {
    content: Element<'a, Message>,
    ids: Vec<u64>,
    pane: Option<PaneSide>,
}

fn pane_drop_target(
    source: Option<PaneSide>,
    viewport: &Rectangle,
    point: Point,
) -> Option<PaneSide> {
    let source = source?;
    if viewport.contains(point) {
        return None;
    }
    let (left, right) = match source {
        PaneSide::Left => (
            viewport.x + viewport.width + PANE_GAP,
            viewport.x + viewport.width * 2.0 + PANE_GAP,
        ),
        PaneSide::Right => (
            viewport.x - PANE_GAP - viewport.width,
            viewport.x - PANE_GAP,
        ),
    };
    (point.y >= viewport.y && point.x >= left && point.x <= right).then_some(match source {
        PaneSide::Left => PaneSide::Right,
        PaneSide::Right => PaneSide::Left,
    })
}

#[derive(Default)]
enum Gesture {
    #[default]
    None,
    Left {
        id: u64,
        start: Point,
        dragging: bool,
    },
    Middle(u64),
}

impl TabStrip<'_> {
    fn hit(&self, row: Layout<'_>, point: Point) -> Option<(u64, bool)> {
        self.ids
            .iter()
            .copied()
            .zip(row.children())
            .find_map(|(id, tab)| {
                tab.bounds().contains(point).then(|| {
                    let over_title = tab.child(0).bounds().contains(point);
                    (id, over_title)
                })
            })
    }

    fn destination(&self, row: Layout<'_>, id: u64, x: f32) -> (Option<u64>, f32) {
        for (other, tab) in self.ids.iter().copied().zip(row.children()) {
            let bounds = tab.bounds();
            if other != id && x < bounds.center_x() {
                return (Some(other), bounds.x - 3.0);
            }
        }
        // The final child is the fixed add button, never a reorder target.
        (None, row.child(self.ids.len()).bounds().x - 3.0)
    }
}

impl Widget<Message, Theme, Renderer> for TabStrip<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Gesture>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Gesture::default())
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        let id = match tree.state.downcast_ref::<Gesture>() {
            Gesture::Left { id, .. } | Gesture::Middle(id) => Some(*id),
            Gesture::None => None,
        };
        if id.is_some_and(|id| !self.ids.contains(&id)) {
            *tree.state.downcast_mut::<Gesture>() = Gesture::None;
        }
        tree.diff_children(&[&self.content]);
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let row = self
            .content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        layout::Node::with_children(row.size(), vec![row])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content.as_widget_mut().operate(
            &mut tree.children[0],
            layout.child(0),
            renderer,
            operation,
        );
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
        let row = layout.child(0);
        let position = cursor.position_over(*viewport);
        let gesture = tree.state.downcast_mut::<Gesture>();
        let handled = match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some((start, (id, true))) =
                    position.and_then(|p| Some((p, self.hit(row, p)?)))
                {
                    if matches!(gesture, Gesture::None) {
                        *gesture = Gesture::Left {
                            id,
                            start,
                            dragging: false,
                        };
                    }
                    true
                } else {
                    false
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Middle)) => {
                if let Some((id, _)) = position.and_then(|p| self.hit(row, p)) {
                    if matches!(gesture, Gesture::None) {
                        *gesture = Gesture::Middle(id);
                    }
                    true
                } else {
                    false
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if let Gesture::Left {
                    start, dragging, ..
                } = gesture
                {
                    // Scrollable translates the cursor into content coordinates.
                    if let Some(current) = cursor.land().position() {
                        *dragging |= current.distance(*start) >= DRAG_THRESHOLD;
                    }
                    true
                } else {
                    false
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                if matches!(gesture, Gesture::Left { .. }) =>
            {
                if let Gesture::Left {
                    id,
                    start,
                    dragging,
                } = std::mem::take(gesture)
                    && let Some(point) = cursor.land().position()
                {
                    if let Some(inside) = cursor.land().position_over(*viewport) {
                        if dragging || inside.distance(start) >= DRAG_THRESHOLD {
                            let (before, _) = self.destination(row, id, inside.x);
                            shell.publish(Message::MoveTab { id, before });
                        } else if self.hit(row, inside) == Some((id, true)) {
                            shell.publish(Message::Select(id));
                        }
                    } else if (dragging || point.distance(start) >= DRAG_THRESHOLD)
                        && let Some(side) = pane_drop_target(self.pane, viewport, point)
                    {
                        shell.publish(Message::MoveTabToPane { id, side });
                    }
                }
                true
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Middle))
                if matches!(gesture, Gesture::Middle(_)) =>
            {
                if let Gesture::Middle(id) = std::mem::take(gesture)
                    && position
                        .and_then(|point| self.hit(row, point))
                        .is_some_and(|hit| hit.0 == id)
                {
                    shell.publish(Message::Close(id));
                }
                true
            }
            Event::Window(window::Event::Unfocused) | Event::Mouse(mouse::Event::CursorLeft) => {
                *gesture = Gesture::None;
                shell.request_redraw();
                false
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Escape),
                ..
            }) if !matches!(gesture, Gesture::None) => {
                *gesture = Gesture::None;
                true
            }
            _ => false,
        };
        if handled {
            shell.capture_event();
            shell.request_redraw();
        } else {
            self.content.as_widget_mut().update(
                &mut tree.children[0],
                event,
                row,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        if matches!(
            tree.state.downcast_ref::<Gesture>(),
            Gesture::Left { dragging: true, .. }
        ) {
            mouse::Interaction::Grabbing
        } else {
            self.content.as_widget().mouse_interaction(
                &tree.children[0],
                layout.child(0),
                cursor,
                viewport,
                renderer,
            )
        }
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
        let row = layout.child(0);
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            row,
            cursor,
            viewport,
        );
        if let Gesture::Left {
            id, dragging: true, ..
        } = tree.state.downcast_ref::<Gesture>()
            && let Some(point) = cursor.position_over(*viewport)
        {
            let (_, x) = self.destination(row, *id, point.x);
            let bounds = row.bounds();
            if let Some(marker) = (Rectangle {
                x: x - 1.0,
                y: bounds.y + 3.0,
                width: 2.0,
                height: (bounds.height - 6.0).max(0.0),
            })
            .intersection(viewport)
            {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: marker,
                        ..renderer::Quad::default()
                    },
                    ACCENT.resolve(theme),
                );
            }
        }
    }
    fn overlay<'a>(
        &'a mut self,
        tree: &'a mut Tree,
        layout: Layout<'a>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'a, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout.child(0),
            renderer,
            viewport,
            translation,
        )
    }
}

pub(super) fn move_tab<T>(items: &mut [T], id: u64, before: Option<u64>, key: impl Fn(&T) -> u64) {
    let Some(from) = items.iter().position(|item| key(item) == id) else {
        return;
    };
    let to = match before {
        Some(target) => {
            let Some(index) = items.iter().position(|item| key(item) == target) else {
                return;
            };
            index
        }
        None => items.len(),
    };
    let to = if from < to { to - 1 } else { to };
    if from < to {
        items[from..=to].rotate_left(1);
    } else if from > to {
        items[to..=from].rotate_right(1);
    }
}

#[cfg(test)]
mod tests {
    use super::{move_tab, pane_drop_target};
    use crate::business::terminal::PaneSide;
    use iced::{Point, Rectangle};

    #[test]
    fn reorders_only_existing_items_and_preserves_their_contents() {
        let mut tabs = vec![(1, "alpha"), (2, "beta"), (3, "gamma"), (4, "delta")];
        let key = |t: &(u64, &str)| t.0;
        move_tab(&mut tabs, 1, Some(4), key);
        assert_eq!(
            tabs,
            [(2, "beta"), (3, "gamma"), (1, "alpha"), (4, "delta")]
        );
        move_tab(&mut tabs, 4, Some(2), key);
        assert_eq!(
            tabs,
            [(4, "delta"), (2, "beta"), (3, "gamma"), (1, "alpha")]
        );
        move_tab(&mut tabs, 2, None, key);
        assert_eq!(
            tabs,
            [(4, "delta"), (3, "gamma"), (1, "alpha"), (2, "beta")]
        );
        let expected = tabs.clone();
        move_tab(&mut tabs, 1, Some(1), key);
        move_tab(&mut tabs, 1, Some(9), key);
        move_tab(&mut tabs, 9, None, key);
        assert_eq!(tabs, expected);
    }

    #[test]
    fn maps_release_geometry_to_the_other_side_by_side_pane() {
        let viewport = Rectangle {
            x: 100.0,
            y: 50.0,
            width: 300.0,
            height: 24.0,
        };
        assert_eq!(
            pane_drop_target(Some(PaneSide::Left), &viewport, Point::new(350.0, 80.0)),
            None
        );
        assert_eq!(
            pane_drop_target(Some(PaneSide::Left), &viewport, Point::new(350.0, 200.0)),
            None
        );
        assert_eq!(
            pane_drop_target(Some(PaneSide::Left), &viewport, Point::new(406.0, 90.0)),
            Some(PaneSide::Right)
        );
        assert_eq!(
            pane_drop_target(Some(PaneSide::Left), &viewport, Point::new(706.0, 90.0)),
            Some(PaneSide::Right)
        );
        assert_eq!(
            pane_drop_target(Some(PaneSide::Left), &viewport, Point::new(707.0, 90.0)),
            None
        );
        let right = Rectangle {
            x: 406.0,
            y: 50.0,
            width: 300.0,
            height: 24.0,
        };
        assert_eq!(
            pane_drop_target(Some(PaneSide::Right), &right, Point::new(100.0, 90.0)),
            Some(PaneSide::Left)
        );
        assert_eq!(
            pane_drop_target(Some(PaneSide::Right), &right, Point::new(400.0, 90.0)),
            Some(PaneSide::Left)
        );
        assert_eq!(
            pane_drop_target(Some(PaneSide::Right), &right, Point::new(450.0, 90.0)),
            None
        );
        assert_eq!(
            pane_drop_target(None, &viewport, Point::new(450.0, 90.0)),
            None
        );
    }
}
