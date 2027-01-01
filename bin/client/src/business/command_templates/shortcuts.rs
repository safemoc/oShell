//! Capture Ctrl+C only when the command list actually owns keyboard focus.
use iced::{
    Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, overlay, renderer,
        widget::{Operation, Tree, operation::Focusable, tree},
    },
    keyboard, mouse, touch,
    widget::Id,
};

pub(super) const FOCUS_ID: &str = "commands.picker-keyboard";

#[derive(Default)]
struct FocusState(bool);

impl Focusable for FocusState {
    fn is_focused(&self) -> bool {
        self.0
    }
    fn focus(&mut self) {
        self.0 = true;
    }
    fn unfocus(&mut self) {
        self.0 = false;
    }
}

pub(crate) fn scope<'a, Message: Clone + 'a>(
    content: impl Into<Element<'a, Message>>,
    active: bool,
    blur: Message,
    copy: Message,
) -> Element<'a, Message> {
    Element::new(ShortcutScope {
        content: content.into(),
        active,
        blur,
        copy,
        id: Id::new(FOCUS_ID),
    })
}

struct ShortcutScope<'a, Message> {
    content: Element<'a, Message>,
    active: bool,
    blur: Message,
    copy: Message,
    id: Id,
}

fn is_copy(event: &Event) -> bool {
    matches!(event, Event::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Character(value), modifiers, ..
    }) if value.eq_ignore_ascii_case("c") && *modifiers == keyboard::Modifiers::CTRL)
}

fn blurs(event: &Event) -> bool {
    matches!(
        event,
        Event::Mouse(mouse::Event::ButtonPressed(_))
            | Event::Touch(touch::Event::FingerPressed { .. })
            | Event::Window(iced::window::Event::Unfocused | iced::window::Event::Closed)
            | Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Tab),
                ..
            })
    )
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for ShortcutScope<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<FocusState>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(FocusState::default())
    }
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
        operation.focusable(
            Some(&self.id),
            layout.bounds(),
            tree.state.downcast_mut::<FocusState>(),
        );
        operation.traverse(&mut |op| {
            self.content.as_widget_mut().operate(
                &mut tree.children[0],
                layout.child(0),
                renderer,
                op,
            );
        });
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
        let focus = tree.state.downcast_mut::<FocusState>();
        // Intercept before the terminal can interpret this key as SIGINT or a terminal
        // copy. Both the model selection and real widget focus must agree.
        if self.active && focus.is_focused() && is_copy(event) {
            shell.publish(self.copy.clone());
            shell.capture_event();
            return;
        }
        if (self.active || focus.is_focused()) && blurs(event) {
            focus.unfocus();
            // Publish before child handlers; clicking a command will then re-acquire focus.
            shell.publish(self.blur.clone());
        }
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
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout.child(0),
            cursor,
            viewport,
        )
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn focus_is_explicit_and_mouse_press_or_window_blur_revokes_it() {
        let mut focus = FocusState::default();
        assert!(!focus.is_focused());
        focus.focus();
        assert!(focus.is_focused());
        assert!(blurs(&Event::Mouse(mouse::Event::ButtonPressed(
            mouse::Button::Left
        ))));
        assert!(blurs(&Event::Window(iced::window::Event::Unfocused)));
        focus.unfocus();
        assert!(!focus.is_focused());
    }
}
