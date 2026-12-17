use iced::{
    Color, Element,
    widget::{Space, container},
};

use super::{MUTED, RED, SUCCESS, UiColor, surface};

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
        let color = self.color();
        container(Space::new())
            .width(7)
            .height(7)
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
