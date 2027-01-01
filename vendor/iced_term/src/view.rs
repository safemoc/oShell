use crate::backend::{
    Backend, Command, LinkAction, MouseButton, RenderableContent,
};
use crate::bindings::{BindingAction, BindingsLayout, InputKind};
use crate::terminal::{Event, Terminal};
use crate::theme::TerminalStyle;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point as TerminalGridPoint};
use alacritty_terminal::selection::SelectionType;
use alacritty_terminal::term::{cell, TermMode};
use alacritty_terminal::vte::ansi::{self as ansi, NamedColor};
use iced::alignment::Vertical;
use iced::font::{Style as FontStyle, Weight as FontWeight};
use iced::mouse::{Cursor, ScrollDelta};
use iced::widget::canvas::{Path, Text};
use iced::widget::container;
use iced::{Color, Element, Length, Point, Rectangle, Size, Theme, Vector};
use iced_core::clipboard::Kind as ClipboardKind;
use iced_core::keyboard::{Key, Modifiers};
use iced_core::mouse::{self, Click};
use iced_core::text::{Alignment, LineHeight, Shaping};
use iced_core::time::{Duration, Instant};
use iced_core::widget::operation::{self, Focusable};
use iced_graphics::core::widget::{tree, Tree};
use iced_graphics::core::Widget;
use iced_graphics::geometry::Stroke;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShortcutKey {
    Letter(u8),
    Named(iced_core::keyboard::key::Named),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyChord {
    pub key: ShortcutKey,
    pub modifiers: Modifiers,
}

impl KeyChord {
    pub fn matches(&self, key: &Key, modifiers: Modifiers) -> bool {
        if self.modifiers != modifiers {
            return false;
        }
        match (self.key, key) {
            (ShortcutKey::Letter(letter), Key::Character(text)) => {
                text.as_bytes().eq_ignore_ascii_case(&[letter])
            },
            (ShortcutKey::Named(expected), Key::Named(actual)) => expected == *actual,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct TerminalShortcuts {
    pub copy: KeyChord,
    pub paste: KeyChord,
    pub dismiss: KeyChord,
}

impl TerminalShortcuts {
    fn clipboard(self, key: &Key, modifiers: Modifiers, macos: bool) -> Option<ClipboardShortcut> {
        let primary = if macos { Modifiers::LOGO } else { Modifiers::CTRL };
        let matches = |chord: KeyChord, letter| {
            chord.matches(key, modifiers)
                || (chord.key == ShortcutKey::Letter(letter)
                    && chord.modifiers == primary
                    && KeyChord {
                        key: chord.key,
                        modifiers: primary | Modifiers::SHIFT,
                    }.matches(key, modifiers))
        };
        if matches(self.copy, b'C') {
            let interrupts = KeyChord {
                key: ShortcutKey::Letter(b'C'), modifiers: Modifiers::CTRL,
            }.matches(key, modifiers);
            Some(if interrupts { ClipboardShortcut::CopyOrInterrupt } else { ClipboardShortcut::Copy })
        } else if matches(self.paste, b'V') {
            Some(ClipboardShortcut::Paste)
        } else {
            None
        }
    }

    fn is_dismiss(self, key: &Key, modifiers: Modifiers) -> bool {
        self.dismiss.matches(key, modifiers)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ClipboardShortcut {
    Copy,
    CopyOrInterrupt,
    Paste,
}

fn clipboard_shortcut(
    key: &str,
    modifiers: Modifiers,
    macos: bool,
) -> Option<ClipboardShortcut> {
    let primary = if macos {
        Modifiers::LOGO
    } else {
        Modifiers::CTRL
    };
    let shifted = primary | Modifiers::SHIFT;
    if modifiers != primary && modifiers != shifted {
        return None;
    }
    match key.to_ascii_lowercase().as_str() {
        "c" if !macos && modifiers == primary => {
            Some(ClipboardShortcut::CopyOrInterrupt)
        },
        "c" => Some(ClipboardShortcut::Copy),
        "v" => Some(ClipboardShortcut::Paste),
        _ => None,
    }
}

pub(crate) fn clipboard_paste(data: &str, mode: TermMode) -> Vec<u8> {
    let normalized = data.replace("\r\n", "\n").replace('\r', "\n");
    let cleaned: String = normalized
        .chars()
        .filter(|&c| !c.is_control() || c == '\n' || c == '\t')
        .collect();
    if cleaned.is_empty() {
        return Vec::new();
    }
    if mode.contains(TermMode::BRACKETED_PASTE) {
        format!("\x1b[200~{cleaned}\x1b[201~").into_bytes()
    } else {
        cleaned.replace('\n', "\r").into_bytes()
    }
}

/// Resolve the tagged CMD prompt without changing the terminal buffer or
/// selection text. Recognize the drive prefix even across a wrapped row.
fn stock_cmd_fg(
    grid: &alacritty_terminal::Grid<cell::Cell>,
    at: TerminalGridPoint,
    enabled: bool,
) -> ansi::Color {
    const TAG: ansi::Color = ansi::Color::Spec(ansi::Rgb { r: 19, g: 113, b: 211 });
    let current = &grid[at];
    if !enabled || current.fg != TAG {
        return current.fg;
    }
    let prev = |p: TerminalGridPoint| {
        if p.column.0 > 0 {
            Some(TerminalGridPoint::new(p.line, Column(p.column.0 - 1)))
        } else if p.line > grid.topmost_line() {
            let previous = TerminalGridPoint::new(Line(p.line.0 - 1), grid.last_column());
            grid[previous].flags.contains(cell::Flags::WRAPLINE).then_some(previous)
        } else {
            None
        }
    };
    let next = |p: TerminalGridPoint| {
        if p.column < grid.last_column() {
            Some(TerminalGridPoint::new(p.line, Column(p.column.0 + 1)))
        } else if p.line < grid.bottommost_line()
            && grid[p].flags.contains(cell::Flags::WRAPLINE)
        {
            Some(TerminalGridPoint::new(Line(p.line.0 + 1), Column(0)))
        } else {
            None
        }
    };
    let run_start = |p| prev(p).is_none_or(|previous| grid[previous].fg != TAG);
    let drive_letter = current.c.is_ascii_alphabetic()
        && run_start(at)
        && next(at).is_some_and(|p| grid[p].fg == TAG && grid[p].c == ':');
    let drive_colon = current.c == ':'
        && prev(at).is_some_and(|p| {
            grid[p].fg == TAG && grid[p].c.is_ascii_alphabetic() && run_start(p)
        });
    ansi::Color::Named(if drive_letter || drive_colon {
        NamedColor::Green
    } else {
        NamedColor::Blue
    })
}


const EDGE_TICK: Duration = Duration::from_millis(90);
const EDGE_ZONE: f32 = 8.0;

fn drag_edge(y: f32, visible: Rectangle) -> i32 {
    let band = EDGE_ZONE.min(visible.height / 3.0);
    if y <= visible.y + band {
        1
    } else if y >= visible.y + visible.height - band {
        -1
    } else {
        0
    }
}

#[derive(Debug, Clone, Default)]
struct SelectionDrag {
    owner: Option<u64>,
    position: Option<Point>,
    last_drawn: Option<Point>,
    edge: i32,
    edge_started: Option<Instant>,
    next_scroll: Option<Instant>,
}

impl SelectionDrag {
    fn clear(&mut self) {
        *self = Self::default();
    }

    fn update_edge(&mut self, edge: i32, now: Instant) {
        if edge != self.edge {
            self.edge = edge;
            self.edge_started = (edge != 0).then_some(now);
            self.next_scroll = (edge != 0).then_some(now + EDGE_TICK);
        }
    }

    fn scroll_due(&mut self, now: Instant) -> i32 {
        let Some(start) = self.edge_started else {
            return 0;
        };
        if self.next_scroll.is_none_or(|deadline| deadline > now) {
            return 0;
        }
        // Use time near or outside the edge, not raw pointer distance; delayed
        // frames do not accumulate an overdue scroll jump.
        let elapsed = now.saturating_duration_since(start).as_millis();
        let lines = if elapsed < 450 {
            1
        } else if elapsed < 950 {
            2
        } else {
            3
        };
        self.next_scroll = Some(now + EDGE_TICK);
        self.edge * lines
    }

    fn command(
        &mut self,
        bounds: Rectangle,
        now: Instant,
        allow_scroll: bool,
    ) -> Option<Command> {
        let position = self.position?;
        let endpoint = Point::new(
            (position.x - bounds.x).clamp(0.0, (bounds.width - 0.01).max(0.0)),
            (position.y - bounds.y).clamp(0.0, (bounds.height - 0.01).max(0.0)),
        );
        let delta = if allow_scroll {
            self.scroll_due(now)
        } else {
            0
        };
        if delta != 0 || self.last_drawn != Some(endpoint) {
            self.last_drawn = Some(endpoint);
            Some(Command::SelectDrag(delta, (endpoint.x, endpoint.y)))
        } else {
            None
        }
    }
}

// Collect only visible logical output lines. The active cursor's logical line
// and the full-screen alternate buffer retain the application-provided styles.
fn output_highlights(
    content: &RenderableContent,
    matcher: &crate::Highlighter,
) -> std::collections::HashMap<(i32, usize), crate::Highlight> {
    use std::collections::HashMap;
    let mut result = HashMap::new();
    if content.terminal_mode.contains(TermMode::ALT_SCREEN) {
        return result;
    }
    let cursor_line = content.grid.cursor.point.line.0;
    let mut text = String::new();
    let mut positions = Vec::<((i32, usize), usize)>::new();
    let mut current_line = None;
    let mut wraps = false;
    let mut has_cursor = false;

    let finish = |text: &str, positions: &[((i32, usize), usize)], has_cursor: bool,
                  result: &mut HashMap<(i32, usize), crate::Highlight>| {
        if has_cursor || text.len() > 8192 {
            return;
        }
        let spans = matcher(text.trim_end());
        let mut next = 0;
        for &(point, offset) in positions {
            while next < spans.len() && spans[next].range.end <= offset {
                next += 1;
            }
            if let Some(found) = spans.get(next).filter(|span| span.range.contains(&offset)) {
                result.insert(point, found.style);
            }
        }
    };

    for indexed in content.grid.display_iter() {
        let line = indexed.point.line.0;
        if current_line != Some(line) {
            if !wraps {
                finish(&text, &positions, has_cursor, &mut result);
                text.clear();
                positions.clear();
                has_cursor = false;
            }
            current_line = Some(line);
        }
        has_cursor |= line == cursor_line;
        let flags = indexed.flags;
        wraps = flags.contains(cell::Flags::WRAPLINE);
        if text.len() > 8192 {
            continue;
        }
        let column = indexed.point.column.0;
        if flags.contains(cell::Flags::WIDE_CHAR_SPACER) {
            if let Some(&(_, offset)) = positions.last() {
                positions.push(((line, column), offset));
            }
            continue;
        }
        if flags.contains(cell::Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }
        if flags.contains(cell::Flags::HIDDEN) {
            text.push(' ');
            continue;
        }
        positions.push(((line, column), text.len()));
        text.push(indexed.c);
        if let Some(marks) = indexed.cell.zerowidth() {
            text.extend(marks);
        }
    }
    finish(&text, &positions, has_cursor, &mut result);
    result
}

pub struct TerminalView<'a> {
    term: &'a Terminal,
    completion: bool,
    context_menu: Option<bool>,
    shortcuts: Option<TerminalShortcuts>,
}

impl<'a> TerminalView<'a> {
    pub fn show(term: &'a Terminal) -> Element<'a, Event> {
        Self::show_with_completion(term, false)
    }

    pub fn show_with_completion(
        term: &'a Terminal,
        completion: bool,
    ) -> Element<'a, Event> {
        Self::show_with_completion_selection(term, completion, false)
    }

    pub fn show_with_completion_selection(
        term: &'a Terminal,
        completion: bool,
        completion_selected: bool,
    ) -> Element<'a, Event> {
        Self::show_with_context_menu(
            term,
            completion,
            completion_selected,
            None,
        )
    }

    pub fn show_with_context_menu(
        term: &'a Terminal,
        completion: bool,
        completion_selected: bool,
        context_menu: Option<bool>,
    ) -> Element<'a, Event> {
        Self::show_with_shortcuts(term, completion, completion_selected, context_menu, None)
    }

    pub fn show_with_shortcuts(
        term: &'a Terminal,
        completion: bool,
        _completion_selected: bool,
        context_menu: Option<bool>,
        shortcuts: Option<TerminalShortcuts>,
    ) -> Element<'a, Event> {
        container(Self { term, completion, context_menu, shortcuts })
        .width(Length::Fill)
        .height(Length::Fill)
        .style(|_| term.theme.container_style())
        .into()
    }

    fn dismiss_shortcut(&self, key: &Key, modifiers: Modifiers) -> bool {
        self.shortcuts.map_or(
            matches!(key, Key::Named(iced_core::keyboard::key::Named::Escape)) && modifiers.is_empty(),
            |keys| keys.is_dismiss(key, modifiers),
        )
    }

    pub fn focus<Message: 'static>(
        id: iced::widget::Id,
    ) -> iced::Task<Message> {
        iced::widget::operation::focus(id)
    }

    fn is_cursor_in_layout(
        &self,
        cursor: Cursor,
        layout: iced_graphics::core::Layout<'_>,
    ) -> bool {
        if let Some(cursor_position) = cursor.position() {
            let layout_position = layout.position();
            let layout_size = layout.bounds();
            let is_triggered = cursor_position.x >= layout_position.x
                && cursor_position.y >= layout_position.y
                && cursor_position.x < (layout_position.x + layout_size.width)
                && cursor_position.y < (layout_position.y + layout_size.height);

            return is_triggered;
        }

        false
    }

    fn is_cursor_hovered_hyperlink(&self, state: &TerminalViewState) -> bool {
        let content = self.term.backend.renderable_content();
        if let Some(hyperlink_range) = &content.hovered_hyperlink {
            return hyperlink_range.contains(&state.mouse_position_on_grid);
        }

        false
    }

    fn handle_resize(
        &mut self,
        state: &mut TerminalViewState,
        layout: iced_graphics::core::Layout<'_>,
        shell: &mut iced_graphics::core::Shell<'_, Event>,
    ) {
        let layout_size = layout.bounds().size();
        if state.size != layout_size {
            state.size = layout_size;
            let cmd = Command::Resize(
                Some(layout_size),
                Some(self.term.font.measure),
            );
            shell.publish(Event::BackendCall(self.term.id, cmd));
        }
    }

    fn handle_focus(
        &self,
        event: &iced_core::Event,
        state: &mut TerminalViewState,
        is_cursor_in_layout: bool,
    ) {
        use iced::Event::Mouse;
        use iced_core::mouse::{Button::Left, Event::ButtonPressed};

        if let Mouse(ButtonPressed(Left)) = event {
            state.focus = is_cursor_in_layout;
        }
    }

    fn handle_mouse_event(
        &self,
        state: &mut TerminalViewState,
        layout_position: Point,
        cursor_position: Point,
        event: &iced::mouse::Event,
    ) -> Vec<Command> {
        let mut commands = Vec::new();
        let terminal_content = self.term.backend.renderable_content();
        let terminal_mode = terminal_content.terminal_mode;

        match event {
            iced_core::mouse::Event::ButtonPressed(
                iced_core::mouse::Button::Left,
            ) => {
                if !state.is_focused() {
                    return Vec::default();
                }

                Self::handle_left_button_pressed(
                    state,
                    &terminal_mode,
                    cursor_position,
                    layout_position,
                    &mut commands,
                );
            },
            iced_core::mouse::Event::CursorMoved { position } => {
                if !state.is_focused() {
                    return Vec::default();
                }

                Self::handle_cursor_moved(
                    state,
                    self.term.backend.renderable_content(),
                    position,
                    layout_position,
                    &mut commands,
                );
            },
            iced_core::mouse::Event::ButtonReleased(
                iced_core::mouse::Button::Left,
            ) => {
                if !state.is_focused() {
                    return Vec::default();
                }

                Self::handle_button_released(
                    state,
                    &terminal_mode,
                    &self.term.bindings,
                    &mut commands,
                );
            },
            iced::mouse::Event::WheelScrolled { delta } => {
                Self::handle_wheel_scrolled(
                    state,
                    *delta,
                    &self.term.font.measure,
                    &mut commands,
                );
            },
            _ => {},
        }

        commands
    }

    fn handle_left_button_pressed(
        state: &mut TerminalViewState,
        terminal_mode: &TermMode,
        cursor_position: Point,
        layout_position: Point,
        commands: &mut Vec<Command>,
    ) {
        let cmd = if terminal_mode.intersects(TermMode::MOUSE_MODE) {
            Command::MouseReport(
                MouseButton::LeftButton,
                state.keyboard_modifiers,
                state.mouse_position_on_grid,
                true,
            )
        } else {
            let current_click = Click::new(
                cursor_position,
                mouse::Button::Left,
                state.last_click,
            );
            let selection_type = match current_click.kind() {
                mouse::click::Kind::Single => SelectionType::Simple,
                mouse::click::Kind::Double => SelectionType::Semantic,
                mouse::click::Kind::Triple => SelectionType::Lines,
            };
            state.last_click = Some(current_click);
            Command::SelectStart(
                selection_type,
                (
                    cursor_position.x - layout_position.x,
                    cursor_position.y - layout_position.y,
                ),
            )
        };
        commands.push(cmd);
        state.is_dragged = true;
    }

    fn handle_cursor_moved(
        state: &mut TerminalViewState,
        terminal_content: &RenderableContent,
        position: &Point,
        layout_position: Point,
        commands: &mut Vec<Command>,
    ) {
        let cursor_x = position.x - layout_position.x;
        let cursor_y = position.y - layout_position.y;
        state.mouse_position_on_grid = Backend::selection_point(
            cursor_x,
            cursor_y,
            &terminal_content.terminal_size,
            terminal_content.grid.display_offset(),
        );

        // Handle command or selection update based on terminal mode and modifiers
        if state.is_dragged {
            let terminal_mode = terminal_content.terminal_mode;
            let cmd = if terminal_mode.intersects(TermMode::MOUSE_MOTION) {
                Command::MouseReport(
                    MouseButton::LeftMove,
                    state.keyboard_modifiers,
                    state.mouse_position_on_grid,
                    true,
                )
            } else {
                Command::SelectUpdate((cursor_x, cursor_y))
            };
            commands.push(cmd);
        }

        // Handle link hover if applicable
        if state.keyboard_modifiers == Modifiers::COMMAND {
            commands.push(Command::ProcessLink(
                LinkAction::Hover,
                state.mouse_position_on_grid,
            ));
        }
    }

    fn handle_button_released(
        state: &mut TerminalViewState,
        terminal_mode: &TermMode,
        bindings: &BindingsLayout, // Use the actual type of your bindings here
        commands: &mut Vec<Command>,
    ) {
        state.is_dragged = false;

        if terminal_mode.intersects(TermMode::MOUSE_MODE) {
            commands.push(Command::MouseReport(
                MouseButton::LeftButton,
                state.keyboard_modifiers,
                state.mouse_position_on_grid,
                false,
            ));
        }

        if bindings.get_action(
            InputKind::Mouse(iced_core::mouse::Button::Left),
            state.keyboard_modifiers,
            *terminal_mode,
        ) == BindingAction::LinkOpen
        {
            commands.push(Command::ProcessLink(
                LinkAction::Open,
                state.mouse_position_on_grid,
            ));
        }
    }

    fn handle_wheel_scrolled(
        state: &mut TerminalViewState,
        delta: ScrollDelta,
        font_measure: &Size<f32>,
        commands: &mut Vec<Command>,
    ) {
        match delta {
            ScrollDelta::Lines { y, .. } => {
                let lines = y.signum() * y.abs().round();
                commands.push(Command::Scroll(lines as i32));
            },
            ScrollDelta::Pixels { y, .. } => {
                state.scroll_pixels -= y;
                let line_height = font_measure.height; // Assume this method exists and gives the height of a line
                let lines = (state.scroll_pixels / line_height).trunc();
                state.scroll_pixels %= line_height;
                if lines != 0.0 {
                    commands.push(Command::Scroll(lines as i32));
                }
            },
        }
    }

    fn handle_search_keyboard(
        &self,
        state: &mut TerminalViewState,
        event: &iced::keyboard::Event,
        shell: &mut iced_graphics::core::Shell<'_, Event>,
    ) -> bool {
        use iced_core::keyboard::key::Named;
        let iced::keyboard::Event::KeyPressed {
            key,
            modifiers,
            text,
            ..
        } = event
        else {
            return false;
        };
        if !state.search_open {
            let macos = cfg!(target_os = "macos");
            let primary = if macos {
                Modifiers::LOGO
            } else {
                Modifiers::CTRL
            };
            if *modifiers == primary
                && matches!(key, Key::Character(value) if value.eq_ignore_ascii_case("f"))
            {
                state.search_open = true;
                shell.capture_event();
                shell.publish(Event::BackendCall(
                    self.term.id,
                    Command::Search(state.search_query.clone()),
                ));
                return true;
            }
            return false;
        }
        let mut command = None;
        match key {
            Key::Named(Named::Escape) => {
                state.search_open = false;
                state.search_query.clear();
                command = Some(Command::Search(String::new()));
            },
            Key::Named(Named::Enter) => {
                let delta = if modifiers.shift() { -1 } else { 1 };
                command = Some(Command::SearchStep(delta));
            },
            Key::Named(Named::Backspace) => {
                state.search_query.pop();
                command = Some(Command::Search(state.search_query.clone()));
            },
            Key::Character(_)
                if !modifiers.intersects(
                    Modifiers::CTRL | Modifiers::ALT | Modifiers::LOGO,
                ) =>
            {
                let input = text.as_deref().unwrap_or_default();
                let input: String = input
                    .chars()
                    .filter(|c| !c.is_control())
                    .collect();
                if !input.is_empty() {
                    state.search_query.push_str(&input);
                    command =
                        Some(Command::Search(state.search_query.clone()));
                }
            },
            _ => {},
        }
        shell.capture_event();
        if let Some(command) = command {
            shell.publish(Event::BackendCall(self.term.id, command));
        }
        true
    }

    fn handle_keyboard_event(
        &self,
        state: &mut TerminalViewState,
        clipboard: &mut dyn iced_graphics::core::Clipboard,
        event: &iced::keyboard::Event,
        shell: &mut iced_graphics::core::Shell<'_, Event>,
    ) -> Option<Command> {
        let mut binding_action = BindingAction::Ignore;
        let last_content = self.term.backend.renderable_content();
        match event {
            iced::keyboard::Event::ModifiersChanged(m) => {
                state.keyboard_modifiers = *m;
                let action = if state.keyboard_modifiers == Modifiers::COMMAND {
                    LinkAction::Hover
                } else {
                    LinkAction::Clear
                };
                return Some(Command::ProcessLink(
                    action,
                    state.mouse_position_on_grid,
                ));
            },
            iced::keyboard::Event::KeyPressed {
                key,
                modifiers,
                text,
                ..
            } => match &key {
                // Use the physical character key for bindings even when text is None (e.g., Ctrl/Cmd combos)
                Key::Character(k) => {
                    let lower = k.to_ascii_lowercase();
                    binding_action = self.term.bindings.get_action(
                        InputKind::Char(lower),
                        state.keyboard_modifiers,
                        last_content.terminal_mode,
                    );

                    // If no binding matched, only write printable text (when provided)
                    if binding_action == BindingAction::Ignore {
                        if let Some(c) = text {
                            return Some(Command::Write(c.as_bytes().to_vec()));
                        }
                    }
                },
                Key::Named(code) => {
                    binding_action = self.term.bindings.get_action(
                        InputKind::KeyCode(*code),
                        *modifiers,
                        last_content.terminal_mode,
                    );
                },
                _ => {},
            },
            _ => {},
        }

        match binding_action {
            BindingAction::Copy | BindingAction::Paste if self.shortcuts.is_some() => {
                // Managed shortcuts already matched above. Never re-enable a remapped alias.
                // Preserve the PTY's interrupt even on a platform binding that masks it.
                if let iced::keyboard::Event::KeyPressed { key, modifiers, .. } = event {
                    if (KeyChord { key: ShortcutKey::Letter(b'C'), modifiers: Modifiers::CTRL })
                        .matches(key, *modifiers)
                    {
                        return Some(Command::Write(vec![0x03]));
                    }
                }
            }
            BindingAction::Char(c) => {
                let mut buf = [0, 0, 0, 0];
                let str = c.encode_utf8(&mut buf);
                return Some(Command::Write(str.as_bytes().to_vec()));
            },
            BindingAction::Esc(seq) => {
                return Some(Command::Write(seq.as_bytes().to_vec()));
            },
            BindingAction::Paste => {
                if self.context_menu.is_some() {
                    shell.capture_event();
                    shell.publish(Event::RequestClipboardPaste(self.term.id));
                } else if let Some(data) =
                    clipboard.read(ClipboardKind::Standard)
                {
                    let input =
                        clipboard_paste(&data, last_content.terminal_mode);
                    if !input.is_empty() {
                        return Some(Command::Write(input));
                    }
                }
            },
            BindingAction::Copy => {
                clipboard.write(
                    ClipboardKind::Standard,
                    self.term.backend.selectable_content(),
                );
            },
            _ => {},
        };

        None
    }
}

impl Widget<Event, Theme, iced::Renderer> for TerminalView<'_> {
    fn size(&self) -> Size<Length> {
        Size {
            width: Length::Fill,
            height: Length::Fill,
        }
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<TerminalViewState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(TerminalViewState::new())
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &iced::Renderer,
        limits: &iced_core::layout::Limits,
    ) -> iced_core::layout::Node {
        let size = limits.resolve(Length::Fill, Length::Fill, Size::ZERO);
        iced::advanced::layout::Node::new(size)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: iced_core::Layout<'_>,
        _renderer: &iced::Renderer,
        operation: &mut dyn operation::Operation,
    ) {
        let state = tree.state.downcast_mut::<TerminalViewState>();
        let wid = self.term.widget_id();
        operation.focusable(Some(wid), layout.bounds(), state);
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        _theme: &Theme,
        _style: &iced::advanced::renderer::Style,
        layout: iced::advanced::Layout,
        _cursor: Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let Some(clip_bounds) = bounds.intersection(viewport) else {
            return;
        };
        let state = tree.state.downcast_ref::<TerminalViewState>();
        let content = self.term.backend.renderable_content();
        let term_size = content.terminal_size;
        let cell_width = term_size.cell_width as f32;
        let cell_height = term_size.cell_height as f32;
        let font_size = self.term.font.size;
        // Cache in widget coordinates so the geometry follows the terminal when
        // a sidebar or the window frame shifts it without changing its size.
        let geom = self.term.cache.draw(renderer, bounds.size(), |frame| {
            // Precompute constants used in the inner loop
            let display_offset_lines = content.grid.display_offset() as i32;
            let display_offset = display_offset_lines as f32;
            let mut search_cells = std::collections::HashMap::<(i32, usize), bool>::new();
            if !content.search_matches.is_empty() {
                let view_top = -display_offset_lines;
                let view_bottom =
                    view_top + content.terminal_size.num_lines as i32 - 1;
                let last_column = content.terminal_size.num_cols as usize - 1;
                for (index, matched) in
                    content.search_matches.iter().enumerate()
                {
                    let start = matched.start();
                    let end = matched.end();
                    if end.line.0 < view_top || start.line.0 > view_bottom {
                        continue;
                    }
                    let current = content.search_current == Some(index);
                    for line in start.line.0.max(view_top)
                        ..=end.line.0.min(view_bottom)
                    {
                        let from = if line == start.line.0 {
                            start.column.0
                        } else {
                            0
                        };
                        let to = if line == end.line.0 {
                            end.column.0
                        } else {
                            last_column
                        };
                        for column in from..=to {
                            search_cells.insert((line, column), current);
                        }
                    }
                }
            }
            let cell_size = Size::new(cell_width, cell_height);
            let half_w = cell_width * 0.5;
            let half_h = cell_height * 0.5;
            // We use the background pallete color as a default
            // because the widget global background color must be the same
            let default_bg = self
                .term
                .theme
                .get_color(ansi::Color::Named(NamedColor::Background));

            let matches = self.term.highlights.as_ref().map(|matcher| output_highlights(content, matcher));
            let mut last_line: Option<i32> = None;
            let mut bg_batch_rect = BackgroundRect::default();

            for indexed in content.grid.display_iter() {
                // Compute per-cell geometry cheaply
                let line = indexed.point.line.0;
                let x = indexed.point.column.0 as f32 * cell_width;
                let y = (line as f32 + display_offset) * cell_height;
                let cell_center_y = y + half_h;
                let flags = indexed.cell.flags;
                let cell_center_x = if flags.contains(cell::Flags::WIDE_CHAR) {
                    x + cell_width
                } else {
                    x + half_w
                };

                // Resolve colors for this cell
                let mut fg = self.term.theme.get_color(stock_cmd_fg(
                    &content.grid, indexed.point, self.term.stock_cmd_prompt,
                ));
                let mut bg = self.term.theme.get_color(indexed.bg);
                let highlight = matches.as_ref()
                    .and_then(|matches| matches.get(&(line, indexed.point.column.0)));
                if let Some(highlight) = highlight {
                    fg = highlight.foreground.unwrap_or(fg);
                    bg = highlight.background.unwrap_or(bg);
                }
                if let Some(&current) =
                    search_cells.get(&(line, indexed.point.column.0))
                {
                    let color = if current {
                        ansi::Color::Indexed(3)
                    } else {
                        ansi::Color::Indexed(6)
                    };
                    bg = self.term.theme.get_color(color);
                    fg = default_bg;
                }


                // If the new line was detected,
                // need to flush pending background rect and init the new one
                if last_line != Some(line) {
                    if bg_batch_rect.can_flush() {
                        let line = last_line.unwrap_or(line);
                        frame.fill(
                            &bg_batch_rect.build(line),
                            bg_batch_rect.color,
                        );
                    }

                    last_line = Some(line);
                    bg_batch_rect = BackgroundRect::default()
                        .with_cell_height(cell_height)
                        .with_display_offset(display_offset);
                }

                // Handle dim, inverse, and selected text
                if flags.contains(cell::Flags::DIM) {
                    fg.a *= 0.7;
                }
                if indexed.cell.flags.contains(cell::Flags::INVERSE)
                    || content
                        .selectable_range
                        .is_some_and(|r| r.contains(indexed.point))
                {
                    std::mem::swap(&mut fg, &mut bg);
                }

                // Batch draw backgrounds: skip default background (container already paints it)
                if bg != default_bg {
                    if bg_batch_rect.can_extend(bg, x) {
                        // Same color and contiguous: extend current run
                        bg_batch_rect.extend(cell_width);
                    } else {
                        // New colored run (or non-contiguous): flush previous run if any
                        if bg_batch_rect.can_flush() {
                            frame.fill(
                                &bg_batch_rect.build(line),
                                bg_batch_rect.color,
                            );
                        }

                        // Start a new run but do not draw yet; wait for potential extensions
                        bg_batch_rect = BackgroundRect::default()
                            .with_cell_height(cell_height)
                            .with_display_offset(display_offset)
                            .activate()
                            .with_color(bg)
                            .with_start_x(x)
                            .with_width(cell_width);
                    }
                } else if bg_batch_rect.can_flush() {
                    // Background returns to default, flush current background rect and init the new one
                    frame.fill(&bg_batch_rect.build(line), bg_batch_rect.color);

                    bg_batch_rect = BackgroundRect::default()
                        .with_cell_height(cell_height)
                        .with_display_offset(display_offset);
                }

                // Draw hovered hyperlink underline (rare; keep per-cell for correctness)
                if content.hovered_hyperlink.as_ref().is_some_and(|range| {
                    range.contains(&indexed.point)
                        && range.contains(&state.mouse_position_on_grid)
                }) || indexed.cell.flags.contains(cell::Flags::UNDERLINE)
                    || highlight.is_some_and(|style| style.underline)
                {
                    let underline_height = y + cell_size.height;
                    let underline = Path::line(
                        Point::new(x, underline_height),
                        Point::new(x + cell_size.width, underline_height),
                    );
                    frame.stroke(
                        &underline,
                        Stroke::default()
                            .with_width(font_size * 0.15)
                            .with_color(fg),
                    );
                }

                // Handle cursor rendering
                if content.grid.cursor.point == indexed.point
                    && content.terminal_mode.contains(TermMode::SHOW_CURSOR)
                {
                    let cursor_color =
                        self.term.theme.get_color(content.cursor.fg);
                    let cursor_rect =
                        Path::rectangle(Point::new(x, y), cell_size);
                    frame.fill(&cursor_rect, cursor_color);
                }

                // Draw text
                let combining_marks = indexed.cell.zerowidth();
                if !flags.contains(cell::Flags::HIDDEN) && indexed.c != '\t'
                    && (indexed.c != ' ' || combining_marks.is_some())
                {
                    if content.grid.cursor.point == indexed.point
                        && content.terminal_mode.contains(TermMode::APP_CURSOR)
                    {
                        fg = bg;
                    }
                    // Resolve font style (bold/italic) from cell flags
                    let mut font = self.term.font.font_type;
                    if flags.contains(cell::Flags::BOLD) || highlight.is_some_and(|style| style.bold) {
                        font.weight = FontWeight::Bold;
                    }
                    if flags.contains(cell::Flags::ITALIC) {
                        font.style = FontStyle::Italic;
                    }
                    let mut glyph = indexed.c.to_string();
                    if let Some(marks) = combining_marks {
                        glyph.extend(marks);
                    }
                    let text = Text {
                        content: glyph,
                        position: Point::new(cell_center_x, cell_center_y),
                        font,
                        size: iced_core::Pixels(font_size),
                        color: fg,
                        align_x: Alignment::Center,
                        align_y: Vertical::Center,
                        shaping: Shaping::Advanced,
                        line_height: LineHeight::Absolute(iced_core::Pixels(
                            cell_height,
                        )),
                        ..Default::default()
                    };
                    frame.fill_text(text);
                }
            }

            // Flush any remaining background run at the end
            if bg_batch_rect.can_flush() {
                frame.fill(
                    &bg_batch_rect.build(last_line.unwrap_or(0)),
                    bg_batch_rect.color,
                );
            }

            if state.search_open {
                let bar_width =
                    (bounds.width - 16.0).clamp(180.0, 380.0);
                let bar_height = (cell_height * 1.8).max(26.0);
                let bar_x = (bounds.width - bar_width - 8.0).max(0.0);
                let bar_y = 8.0;
                let rect = Path::rectangle(
                    Point::new(bar_x, bar_y),
                    Size::new(bar_width, bar_height),
                );
                let foreground = self
                    .term
                    .theme
                    .get_color(ansi::Color::Named(NamedColor::Foreground));
                frame.fill(&rect, default_bg);
                frame.stroke(
                    &rect,
                    Stroke::default()
                        .with_width(1.0)
                        .with_color(Color { a: 0.45, ..foreground }),
                );
                let status = if state.search_query.is_empty() {
                    "输入查找内容 · Enter 下一个 · Esc 关闭".to_owned()
                } else if content.search_matches.is_empty() {
                    "无匹配 · Esc 关闭".to_owned()
                } else {
                    let current =
                        content.search_current.map_or(0, |index| index + 1);
                    format!(
                        "{current}/{} · Enter 下一个 · Shift+Enter 上一个 · Esc 关闭",
                        content.search_matches.len()
                    )
                };
                let label = if state.search_query.is_empty() {
                    status
                } else {
                    format!("查找: {}   {status}", state.search_query)
                };
                frame.fill_text(Text {
                    content: label,
                    position: Point::new(bar_x + 8.0, bar_y + bar_height / 2.0),
                    font: self.term.font.font_type,
                    size: iced_core::Pixels((font_size - 1.0).max(10.0)),
                    color: foreground,
                    align_x: Alignment::Left,
                    align_y: Vertical::Center,
                    shaping: Shaping::Advanced,
                    line_height: LineHeight::Absolute(iced_core::Pixels(
                        bar_height - 4.0,
                    )),
                    ..Default::default()
                });
            }
        });

        use iced::advanced::graphics::geometry::Renderer as _;
        use iced::advanced::Renderer as _;
        renderer.with_layer(clip_bounds, |renderer| {
            renderer.with_translation(
                Vector::new(bounds.x, bounds.y),
                |renderer| {
                    renderer.draw_geometry(geom);
                },
            );
        });
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &iced_core::Event,
        layout: iced_graphics::core::Layout<'_>,
        cursor: Cursor,
        _renderer: &iced::Renderer,
        clipboard: &mut dyn iced_graphics::core::Clipboard,
        shell: &mut iced_graphics::core::Shell<'_, Event>,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<TerminalViewState>();
        self.handle_resize(state, layout, shell);

        // Iced can process a press/move/release batch with the same *latest*
        // cursor snapshot. Replay the actual positions from CursorMoved so
        // the mouse-down anchor does not jump forward to the drag endpoint.
        let cursor = state.event_cursor(event, cursor);
        let is_cursor_in_layout = self.is_cursor_in_layout(cursor, layout);
        self.handle_focus(event, state, is_cursor_in_layout);
        if is_cursor_in_layout
            && matches!(event, iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left)))
        {
            shell.publish(Event::PaneFocused(self.term.id));
        }


        use iced::{window::Event as WindowEvent, Event as UiEvent};
        use iced_core::mouse::{Button as MouseKey, Event as MouseEvent};
        let bounds = layout.bounds();
        let visible = bounds.intersection(viewport);
        let terminal_mode =
            self.term.backend.renderable_content().terminal_mode;
        let selecting = state.selection_drag.owner == Some(self.term.id);
        if (state.selection_drag.owner.is_some() && !selecting)
            || !state.is_focused()
            || visible.is_none()
            || matches!(
                event,
                UiEvent::Window(WindowEvent::Unfocused | WindowEvent::Closed)
            )
            || terminal_mode.intersects(TermMode::MOUSE_MODE)
        {
            if state.selection_drag.owner.is_some() {
                state.selection_drag.clear();
                state.is_dragged = false;
            }
        }
        if state.selection_drag.owner == Some(self.term.id) {
            let visible =
                visible.expect("selection only active in a visible viewport");
            let mut drag_command = None;
            let mut handled = true;
            match event {
                UiEvent::Mouse(MouseEvent::CursorMoved { position }) => {
                    let now = Instant::now();
                    let edge = drag_edge(position.y, visible);
                    let y = match edge {
                        1 => visible.y,
                        -1 => visible.y + visible.height,
                        _ => position.y,
                    };
                    state.selection_drag.position =
                        Some(Point::new(position.x, y));
                    state.selection_drag.update_edge(edge, now);
                    // Paint the selection from the actual pointer without relying
                    // on delivery of a later frame event. Redraw timers only
                    // continue autoscrolling at the viewport edge.
                    drag_command = state.selection_drag.command(bounds, now, false);
                    if let Some(deadline) = state.selection_drag.next_scroll {
                        shell.request_redraw_at(deadline);
                    }
                },
                UiEvent::Mouse(MouseEvent::CursorLeft) => {
                    let now = Instant::now();
                    if let Some(p) = state.selection_drag.position {
                        let edge = if p.y < visible.y + 12.0 {
                            1
                        } else if p.y >= visible.y + visible.height - 12.0 {
                            -1
                        } else {
                            0
                        };
                        if edge != 0 {
                            let y = if edge > 0 {
                                visible.y - 1.0
                            } else {
                                visible.y + visible.height
                            };
                            state.selection_drag.position =
                                Some(Point::new(p.x, y));
                            state.selection_drag.update_edge(edge, now);
                            drag_command = state.selection_drag.command(bounds, now, false);
                            if let Some(deadline) = state.selection_drag.next_scroll {
                                shell.request_redraw_at(deadline);
                            }
                        }
                    }
                },
                UiEvent::Window(WindowEvent::RedrawRequested(now)) => {
                    drag_command =
                        state.selection_drag.command(bounds, *now, true);
                    if let Some(deadline) = state.selection_drag.next_scroll {
                        shell.request_redraw_at(deadline);
                    }
                },
                UiEvent::Mouse(MouseEvent::ButtonReleased(MouseKey::Left)) => {
                    // Windows may coalesce the final motion before releasing.
                    // Use the release cursor when available; otherwise retain
                    // the last drag endpoint recorded before leaving the pane.
                    if let Some(position) = cursor.position() {
                        state.selection_drag.position = Some(Point::new(
                            position.x.clamp(visible.x, visible.x + visible.width),
                            position.y.clamp(visible.y, visible.y + visible.height),
                        ));
                    }
                    drag_command = state.selection_drag.command(
                        bounds,
                        Instant::now(),
                        false,
                    );
                    state.selection_drag.clear();
                    state.is_dragged = false;
                },
                UiEvent::Keyboard(iced::keyboard::Event::KeyPressed {
                    key: Key::Named(iced_core::keyboard::key::Named::Escape),
                    ..
                }) => {
                    state.selection_drag.clear();
                    state.is_dragged = false;
                    handled = false;
                },
                _ => handled = false,
            }
            if let Some(command) = drag_command {
                shell.publish(Event::BackendCall(self.term.id, command));
            }
            if handled {
                if matches!(event, UiEvent::Mouse(_)) {
                    shell.capture_event();
                }
                return;
            }
        }
        if is_cursor_in_layout
            && !terminal_mode.intersects(TermMode::MOUSE_MODE)
            && matches!(
                event,
                UiEvent::Mouse(MouseEvent::ButtonPressed(MouseKey::Left))
            )
            && state.keyboard_modifiers != Modifiers::COMMAND
        {
            state.selection_drag.owner = Some(self.term.id);
        }

        if let Some(menu_open) = self.context_menu {
            use iced_core::mouse::Button;
            match event {
                iced::Event::Mouse(iced::mouse::Event::ButtonPressed(
                    Button::Right,
                )) if is_cursor_in_layout => {
                    let mode =
                        self.term.backend.renderable_content().terminal_mode;
                    if !mode
                        .intersects(TermMode::MOUSE_MODE | TermMode::ALT_SCREEN)
                    {
                        let bounds = layout.bounds();
                        let point =
                            cursor.position().expect("cursor inside terminal");
                        shell.capture_event();
                        shell.publish(Event::OpenContextMenu(
                            self.term.id,
                            Point::new(point.x - bounds.x, point.y - bounds.y),
                            iced::Size::new(bounds.width, bounds.height),
                        ));
                        return;
                    }
                },
                iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key, modifiers, ..
                }) if menu_open && self.dismiss_shortcut(key, *modifiers) => {
                    shell.capture_event();
                    shell.publish(Event::CloseContextMenu(self.term.id));
                    return;
                },
                iced::Event::Mouse(iced::mouse::Event::ButtonPressed(_))
                | iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    ..
                }) if menu_open => {
                    shell.publish(Event::CloseContextMenu(self.term.id));
                },
                _ => {},
            }
        }

        let commands = match event {
            iced::Event::Mouse(mouse_event) if is_cursor_in_layout => self
                .handle_mouse_event(
                    state,
                    layout.position(),
                    cursor.position().unwrap(),
                    mouse_event,
                ),
            iced::Event::Keyboard(keyboard_event) => {
                if !state.is_focused() {
                    return;
                }
                if self.handle_search_keyboard(state, keyboard_event, shell) {
                    return;
                }

                let clipboard_action = match keyboard_event {
                    iced::keyboard::Event::KeyPressed { key, modifiers, .. } => {
                        let macos = cfg!(target_os = "macos");
                        if let Some(keys) = self.shortcuts {
                            keys.clipboard(key, *modifiers, macos)
                        } else if let Key::Character(key) = key {
                            clipboard_shortcut(key, *modifiers, macos)
                        } else {
                            None
                        }
                    },
                    _ => None,
                };
                if let Some(shortcut) = clipboard_action {
                    shell.capture_event();
                    let command = match shortcut {
                        ClipboardShortcut::Copy
                        | ClipboardShortcut::CopyOrInterrupt => {
                            let text = self.term.backend.selectable_content();
                            if text.is_empty() {
                                (shortcut == ClipboardShortcut::CopyOrInterrupt)
                                    .then(|| Command::Write(vec![0x03]))
                            } else {
                                clipboard.write(ClipboardKind::Standard, text);
                                None
                            }
                        },
                        ClipboardShortcut::Paste
                            if self.context_menu.is_some() =>
                        {
                            shell.publish(Event::RequestClipboardPaste(
                                self.term.id,
                            ));
                            None
                        },
                        ClipboardShortcut::Paste => clipboard
                            .read(ClipboardKind::Standard)
                            .map(|text| {
                                clipboard_paste(
                                    &text,
                                    self.term
                                        .backend
                                        .renderable_content()
                                        .terminal_mode,
                                )
                            })
                            .filter(|input| !input.is_empty())
                            .map(Command::Write),
                    };
                    if let Some(command) = command {
                        shell
                            .publish(Event::BackendCall(self.term.id, command));
                    }
                    return;
                }

                if self.completion {
                    use iced_core::keyboard::key::Named;
                    if let iced::keyboard::Event::KeyPressed { key, modifiers, .. } = keyboard_event {
                        let id = self.term.id;
                        let completion_event = if self.dismiss_shortcut(key, *modifiers) {
                            Some(Event::DismissCompletion(id))
                        } else if modifiers.is_empty() {
                            match key {
                                Key::Named(Named::Tab) => Some(Event::Complete(id)),
                                Key::Named(Named::ArrowUp) => {
                                    Some(Event::NavigateCompletion(id, -1))
                                },
                                Key::Named(Named::ArrowDown) => {
                                    Some(Event::NavigateCompletion(id, 1))
                                },
                                _ => None,
                            }
                        } else {
                            None
                        };
                        if let Some(event) = completion_event {
                            shell.capture_event();
                            shell.publish(event);
                            return;
                        }
                    }
                }

                self.handle_keyboard_event(
                    state,
                    clipboard,
                    keyboard_event,
                    shell,
                )
                .into_iter()
                .collect()
            },
            _ => Vec::new(),
        };

        if !commands.is_empty() {
            shell.capture_event();
        }

        for cmd in commands {
            shell.publish(Event::BackendCall(self.term.id, cmd));
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: iced_core::Layout<'_>,
        cursor: iced_core::mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> iced_core::mouse::Interaction {
        let state = tree.state.downcast_ref::<TerminalViewState>();
        let mut cursor_mode = iced_core::mouse::Interaction::Idle;
        let terminal_mode =
            self.term.backend.renderable_content().terminal_mode;
        if self.is_cursor_in_layout(cursor, layout)
            && !terminal_mode.contains(TermMode::SGR_MOUSE)
        {
            cursor_mode = iced_core::mouse::Interaction::Text;
        }

        if self.is_cursor_hovered_hyperlink(state) {
            cursor_mode = iced_core::mouse::Interaction::Pointer;
        }

        cursor_mode
    }
}

impl<'a> From<TerminalView<'a>> for Element<'a, Event, Theme, iced::Renderer> {
    fn from(widget: TerminalView<'a>) -> Self {
        Self::new(widget)
    }
}

#[derive(Debug, Clone)]
struct TerminalViewState {
    focus: bool,
    is_dragged: bool,
    selection_drag: SelectionDrag,
    event_pointer: Option<Point>,
    last_click: Option<mouse::Click>,
    scroll_pixels: f32,
    keyboard_modifiers: Modifiers,
    size: Size<f32>,
    mouse_position_on_grid: TerminalGridPoint,
    search_open: bool,
    search_query: String,
}

impl TerminalViewState {
    fn event_cursor(&mut self, event: &iced::Event, snapshot: Cursor) -> Cursor {
        use iced::mouse::Event as MouseEvent;
        match event {
            iced::Event::Mouse(MouseEvent::CursorMoved { position }) => {
                self.event_pointer = Some(*position);
            }
            iced::Event::Mouse(MouseEvent::CursorEntered | MouseEvent::CursorLeft)
            | iced::Event::Window(iced::window::Event::Unfocused | iced::window::Event::Closed) => {
                self.event_pointer = None;
                return snapshot;
            }
            iced::Event::Mouse(MouseEvent::ButtonPressed(_) | MouseEvent::ButtonReleased(_)) => {}
            _ => return snapshot,
        }
        match (snapshot, self.event_pointer) {
            // Never pierce a stack's modal/hover obstruction.
            (Cursor::Levitating(_), Some(position)) => Cursor::Levitating(position),
            (Cursor::Available(_), Some(position)) => Cursor::Available(position),
            _ => snapshot,
        }
    }

    fn new() -> Self {
        Self {
            focus: false,
            is_dragged: false,
            selection_drag: SelectionDrag::default(),
            event_pointer: None,
            last_click: None,
            scroll_pixels: 0.0,
            keyboard_modifiers: Modifiers::empty(),
            size: Size::from([0.0, 0.0]),
            mouse_position_on_grid: TerminalGridPoint::default(),
            search_open: false,
            search_query: String::new(),
        }
    }
}

impl Default for TerminalViewState {
    fn default() -> Self {
        Self::new()
    }
}

impl operation::Focusable for TerminalViewState {
    fn is_focused(&self) -> bool {
        self.focus
    }

    fn focus(&mut self) {
        self.focus = true;
    }

    fn unfocus(&mut self) {
        self.focus = false;
        self.selection_drag.clear();
        self.is_dragged = false;
    }
}

#[derive(Default)]
struct BackgroundRect {
    display_offset: f32,
    cell_height: f32,
    is_active: bool,
    color: Color,
    start_x: f32,
    width: f32,
}

impl BackgroundRect {
    fn with_display_offset(mut self, value: f32) -> Self {
        self.display_offset = value;
        self
    }

    fn with_cell_height(mut self, value: f32) -> Self {
        self.cell_height = value;
        self
    }

    fn with_width(mut self, value: f32) -> Self {
        self.width = value;
        self
    }

    fn with_start_x(mut self, value: f32) -> Self {
        self.start_x = value;
        self
    }

    fn with_color(mut self, value: Color) -> Self {
        self.color = value;
        self
    }

    fn activate(mut self) -> Self {
        self.is_active = true;
        self
    }

    fn build(&self, line: i32) -> Path {
        let flush_y = (line as f32 + self.display_offset) * self.cell_height;
        Path::rectangle(
            Point::new(self.start_x, flush_y),
            Size::new(self.width, self.cell_height),
        )
    }

    fn can_flush(&self) -> bool {
        self.is_active && self.width > 0.0
    }

    fn can_extend(&self, bg: Color, x: f32) -> bool {
        self.is_active
            && bg == self.color
            && (self.start_x + self.width - x).abs() < f32::EPSILON
    }

    fn extend(&mut self, value: f32) {
        self.width += value;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_events_replay_cursor_positions_instead_of_using_batch_endpoint() {
        let mut state = TerminalViewState::new();
        let start = Point::new(54.0, 109.0);
        let end = Point::new(361.0, 126.0);
        let latest = Cursor::Available(end);
        let event = |event| iced::Event::Mouse(event);
        assert_eq!(
            state.event_cursor(&event(mouse::Event::CursorMoved { position: start }), latest),
            Cursor::Available(start)
        );
        assert_eq!(
            state.event_cursor(&event(mouse::Event::ButtonPressed(mouse::Button::Left)), latest),
            Cursor::Available(start)
        );
        assert_eq!(
            state.event_cursor(&event(mouse::Event::CursorMoved { position: end }), latest),
            latest
        );
        assert_eq!(
            state.event_cursor(&event(mouse::Event::ButtonReleased(mouse::Button::Left)), latest),
            latest
        );
        // Do not pierce a modal overlay, even with an older tracked position.
        assert_eq!(
            state.event_cursor(&event(mouse::Event::ButtonPressed(mouse::Button::Left)), Cursor::Levitating(start)),
            Cursor::Levitating(end)
        );
        state.event_cursor(&event(mouse::Event::CursorLeft), Cursor::Unavailable);
        assert_eq!(
            state.event_cursor(&event(mouse::Event::ButtonPressed(mouse::Button::Left)), Cursor::Available(start)),
            Cursor::Available(start)
        );
    }

    #[test]
    fn stock_cmd_drive_prefix_can_wrap_without_changing_path_text_or_logs() {
        let mut grid = alacritty_terminal::Grid::<cell::Cell>::new(2, 5, 0);
        let drive = TerminalGridPoint::new(Line(0), Column(4));
        let colon = TerminalGridPoint::new(Line(1), Column(0));
        let remainder = TerminalGridPoint::new(Line(1), Column(1));
        let terminator = TerminalGridPoint::new(Line(1), Column(2));
        let tag = ansi::Color::Spec(ansi::Rgb { r: 19, g: 113, b: 211 });
        for (point, value) in [(drive, 'D'), (colon, ':'), (remainder, '\\')] {
            grid[point].c = value;
            grid[point].fg = tag;
        }
        grid[drive].flags.insert(cell::Flags::WRAPLINE);
        grid[terminator].c = '>';
        assert_eq!(stock_cmd_fg(&grid, drive, true), ansi::Color::Named(NamedColor::Green));
        assert_eq!(stock_cmd_fg(&grid, colon, true), ansi::Color::Named(NamedColor::Green));
        assert_eq!(stock_cmd_fg(&grid, remainder, true), ansi::Color::Named(NamedColor::Blue));
        assert_eq!(stock_cmd_fg(&grid, terminator, true), ansi::Color::Named(NamedColor::Foreground));
        assert_eq!(stock_cmd_fg(&grid, drive, false), tag);
        assert_eq!(grid[drive].c, 'D');
        assert_eq!(grid[colon].c, ':');
        assert_eq!(grid[remainder].c, '\\');
    }

    #[test]
    fn highlighting_only_decorates_normal_output_cells() {
        use alacritty_terminal::{grid::Grid, index::{Column, Line}};
        use std::sync::Arc;
        let mut content = RenderableContent {
            grid: Grid::new(4, 16, 0),
            ..RenderableContent::default()
        };
        for (line, value) in ["FAIL output", "FAIL wrapped", "FAIL input", "FAIL secret"].into_iter().enumerate() {
            for (column, c) in value.chars().enumerate() {
                let cell = &mut content.grid[TerminalGridPoint::new(Line(line as i32), Column(column))];
                cell.c = c;
                if line == 3 {
                    cell.flags.insert(cell::Flags::HIDDEN);
                }
            }
        }
        content.grid[TerminalGridPoint::new(Line(1), Column(15))].flags.insert(cell::Flags::WRAPLINE);
        content.grid.cursor.point = TerminalGridPoint::new(Line(2), Column(11));
        let matcher: crate::Highlighter = Arc::new(|line| {
            line.match_indices("FAIL").map(|(offset, word)| crate::HighlightMatch {
                range: offset..offset + word.len(),
                style: crate::Highlight { bold: true, ..crate::Highlight::default() },
            }).collect()
        });
        let result = output_highlights(&content, &matcher);
        assert_eq!(result.len(), 4);
        assert!(result.contains_key(&(0, 0)));
        content.terminal_mode = TermMode::ALT_SCREEN;
        assert!(output_highlights(&content, &matcher).is_empty());
    }

    #[test]
    fn drag_edges_accelerate_without_catching_up_and_cancel_cleanly() {
        let start = Instant::now();
        for edge in [1, -1] {
            let mut drag = SelectionDrag::default();
            drag.update_edge(edge, start);
            assert_eq!(drag.scroll_due(start), 0);
            assert_eq!(drag.scroll_due(start + EDGE_TICK), edge);
            assert_eq!(
                drag.scroll_due(start + Duration::from_millis(600)),
                edge * 2
            );
            let late = start + Duration::from_secs(10);
            assert_eq!(drag.scroll_due(late), edge * 3);
            assert_eq!(drag.scroll_due(late), 0);
            drag.clear();
            assert_eq!(drag.scroll_due(late + EDGE_TICK), 0);
            assert!(drag.next_scroll.is_none());
        }
    }

    #[test]
    fn drag_clamps_both_edges_and_release_never_scrolls() {
        let bounds = Rectangle {
            x: 10.0,
            y: 20.0,
            width: 100.0,
            height: 200.0,
        };
        let now = Instant::now();
        let mut drag = SelectionDrag::default();
        drag.position = Some(Point::new(15.0, -100.0));
        drag.update_edge(1, now);
        let late = now + Duration::from_secs(3);
        assert!(matches!(
            drag.command(bounds, late, false),
            Some(Command::SelectDrag(0, (5.0, 0.0)))
        ));
        assert!(matches!(
            drag.command(bounds, late, true),
            Some(Command::SelectDrag(3, (5.0, 0.0)))
        ));
        drag.position = Some(Point::new(15.0, 500.0));
        drag.update_edge(-1, late);
        assert!(
            matches!(drag.command(bounds, late + EDGE_TICK, true), Some(Command::SelectDrag(-1, (5.0, y))) if y > 199.0 && y < 200.0)
        );
        drag.clear();
        assert!(drag.command(bounds, late, true).is_none());
    }

    #[test]
    fn clipboard_shortcuts_match_platform_without_stealing_macos_control() {
        use ClipboardShortcut::*;
        assert_eq!(
            clipboard_shortcut("C", Modifiers::CTRL, false),
            Some(CopyOrInterrupt)
        );
        assert_eq!(
            clipboard_shortcut("v", Modifiers::CTRL, false),
            Some(Paste)
        );
        assert_eq!(
            clipboard_shortcut("c", Modifiers::CTRL | Modifiers::SHIFT, false),
            Some(Copy)
        );
        assert_eq!(clipboard_shortcut("c", Modifiers::LOGO, true), Some(Copy));
        assert_eq!(clipboard_shortcut("v", Modifiers::LOGO, true), Some(Paste));
        assert_eq!(clipboard_shortcut("c", Modifiers::CTRL, true), None);
        assert_eq!(clipboard_shortcut("v", Modifiers::CTRL, true), None);
        assert_eq!(
            clipboard_shortcut("v", Modifiers::CTRL | Modifiers::ALT, false),
            None
        );
    }

    #[test]
    fn managed_chords_replace_defaults_and_keep_real_interrupt() {
        let shortcuts = TerminalShortcuts {
            copy: KeyChord { key: ShortcutKey::Letter(b'C'), modifiers: Modifiers::CTRL },
            paste: KeyChord { key: ShortcutKey::Letter(b'P'), modifiers: Modifiers::CTRL | Modifiers::SHIFT },
            dismiss: KeyChord { key: ShortcutKey::Named(iced_core::keyboard::key::Named::Escape), modifiers: Modifiers::ALT },
        };
        assert_eq!(shortcuts.clipboard(&Key::Character("p".into()), Modifiers::CTRL | Modifiers::SHIFT, false), Some(ClipboardShortcut::Paste));
        assert_eq!(shortcuts.clipboard(&Key::Character("v".into()), Modifiers::CTRL, false), None);
        assert_eq!(shortcuts.clipboard(&Key::Character("c".into()), Modifiers::CTRL, true), Some(ClipboardShortcut::CopyOrInterrupt));
        assert_eq!(shortcuts.clipboard(&Key::Character("c".into()), Modifiers::CTRL | Modifiers::SHIFT, false), Some(ClipboardShortcut::Copy));
    }

    #[test]
    fn clipboard_paste_uses_bracketed_mode_and_removes_control_codes() {
        assert_eq!(clipboard_paste("a\r\nb\x03", TermMode::empty()), b"a\rb");
        assert_eq!(
            clipboard_paste("a\x1b[201~\nb", TermMode::BRACKETED_PASTE),
            b"\x1b[200~a[201~\nb\x1b[201~"
        );
        assert!(clipboard_paste("\x1b", TermMode::BRACKETED_PASTE).is_empty());
    }

    mod handle_left_button_pressed_tests {
        use super::*;
        use alacritty_terminal::index::{Column, Line};

        #[test]
        fn handles_mouse_mode_with_left_click() {
            let mut state = TerminalViewState::new();
            let terminal_mode = TermMode::MOUSE_MODE;
            let layout_position = Point { x: 5.0, y: 5.0 };
            let cursor_position = Point { x: 100.0, y: 150.0 };
            let mut commands = Vec::new();
            let _modifiers = Modifiers::empty();

            TerminalView::handle_left_button_pressed(
                &mut state,
                &terminal_mode,
                cursor_position,
                layout_position,
                &mut commands,
            );

            assert_eq!(commands.len(), 1);
            assert!(matches!(
                commands[0],
                Command::MouseReport(
                    MouseButton::LeftButton,
                    _modifiers,
                    TerminalGridPoint {
                        line: Line(0),
                        column: Column(0),
                    },
                    true,
                )
            ));
            assert!(state.is_dragged);
        }

        #[test]
        fn starts_simple_selection_with_left_click() {
            let terminal_mode = TermMode::SGR_MOUSE;
            let cursor_position = Point { x: 200.0, y: 150.0 };
            let layout_position = Point { x: 50.0, y: 50.0 };

            let cases = vec![
                SelectionType::Simple,
                SelectionType::Semantic,
                SelectionType::Lines,
            ];

            for _selection_type in cases {
                let mut state = TerminalViewState::new();
                state.keyboard_modifiers = Modifiers::SHIFT;
                let mut commands = Vec::new();

                TerminalView::handle_left_button_pressed(
                    &mut state,
                    &terminal_mode,
                    cursor_position,
                    layout_position,
                    &mut commands,
                );

                assert_eq!(commands.len(), 1);
                assert!(matches!(
                    commands[0],
                    Command::SelectStart(_selection_type, (150.0, 100.0))
                ),);
                assert!(state.is_dragged);
            }
        }
    }

    mod handle_cursor_moved_tests {
        use alacritty_terminal::index::{Column, Line};

        use super::*;

        #[test]
        fn updates_mouse_position_on_grid() {
            let mut state = TerminalViewState::new();
            let terminal_content = RenderableContent::default();
            let mut commands = Vec::new();
            let cases = vec![
                (
                    Point { x: 0.0, y: 0.0 },
                    Point { x: 1.0, y: 1.0 },
                    TerminalGridPoint {
                        line: Line(1),
                        column: Column(1),
                    },
                ),
                (
                    Point { x: 0.0, y: 0.0 },
                    Point { x: 2.0, y: 2.0 },
                    TerminalGridPoint {
                        line: Line(2),
                        column: Column(2),
                    },
                ),
                (
                    Point { x: 0.0, y: 0.0 },
                    Point { x: 30.0, y: 2.0 },
                    TerminalGridPoint {
                        line: Line(2),
                        column: Column(30),
                    },
                ),
                (
                    Point { x: 10.0, y: 0.0 },
                    Point { x: 30.0, y: 2.0 },
                    TerminalGridPoint {
                        line: Line(2),
                        column: Column(20),
                    },
                ),
                (
                    Point { x: 10.0, y: 10.0 },
                    Point { x: 30.0, y: 2.0 },
                    TerminalGridPoint {
                        line: Line(0),
                        column: Column(20),
                    },
                ),
            ];

            for (layout_position, cursor_position, expected) in cases {
                TerminalView::handle_cursor_moved(
                    &mut state,
                    &terminal_content,
                    &cursor_position,
                    layout_position,
                    &mut commands,
                );

                assert_eq!(state.mouse_position_on_grid, expected);
            }
        }

        #[test]
        fn generates_drag_update_command_when_dragged() {
            let mut state = TerminalViewState::new();
            state.is_dragged = true; // Simulate an ongoing drag operation
            let terminal_content = RenderableContent::default();
            let layout_position = Point { x: 5.0, y: 5.0 };
            let cursor_position = Point { x: 100.0, y: 150.0 };
            let mut commands = Vec::new();

            TerminalView::handle_cursor_moved(
                &mut state,
                &terminal_content,
                &cursor_position,
                layout_position,
                &mut commands,
            );

            assert_eq!(commands.len(), 1);
            assert!(matches!(
                commands[0],
                Command::SelectUpdate((95.0, 145.0))
            ));
        }

        #[test]
        fn generates_drag_update_command_when_dragged_in_mouse_motion_mode() {
            let mut state = TerminalViewState::new();
            state.is_dragged = true; // Simulate an ongoing drag operation
            let mut terminal_content = RenderableContent::default();
            terminal_content.terminal_mode = TermMode::MOUSE_MOTION;
            let layout_position = Point { x: 5.0, y: 5.0 };
            let cursor_position = Point { x: 100.0, y: 150.0 };
            let mut commands = Vec::new();
            let _modifiers = Modifiers::empty();

            TerminalView::handle_cursor_moved(
                &mut state,
                &terminal_content,
                &cursor_position,
                layout_position,
                &mut commands,
            );

            assert_eq!(commands.len(), 1);
            assert!(matches!(
                commands[0],
                Command::MouseReport(
                    MouseButton::LeftMove,
                    _modifiers,
                    TerminalGridPoint {
                        line: Line(49),
                        column: Column(79),
                    },
                    true,
                )
            ));
        }

        #[test]
        fn generates_drag_update_command_when_dragged_in_srg_mode_with_key_mods(
        ) {
            let mut state = TerminalViewState::new();
            state.keyboard_modifiers = Modifiers::SHIFT;
            state.is_dragged = true; // Simulate an ongoing drag operation
            let mut terminal_content = RenderableContent::default();
            terminal_content.terminal_mode = TermMode::SGR_MOUSE;
            let layout_position = Point { x: 5.0, y: 5.0 };
            let cursor_position = Point { x: 100.0, y: 150.0 };
            let mut commands = Vec::new();

            TerminalView::handle_cursor_moved(
                &mut state,
                &terminal_content,
                &cursor_position,
                layout_position,
                &mut commands,
            );

            assert_eq!(commands.len(), 1);
            assert!(matches!(
                commands[0],
                Command::SelectUpdate((95.0, 145.0))
            ));
        }

        #[test]
        fn generates_drag_update_and_link_open() {
            let mut state = TerminalViewState::new();
            state.keyboard_modifiers = Modifiers::COMMAND;
            state.is_dragged = true; // Simulate an ongoing drag operation
            let mut terminal_content = RenderableContent::default();
            terminal_content.terminal_mode = TermMode::SGR_MOUSE;
            let layout_position = Point { x: 5.0, y: 5.0 };
            let cursor_position = Point { x: 100.0, y: 150.0 };
            let mut commands = Vec::new();

            TerminalView::handle_cursor_moved(
                &mut state,
                &terminal_content,
                &cursor_position,
                layout_position,
                &mut commands,
            );

            assert_eq!(commands.len(), 2);
            assert!(matches!(
                commands[0],
                Command::SelectUpdate((95.0, 145.0))
            ));
            assert!(matches!(
                commands[1],
                Command::ProcessLink(
                    LinkAction::Hover,
                    TerminalGridPoint {
                        line: Line(49),
                        column: Column(79),
                    },
                )
            ));
        }
    }

    mod handle_button_released_tests {
        use super::*;
        use alacritty_terminal::index::{Column, Line};

        #[test]
        fn mouse_mode_activated() {
            let mut state = TerminalViewState::new();
            let terminal_mode = TermMode::MOUSE_MODE;
            let bindings = BindingsLayout::new();
            let mut commands = Vec::new();
            let _modifiers = Modifiers::empty();

            TerminalView::handle_button_released(
                &mut state,
                &terminal_mode,
                &bindings,
                &mut commands,
            );

            assert_eq!(commands.len(), 1);
            assert!(matches!(
                commands[0],
                Command::MouseReport(
                    MouseButton::LeftButton,
                    _modifiers,
                    TerminalGridPoint {
                        line: Line(0),
                        column: Column(0)
                    },
                    false
                )
            ));
        }

        #[test]
        fn link_open_on_button_release() {
            let mut state = TerminalViewState::new();
            state.keyboard_modifiers = Modifiers::COMMAND;
            let terminal_mode = TermMode::MOUSE_MODE;
            let bindings = BindingsLayout::new();
            let mut commands = Vec::new();
            let _modifiers = Modifiers::empty();

            TerminalView::handle_button_released(
                &mut state,
                &terminal_mode,
                &bindings,
                &mut commands,
            );

            assert_eq!(commands.len(), 2);
            assert!(matches!(
                commands[0],
                Command::MouseReport(
                    MouseButton::LeftButton,
                    _modifiers,
                    TerminalGridPoint {
                        line: Line(0),
                        column: Column(0)
                    },
                    false
                )
            ));
            assert!(matches!(
                commands[1],
                Command::ProcessLink(
                    LinkAction::Open,
                    TerminalGridPoint {
                        line: Line(0),
                        column: Column(0)
                    }
                ),
            ));
        }

        #[test]
        fn link_open_on_button_release_in_non_mouse_mode() {
            let mut state = TerminalViewState::new();
            state.keyboard_modifiers = Modifiers::COMMAND;
            state.mouse_position_on_grid = TerminalGridPoint {
                line: Line(4),
                column: Column(10),
            };
            let terminal_mode = TermMode::empty(); // Assume SGR_MOUSE mode doesn't affect link opening
            let bindings = BindingsLayout::new();
            let mut commands = Vec::new();

            TerminalView::handle_button_released(
                &mut state,
                &terminal_mode,
                &bindings,
                &mut commands,
            );

            assert_eq!(commands.len(), 1);
            assert!(matches!(
                commands[0],
                Command::ProcessLink(
                    LinkAction::Open,
                    TerminalGridPoint {
                        line: Line(4),
                        column: Column(10)
                    }
                ),
            ));
        }
    }

    mod handle_wheel_scrolled_tests {
        use super::*;
        use crate::font::TermFont;
        use crate::settings::FontSettings;

        #[test]
        fn scroll_with_lines_downward() {
            let mut state = TerminalViewState::new();
            let font = TermFont::new(FontSettings::default());
            let mut commands = Vec::new();

            TerminalView::handle_wheel_scrolled(
                &mut state,
                ScrollDelta::Lines { y: 3.0, x: 0.0 }, // Scroll down 3 lines
                &font.measure,
                &mut commands,
            );

            assert_eq!(commands.len(), 1);
            assert!(matches!(commands[0], Command::Scroll(3)));
        }

        #[test]
        fn scroll_with_lines_upward() {
            let mut state = TerminalViewState::new();
            let font = TermFont::new(FontSettings::default());
            let mut commands = Vec::new();

            TerminalView::handle_wheel_scrolled(
                &mut state,
                ScrollDelta::Lines { y: -2.0, x: 0.0 },
                &font.measure,
                &mut commands,
            );

            assert_eq!(commands.len(), 1);
            assert!(matches!(commands[0], Command::Scroll(-2)));
        }

        #[test]
        fn scroll_with_pixels_accumulating_downward() {
            let mut state = TerminalViewState::new();
            let cell = Size::new(9.0, 19.0);
            let mut commands = Vec::new();

            TerminalView::handle_wheel_scrolled(
                &mut state,
                ScrollDelta::Pixels { y: 45.0, x: 0.0 },
                &cell,
                &mut commands,
            );

            assert_eq!(commands.len(), 1);
            assert!(matches!(commands[0], Command::Scroll(-2)));
            assert_eq!(state.scroll_pixels, -7.0);
        }

        #[test]
        fn scroll_with_pixels_accumulating_upward() {
            let mut state = TerminalViewState::new();
            let cell = Size::new(9.0, 19.0);
            let mut commands = Vec::new();

            TerminalView::handle_wheel_scrolled(
                &mut state,
                ScrollDelta::Pixels { y: -60.0, x: 0.0 },
                &cell,
                &mut commands,
            );

            assert_eq!(commands.len(), 1);
            assert!(matches!(commands[0], Command::Scroll(3)));
            assert_eq!(state.scroll_pixels, 3.0);
        }
    }
}
