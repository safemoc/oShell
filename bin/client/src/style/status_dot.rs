use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};

use iced::{
    Color, Element, Event, Point, Rectangle, Renderer, Theme, mouse,
    widget::{Space, canvas, container},
    window,
};

use super::{MUTED, RED, SUCCESS, UiColor, surface};

const FRAME_INTERVAL: Duration = Duration::from_millis(32);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Light {
    Neutral,
    Offline,
    Online,
}

impl Light {
    pub(crate) fn aggregate(total: usize, online: usize) -> Self {
        match (total, online) {
            (0, _) => Self::Neutral,
            (_, 0) => Self::Offline,
            _ => Self::Online,
        }
    }

    fn opacity(self, elapsed: f32) -> f32 {
        let period = match self {
            Self::Neutral => return 1.0,
            Self::Offline => 1.2,
            Self::Online => 2.8,
        };
        let wave = (std::f32::consts::TAU * (elapsed % period) / period).cos();
        0.76 + 0.24 * wave
    }

    pub(crate) fn color(self) -> UiColor {
        match self {
            Self::Neutral => MUTED,
            Self::Offline => RED,
            Self::Online => SUCCESS,
        }
    }

    pub(crate) fn dot<'a, Message: 'a>(self, elapsed: f32) -> Element<'a, Message> {
        self.dot_with_size(elapsed, 7.0)
    }

    pub(crate) fn dot_with_size<'a, Message: 'a>(
        self,
        elapsed: f32,
        size: f32,
    ) -> Element<'a, Message> {
        let color = self.color();
        container(Space::new())
            .width(size)
            .height(size)
            .style(move |theme| {
                let tint = color.resolve(theme);
                surface(
                    theme,
                    Color {
                        a: tint.a * self.opacity(elapsed),
                        ..tint
                    },
                    4,
                )
            })
            .into()
    }

    /// Canvas-backed dot that drives its own redraws while the light breathes.
    pub(crate) fn breathe<'a, Message: 'a>(self, size: f32) -> Element<'a, Message> {
        canvas(Pulse { light: self })
            .width(size)
            .height(size)
            .into()
    }
}

struct Pulse {
    light: Light,
}

impl<Message> canvas::Program<Message> for Pulse {
    type State = ();

    fn update(
        &self,
        _: &mut Self::State,
        event: &Event,
        _: Rectangle,
        _: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        if self.light == Light::Neutral {
            return None;
        }
        if let Event::Window(window::Event::RedrawRequested(at)) = event {
            return Some(canvas::Action::request_redraw_at(*at + FRAME_INTERVAL));
        }
        None
    }

    fn draw(
        &self,
        _: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let tint = self.light.color().resolve(theme);
        let radius = bounds.width.min(bounds.height) / 2.0;
        let color = Color {
            a: tint.a * self.light.opacity(elapsed()),
            ..tint
        };
        frame.fill(
            &canvas::Path::circle(Point::new(bounds.width / 2.0, bounds.height / 2.0), radius),
            color,
        );
        vec![frame.into_geometry()]
    }
}

fn elapsed() -> f32 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f32()
}

#[cfg(test)]
mod tests {
    use super::Light;

    #[test]
    fn aggregate_color_and_animation_tempo() {
        assert_eq!(Light::aggregate(0, 0), Light::Neutral);
        assert_eq!(Light::aggregate(2, 0), Light::Offline);
        assert_eq!(Light::aggregate(2, 1), Light::Online);
        let red = |time| Light::Offline.opacity(time);
        let green = |time| Light::Online.opacity(time);
        assert!(red(0.6) < green(0.6));
        assert!((red(1.2) - 1.0).abs() < 0.001);
        assert!((green(1.4) - 0.52).abs() < 0.001);
        assert!((green(2.8) - 1.0).abs() < 0.001);
        for elapsed in [0.0, 0.6, 1.4, 15.0] {
            assert_eq!(Light::Neutral.opacity(elapsed), 1.0);
        }
    }
}
