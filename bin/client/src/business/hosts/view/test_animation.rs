use std::f32::consts::{FRAC_PI_2, PI, TAU};

use iced::{
    Fill, Point, Radians, Rectangle, Renderer, Theme, Vector, mouse,
    time::{Duration, Instant},
    widget::{canvas, container},
};

use super::{
    super::{Editor, Message, Status, TEST_RESULT_DURATION, TestResult},
    View,
};
use crate::style::{ACCENT, Icon, RED, SUCCESS, TEXT, icon};

const WIDTH: u32 = 26;
const HEIGHT: u32 = 20;
const GATHER: f32 = 0.16;

enum TestState {
    Idle,
    Wave(Duration),
    Result {
        outcome: Outcome,
        wave: Duration,
        elapsed: Duration,
    },
}

#[derive(Clone, Copy)]
enum Outcome {
    Success,
    Failure,
}

pub(super) struct TestIndicator(TestState);

impl TestIndicator {
    pub(super) fn new(editor: &Editor, result: Option<&TestResult>, now: Instant) -> Self {
        if let Some(test) = &editor.test {
            return Self(TestState::Wave(now.saturating_duration_since(test.started)));
        }
        let Some(result) = result else {
            return Self(TestState::Idle);
        };
        let outcome = match result.status {
            Status::Online => Outcome::Success,
            Status::Offline => Outcome::Failure,
            Status::Unknown => return Self(TestState::Idle),
        };
        let start = result.animation_start();
        if now < start {
            return Self(TestState::Wave(
                now.saturating_duration_since(result.started),
            ));
        }
        Self(TestState::Result {
            outcome,
            wave: start - result.started,
            elapsed: (now - start).min(TEST_RESULT_DURATION),
        })
    }

    pub(super) fn connecting(&self) -> bool {
        matches!(self.0, TestState::Wave(_))
    }

    pub(super) fn label(&self) -> &'static str {
        match self.0 {
            TestState::Idle => "测试连接",
            TestState::Wave(_) => "连接中…",
            TestState::Result {
                outcome: Outcome::Success,
                ..
            } => "连接成功",
            TestState::Result {
                outcome: Outcome::Failure,
                ..
            } => "连接失败",
        }
    }

    pub(super) fn view(self) -> View<'static> {
        let display = match self.0 {
            TestState::Idle => View::from(icon(Icon::Activity, TEXT, 14)),
            _ => canvas(self).width(Fill).height(Fill).into(),
        };
        container(display).center_x(WIDTH).center_y(HEIGHT).into()
    }
}

impl canvas::Program<Message> for TestIndicator {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let center = Point::new(bounds.width / 2.0, bounds.height / 2.0);
        let accent = ACCENT.resolve(theme);
        match self.0 {
            TestState::Idle => {}
            TestState::Wave(elapsed) => dots(&mut frame, center, elapsed, 0.0, accent),
            TestState::Result {
                outcome,
                wave,
                elapsed,
            } => {
                let elapsed = elapsed.as_secs_f32();
                if elapsed < GATHER {
                    dots(&mut frame, center, wave, ease_out(elapsed / GATHER), accent);
                } else {
                    let ring = ease_out(progress(elapsed, GATHER, 0.25));
                    let radius = 2.0 + 6.0 * ring;
                    let color = match outcome {
                        Outcome::Success => SUCCESS,
                        Outcome::Failure => RED,
                    };
                    let stroke = canvas::Stroke::default()
                        .with_color(color.resolve(theme))
                        .with_width(1.5)
                        .with_line_cap(canvas::LineCap::Round)
                        .with_line_join(canvas::LineJoin::Round);
                    let arc = canvas::Path::new(|path| {
                        path.arc(canvas::path::Arc {
                            center,
                            radius,
                            start_angle: Radians(-FRAC_PI_2),
                            end_angle: Radians(-FRAC_PI_2 + TAU * ring),
                        });
                    });
                    frame.stroke(&arc, stroke);
                    let fill = (1.0 - progress(elapsed, GATHER, 0.09)) * 0.9;
                    frame.fill(&canvas::Path::circle(center, 2.1), accent.scale_alpha(fill));

                    let mark = ease_out(progress(elapsed, 0.30, 0.22));
                    if mark > 0.0 {
                        frame.stroke(&outcome.mark(center, mark), stroke);
                    }
                }
            }
        }
        vec![frame.into_geometry()]
    }
}

impl Outcome {
    fn mark(self, center: Point, progress: f32) -> canvas::Path {
        match self {
            Self::Success => {
                let start = center + Vector::new(-3.7, 0.0);
                let joint = center + Vector::new(-1.1, 2.5);
                let end = center + Vector::new(3.8, -2.8);
                canvas::Path::new(|path| {
                    path.move_to(start);
                    path.line_to(start + (joint - start) * (progress / 0.36).min(1.0));
                    if progress > 0.36 {
                        path.line_to(joint + (end - joint) * ((progress - 0.36) / 0.64));
                    }
                })
            }
            Self::Failure => canvas::Path::new(|path| {
                for direction in [-1.0, 1.0] {
                    let start = center + Vector::new(-3.2, 3.2 * direction);
                    let end = center + Vector::new(3.2, -3.2 * direction);
                    path.move_to(start);
                    path.line_to(start + (end - start) * progress);
                }
            }),
        }
    }
}

fn dots(frame: &mut canvas::Frame, center: Point, wave: Duration, gather: f32, color: iced::Color) {
    for index in 0..3 {
        let pulse = dot_pulse(wave, index);
        let spread = 1.0 - gather;
        let x = (index as f32 - 1.0) * 7.0 * spread;
        let y = -3.7 * pulse * spread;
        let dot = canvas::Path::circle(center + Vector::new(x, y), 2.1 + 0.35 * pulse * spread);
        frame.fill(&dot, color.scale_alpha(0.60 + 0.40 * pulse.max(gather)));
    }
}

fn dot_pulse(wave: Duration, index: u32) -> f32 {
    let delay = Duration::from_millis(180) * index;
    let Some(elapsed) = wave.checked_sub(delay) else {
        return 0.0;
    };
    let phase = elapsed.as_secs_f32() % 1.08;
    (PI * (phase / 0.54).min(1.0)).sin().powi(2)
}

fn progress(elapsed: f32, start: f32, duration: f32) -> f32 {
    ((elapsed - start) / duration).clamp(0.0, 1.0)
}

fn ease_out(progress: f32) -> f32 {
    1.0 - (1.0 - progress).powi(3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dots_start_in_180_millisecond_steps() {
        for index in 0..3 {
            let delay = Duration::from_millis(180) * index;
            assert_eq!(dot_pulse(delay, index), 0.0);
            assert!(dot_pulse(delay + Duration::from_millis(270), index) > 0.99);
        }
        assert_eq!(dot_pulse(Duration::from_millis(170), 1), 0.0);
        assert_eq!(dot_pulse(Duration::from_millis(350), 2), 0.0);
    }
}
