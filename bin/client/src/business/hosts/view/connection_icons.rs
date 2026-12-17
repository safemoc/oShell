use std::{sync::LazyLock, time::Duration};

use iced::widget::{svg, svg::Handle};
use serde::Deserialize;

use super::{
    super::{NEW_HOST_ANIMATION, TEST_HOVER_ANIMATION},
    View,
};
use crate::style::{GOLD, RED, SUCCESS, TEXT, UiColor};

static PLUS: LazyLock<Handle> =
    LazyLock::new(|| Handle::from_memory(include_bytes!("icons/plus.svg").as_slice()));
static ACTIVITY: LazyLock<Handle> =
    LazyLock::new(|| Handle::from_memory(include_bytes!("icons/activity.svg").as_slice()));
static PLUS_TO_X: LazyLock<Animation> =
    LazyLock::new(|| Animation::load(include_str!("icons/plus-to-x.frames.json")));
static ACTIVITY_MOTION: LazyLock<Animation> =
    LazyLock::new(|| Animation::load(include_str!("icons/activity.frames.json")));
static PENDING: LazyLock<Animation> =
    LazyLock::new(|| Animation::load(include_str!("icons/more-horizontal.frames.json")));
static SUCCESSFUL: LazyLock<Animation> =
    LazyLock::new(|| Animation::load(include_str!("icons/check-circle.frames.json")));
static FAILED: LazyLock<Animation> =
    LazyLock::new(|| Animation::load(include_str!("icons/x-octagon.frames.json")));

#[derive(Deserialize)]
struct Frames {
    svg: Vec<String>,
    frames: Vec<usize>,
}

struct Animation {
    artwork: Vec<Handle>,
    order: Vec<usize>,
}

impl Animation {
    fn load(raw: &str) -> Self {
        let parsed: Frames = serde_json::from_str(raw).expect("embedded host animation JSON");
        assert!(!parsed.frames.is_empty());
        assert!(parsed.frames.iter().all(|index| *index < parsed.svg.len()));
        Self {
            artwork: parsed
                .svg
                .into_iter()
                .map(|svg| Handle::from_memory(svg.into_bytes()))
                .collect(),
            order: parsed.frames,
        }
    }

    fn at(&self, frame: usize) -> &Handle {
        &self.artwork[self.order[frame]]
    }

    fn loop_at(&self, elapsed: Duration) -> &Handle {
        let frame = (elapsed.as_millis() * 30 / 1000) % self.order.len() as u128;
        self.at(frame as usize)
    }

    fn result_at(&self, elapsed: Duration, allotted: Duration) -> &Handle {
        let ratio = (elapsed.as_secs_f64() / allotted.as_secs_f64()).clamp(0.0, 1.0);
        self.at((ratio * (self.order.len() - 1) as f64) as usize)
    }
}

fn paint(handle: &Handle, tint: UiColor, size: u32) -> View<'static> {
    svg(handle.clone())
        .width(size)
        .height(size)
        .style(move |theme, _| svg::Style {
            color: Some(tint.resolve(theme)),
        })
        .into()
}

pub(super) fn add(tint: UiColor, size: u32, elapsed: Option<Duration>) -> View<'static> {
    // The last frame stays visible briefly before the editor covers the button.
    let handle = elapsed.map_or(&*PLUS, |elapsed| {
        PLUS_TO_X.result_at(elapsed, NEW_HOST_ANIMATION - Duration::from_millis(36))
    });
    paint(handle, tint, size)
}

pub(super) fn idle(elapsed: Option<Duration>) -> View<'static> {
    match elapsed {
        Some(elapsed) => paint(
            ACTIVITY_MOTION.result_at(elapsed, TEST_HOVER_ANIMATION),
            TEXT,
            19,
        ),
        None => paint(&ACTIVITY, TEXT, 14),
    }
}

pub(super) fn pending(elapsed: Duration) -> View<'static> {
    paint(PENDING.loop_at(elapsed), GOLD, 20)
}

pub(super) fn result(success: bool, elapsed: Duration, allotted: Duration) -> View<'static> {
    let (animation, tint) = if success {
        (&*SUCCESSFUL, SUCCESS)
    } else {
        (&*FAILED, RED)
    };
    paint(animation.result_at(elapsed, allotted), tint, 20)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provided_animations_decode_and_change_frames() {
        for (animation, count) in [
            (&*PLUS_TO_X, 30),
            (&*ACTIVITY_MOTION, 40),
            (&*PENDING, 40),
            (&*SUCCESSFUL, 40),
            (&*FAILED, 34),
        ] {
            assert_eq!(animation.order.len(), count);
            assert!(animation.artwork.len() > 4);
        }
    }

    #[test]
    fn waiting_loops_and_results_hold_their_last_frame() {
        assert_eq!(
            PENDING.loop_at(Duration::ZERO),
            PENDING.loop_at(Duration::from_secs(4))
        );
        assert_ne!(
            PENDING.loop_at(Duration::ZERO),
            PENDING.loop_at(Duration::from_millis(240))
        );
        let allotted = Duration::from_millis(520);
        for animation in [&*SUCCESSFUL, &*FAILED] {
            assert_ne!(
                animation.result_at(Duration::from_millis(180), allotted),
                animation.result_at(allotted, allotted)
            );
            assert_eq!(
                animation.result_at(allotted * 2, allotted),
                animation.at(animation.order.len() - 1)
            );
        }
    }
}
