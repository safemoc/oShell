use iced::{
    time::{Duration, Instant},
    widget::container,
};

use super::{
    super::{Editor, Status, TEST_RESULT_DURATION, TestResult},
    View, connection_icons,
};

const WIDTH: u32 = 26;
const HEIGHT: u32 = 20;

enum TestState {
    Idle,
    Wave(Duration),
    Result { outcome: Outcome, elapsed: Duration },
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
            TestState::Idle => connection_icons::idle(),
            TestState::Wave(elapsed) => connection_icons::pending(elapsed),
            TestState::Result { outcome, elapsed } => connection_icons::result(
                matches!(outcome, Outcome::Success),
                elapsed,
                TEST_RESULT_DURATION,
            ),
        };
        container(display).center_x(WIDTH).center_y(HEIGHT).into()
    }
}
