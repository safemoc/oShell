use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use iced::{
    Background, Border, Color, Element, Event, Length, Pixels, Point, Rectangle, Renderer, Shadow,
    Size, Theme, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, overlay,
        renderer::{self, Renderer as _},
        text::{self, Renderer as _},
        widget::{Operation, Tree, tree},
    },
    alignment, keyboard, mouse,
    widget::pane_grid,
    window,
};

use super::{Message, TabMenuAction};
use crate::{
    config, i18n,
    style::{ACCENT, ACCENT_SURFACE, BORDER, PANEL, TEXT, line_height},
};

const DRAG_THRESHOLD: f32 = 6.0;
const MENU_WIDTH: f32 = 176.0;
const MENU_PADDING: f32 = 4.0;
const MENU_ITEM_HEIGHT: f32 = 30.0;

pub(super) type PaneBounds = Arc<Mutex<HashMap<pane_grid::Pane, Rectangle>>>;

pub(super) fn pane_bounds() -> PaneBounds {
    Arc::new(Mutex::new(HashMap::new()))
}

#[derive(Clone, Copy)]
struct MenuItem {
    label: &'static str,
    action: TabMenuAction,
}

const MENU_ITEMS: [MenuItem; 6] = [
    MenuItem {
        label: "重命名",
        action: TabMenuAction::Rename,
    },
    MenuItem {
        label: "向右拆分",
        action: TabMenuAction::SplitRight,
    },
    MenuItem {
        label: "向下拆分",
        action: TabMenuAction::SplitDown,
    },
    MenuItem {
        label: "关闭标签页",
        action: TabMenuAction::Close,
    },
    MenuItem {
        label: "关闭其他标签页",
        action: TabMenuAction::CloseOthers,
    },
    MenuItem {
        label: "关闭所有标签页",
        action: TabMenuAction::CloseAll,
    },
];

const MENU_HEIGHT: f32 = MENU_PADDING * 2.0 + MENU_ITEM_HEIGHT * MENU_ITEMS.len() as f32;

fn menu_item_at(local: Point) -> Option<usize> {
    let x = local.x - MENU_PADDING;
    let y = local.y - MENU_PADDING;
    if x < 0.0 || x > MENU_WIDTH - MENU_PADDING * 2.0 || y < 0.0 {
        return None;
    }
    let index = (y / MENU_ITEM_HEIGHT) as usize;
    (index < MENU_ITEMS.len()).then_some(index)
}

pub(super) fn view<'a>(
    content: impl Into<Element<'a, Message>>,
    ids: Vec<u64>,
    pane: pane_grid::Pane,
    pane_bounds: PaneBounds,
    editing: Option<u64>,
) -> Element<'a, Message> {
    Element::new(TabStrip {
        content: content.into(),
        ids,
        pane,
        pane_bounds,
        editing,
    })
}

struct TabStrip<'a> {
    content: Element<'a, Message>,
    ids: Vec<u64>,
    pane: pane_grid::Pane,
    pane_bounds: PaneBounds,
    editing: Option<u64>,
}

fn drop_target_in(
    source: pane_grid::Pane,
    bounds: &HashMap<pane_grid::Pane, Rectangle>,
    point: Point,
) -> Option<pane_grid::Pane> {
    bounds
        .iter()
        .filter(|(pane, _)| **pane != source)
        .find_map(|(pane, bounds)| bounds.contains(point).then_some(*pane))
}

enum Gesture {
    None,
    Left {
        id: u64,
        start: Point,
        dragging: bool,
    },
    Middle(u64),
}

impl Default for Gesture {
    fn default() -> Self {
        Self::None
    }
}

struct MenuState {
    id: u64,
    point: Point,
    hovered: Option<usize>,
}

#[derive(Default)]
struct State {
    gesture: Gesture,
    menu: Option<MenuState>,
}

impl TabStrip<'_> {
    fn drop_target(&self, point: Point) -> Option<pane_grid::Pane> {
        let bounds = self.pane_bounds.lock().ok()?;
        drop_target_in(self.pane, &bounds, point)
    }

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
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<State>();
        let id = match &state.gesture {
            Gesture::Left { id, .. } | Gesture::Middle(id) => Some(*id),
            Gesture::None => None,
        };
        if id.is_some_and(|id| !self.ids.contains(&id)) {
            state.gesture = Gesture::None;
        }
        if state
            .menu
            .as_ref()
            .is_some_and(|menu| !self.ids.contains(&menu.id))
        {
            state.menu = None;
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
        let state = tree.state.downcast_mut::<State>();
        let handled = match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                if let Some(point) = position {
                    if let Some((id, _)) = self
                        .hit(row, point)
                        .filter(|(id, _)| self.editing != Some(*id))
                    {
                        let row_bounds = row.bounds();
                        state.menu = Some(MenuState {
                            id,
                            point: Point::new(point.x - row_bounds.x, point.y - row_bounds.y),
                            hovered: None,
                        });
                        state.gesture = Gesture::None;
                        true
                    } else if state.menu.is_some() {
                        state.menu = None;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                if state.menu.is_some() =>
            {
                state.menu = None;
                true
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some((start, (id, true))) =
                    position.and_then(|p| Some((p, self.hit(row, p)?)))
                {
                    if self.editing == Some(id) {
                        false
                    } else {
                        if matches!(state.gesture, Gesture::None) {
                            state.gesture = Gesture::Left {
                                id,
                                start,
                                dragging: false,
                            };
                        }
                        true
                    }
                } else {
                    false
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Middle)) => {
                if let Some((id, _)) = position.and_then(|p| self.hit(row, p)) {
                    if self.editing == Some(id) {
                        false
                    } else {
                        if matches!(state.gesture, Gesture::None) {
                            state.gesture = Gesture::Middle(id);
                        }
                        true
                    }
                } else {
                    false
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if let Gesture::Left {
                    start, dragging, ..
                } = &mut state.gesture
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
                if matches!(state.gesture, Gesture::Left { .. }) =>
            {
                if let Gesture::Left {
                    id,
                    start,
                    dragging,
                } = std::mem::take(&mut state.gesture)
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
                        && let Some(pane) = self.drop_target(point)
                    {
                        shell.publish(Message::MoveTabToPane { id, pane });
                    }
                }
                true
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Middle))
                if matches!(state.gesture, Gesture::Middle(_)) =>
            {
                if let Gesture::Middle(id) = std::mem::take(&mut state.gesture)
                    && position
                        .and_then(|point| self.hit(row, point))
                        .is_some_and(|hit| hit.0 == id)
                {
                    shell.publish(Message::Close(id));
                }
                true
            }
            Event::Window(window::Event::Unfocused) | Event::Mouse(mouse::Event::CursorLeft) => {
                state.gesture = Gesture::None;
                shell.request_redraw();
                false
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Escape),
                ..
            }) if state.menu.is_some() => {
                state.menu = None;
                true
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Escape),
                ..
            }) if !matches!(state.gesture, Gesture::None) => {
                state.gesture = Gesture::None;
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
            &tree.state.downcast_ref::<State>().gesture,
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
        } = &tree.state.downcast_ref::<State>().gesture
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
        if tree.state.downcast_ref::<State>().menu.is_some() {
            let state = tree.state.downcast_mut::<State>();
            let origin = layout.bounds().position() + translation;
            let offset = state
                .menu
                .as_ref()
                .map_or(Point::new(0.0, 0.0), |menu| menu.point);
            let anchor = Point::new(origin.x + offset.x, origin.y + offset.y);
            Some(overlay::Element::new(Box::new(TabMenuOverlay {
                menu: &mut state.menu,
                anchor,
            })))
        } else {
            self.content.as_widget_mut().overlay(
                &mut tree.children[0],
                layout.child(0),
                renderer,
                viewport,
                translation,
            )
        }
    }
}

struct TabMenuOverlay<'a> {
    menu: &'a mut Option<MenuState>,
    anchor: Point,
}

impl overlay::Overlay<Message, Theme, Renderer> for TabMenuOverlay<'_> {
    fn layout(&mut self, _renderer: &Renderer, bounds: Size) -> layout::Node {
        let x = self
            .anchor
            .x
            .min((bounds.width - MENU_WIDTH - MENU_PADDING).max(0.0))
            .max(MENU_PADDING);
        let y = self
            .anchor
            .y
            .min((bounds.height - MENU_HEIGHT - MENU_PADDING).max(0.0))
            .max(MENU_PADDING);
        layout::Node::new(Size::new(MENU_WIDTH, MENU_HEIGHT)).move_to(Point::new(x, y))
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
    ) {
        let bounds = layout.bounds();
        renderer.fill_quad(
            renderer::Quad {
                bounds,
                border: Border {
                    color: BORDER.resolve(theme),
                    width: 1.0,
                    radius: 8.0.into(),
                },
                shadow: Shadow {
                    color: Color::from_rgba(0.0, 0.0, 0.0, 0.24),
                    offset: Vector::new(0.0, 4.0),
                    blur_radius: 12.0,
                },
                ..renderer::Quad::default()
            },
            Background::Color(PANEL.resolve(theme)),
        );
        let hovered = self.menu.as_ref().and_then(|menu| menu.hovered);
        let font = config::typography().font();
        for (index, item) in MENU_ITEMS.iter().enumerate() {
            let item_bounds = Rectangle {
                x: bounds.x + MENU_PADDING,
                y: bounds.y + MENU_PADDING + index as f32 * MENU_ITEM_HEIGHT,
                width: MENU_WIDTH - MENU_PADDING * 2.0,
                height: MENU_ITEM_HEIGHT,
            };
            if hovered == Some(index) {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: item_bounds,
                        border: Border {
                            radius: 5.0.into(),
                            ..Border::default()
                        },
                        ..renderer::Quad::default()
                    },
                    Background::Color(ACCENT_SURFACE.resolve(theme)),
                );
            }
            let label = text::Text {
                content: i18n::localize(item.label),
                bounds: Size::new(item_bounds.width, item_bounds.height),
                size: Pixels(13.0),
                line_height: line_height(),
                font,
                align_x: text::Alignment::Left,
                align_y: alignment::Vertical::Center,
                shaping: text::Shaping::Advanced,
                wrapping: text::Wrapping::None,
            };
            renderer.fill_text(
                label,
                Point::new(
                    item_bounds.x + 10.0,
                    item_bounds.y + item_bounds.height / 2.0,
                ),
                TEXT.resolve(theme),
                item_bounds,
            );
        }
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        let bounds = layout.bounds();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(local) = cursor.position_in(bounds) {
                    if let Some(index) = menu_item_at(local)
                        && let Some(menu) = self.menu.as_ref()
                    {
                        shell.publish(Message::TabMenuAction {
                            id: menu.id,
                            action: MENU_ITEMS[index].action,
                        });
                    }
                    *self.menu = None;
                    shell.capture_event();
                    shell.request_redraw();
                } else {
                    *self.menu = None;
                    shell.capture_event();
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right))
            | Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Escape),
                ..
            }) => {
                *self.menu = None;
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let hovered = cursor.position_in(bounds).and_then(menu_item_at);
                if let Some(menu) = self.menu.as_mut()
                    && menu.hovered != hovered
                {
                    menu.hovered = hovered;
                    shell.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        if cursor.position_in(layout.bounds()).is_some() {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }
}

pub(super) fn track_pane<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    pane: pane_grid::Pane,
    bounds: PaneBounds,
) -> Element<'a, Message> {
    Element::new(PaneBoundsRecorder {
        content: content.into(),
        pane,
        bounds,
    })
}

struct PaneBoundsRecorder<'a, Message> {
    content: Element<'a, Message>,
    pane: pane_grid::Pane,
    bounds: PaneBounds,
}

impl<Message> PaneBoundsRecorder<'_, Message> {
    fn record(&self, bounds: Rectangle) {
        if let Ok(mut recorded) = self.bounds.lock() {
            recorded.insert(self.pane, bounds);
        }
    }
}

impl<Message> Widget<Message, Theme, Renderer> for PaneBoundsRecorder<'_, Message> {
    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&[&self.content]);
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let child = self
            .content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        layout::Node::with_children(child.size(), vec![child])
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
        self.record(layout.bounds());
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout.child(0),
            cursor,
            renderer,
            clipboard,
            shell,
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
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout.child(0),
            cursor,
            viewport,
            renderer,
        )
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
        self.record(layout.bounds());
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout.child(0),
            cursor,
            viewport,
        );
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
    use super::{drop_target_in, move_tab};
    use iced::{Point, Rectangle, widget::pane_grid};
    use std::collections::HashMap;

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
    fn maps_release_position_to_any_other_pane() {
        let (mut state, root) = pane_grid::State::new(());
        let (right, _) = state.split(pane_grid::Axis::Vertical, root, ()).unwrap();
        let (down, _) = state.split(pane_grid::Axis::Horizontal, right, ()).unwrap();
        let mut bounds = HashMap::new();
        bounds.insert(
            root,
            Rectangle {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 400.0,
            },
        );
        bounds.insert(
            right,
            Rectangle {
                x: 208.0,
                y: 0.0,
                width: 200.0,
                height: 196.0,
            },
        );
        bounds.insert(
            down,
            Rectangle {
                x: 208.0,
                y: 204.0,
                width: 200.0,
                height: 196.0,
            },
        );
        assert_eq!(drop_target_in(root, &bounds, Point::new(50.0, 50.0)), None);
        assert_eq!(
            drop_target_in(root, &bounds, Point::new(300.0, 50.0)),
            Some(right)
        );
        assert_eq!(
            drop_target_in(root, &bounds, Point::new(300.0, 300.0)),
            Some(down)
        );
        assert_eq!(
            drop_target_in(right, &bounds, Point::new(50.0, 50.0)),
            Some(root)
        );
        assert_eq!(
            drop_target_in(right, &bounds, Point::new(300.0, 300.0)),
            Some(down)
        );
        assert_eq!(
            drop_target_in(down, &bounds, Point::new(300.0, 50.0)),
            Some(right)
        );
        assert_eq!(drop_target_in(down, &bounds, Point::new(700.0, 50.0)), None);
    }
}
