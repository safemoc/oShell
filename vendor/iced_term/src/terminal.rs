use crate::AlacrittyEvent;
use crate::actions::Action;
use crate::backend;
use crate::bindings::{Binding, BindingAction, BindingsLayout, InputKind};
use crate::font::TermFont;
use crate::settings::{FontSettings, Settings, ThemeSettings};
use crate::theme::{ColorPalette, Theme};
use iced::Subscription;
use iced::futures::stream::BoxStream;
use iced::futures::{SinkExt, StreamExt};
use iced::widget::canvas::Cache;
use std::hash::{Hash, Hasher};
use std::io::Result;
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio::sync::mpsc::{self, Receiver};

#[derive(Debug, Clone)]
pub enum Event {
    BackendCall(u64, backend::Command),
    PaneFocused(u64),
    Complete(u64),
    NavigateCompletion(u64, i8),
    DismissCompletion(u64),
    OpenContextMenu(u64, iced::Point, iced::Size),
    CloseContextMenu(u64),
    RequestClipboardPaste(u64),
}

#[derive(Debug, Clone)]
pub enum Command {
    ChangeTheme(Box<ColorPalette>),
    ChangeFont(FontSettings),
    AddBindings(Vec<(Binding<InputKind>, BindingAction)>),
    ProxyToBackend(backend::Command),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Highlight {
    pub foreground: Option<iced::Color>,
    pub background: Option<iced::Color>,
    pub bold: bool,
    pub underline: bool,
}

pub struct HighlightMatch {
    pub range: std::ops::Range<usize>,
    pub style: Highlight,
}

pub type Highlighter = Arc<dyn Fn(&str) -> Vec<HighlightMatch> + Send + Sync>;

/// Rare truecolor tag for the stock Windows CMD prompt. Only sessions opened
/// by the application as that stock prompt interpret it semantically.
pub const STOCK_CMD_PATH_SGR: &str = "$E[38;2;19;113;211m";

pub struct Terminal {
    pub id: u64,
    pub(crate) stock_cmd_prompt: bool,
    pub(crate) highlights: Option<Highlighter>,
    widget_id: iced::widget::Id,
    pub(crate) font: TermFont,
    pub(crate) theme: Theme,
    pub(crate) cache: Cache,
    pub(crate) bindings: BindingsLayout,
    pub(crate) backend: backend::Backend,
    backend_event_rx: Arc<Mutex<Receiver<AlacrittyEvent>>>,
}

impl Terminal {
    pub fn new(id: u64, settings: Settings) -> Result<Self> {
        let (backend_event_tx, backend_event_rx) = mpsc::channel(100);
        let theme = Theme::new(settings.theme);
        let font = TermFont::new(settings.font);

        Ok(Self {
            highlights: None,
            stock_cmd_prompt: false,
            id,
            widget_id: iced::widget::Id::unique(),
            font,
            theme,
            bindings: BindingsLayout::default(),
            cache: Cache::default(),
            backend: backend::Backend::new(
                id,
                backend_event_tx,
                settings.backend,
            )?,
            backend_event_rx: Arc::new(Mutex::new(backend_event_rx)),
        })
    }

    /// Cursor anchor only when the visible text really ends in the expected prefix.
    pub fn completion_anchor(
        &self,
        prefix: &str,
    ) -> Option<(iced::Point, iced::Size, f32)> {
        self.completion_anchor_for_prompt(prefix, true)
    }

    /// Native Windows shells do not necessarily enable bracketed paste.
    /// Callers must have verified that the current prompt belongs to the session.
    pub fn completion_anchor_for_prompt(
        &self,
        prefix: &str,
        require_bracketed_paste: bool,
    ) -> Option<(iced::Point, iced::Size, f32)> {
        let content = self.backend.renderable_content();
        let mode = content.terminal_mode;
        if content.grid.display_offset() != 0
            || mode.contains(crate::TermMode::ALT_SCREEN)
            || (require_bracketed_paste
                && !mode.contains(crate::TermMode::BRACKETED_PASTE))
        {
            return None;
        }
        let point = content.grid.cursor.point;
        let start = point.column.0.checked_sub(prefix.len())?;
        if !prefix.bytes().enumerate().all(|(i, byte)| {
            let mut cell = point;
            cell.column.0 = start + i;
            content.grid[cell].c == char::from(byte)
        }) {
            return None;
        }
        Some(content.terminal_size.anchor(point))
    }

    pub fn has_selection(&self) -> bool {
        self.backend.renderable_content().selectable_range.is_some()
    }

    pub fn selected_text(&self) -> String {
        self.backend.selectable_content()
    }

    pub fn clear_selection(&mut self) {
        self.backend.clear_selection();
        self.redraw();
    }

    pub fn clipboard_input(&self, text: &str) -> Vec<u8> {
        crate::view::clipboard_paste(
            text,
            self.backend.renderable_content().terminal_mode,
        )
    }

    pub fn widget_id(&self) -> &iced::widget::Id {
        &self.widget_id
    }

    pub fn subscription(&self) -> Subscription<Event> {
        let data = TerminalSubscriptionData {
            id: self.id,
            event_receiver: self.backend_event_rx.clone(),
        };

        Subscription::run_with(data, terminal_subscription_stream)
    }

    pub fn handle(&mut self, cmd: Command) -> Action {
        let mut action = Action::default();

        match cmd {
            Command::ChangeTheme(color_pallete) => {
                self.theme = Theme::new(ThemeSettings::new(color_pallete));
            },
            Command::ChangeFont(font_settings) => {
                self.font = TermFont::new(font_settings);
            },
            Command::AddBindings(bindings) => {
                self.bindings.add_bindings(bindings);
            },
            Command::ProxyToBackend(cmd) => {
                let selection_only = matches!(
                    cmd,
                    backend::Command::SelectStart(..)
                        | backend::Command::SelectUpdate(..)
                        | backend::Command::SelectDrag(..)
                );
                action = self.backend.handle(cmd);
                if selection_only {
                    self.redraw();
                    return action;
                }
            },
        };

        self.sync_and_redraw();
        action
    }

    fn sync_and_redraw(&mut self) {
        self.sync_font();
        self.backend.sync();
        self.redraw();
    }

    fn sync_font(&mut self) {
        self.font.sync();
        self.backend
            .handle(backend::Command::Resize(None, Some(self.font.measure)));
    }

    pub fn set_stock_cmd_prompt(&mut self, enabled: bool) {
        self.stock_cmd_prompt = enabled;
        self.redraw();
    }

    pub fn set_highlighter(&mut self, highlighter: Option<Highlighter>) {
        self.highlights = highlighter;
        self.redraw();
    }

    fn redraw(&mut self) {
        self.cache.clear();
    }
}

#[derive(Clone)]
struct TerminalSubscriptionData {
    id: u64,
    event_receiver: Arc<Mutex<Receiver<AlacrittyEvent>>>,
}

impl Hash for TerminalSubscriptionData {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

fn terminal_subscription_stream(
    data: &TerminalSubscriptionData,
) -> BoxStream<'static, Event> {
    let id = data.id;
    let event_receiver = data.event_receiver.clone();
    iced::stream::channel(1000, async move |mut output| {
        let mut shutdown = false;
        loop {
            let mut event_receiver = event_receiver.lock().await;
            match event_receiver.recv().await {
                Some(event) => {
                    if let AlacrittyEvent::Exit = event {
                        shutdown = true
                    };

                    output
                        .send(Event::BackendCall(id, backend::Command::ProcessAlacrittyEvent(event)))
                        .await
                        .unwrap_or_else(|_| {
                            panic!("iced_term stream {}: sending BackendEventReceived event is failed", id)
                        });
                },
                None => {
                    if !shutdown {
                        panic!("iced_term stream {}: terminal event channel closed unexpected", id);
                    }
                },
            }
        }
    })
    .boxed()
}

#[cfg(all(test, windows))]
mod native_completion_tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn windows_cmd_real_pty_anchors_and_inserts_completion_without_bracketed_paste()
     {
        let mut settings = Settings::default();
        settings.backend.program = "cmd.exe".into();
        settings.backend.args = vec!["/D".into()];
        settings.backend.env.insert(
            "PROMPT".into(),
            "fixture>$E]2;oshell-fixture:completion-ready$E\\".into(),
        );
        let mut terminal =
            Terminal::new(99, settings).expect("open Windows CMD PTY");
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut ready = false;
        while Instant::now() < deadline {
            if let Ok(mut events) = terminal.backend_event_rx.try_lock() {
                while let Ok(event) = events.try_recv() {
                    if matches!(event, AlacrittyEvent::Title(ref title) if title == "oshell-fixture:completion-ready")
                    {
                        ready = true;
                    }
                }
            }
            if ready {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        terminal.handle(Command::ProxyToBackend(
            backend::Command::ProcessAlacrittyEvent(AlacrittyEvent::Wakeup),
        ));
        assert!(
            ready,
            "CMD prompt marker did not reach the PTY's terminal event queue"
        );
        terminal.handle(Command::ProxyToBackend(backend::Command::Write(
            b"di".to_vec(),
        )));
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline
            && terminal.completion_anchor_for_prompt("di", false).is_none()
        {
            std::thread::sleep(Duration::from_millis(10));
            terminal.handle(Command::ProxyToBackend(
                backend::Command::ProcessAlacrittyEvent(AlacrittyEvent::Wakeup),
            ));
        }
        assert!(
            terminal.completion_anchor("di").is_none(),
            "CMD should not require or advertise bracketed paste"
        );
        assert!(
            terminal.completion_anchor_for_prompt("di", false).is_some(),
            "visible typed prefix must match"
        );
        assert!(
            terminal
                .completion_anchor_for_prompt("wrong", false)
                .is_none()
        );
        let suffix = terminal.clipboard_input("r ");
        assert_eq!(suffix, b"r ");
        terminal
            .handle(Command::ProxyToBackend(backend::Command::Write(suffix)));
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline
            && terminal
                .completion_anchor_for_prompt("dir ", false)
                .is_none()
        {
            std::thread::sleep(Duration::from_millis(10));
            terminal.handle(Command::ProxyToBackend(
                backend::Command::ProcessAlacrittyEvent(AlacrittyEvent::Wakeup),
            ));
        }
        assert!(
            terminal
                .completion_anchor_for_prompt("dir ", false)
                .is_some(),
            "completed text must be echoed without escape codes"
        );
        // Do not submit the typed command. Dropping the terminal closes the isolated PTY.
    }
}
