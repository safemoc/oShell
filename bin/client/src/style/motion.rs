//! Native reimplementation of hover-forward/reverse and click-replay microinteractions.
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

use iced::{
    Length, Point, Radians, Rectangle, Renderer, Size, Theme, Vector,
    advanced::{
        Layout, Widget, layout, renderer,
        svg::{self, Renderer as _},
        widget::Tree,
    },
    mouse,
};

use super::{Icon, UiColor};

pub(super) const FRAME_INTERVAL: Duration = Duration::from_millis(16);
const HOVER_TIME: Duration = Duration::from_millis(170);
const REPLAY_TIME: Duration = Duration::from_millis(320);

#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub(super) hover: f32,
    click: f32,
}

impl Default for Frame {
    fn default() -> Self {
        Self::STILL
    }
}

impl Frame {
    const STILL: Self = Self {
        hover: 0.0,
        click: 1.0,
    };

    pub(super) fn click_bump(self) -> f32 {
        (std::f32::consts::PI * self.click).sin().max(0.0)
    }
}

thread_local! {
    // Strictly draw-scoped: descendants can read motion without changing input/layout.
    static DRAW_FRAME: Cell<Frame> = const { Cell::new(Frame::STILL) };
}

pub(super) fn with_frame(frame: Frame, draw: impl FnOnce()) {
    struct Restore<'a>(&'a Cell<Frame>, Frame);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            self.0.set(self.1);
        }
    }
    DRAW_FRAME.with(|cell| {
        let _restore = Restore(cell, cell.replace(frame));
        draw();
    });
}

#[derive(Default)]
pub(super) struct AnimationState {
    hover: bool,
    previous: f32,
    edge: Option<Instant>,
    replay: Option<Instant>,
}

impl AnimationState {
    pub(super) fn set_hover(&mut self, now: Instant, value: bool) -> bool {
        if self.hover == value {
            return false;
        }
        self.previous = self.frame(now).hover;
        self.edge = Some(now);
        self.hover = value;
        true
    }

    pub(super) fn replay(&mut self, now: Instant) {
        self.replay = Some(now);
    }

    pub(super) fn frame(&self, now: Instant) -> Frame {
        let progress = |start, duration: Duration| {
            (now.saturating_duration_since(start).as_secs_f32() / duration.as_secs_f32())
                .clamp(0.0, 1.0)
        };
        let t = self.edge.map_or(1.0, |edge| progress(edge, HOVER_TIME));
        Frame {
            hover: self.previous
                + (if self.hover { 1.0 } else { 0.0 } - self.previous) * (t * t * (3.0 - 2.0 * t)),
            click: self
                .replay
                .map_or(1.0, |start| progress(start, REPLAY_TIME)),
        }
    }

    pub(super) fn is_animating(&self, now: Instant) -> bool {
        self.edge
            .is_some_and(|at| now.saturating_duration_since(at) < HOVER_TIME)
            || self
                .replay
                .is_some_and(|at| now.saturating_duration_since(at) < REPLAY_TIME)
    }
}

pub(super) struct Glyph {
    kind: Icon,
    handle: svg::Handle,
    part: Option<svg::Handle>,
    tint: UiColor,
    size: u32,
}

impl Glyph {
    pub(super) fn new(
        kind: Icon,
        handle: svg::Handle,
        part: Option<svg::Handle>,
        tint: UiColor,
        size: u32,
    ) -> Self {
        Self {
            kind,
            handle,
            part,
            tint,
            size,
        }
    }
}

fn glyph_pose(kind: Icon, frame: Frame) -> (Vector, f32, f32) {
    let h = frame.hover;
    let c = frame.click_bump();
    match kind {
        Icon::Refresh => (
            Vector::ZERO,
            1.0,
            std::f32::consts::TAU
                * (frame.click * frame.click * (3.0 - 2.0 * frame.click)).rem_euclid(1.0),
        ),
        Icon::Settings | Icon::Tools => (Vector::ZERO, 1.0, h * 0.54),
        Icon::Download | Icon::ArrowDownToLine | Icon::ChevronDown => {
            (Vector::new(0.0, h - c * 1.5), 1.0, 0.0)
        }
        Icon::Chevron | Icon::FolderMove => (Vector::new(h * 1.5, 0.0), 1.0, 0.0),
        Icon::ChevronLeft => (Vector::new(-h * 1.5, 0.0), 1.0, 0.0),
        Icon::Star | Icon::StarFilled | Icon::Plus | Icon::Check => {
            (Vector::ZERO, 1.0 + 0.21 * c, 0.0)
        }
        Icon::Search => (Vector::ZERO, 1.0 + 0.11 * h, 0.0),
        Icon::Trash | Icon::Copy => (Vector::ZERO, 1.0, 0.0),
        Icon::Close => (Vector::ZERO, 1.0 - 0.06 * h, c * 0.12),
        _ => (Vector::new(0.0, -h * 0.8 + c * 0.45), 1.0 + c * 0.05, 0.0),
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Glyph {
    fn size(&self) -> Size<Length> {
        let side = Length::Fixed(self.size as f32);
        Size::new(side, side)
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        let side = Length::Fixed(self.size as f32);
        layout::Node::new(limits.resolve(side, side, Size::ZERO))
    }

    fn draw(
        &self,
        _: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let frame = DRAW_FRAME.with(Cell::get);
        let (shift, scale, angle) = glyph_pose(self.kind, frame);
        let side = bounds.width.min(bounds.height) * scale;
        let paint_bounds = Rectangle::new(
            Point::new(
                bounds.center_x() + shift.x - side / 2.0,
                bounds.center_y() + shift.y - side / 2.0,
            ),
            Size::new(side, side),
        );
        renderer.draw_svg(
            svg::Svg::from(&self.handle)
                .color(self.tint.resolve(theme))
                .rotation(Radians(angle)),
            paint_bounds,
            *viewport,
        );
        if let Some(part) = self.part.as_ref() {
            let h = frame.hover;
            let (offset, angle) = match self.kind {
                Icon::Trash => (Vector::new(-h * 0.60, -h * 1.65), -h * 0.16),
                Icon::Copy => (Vector::new(h * 1.25, h * 1.25), 0.0),
                _ => (Vector::ZERO, 0.0),
            };
            renderer.draw_svg(
                svg::Svg::from(part)
                    .color(self.tint.resolve(theme))
                    .rotation(Radians(angle)),
                Rectangle::new(paint_bounds.position() + offset, paint_bounds.size()),
                *viewport,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_reverses_from_current_progress() {
        let now = Instant::now();
        let mut animation = AnimationState::default();
        assert_eq!(animation.frame(now).hover, 0.0);
        assert!(!animation.is_animating(now));
        assert!(animation.set_hover(now, true));
        let mid = now + HOVER_TIME / 2;
        let position = animation.frame(mid).hover;
        assert!((0.4..0.6).contains(&position));
        assert!(animation.set_hover(mid, false));
        assert_eq!(animation.frame(mid).hover, position);
        assert_eq!(animation.frame(mid + HOVER_TIME).hover, 0.0);
        assert!(!animation.is_animating(mid + HOVER_TIME));
    }

    #[test]
    fn click_replay_is_bounded_and_icon_motion_is_semantic() {
        let now = Instant::now();
        let mut animation = AnimationState::default();
        animation.replay(now);
        let midway = animation.frame(now + REPLAY_TIME / 2);
        assert!(midway.click_bump() > 0.99);
        assert!(glyph_pose(Icon::Refresh, midway).2 > 3.0);
        assert!(glyph_pose(Icon::Star, midway).1 > 1.0);
        assert_eq!(animation.frame(now + REPLAY_TIME).click_bump(), 0.0);
        assert!(!animation.is_animating(now + REPLAY_TIME));
    }
}
