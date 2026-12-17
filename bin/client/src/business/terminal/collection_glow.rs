use std::{
    f32::consts::FRAC_PI_2,
    time::{Duration, Instant},
};

use iced::{
    Event, Point, Rectangle, Renderer, Theme, alignment, mouse,
    widget::canvas::{self, LineCap, LineJoin, Stroke},
    window,
};

use super::{Message, monitor::SAMPLE_INTERVAL};
use crate::{
    config,
    style::{ACCENT, RED, SUCCESS, line_height},
};

pub(super) const WIDTH: u32 = 28;
pub(super) const HEIGHT: u32 = 24;
const FRAME_INTERVAL: Duration = Duration::from_millis(32);
const PULSE_TIME: Duration = Duration::from_millis(440);
const PULSE_RISE: f32 = 0.16;
const SLOW_TURNS_PER_SECOND: f32 = 1.0 / 6.0;
const BEAM_SPAN: f32 = 0.26;
const BEAM_SEGMENTS: usize = 18;

fn beam_alpha(t: f32) -> f32 {
    // Transparent → theme tint → transparent, as in the reference.
    0.5 - 0.5 * (std::f32::consts::TAU * t).cos()
}

#[derive(Clone, Copy)]
pub(super) struct Motion {
    started: Instant,
    pulse: Option<Instant>,
}

impl Motion {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            started: now,
            pulse: None,
        }
    }

    pub(super) fn sample(&mut self, now: Instant) {
        self.pulse = Some(now);
    }

    fn phase(self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.started).as_secs_f32();
        (0.25 + elapsed * SLOW_TURNS_PER_SECOND).rem_euclid(1.0)
    }

    fn pulse_strength(self, now: Instant) -> f32 {
        let Some(start) = self.pulse else {
            return 0.0;
        };
        let progress =
            now.saturating_duration_since(start).as_secs_f32() / PULSE_TIME.as_secs_f32();
        if progress < PULSE_RISE {
            progress / PULSE_RISE
        } else {
            ((1.0 - progress) / (1.0 - PULSE_RISE))
                .clamp(0.0, 1.0)
                .powi(2)
        }
    }
}

impl canvas::Program<Message> for Motion {
    type State = ();

    fn update(
        &self,
        _: &mut Self::State,
        event: &Event,
        _: Rectangle,
        _: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        if let Event::Window(window::Event::RedrawRequested(at)) = event {
            // Canvas owns the redraw tick; no app or terminal update message.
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
        let outline = Orbit::new(bounds.width, bounds.height);
        let now = Instant::now();
        let phase = self.phase(now);
        for (offset, tint, width) in [
            (0.0, RED.resolve(theme), 1.0),
            (0.5, ACCENT.resolve(theme), 2.0),
        ] {
            let center = phase + offset;
            let step = BEAM_SPAN / BEAM_SEGMENTS as f32;
            for segment in 0..BEAM_SEGMENTS {
                let start = center - BEAM_SPAN / 2.0 + segment as f32 * step;
                let alpha = beam_alpha((segment as f32 + 0.5) / BEAM_SEGMENTS as f32);
                let path = canvas::Path::new(|builder| {
                    builder.move_to(outline.at(start));
                    builder.line_to(outline.at(start + step * 0.5));
                    builder.line_to(outline.at(start + step * 1.08));
                });
                frame.stroke(
                    &path,
                    Stroke::default()
                        .with_color(tint.scale_alpha(alpha))
                        .with_width(width)
                        .with_line_cap(LineCap::Butt)
                        .with_line_join(LineJoin::Round),
                );
            }
        }
        let green = SUCCESS.resolve(theme);
        let pulse = self.pulse_strength(now);
        let lift = 0.48 * pulse;
        let center = Point::new(bounds.width / 2.0, bounds.height / 2.0);
        if pulse > 0.0 {
            frame.fill(
                &canvas::Path::circle(center, 7.0),
                green.scale_alpha(pulse * 0.11),
            );
        }
        frame.fill_text(canvas::Text {
            content: SAMPLE_INTERVAL.as_secs().to_string(),
            position: center,
            color: iced::Color::from_rgb(
                green.r + (1.0 - green.r) * lift,
                green.g + (1.0 - green.g) * lift,
                green.b + (1.0 - green.b) * lift,
            ),
            size: iced::Pixels(12.0),
            line_height: line_height(),
            font: config::typography().font(),
            align_x: iced::widget::text::Alignment::Center,
            align_y: alignment::Vertical::Center,
            shaping: iced::widget::text::Shaping::Advanced,
            ..canvas::Text::default()
        });
        vec![frame.into_geometry()]
    }
}

// Uniform arc-length along the outline. Opposite phases are physically on
// opposite sides even though the button is wider than it is tall.
struct Orbit {
    width: f32,
    height: f32,
    radius: f32,
    inset: f32,
}

impl Orbit {
    fn new(width: f32, height: f32) -> Self {
        let inset = 2.0_f32.min(width.min(height) / 3.0);
        let width = width - inset * 2.0;
        let height = height - inset * 2.0;
        Self {
            width,
            height,
            radius: 4.0_f32.min(width.min(height) / 2.0),
            inset,
        }
    }

    fn at(&self, phase: f32) -> Point {
        let Self {
            width: w,
            height: h,
            radius: r,
            inset,
        } = *self;
        if r <= 0.0 {
            return Point::new(w / 2.0 + inset, h / 2.0 + inset);
        }
        let horizontal = w - 2.0 * r;
        let vertical = h - 2.0 * r;
        let curve = r * FRAC_PI_2;
        let perimeter = 2.0 * (horizontal + vertical) + 4.0 * curve;
        let mut distance = phase.rem_euclid(1.0) * perimeter;
        let arc = |x: f32, y: f32, angle: f32, distance: f32| {
            let angle = angle + distance / r;
            (x + r * angle.cos(), y + r * angle.sin())
        };
        let coords = if distance < horizontal {
            (r + distance, 0.0)
        } else {
            distance -= horizontal;
            if distance < curve {
                arc(w - r, r, -FRAC_PI_2, distance)
            } else {
                distance -= curve;
                if distance < vertical {
                    (w, r + distance)
                } else {
                    distance -= vertical;
                    if distance < curve {
                        arc(w - r, h - r, 0.0, distance)
                    } else {
                        distance -= curve;
                        if distance < horizontal {
                            (w - r - distance, h)
                        } else {
                            distance -= horizontal;
                            if distance < curve {
                                arc(r, h - r, FRAC_PI_2, distance)
                            } else {
                                distance -= curve;
                                if distance < vertical {
                                    (0.0, h - r - distance)
                                } else {
                                    arc(r, r, std::f32::consts::PI, distance - vertical)
                                }
                            }
                        }
                    }
                }
            }
        };
        Point::new(coords.0 + inset, coords.1 + inset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beams_fade_to_transparency_at_both_ends() {
        assert!(beam_alpha(0.0).abs() < 0.001);
        assert!(beam_alpha(1.0).abs() < 0.001);
        assert!((beam_alpha(0.5) - 1.0).abs() < 0.001);
        assert!((beam_alpha(0.2) - beam_alpha(0.8)).abs() < 0.001);
    }

    #[test]
    fn beams_remain_opposite_and_inside_the_button() {
        let orbit = Orbit::new(WIDTH as f32, HEIGHT as f32);
        for step in 0..100 {
            let phase = step as f32 / 100.0;
            let a = orbit.at(phase);
            let b = orbit.at(phase + 0.5);
            assert!((a.x + b.x - WIDTH as f32).abs() < 0.001);
            assert!((a.y + b.y - HEIGHT as f32).abs() < 0.001);
            assert!((2.0..=WIDTH as f32 - 2.0).contains(&a.x));
            assert!((2.0..=HEIGHT as f32 - 2.0).contains(&a.y));
        }
    }

    #[test]
    fn sampling_pulses_the_digit_without_changing_border_speed() {
        let start = Instant::now();
        let idle = Motion::new(start);
        let mut collecting = idle;
        let tick = start + Duration::from_secs(3);
        assert_eq!(idle.pulse_strength(tick), 0.0);
        collecting.sample(tick);
        assert_eq!(collecting.pulse_strength(tick), 0.0);
        let peak = tick + PULSE_TIME.mul_f32(PULSE_RISE);
        assert!(collecting.pulse_strength(peak) > 0.99);
        let fade = tick + PULSE_TIME.mul_f32(0.55);
        assert!((0.0..0.5).contains(&collecting.pulse_strength(fade)));
        assert_eq!(collecting.pulse_strength(tick + PULSE_TIME), 0.0);
        for step in 0..50 {
            let at = tick + Duration::from_millis(step * 20);
            assert_eq!(collecting.phase(at), idle.phase(at));
        }
    }
}
