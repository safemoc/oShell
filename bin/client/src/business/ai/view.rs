use super::{Assistant, Message, Mode, PROMPT_ID, Pane, SEARCH_ID};
use crate::style::control::button;
use crate::style::{
    self, ACCENT, BORDER, FIELD, Icon, MUTED, SUCCESS, TEXT, caption, heading, icon, quiet,
    raw_caption, raw_heading, raw_text, secondary, surface, ui_input, ui_text,
};
use iced::{
    Border, Center, Color, Element, Fill, Theme, color,
    widget::{
        Space, button as native_button, column, container, row, rule, scrollable, sensor,
        text::Wrapping, tooltip,
    },
};

fn divider(theme: &Theme) -> rule::Style {
    rule::Style {
        color: if style::is_light(theme) {
            color!(0xe4e6ea)
        } else {
            color!(0x29292c)
        },
        ..rule::default(theme)
    }
}

fn dim(theme: &Theme) -> Color {
    if style::is_light(theme) {
        color!(0xf4f5f7)
    } else {
        color!(0x202023)
    }
}

impl Assistant {
    pub(crate) fn view<'a, M: 'a>(
        &'a self,
        space_for_history: bool,
        map: fn(Message) -> M,
        badge: Element<'a, M>,
    ) -> Element<'a, M> {
        let compact = self.width < 940.0;
        let mut layout = row![]
            .spacing(style::panel::PAGE_GAP)
            .width(Fill)
            .height(Fill);
        let mut chat_width = self.width;
        if self.history && space_for_history {
            let width = if compact { 212 } else { 280 };
            chat_width -= (width + style::panel::PAGE_GAP) as f32;
            layout = layout.push(style::panel::pane(sidebar(self, compact, width).map(map)));
        }
        let tight = chat_width < 400.0;
        let header = row![toolbar(self, tight).map(map), badge]
            .spacing(if tight { 4 } else { 8 })
            .padding([8, if tight { 8 } else { 16 }])
            .align_y(Center);
        let chat = column![header, conversation(self, compact).map(map)]
            .width(Fill)
            .height(Fill);
        sensor(layout.push(style::panel::pane(chat)))
            .key("ai-assistant")
            .anticipate(2)
            .on_show(move |s| map(Message::Resize(s.width)))
            .on_resize(move |s| map(Message::Resize(s.width)))
            .into()
    }
}

fn sidebar(ai: &Assistant, compact: bool, width: u32) -> Element<'_, Message> {
    let heading_row = row![
        column![
            heading("AI").size(style::type_size(style::Type::Title)),
            caption("对话工作区").size(style::type_size(style::Type::Small))
        ]
        .spacing(2)
        .width(Fill),
        action_icon(
            Icon::Trash,
            "清空对话历史",
            (!ai.chats.is_empty() && ai.pending.is_none()).then_some(Message::RequestClearHistory)
        ),
    ]
    .align_y(Center)
    .padding([0, 4]);
    let create = button(
        container(
            row![
                icon(Icon::Plus, TEXT, 14),
                heading("新建对话").size(style::type_size(style::Type::Body))
            ]
            .align_y(Center)
            .spacing(6),
        )
        .center_x(Fill),
    )
    .width(Fill)
    .padding([7, 6])
    .style(|t, s| bordered(t, s, true))
    .on_press(Message::New);
    let segmented = row![
        mode_button(ai, Mode::Ops, "运维模式"),
        mode_button(ai, Mode::General, "通用模式"),
        mode_button(ai, Mode::Agent, "Agent"),
    ]
    .spacing(3)
    .padding(2);
    let field = ui_input("搜索会话", &ai.query)
        .id(SEARCH_ID)
        .width(Fill)
        .size(style::type_size(style::Type::Body))
        .padding([5, 4])
        .on_input(Message::Search)
        .style(style::inline_input);
    let search = container(
        row![icon(Icon::Search, MUTED, 13), field]
            .extend((!ai.query.is_empty()).then(|| {
                action_icon(
                    Icon::Close,
                    "清除搜索",
                    Some(Message::Search(String::new())),
                )
            }))
            .align_y(Center)
            .padding([0, 7]),
    )
    .style(|t| surface(t, FIELD, 6));
    let mut items = column![].spacing(4).width(Fill);
    for (index, chat) in ai.matching_chats().rev() {
        let leading = if ai.active == Some(index) {
            ACCENT
        } else {
            MUTED
        };
        let title = shorten(chat.title(), if compact { 14 } else { 19 });
        items = items.push(
            button(
                row![
                    icon(Icon::Notebook, leading, 14),
                    raw_heading(title).size(style::type_size(style::Type::Body))
                ]
                .spacing(7)
                .align_y(Center),
            )
            .width(Fill)
            .padding([6, 7])
            .style(if ai.active == Some(index) {
                secondary
            } else {
                quiet
            })
            .on_press(Message::Select(index)),
        );
    }
    if !ai.query.trim().is_empty() && ai.matching_chats().next().is_none() {
        items = items.push(
            container(caption("没有匹配的会话").size(style::type_size(style::Type::Small)))
                .padding([6, 5]),
        );
    }
    let content = column![
        heading_row,
        container(create).width(Fill),
        container(segmented)
            .width(Fill)
            .style(|t| surface(t, dim(t), 7)),
        search,
        scrollable(items).height(Fill),
    ]
    .spacing(9)
    .padding([13, 12])
    .height(Fill);
    let status = row![
        ui_text("●").size(9).style(SUCCESS.text_style()),
        caption("会话仅保留至应用退出")
            .size(style::type_size(style::Type::Small))
            .width(Fill),
        action_icon(Icon::Sliders, "AI 选项", Some(Message::Options)),
    ]
    .align_y(Center)
    .spacing(6)
    .padding([5, 11]);
    column![content, rule::horizontal(1).style(divider), status]
        .height(Fill)
        .width(width)
        .into()
}

fn toolbar(ai: &Assistant, tight: bool) -> Element<'_, Message> {
    let history = action_icon(
        Icon::Clock,
        if ai.history {
            "隐藏会话"
        } else {
            "显示会话"
        },
        Some(Message::ToggleHistory),
    );
    let new = action_icon(Icon::Plus, "新对话", Some(Message::New));
    if tight {
        return row![
            history,
            new,
            action_icon(Icon::Sliders, "AI 选项", Some(Message::Options))
        ]
        .spacing(2)
        .width(Fill)
        .wrap()
        .into();
    }
    row![
        icon(Icon::Sparkles, MUTED, 17),
        heading("AI 助手").size(style::type_size(style::Type::Body)),
        history,
        new,
        Space::new().width(Fill),
        command_button("AI 选项", Message::Options, true, false),
    ]
    .spacing(7)
    .align_y(Center)
    .into()
}

fn conversation(ai: &Assistant, compact: bool) -> Element<'_, Message> {
    let thread = match ai.active.and_then(|index| ai.chats.get(index)) {
        Some(chat) => transcript(
            chat,
            ai.pending
                .as_ref()
                .filter(|pending| Some(pending.index) == ai.active),
        ),
        None => prompts(ai.mode),
    };
    let middle = scrollable(centered(thread, 848, [7, 16]))
        .height(Fill)
        .id("ai-preview-thread");
    column![
        centered(dialog(ai), 848, [0, 16]),
        middle,
        centered(composer(ai, compact), 848, [0, 16])
    ]
    .height(Fill)
    .width(Fill)
    .into()
}

fn centered<'a>(content: Element<'a, Message>, max: u16, pad: [u16; 2]) -> Element<'a, Message> {
    container(
        container(content)
            .padding(pad)
            .width(Fill)
            .max_width(f32::from(max)),
    )
    .width(Fill)
    .center_x(Fill)
    .into()
}

fn dialog(ai: &Assistant) -> Element<'_, Message> {
    match ai.pane {
        Pane::None => Space::new().height(0).into(),
        Pane::Options => options(ai),
        Pane::ConfirmClearHistory => container(
            column![
                heading("清空本次会话历史？").size(style::type_size(style::Type::Body)),
                row![
                    command_button("取消", Message::Dismiss, true, false),
                    command_button("清空历史", Message::ConfirmClearHistory, true, true)
                ]
                .spacing(6)
            ]
            .spacing(5),
        )
        .padding([6, 9])
        .width(Fill)
        .style(|t| surface(t, dim(t), 6))
        .into(),
    }
}

fn options(ai: &Assistant) -> Element<'_, Message> {
    let key_state = if ai.key_busy {
        "正在访问系统钥匙串…"
    } else {
        match ai.key_exists {
            Some(true) => "API Key 已保存在系统钥匙串。",
            Some(false) => "尚未保存 API Key。",
            None => "API Key 状态未知。",
        }
    };
    let key = ui_input("粘贴 Anthropic API Key", ai.key_draft.expose())
        .secure(true)
        .size(style::type_size(style::Type::Body))
        .padding([5, 8])
        .on_input(|value| Message::EditKey(crate::system::credentials::Secret::new(value)));
    let model = ui_input("Anthropic 模型 ID", &ai.model_draft)
        .size(style::type_size(style::Type::Body))
        .padding([5, 8])
        .on_input(Message::EditModel);
    let keys_available = !ai.key_busy && ai.pending.is_none();
    let mut controls = column![
        row![
            heading("Anthropic 对话设置").width(Fill),
            action_icon(Icon::Close, "关闭", Some(Message::Dismiss)),
        ]
        .align_y(Center),
        caption(key_state).size(style::type_size(style::Type::Small)),
        row![
            key.width(Fill),
            command_button(
                "保存 Key",
                Message::SaveKey,
                keys_available && !ai.key_draft.expose().is_empty(),
                true
            ),
            command_button(
                "删除 Key",
                Message::RemoveKey,
                keys_available && ai.key_exists == Some(true),
                false
            ),
        ]
        .spacing(6)
        .align_y(Center),
        row![
            model.width(Fill),
            command_button("应用模型", Message::ApplyModel, true, false),
        ]
        .spacing(6)
        .align_y(Center),
    ]
    .spacing(5);
    if let Some(note) = ai.settings_notice {
        controls = controls.push(caption(note).size(style::type_size(style::Type::Small)));
    }
    container(controls)
        .padding([7, 9])
        .width(Fill)
        .style(|t| surface(t, dim(t), 6))
        .into()
}

fn prompts(mode: Mode) -> Element<'static, Message> {
    let (title, explanation, samples) = match mode {
        Mode::Agent => (
            "让 AI 帮你制定操作计划",
            "发送后由 Anthropic 回复。这个对话不会查询主机库或执行命令。",
            [
                ("规划服务器巡检", "帮我拟一份 Linux 服务器的日常巡检计划。"),
                ("解释命令或报错", "帮我解释这条命令或报错。"),
                ("整理说明或翻译", "帮我整理这段说明，并给出一版清晰的翻译。"),
            ],
        ),
        Mode::Ops => (
            "让 AI 协助运维",
            "从排查问题或整理命令开始。此对话不会在终端运行命令。",
            [
                ("排查服务启动失败", "给我一份排查服务启动失败的检查清单。"),
                ("解释命令参数", "帮我解释下面的命令及参数。"),
                ("整理部署步骤", "把这些部署步骤整理成检查清单。"),
            ],
        ),
        Mode::General => (
            "和 AI 聊一聊",
            "试试从总结、解释或翻译开始。输入内容仅在你点发送后提交给 Anthropic。",
            [
                ("总结一段内容", "将这段内容提炼成三个要点。"),
                ("解释一个概念", "用简单的话解释这个概念。"),
                ("整理说明或翻译", "帮我整理这段说明，并给出一版清晰的翻译。"),
            ],
        ),
    };
    let mut content = column![
        heading(title).size(style::type_size(style::Type::Section)),
        container(caption(explanation).size(style::type_size(style::Type::Body))).padding([6, 0]),
    ]
    .spacing(7)
    .width(Fill);
    for (label, prompt) in samples {
        content = content.push(
            button(heading(label).size(style::type_size(style::Type::Body)))
                .padding([9, 12])
                .width(Fill)
                .on_press(Message::UsePrompt(prompt))
                .style(|t, s| {
                    if matches!(
                        s,
                        native_button::Status::Hovered | native_button::Status::Pressed
                    ) {
                        secondary(t, s)
                    } else {
                        quiet(t, s).with_background(dim(t))
                    }
                }),
        );
    }
    content.into()
}

fn transcript<'a>(
    chat: &'a super::Chat,
    pending: Option<&'a super::Pending>,
) -> Element<'a, Message> {
    let mut content = column![heading("当前对话").size(style::type_size(style::Type::Section))]
        .spacing(10)
        .width(Fill);
    for turn in &chat.turns {
        content = content.push(chat_bubble(
            if turn.role == "user" { "你" } else { "Claude" },
            &turn.content,
        ));
    }
    if let Some(pending) = pending {
        content = content.push(chat_bubble("你", &pending.prompt));
        content =
            content.push(caption("Claude 正在回复…").size(style::type_size(style::Type::Small)));
    }
    if let Some((prompt, error)) = &chat.failed {
        content = content.push(chat_bubble("你 · 未取得回复", prompt));
        content = content.push(
            row![
                caption(*error)
                    .size(style::type_size(style::Type::Body))
                    .width(Fill),
                command_button("填回草稿", Message::Retry, pending.is_none(), false),
            ]
            .spacing(6)
            .align_y(Center),
        );
    }
    content.into()
}

fn chat_bubble<'a>(label: &'static str, value: &'a str) -> Element<'a, Message> {
    style::panel::card(
        container(
            column![
                heading(label).size(style::type_size(style::Type::Small)),
                raw_text(value)
                    .size(style::type_size(style::Type::Body))
                    .wrapping(Wrapping::WordOrGlyph),
            ]
            .spacing(6),
        )
        .padding([style::SPACE_SM, style::SPACE_MD])
        .width(Fill),
        style::PANEL,
        12.0,
    )
}

fn composer(ai: &Assistant, compact: bool) -> Element<'_, Message> {
    let ready = !ai.draft.text().trim().is_empty();
    let busy = ai.pending.is_some();
    let note = if busy {
        "正在等待回复…"
    } else if ai.key_exists == Some(false) {
        "请先在 AI 选项内保存 API Key。"
    } else {
        "不会访问主机、命令库或终端。"
    };
    let state = row![
        ui_text("●").size(9).style(MUTED.text_style()),
        caption(note)
            .size(style::type_size(style::Type::Small))
            .width(Fill),
        raw_caption(&ai.model)
            .size(style::type_size(style::Type::Small))
            .wrapping(Wrapping::WordOrGlyph),
    ]
    .align_y(Center)
    .spacing(5);
    let editor = style::ui_editor(&ai.draft)
        .id(PROMPT_ID)
        .placeholder(crate::i18n::localize("例如：帮我解释一段终端报错"))
        .height(if compact { 64 } else { 84 })
        .on_action(Message::Edit);
    column![
        rule::horizontal(1).style(divider),
        caption("点击发送会把输入和当前对话的部分历史发送给 Anthropic。请勿发送密钥或密码。")
            .size(style::type_size(style::Type::Small)),
        state,
        ai.request_notice
            .map(|note| caption(note).size(style::type_size(style::Type::Small)))
            .map(Element::from)
            .unwrap_or_else(|| Space::new().height(0).into()),
        editor,
        row![
            button(ui_text("发送"))
                .padding([style::SPACE_SM, style::SPACE_MD])
                .style(style::primary)
                .on_press_maybe((ready && !busy && !ai.key_busy).then_some(Message::Submit)),
            labeled_icon("新对话", Icon::Plus, Message::New, true),
            labeled_icon("清空", Icon::Trash, Message::Clear, ready),
        ]
        .spacing(7)
        .align_y(Center),
    ]
    .spacing(8)
    .padding([6, 0])
    .width(Fill)
    .into()
}

fn mode_button(ai: &Assistant, mode: Mode, label: &'static str) -> Element<'static, Message> {
    let active = ai.mode == mode;
    let label = if active {
        heading(label)
    } else {
        caption(label)
    };
    button(container(label.size(style::type_size(style::Type::Small))).center_x(Fill))
        .width(Fill)
        .padding([5, 2])
        .style(if active { secondary } else { quiet })
        .on_press(Message::SwitchMode(mode))
        .into()
}

fn bordered(theme: &Theme, status: native_button::Status, regular: bool) -> native_button::Style {
    let base = if regular {
        secondary(theme, status)
    } else {
        quiet(theme, status)
    };
    native_button::Style {
        border: Border {
            width: 1.,
            color: BORDER.resolve(theme),
            radius: 6.0.into(),
        },
        ..base
    }
}

fn action_icon(kind: Icon, label: &'static str, msg: Option<Message>) -> Element<'static, Message> {
    tooltip(
        button(icon(kind, MUTED, 15))
            .compact()
            .padding(5)
            .style(quiet)
            .on_press_maybe(msg),
        container(caption(label).size(style::type_size(style::Type::Small)))
            .padding(5)
            .style(|t| surface(t, FIELD, 6)),
        tooltip::Position::Bottom,
    )
    .into()
}

fn labeled_icon(
    label: &'static str,
    kind: Icon,
    message: Message,
    enabled: bool,
) -> Element<'static, Message> {
    button(
        row![
            icon(kind, MUTED, 13),
            caption(label).size(style::type_size(style::Type::Small))
        ]
        .align_y(Center)
        .spacing(4),
    )
    .padding([5, 6])
    .style(quiet)
    .on_press_maybe(enabled.then_some(message))
    .into()
}

fn command_button(
    label: &'static str,
    msg: Message,
    enabled: bool,
    regular: bool,
) -> Element<'static, Message> {
    button(ui_text(label).size(style::type_size(style::Type::Body)))
        .padding([7, 9])
        .style(move |t, s| bordered(t, s, regular))
        .on_press_maybe(enabled.then_some(msg))
        .into()
}

fn shorten(value: &str, max: usize) -> String {
    let mut chars = value.chars();
    let mut shown: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        shown.push('…');
    }
    shown
}
