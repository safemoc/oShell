//! Paint a shared shape without replacing Iced's input and accessibility behavior.
use std::rc::Rc;

use iced::{
    Background, Element, Event, Length, Padding, Rectangle, Renderer, Size, Theme, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget,
        graphics::geometry::Renderer as _,
        layout, overlay, renderer,
        renderer::Renderer as _,
        widget::{Operation, Tree, tree},
    },
    mouse, touch,
    widget::{button as native, canvas},
    window,
};

use super::motion::{self, AnimationState};
use super::{ACCENT, panel, secondary};

type Skin<'a> = Rc<dyn Fn(&Theme, native::Status) -> native::Style + 'a>;

pub(crate) fn button<'a, Message: Clone + 'a>(
    content: impl Into<Element<'a, Message>>,
) -> Button<'a, Message> {
    Button {
        native: native(content).padding([8, 12]),
        skin: Rc::new(secondary),
        enabled: false,
        minimum: 32.0,
        shaped: true,
        motion: true,
    }
}

/// Attach motion without changing existing native dimensions, padding or skin.
pub(crate) fn animated<'a, Message: Clone + 'a>(
    content: impl Into<Element<'a, Message>>,
) -> Button<'a, Message> {
    Button {
        native: native(content),
        skin: Rc::new(native::primary),
        enabled: false,
        minimum: 0.0,
        shaped: false,
        motion: true,
    }
}

pub(crate) struct Button<'a, Message> {
    native: native::Button<'a, Message>,
    skin: Skin<'a>,
    enabled: bool,
    minimum: f32,
    shaped: bool,
    motion: bool,
}

impl<'a, Message: Clone + 'a> Button<'a, Message> {
    pub(crate) fn width(mut self, width: impl Into<Length>) -> Self {
        self.native = self.native.width(width);
        self
    }

    pub(crate) fn height(mut self, height: impl Into<Length>) -> Self {
        self.native = self.native.height(height);
        self
    }

    pub(crate) fn padding(mut self, padding: impl Into<Padding>) -> Self {
        let padding = padding.into();
        if !self.shaped {
            self.native = self.native.padding(padding);
            return self;
        }
        self.native = self.native.padding(Padding {
            top: snap(padding.top),
            bottom: snap(padding.bottom),
            left: snap(padding.left),
            right: snap(padding.right),
        });
        self
    }

    pub(crate) fn without_motion(mut self) -> Self {
        self.motion = false;
        self
    }

    pub(crate) fn compact(mut self) -> Self {
        self.minimum = 24.0;
        self
    }

    pub(crate) fn style(
        mut self,
        style: impl Fn(&Theme, native::Status) -> native::Style + 'a,
    ) -> Self {
        self.skin = Rc::new(style);
        self
    }

    pub(crate) fn on_press(mut self, message: Message) -> Self {
        self.enabled = true;
        self.native = self.native.on_press(message);
        self
    }

    pub(crate) fn on_press_maybe(mut self, message: Option<Message>) -> Self {
        self.enabled = message.is_some();
        self.native = self.native.on_press_maybe(message);
        self
    }
}

impl<'a, Message: Clone + 'a> From<Button<'a, Message>> for Element<'a, Message> {
    fn from(button: Button<'a, Message>) -> Self {
        let text_style = button.skin.clone();
        let content = if button.shaped {
            button.native.style(move |theme, status| native::Style {
                text_color: text_style(theme, status).text_color,
                ..native::Style::default()
            })
        } else {
            button
                .native
                .style(move |theme, status| text_style(theme, status))
        };
        Element::new(Painted {
            content: content.into(),
            skin: button.skin,
            enabled: button.enabled,
            minimum: button.minimum,
            shaped: button.shaped,
            motion: button.motion,
        })
    }
}

fn snap(value: f32) -> f32 {
    if value <= 0.0 {
        return 0.0;
    }
    (value / 4.0).round().max(1.0) * 4.0
}

struct Painted<'a, Message> {
    content: Element<'a, Message>,
    skin: Skin<'a>,
    enabled: bool,
    minimum: f32,
    shaped: bool,
    motion: bool,
}

impl<Message> Widget<Message, Theme, Renderer> for Painted<'_, Message> {
    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<AnimationState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(AnimationState::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content.as_widget_mut().layout(
            &mut tree.children[0],
            renderer,
            &limits.min_width(self.minimum).min_height(self.minimum),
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
        let bounds = layout.bounds();
        if bounds.intersection(viewport).is_none() {
            return;
        }
        // Pressed and hover share the same surface token. The native button
        // still owns press/release and captures events exactly once.
        let status = if !self.enabled {
            native::Status::Disabled
        } else if cursor.is_over(bounds) {
            native::Status::Hovered
        } else {
            native::Status::Active
        };
        let skin = (self.skin)(theme, status);
        let background = match skin.background {
            Some(Background::Color(color)) => Some(color),
            _ => None,
        };
        if self.shaped
            && bounds.width >= 1.0
            && bounds.height >= 1.0
            && (background.is_some() || skin.border.width > 0.0)
        {
            let radius = if self.minimum <= 24.0 { 6.0 } else { 8.0 };
            renderer.with_translation(Vector::new(bounds.x, bounds.y), |renderer| {
                let mut frame = canvas::Frame::new(renderer, bounds.size());
                panel::paint(
                    &mut frame,
                    bounds.size(),
                    radius,
                    background,
                    skin.border.color,
                    skin.border.width,
                );
                renderer.draw_geometry(frame.into_geometry());
            });
        }
        let motion = if self.enabled && self.motion {
            tree.state
                .downcast_ref::<AnimationState>()
                .frame(std::time::Instant::now())
        } else {
            motion::Frame::default()
        };
        motion::with_frame(motion, || {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                layout,
                cursor,
                viewport,
            );
        });

        let wash = motion.hover * 0.04 + motion.click_bump() * 0.075;
        if wash > 0.0 && bounds.width >= 2.0 && bounds.height >= 2.0 {
            // No layer or animation is drawn while this button is idle.
            renderer.with_translation(Vector::new(bounds.x, bounds.y), |renderer| {
                let mut frame = canvas::Frame::new(renderer, bounds.size());
                panel::paint(
                    &mut frame,
                    bounds.size(),
                    6.0,
                    Some(ACCENT.resolve(theme).scale_alpha(wash)),
                    iced::Color::TRANSPARENT,
                    0.0,
                );
                renderer.draw_geometry(frame.into_geometry());
            });
        }
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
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
        let empty = shell.is_empty();
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        let animation = tree.state.downcast_mut::<AnimationState>();
        if !self.enabled || !self.motion {
            *animation = AnimationState::default();
            return;
        }
        let now = match event {
            Event::Window(window::Event::RedrawRequested(now)) => *now,
            _ => std::time::Instant::now(),
        };
        let bounds = layout.bounds();
        let visible = bounds.intersection(viewport);
        let hovered = visible.is_some_and(|hit| cursor.is_over(hit))
            && !matches!(
                event,
                Event::Mouse(mouse::Event::CursorLeft) | Event::Window(window::Event::Unfocused)
            );
        let hover_changed = animation.set_hover(now, hovered);
        // Playback follows a real native release, never a cancelled or disabled press.
        let clicked = empty
            && !shell.is_empty()
            && hovered
            && matches!(
                event,
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                    | Event::Touch(touch::Event::FingerLifted { .. })
            );
        if clicked {
            animation.replay(now);
        }
        if hover_changed || clicked {
            shell.request_redraw();
        }
        if visible.is_some() && animation.is_animating(now) {
            shell.request_redraw_at(now + motion::FRAME_INTERVAL);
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
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padding_snaps_to_the_four_point_grid_and_zero_stays_zero() {
        for (before, after) in [
            (0.0, 0.0),
            (3.0, 4.0),
            (6.0, 8.0),
            (11.0, 12.0),
            (15.0, 16.0),
        ] {
            assert_eq!(snap(before), after);
        }
    }

    #[test]
    fn native_enabled_state_follows_the_message() {
        assert!(!button::<()>("Button").on_press_maybe(None).enabled);
        let icon = button("Button").compact().on_press(());
        assert!(icon.enabled);
        assert_eq!(icon.minimum, 24.0);
    }
}
