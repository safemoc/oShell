//! 本地 AI 对话：显式提交文本到 Anthropic，不授予任何 oShell 工具权限。
mod anthropic;
mod view;

use crate::system::credentials::Secret;
use anthropic::{DEFAULT_MODEL, Turn};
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

impl Mode {
    fn instruction(self) -> &'static str {
        match self {
            Self::Ops => {
                "你是 oShell 的技术助手。用简明中文解释排查步骤和风险；没有用户主机、文件、工具或终端访问权，不能声称已执行命令。"
            }
            Self::General => {
                "你是 oShell 的对话助手。请清楚、简洁地回答。你不能读取本地数据、执行命令或操作终端。"
            }
            Self::Agent => {
                "你是 oShell 的技术计划助手。帮用户把任务拆成步骤；只提供文字建议，没有工具、主机或终端访问权，不要声称已执行操作。"
            }
        }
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
    Retry,
    EditKey(Secret),
    SaveKey,
    RemoveKey,
    KeyUpdated(Result<bool, &'static str>),
    EditModel(String),
    ApplyModel,
    Reply(Result<String, &'static str>),
}

struct Chat {
    mode: Mode,
    turns: Vec<Turn>,
    failed: Option<(String, &'static str)>,
}

impl Chat {
    fn title(&self) -> &str {
        self.turns
            .first()
            .map(|turn| turn.content.as_str())
            .or(self.failed.as_ref().map(|(prompt, _)| prompt.as_str()))
            .and_then(|first| first.lines().next())
            .unwrap_or("新对话")
    }
}

struct Pending {
    index: usize,
    prompt: String,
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
    model: String,
    model_draft: String,
    key_draft: Secret,
    key_exists: Option<bool>,
    key_busy: bool,
    settings_notice: Option<&'static str>,
    request_notice: Option<&'static str>,
    pending: Option<Pending>,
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
            model: DEFAULT_MODEL.into(),
            model_draft: DEFAULT_MODEL.into(),
            key_draft: Secret::default(),
            key_exists: None,
            key_busy: false,
            settings_notice: None,
            request_notice: None,
            pending: None,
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
        self.key_draft = Secret::default();
        self.model_draft.clone_from(&self.model);
        self.settings_notice = None;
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
                self.request_notice = None;
                self.draft = text_editor::Content::new();
                self.dismiss();
                return operation::focus(PROMPT_ID);
            }
            Message::Select(index) => {
                if let Some(chat) = self.chats.get(index) {
                    self.mode = chat.mode;
                    self.active = Some(index);
                    self.request_notice = None;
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
                if matches!(self.pane, Pane::Options) {
                    self.dismiss();
                } else {
                    self.dismiss();
                    self.pane = Pane::Options;
                    if self.key_exists.is_none() && !self.key_busy {
                        self.key_busy = true;
                        return Task::perform(anthropic::saved_key(), Message::KeyUpdated);
                    }
                }
            }
            Message::RequestClearHistory if !self.chats.is_empty() && self.pending.is_none() => {
                self.dismiss();
                self.pane = Pane::ConfirmClearHistory;
            }
            Message::ConfirmClearHistory
                if matches!(self.pane, Pane::ConfirmClearHistory) && self.pending.is_none() =>
            {
                self.chats.clear();
                return self.update(Message::New);
            }
            Message::RequestClearHistory | Message::ConfirmClearHistory => {}
            Message::Dismiss => self.dismiss(),
            Message::UsePrompt(prompt) => {
                self.draft = text_editor::Content::with_text(prompt);
                return operation::focus(PROMPT_ID);
            }
            Message::Edit(action) => {
                self.draft.perform(action);
                self.request_notice = None;
            }
            Message::Clear => {
                self.draft = text_editor::Content::new();
                self.request_notice = None;
                return operation::focus(PROMPT_ID);
            }
            Message::Submit => {
                let input = self.draft.text();
                return self.submit(input.trim().to_owned());
            }
            Message::Retry if self.pending.is_none() => {
                if let Some((prompt, _)) = self
                    .active
                    .and_then(|index| self.chats[index].failed.as_ref())
                {
                    let draft = self.draft.text();
                    if draft.trim().is_empty() {
                        self.draft = text_editor::Content::with_text(prompt);
                    }
                    return operation::focus(PROMPT_ID);
                }
            }
            Message::Retry => {}
            Message::Reply(result) => {
                if let Some(Pending { index, prompt }) = self.pending.take()
                    && let Some(chat) = self.chats.get_mut(index)
                {
                    match result {
                        Ok(text) => {
                            self.key_exists = Some(true);
                            chat.turns.push(Turn {
                                role: "user",
                                content: prompt,
                            });
                            chat.turns.push(Turn {
                                role: "assistant",
                                content: text,
                            });
                            chat.failed = None;
                        }
                        Err(error) => {
                            chat.failed = Some((prompt, error));
                        }
                    }
                    if self.active == Some(index) {
                        return scrollable_end();
                    }
                }
            }
            Message::EditKey(key) if matches!(self.pane, Pane::Options) => self.key_draft = key,
            Message::EditKey(_) => {}
            Message::SaveKey
                if matches!(self.pane, Pane::Options)
                    && !self.key_busy
                    && self.pending.is_none()
                    && !self.key_draft.expose().is_empty() =>
            {
                let key = std::mem::take(&mut self.key_draft);
                self.key_busy = true;
                self.settings_notice = None;
                return Task::perform(anthropic::change_key(Some(key)), Message::KeyUpdated);
            }
            Message::RemoveKey
                if matches!(self.pane, Pane::Options)
                    && !self.key_busy
                    && self.pending.is_none() =>
            {
                self.key_busy = true;
                self.settings_notice = None;
                return Task::perform(anthropic::change_key(None), Message::KeyUpdated);
            }
            Message::SaveKey | Message::RemoveKey => {}
            Message::KeyUpdated(result) => {
                self.key_busy = false;
                match result {
                    Ok(exists) => self.key_exists = Some(exists),
                    Err(error) => self.settings_notice = Some(error),
                }
            }
            Message::EditModel(model) if model.len() <= 100 => self.model_draft = model,
            Message::EditModel(_) => {}
            Message::ApplyModel => {
                let model = self.model_draft.trim();
                if anthropic::valid_model(model) {
                    self.model = model.into();
                    self.settings_notice = Some("已应用模型设置。");
                } else {
                    self.settings_notice = Some("请输入有效的 Anthropic 模型 ID。");
                }
            }
        }
        Task::none()
    }

    fn submit(&mut self, prompt: String) -> Task<Message> {
        if prompt.is_empty() || self.pending.is_some() || self.key_busy {
            return Task::none();
        }
        if prompt.len() > anthropic::PROMPT_LIMIT {
            self.request_notice = Some("消息太长，请缩短后再发送。");
            return Task::none();
        }
        if self.key_exists == Some(false) {
            self.request_notice = Some("请先在 AI 选项中保存 Anthropic API Key。");
            return Task::none();
        }
        let index = self.active.unwrap_or_else(|| {
            let index = self.chats.len();
            self.chats.push(Chat {
                mode: self.mode,
                turns: vec![],
                failed: None,
            });
            self.active = Some(index);
            index
        });
        self.chats[index].failed = None;
        let messages = anthropic::history(&self.chats[index].turns, &prompt);
        self.pending = Some(Pending { index, prompt });
        self.query.clear();
        self.request_notice = None;
        self.draft = text_editor::Content::new();
        Task::batch([
            Task::perform(
                anthropic::reply(self.mode.instruction(), self.model.clone(), messages),
                Message::Reply,
            ),
            scrollable_end(),
        ])
    }

    fn matching_chats(&self) -> impl DoubleEndedIterator<Item = (usize, &Chat)> {
        let query = self.query.trim().to_lowercase();
        self.chats.iter().enumerate().filter(move |(_, chat)| {
            query.is_empty()
                || chat
                    .turns
                    .iter()
                    .any(|turn| turn.content.to_lowercase().contains(&query))
                || chat.title().to_lowercase().contains(&query)
        })
    }

    pub(crate) fn view(&self, space_for_history: bool) -> Element<'_, Message> {
        view::render(self, space_for_history)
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
    fn completed_reply_goes_to_originating_chat() {
        let mut ai = Assistant::default();
        send(&mut ai, Message::UsePrompt("解释这个错误"));
        assert!(ai.chats.is_empty());
        send(&mut ai, Message::Submit);
        assert_eq!(ai.pending.as_ref().map(|pending| pending.index), Some(0));
        send(&mut ai, Message::New);
        send(&mut ai, Message::Reply(Ok("原对话的回答".into())));
        assert_eq!(ai.active, None);
        assert_eq!(&ai.chats[0].turns[1].content, "原对话的回答");
        send(&mut ai, Message::Search("错误".into()));
        assert_eq!(ai.matching_chats().count(), 1);
    }

    #[test]
    fn failed_request_is_not_included_in_model_history() {
        let mut ai = Assistant::default();
        send(&mut ai, Message::UsePrompt("失败提示"));
        send(&mut ai, Message::Submit);
        send(&mut ai, Message::Reply(Err("模拟错误")));
        assert!(ai.chats[0].turns.is_empty());
        send(&mut ai, Message::Retry);
        assert_eq!(ai.draft.text().trim(), "失败提示");
    }

    #[test]
    fn blank_or_unconfigured_does_not_send() {
        let mut ai = Assistant {
            key_exists: Some(false),
            ..Default::default()
        };
        send(&mut ai, Message::UsePrompt("保留草稿"));
        send(&mut ai, Message::Submit);
        assert!(ai.pending.is_none() && ai.chats.is_empty());
        assert_eq!(ai.draft.text().trim(), "保留草稿");
    }

    #[test]
    fn clear_requires_confirmation_after_request_finishes() {
        let mut ai = Assistant::default();
        send(&mut ai, Message::UsePrompt("测试"));
        send(&mut ai, Message::Submit);
        send(&mut ai, Message::RequestClearHistory);
        send(&mut ai, Message::ConfirmClearHistory);
        assert_eq!(ai.chats.len(), 1);
        send(&mut ai, Message::Reply(Ok("测试响应".into())));
        send(&mut ai, Message::RequestClearHistory);
        send(&mut ai, Message::ConfirmClearHistory);
        assert!(ai.chats.is_empty());
    }
}
