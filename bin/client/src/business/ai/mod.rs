//! AI 助手原型：本地内存中的对话和选项，不调用模型、终端或工具。
mod view;

use iced::{
    Element, Task,
    widget::{operation, text_editor},
};

const SEARCH_ID: &str = "ai-assistant-search";
const PROMPT_ID: &str = "ai-assistant-prompt";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Ops,
    General,
    Agent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    None,
    LocalPreview,
}

impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::None => "oShell 工作区 · 选择终端",
            Self::LocalPreview => "本地终端（演示）",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Model {
    Default,
    Custom,
}

impl std::fmt::Display for Model {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Default => "oShell 默认 AI",
            Self::Custom => "自定义模型（演示）",
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    Resize(f32),
    SwitchMode(Mode),
    Search(String),
    New,
    Select(usize),
    ToggleHistory,
    OpenHistory,
    Options,
    RequestClearHistory,
    ConfirmClearHistory,
    Dismiss,
    UsePrompt(&'static str),
    Edit(text_editor::Action),
    Clear,
    Submit,
    SetTarget(Target),
    SetModel(Model),
    SetTools(bool),
}

struct Chat {
    mode: Mode,
    prompts: Vec<String>,
}

impl Chat {
    fn title(&self) -> &str {
        self.prompts
            .first()
            .and_then(|first| first.lines().next())
            .unwrap_or("新对话")
    }
}

#[derive(Default)]
enum Pane {
    #[default]
    None,
    Options,
    ConfirmClearHistory,
}

pub(crate) struct Assistant {
    mode: Mode,
    chats: Vec<Chat>,
    active: Option<usize>,
    query: String,
    draft: text_editor::Content,
    target: Target,
    model: Model,
    tools: bool,
    history: bool,
    pane: Pane,
    width: f32,
}

impl Default for Assistant {
    fn default() -> Self {
        Self {
            mode: Mode::Agent,
            chats: Vec::new(),
            active: None,
            query: String::new(),
            draft: text_editor::Content::new(),
            target: Target::None,
            model: Model::Default,
            tools: true,
            history: true,
            pane: Pane::None,
            width: 1200.0,
        }
    }
}

impl Assistant {
    pub(crate) fn focus_search(&self) -> Task<Message> {
        if self.history {
            operation::focus(SEARCH_ID)
        } else {
            Task::done(Message::OpenHistory)
        }
    }

    pub(crate) fn dismiss(&mut self) {
        self.pane = Pane::None;
    }

    pub(crate) fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Resize(w) => self.width = w,
            Message::SwitchMode(mode) => {
                self.mode = mode;
                if let Some(index) = self.active {
                    self.chats[index].mode = mode;
                }
            }
            Message::Search(query) => self.query = query,
            Message::New => {
                self.active = None;
                self.query.clear();
                self.draft = text_editor::Content::new();
                self.dismiss();
                return operation::focus(PROMPT_ID);
            }
            Message::Select(index) => {
                if let Some(chat) = self.chats.get(index) {
                    self.mode = chat.mode;
                    self.active = Some(index);
                    self.draft = text_editor::Content::new();
                    self.dismiss();
                }
            }
            Message::ToggleHistory => {
                self.history = !self.history;
                if self.history {
                    return self.focus_search();
                }
            }
            Message::OpenHistory => {
                self.history = true;
                return self.focus_search();
            }
            Message::Options => {
                self.pane = if matches!(self.pane, Pane::Options) {
                    Pane::None
                } else {
                    Pane::Options
                };
            }
            Message::RequestClearHistory if !self.chats.is_empty() => {
                self.pane = Pane::ConfirmClearHistory;
            }
            Message::ConfirmClearHistory if matches!(self.pane, Pane::ConfirmClearHistory) => {
                self.chats.clear();
                return self.update(Message::New);
            }
            Message::RequestClearHistory | Message::ConfirmClearHistory => {}
            Message::Dismiss => self.dismiss(),
            Message::UsePrompt(prompt) => {
                self.draft = text_editor::Content::with_text(prompt);
                return operation::focus(PROMPT_ID);
            }
            Message::Edit(action) => self.draft.perform(action),
            Message::Clear => {
                self.draft = text_editor::Content::new();
                return operation::focus(PROMPT_ID);
            }
            Message::Submit => {
                let input = self.draft.text();
                let prompt = input.trim();
                if !prompt.is_empty() {
                    if let Some(index) = self.active {
                        self.chats[index].prompts.push(prompt.into());
                    } else {
                        self.active = Some(self.chats.len());
                        self.chats.push(Chat {
                            mode: self.mode,
                            prompts: vec![prompt.into()],
                        });
                    }
                    self.query.clear();
                    self.draft = text_editor::Content::new();
                    return scrollable_end();
                }
            }
            Message::SetTarget(target) => self.target = target,
            Message::SetModel(model) => self.model = model,
            Message::SetTools(enabled) => self.tools = enabled,
        }
        Task::none()
    }

    fn matching_chats(&self) -> impl DoubleEndedIterator<Item = (usize, &Chat)> {
        let query = self.query.trim().to_lowercase();
        self.chats.iter().enumerate().filter(move |(_, chat)| {
            query.is_empty()
                || chat
                    .prompts
                    .iter()
                    .any(|prompt| prompt.to_lowercase().contains(&query))
        })
    }

    pub(crate) fn view(&self) -> Element<'_, Message> {
        view::render(self)
    }
}

fn scrollable_end() -> Task<Message> {
    operation::snap_to(
        "ai-preview-thread",
        iced::widget::scrollable::RelativeOffset::END,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn send(ai: &mut Assistant, message: Message) {
        drop(ai.update(message));
    }

    #[test]
    fn suggested_prompt_creates_searchable_local_chat_on_submit() {
        let mut ai = Assistant::default();
        assert_eq!(ai.mode, Mode::Agent);
        send(&mut ai, Message::UsePrompt("解释这个错误"));
        assert!(ai.chats.is_empty());
        send(&mut ai, Message::Submit);
        assert_eq!(ai.active, Some(0));
        assert_eq!(ai.chats[0].prompts, ["解释这个错误"]);
        send(&mut ai, Message::New);
        send(&mut ai, Message::Search("错误".into()));
        assert_eq!(ai.matching_chats().count(), 1);
        send(&mut ai, Message::Select(0));
        assert_eq!(ai.active, Some(0));
    }

    #[test]
    fn clear_requires_confirmation_and_draft_clear_keeps_history() {
        let mut ai = Assistant::default();
        send(&mut ai, Message::UsePrompt("测试"));
        send(&mut ai, Message::Submit);
        send(&mut ai, Message::UsePrompt("草稿"));
        send(&mut ai, Message::Clear);
        assert_eq!(ai.chats.len(), 1);
        assert!(ai.draft.text().trim().is_empty());
        send(&mut ai, Message::RequestClearHistory);
        ai.dismiss();
        send(&mut ai, Message::ConfirmClearHistory);
        assert_eq!(ai.chats.len(), 1);
        send(&mut ai, Message::RequestClearHistory);
        send(&mut ai, Message::ConfirmClearHistory);
        assert!(ai.chats.is_empty());
    }

    #[test]
    fn options_change_preview_only() {
        let mut ai = Assistant::default();
        send(&mut ai, Message::SetTarget(Target::LocalPreview));
        send(&mut ai, Message::SetModel(Model::Custom));
        send(&mut ai, Message::SetTools(false));
        send(&mut ai, Message::Submit);
        assert_eq!(ai.target, Target::LocalPreview);
        assert_eq!(ai.model, Model::Custom);
        assert!(!ai.tools);
        assert!(ai.chats.is_empty());
    }
}
