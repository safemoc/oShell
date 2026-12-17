use std::{sync::LazyLock, time::Duration};

use iced::widget::{svg, svg::Handle};
use serde::Deserialize;

use super::View;
use crate::style::{GOLD, Icon, RED, SUCCESS, TEXT, UiColor, icon};

// All five bundled compositions use 30 fps. Keep the source frame cadence
// rather than stretching a sequence to fit the UI's state transitions.
const SOURCE_FPS: u128 = 30;
const TEST_ICON_SIZE: u32 = 20;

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

    fn source_frame(elapsed: Duration) -> u128 {
        elapsed.as_nanos() * SOURCE_FPS / 1_000_000_000
    }

    fn loop_at(&self, elapsed: Duration) -> &Handle {
        self.at((Self::source_frame(elapsed) % self.order.len() as u128) as usize)
    }

    fn once_at(&self, elapsed: Duration) -> &Handle {
        self.at(Self::source_frame(elapsed).min((self.order.len() - 1) as u128) as usize)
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
    if let Some(elapsed) = elapsed.filter(|elapsed| Animation::source_frame(*elapsed) > 0) {
        paint(PLUS_TO_X.once_at(elapsed), tint, size)
    } else {
        // At 15 px the original filled cross keeps both arms legible.
        icon(Icon::Plus, tint, size)
    }
}

pub(super) fn idle(elapsed: Duration) -> View<'static> {
    paint(ACTIVITY_MOTION.once_at(elapsed), TEXT, TEST_ICON_SIZE)
}

pub(super) fn pending(elapsed: Duration) -> View<'static> {
    paint(PENDING.loop_at(elapsed), GOLD, TEST_ICON_SIZE)
}

pub(super) fn result(success: bool, elapsed: Duration) -> View<'static> {
    let (animation, tint) = if success {
        (&*SUCCESSFUL, SUCCESS)
    } else {
        (&*FAILED, RED)
    };
    paint(animation.once_at(elapsed), tint, TEST_ICON_SIZE)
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
    fn pending_keeps_the_original_eased_intermediate_frames() {
        assert_eq!(PENDING.order.len(), 40);
        // A stepped export had only six poses and sat still for its first six frames.
        assert_eq!(PENDING.artwork.len(), 20);
        for i in 0..20 {
            assert_ne!(PENDING.at(i), PENDING.at(i + 1));
        }
        assert_eq!(PENDING.at(20), PENDING.at(0));
        assert_eq!(PENDING.at(39), PENDING.at(0));
        assert_eq!(PENDING.loop_at(Duration::from_millis(1334)), PENDING.at(0));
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
        for animation in [&*SUCCESSFUL, &*FAILED] {
            assert_ne!(
                animation.once_at(Duration::from_millis(180)),
                animation.once_at(Duration::from_secs(2))
            );
            assert_eq!(
                animation.once_at(Duration::from_secs(4)),
                animation.at(animation.order.len() - 1)
            );
        }
    }
}
