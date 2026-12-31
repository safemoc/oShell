use super::{
    Assistant, Message, Mode, PROMPT_ID, Pane, SEARCH_ID, TerminalContext, harness, proposed_shell,
    proposed_sql, tools,
};
use crate::style::control::button;
use crate::style::{
    self, ACCENT, BORDER, FIELD, Icon, MUTED, SUCCESS, TEXT, caption, heading, icon, quiet,
    raw_caption, raw_heading, raw_text, secondary, surface, ui_input, ui_text,
};
use iced::{
    Border, Center, Color, Element, Fill, Theme, color,
    widget::{
        Space, button as native_button, column, container, responsive, row, rule, scrollable,
        sensor, text::Wrapping, tooltip,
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
        history_available: bool,
        map: fn(Message) -> M,
        terminal: Option<TerminalContext>,
        sql_target: Option<tools::SqlTarget>,
    ) -> Element<'a, M> {
        let compact = self.width < 940.0;
        let mut layout = row![]
            .spacing(style::panel::PAGE_GAP)
            .width(Fill)
            .height(Fill);
        let mut chat_width = self.width;
        if self.history && history_available {
            let width = style::panel::sidebar_width(
                self.width,
                style::panel::NAV_WIDTH,
                style::panel::NAV_MIN_WIDTH,
                style::panel::NAV_MAIN_MIN,
            );
            chat_width -= width + style::panel::PAGE_GAP as f32;
            layout = layout.push(sidebar(self, compact, width).map(map));
        }
        let tight = chat_width < 400.0;
        let header = row![toolbar(self, tight, history_available).map(map)]
            .spacing(if tight { 4 } else { 8 })
            .padding([8, if tight { 8 } else { 16 }])
            .align_y(Center);
        let chat = column![
            header,
            conversation(self, compact, chat_width < 240.0, terminal, sql_target).map(map)
        ]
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

fn sidebar(ai: &Assistant, compact: bool, width: f32) -> Element<'_, Message> {
    use style::panel as layout;
    let narrow = layout::navigation_compact(width);
    let heading_row = layout::navigation_header(
        row![
            column![
                style::section_heading("AI"),
                caption("对话工作区").size(style::type_size(style::Type::Small))
            ]
            .spacing(2)
            .width(Fill),
            action_icon(
                Icon::Trash,
                "清空对话历史",
                (!ai.chats.is_empty() && ai.pending.is_none() && !ai.operation_running())
                    .then_some(Message::RequestClearHistory)
            ),
        ]
        .align_y(Center),
        narrow,
    );
    let create = iced::widget::button(
        container(
            row![
                icon(Icon::Plus, TEXT, layout::NAV_ICON_SIZE),
                heading("新建对话").size(style::type_size(style::Type::Body))
            ]
            .align_y(Center)
            .spacing(layout::NAV_ROW_SPACING),
        )
        .center_x(Fill)
        .align_y(Center)
        .height(Fill),
    )
    .width(Fill)
    .height(layout::NAV_ITEM_HEIGHT)
    .padding([0, layout::navigation_row_padding(narrow)])
    .style(|t, s| bordered(t, s, true))
    .on_press_maybe((!ai.operation_running()).then_some(Message::New));
    let field = ui_input("搜索会话", &ai.query)
        .id(SEARCH_ID)
        .width(Fill)
        .size(style::type_size(style::Type::Body))
        .padding([5, 4])
        .on_input(Message::Search)
        .style(style::inline_input);
    let search = container(
        row![icon(Icon::Search, MUTED, 14), field]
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
    .height(layout::NAV_ITEM_HEIGHT)
    .align_y(Center)
    .style(|t| surface(t, FIELD, 6));
    let mut items = column![].spacing(layout::NAV_ITEM_GAP).width(Fill);
    for (index, chat) in ai.matching_chats().rev() {
        let active = ai.active == Some(index);
        let title = shorten(chat.title(), if compact { 14 } else { 19 });
        items = items.push(layout::navigation_item(
            row![
                icon(
                    Icon::Notebook,
                    if active { ACCENT } else { MUTED },
                    layout::NAV_ICON_SIZE
                ),
                raw_text(title)
                    .size(style::type_size(style::Type::Body))
                    .width(Fill)
            ]
            .spacing(layout::navigation_row_spacing(narrow))
            .align_y(Center),
            narrow,
            active,
            (!ai.operation_running()).then_some(Message::Select(index)),
        ));
    }
    if !ai.query.trim().is_empty() && ai.matching_chats().next().is_none() {
        items = items.push(
            container(caption("没有匹配的会话"))
                .padding([0, layout::navigation_row_padding(narrow)])
                .height(layout::NAV_ITEM_HEIGHT)
                .align_y(Center),
        );
    }
    let controls = column![heading_row, create, search].spacing(layout::NAV_ITEM_GAP);
    let content = column![controls, scrollable(items).height(Fill)]
        .spacing(layout::NAV_SECTION_GAP)
        .height(Fill);
    let status = row![
        ui_text("●").size(9).style(SUCCESS.text_style()),
        caption("会话仅保留至应用退出")
            .size(style::type_size(style::Type::Small))
            .width(Fill)
    ]
    .align_y(Center)
    .spacing(layout::NAV_ROW_SPACING)
    .padding([0, layout::navigation_row_padding(narrow)]);
    layout::navigation_pane(
        column![content, rule::horizontal(1).style(divider), status]
            .spacing(layout::NAV_FOOTER_GAP)
            .height(Fill),
        width,
    )
}

#[cfg(test)]
#[test]
fn history_sidebar_shrinks_with_the_chat_card() {
    use iced::{
        Font, Pixels, Renderer, Size,
        advanced::{layout::Limits, renderer::Headless, widget::Tree},
    };

    let renderer = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(Renderer::new(
            Font::DEFAULT,
            Pixels(13.0),
            Some("tiny-skia"),
        ))
        .unwrap();
    let mut assistant = Assistant::default();
    for (width, expected_sidebar) in [(1200.0, 256.0), (508.0, 250.0), (320.0, 160.0)] {
        drop(assistant.update(Message::Resize(width)));
        let mut view = assistant.view(true, |message| message, None, None);
        let mut tree = Tree::new(view.as_widget());
        let size = Size::new(width, 700.0);
        let layout = view
            .as_widget_mut()
            .layout(&mut tree, &renderer, &Limits::new(size, size));
        let [history, chat] = layout.children() else {
            panic!("expected history and chat cards");
        };
        let (history, chat) = (history.bounds(), chat.bounds());
        assert_eq!(history.width, expected_sidebar);
        assert_eq!(
            chat.x - history.x - history.width,
            style::panel::PAGE_GAP as f32
        );
        if width >= 392.0 {
            assert!(chat.width >= history.width);
        }
    }
}

fn toolbar(ai: &Assistant, tight: bool, history_available: bool) -> Element<'_, Message> {
    let new = action_icon(
        Icon::Plus,
        "新对话",
        (!ai.operation_running()).then_some(Message::New),
    );
    let mut controls = row![];
    if !tight {
        controls = controls
            .push(icon(Icon::Sparkles, MUTED, 17))
            .push(heading("AI 助手").size(style::type_size(style::Type::Body)));
    }
    if history_available {
        controls = controls.push(action_icon(
            Icon::Clock,
            if ai.history {
                "隐藏会话"
            } else {
                "显示会话"
            },
            Some(Message::ToggleHistory),
        ));
    }
    controls = controls.push(new);
    if tight {
        return controls.spacing(2).width(Fill).wrap().into();
    }
    controls.spacing(7).align_y(Center).into()
}

fn conversation<'a>(
    ai: &'a Assistant,
    compact: bool,
    narrow_chat: bool,
    terminal: Option<TerminalContext>,
    sql_target: Option<tools::SqlTarget>,
) -> Element<'a, Message> {
    responsive(move |size| {
        conversation_at_size(
            ai,
            compact,
            narrow_chat,
            terminal.as_ref(),
            sql_target.as_ref(),
            size.height,
        )
    })
    .into()
}

fn conversation_at_size<'a>(
    ai: &'a Assistant,
    compact: bool,
    narrow_chat: bool,
    terminal: Option<&TerminalContext>,
    sql_target: Option<&tools::SqlTarget>,
    height: f32,
) -> Element<'a, Message> {
    let thread = match ai.active.and_then(|index| ai.chats.get(index)) {
        Some(chat) => transcript(
            chat,
            ai.pending
                .as_ref()
                .filter(|pending| Some(pending.index) == ai.active),
            ai.agent_enabled(),
        ),
        None => prompts(ai.mode),
    };
    let mut thread = column![thread].spacing(10);
    if let Some(run) = &ai.harness {
        if Some(run.index()) == ai.active {
            thread = thread.push(harness_progress(ai, run));
        }
    } else if let Some(record) = ai
        .active
        .and_then(|i| ai.chats.get(i))
        .and_then(|chat| chat.harness_record.as_ref())
    {
        let mut trace = column![
            row![
                heading("Harness 执行记录").width(Fill),
                command_button(
                    if ai.harness_show_trace {
                        "收起记录"
                    } else {
                        "查看记录"
                    },
                    Message::Harness(harness::HarnessMessage::ToggleTrace),
                    true,
                    false
                )
            ]
            .align_y(Center),
            raw_caption(format!("{} · {} 步", record.status, record.trace.len()))
        ]
        .spacing(6);
        if ai.harness_show_trace {
            trace = trace.push(raw_caption(format!("任务：{}", record.prompt)));
            for (i, step) in record.trace.iter().enumerate() {
                trace = trace
                    .push(raw_heading(format!("步骤 {} · {}", i + 1, step.title)))
                    .push(raw_text(&step.feedback).wrapping(Wrapping::WordOrGlyph));
            }
        }
        thread = thread.push(container(trace).padding(8).style(|t| surface(t, dim(t), 6)));
    }
    let middle = scrollable(centered(thread.into(), 848, [7, 16]))
        .height(Fill)
        .id("ai-preview-thread");
    let composer = centered(composer(ai, compact, terminal, sql_target), 848, [0, 16]);
    let composer: Element<'a, Message> = if narrow_chat || height < 480.0 {
        container(scrollable(composer).height(iced::Shrink).direction(
            scrollable::Direction::Vertical(
                scrollable::Scrollbar::new().width(4).scroller_width(4),
            ),
        ))
        .max_height((height * 0.55).clamp(96.0, 320.0))
        .width(Fill)
        .into()
    } else {
        composer
    };
    column![
        centered(dialog(ai), 848, [0, 16]),
        middle,
        centered(
            if ai.harness_active() {
                Space::new().height(0).into()
            } else {
                remote_operations(ai, terminal, sql_target)
            },
            848,
            [0, 16]
        ),
        composer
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

impl Assistant {
    pub(crate) fn connection_view(&self) -> Element<'_, Message> {
        connection_settings(self)
    }
}

fn connection_settings(ai: &Assistant) -> Element<'_, Message> {
    let key_state = if ai.key_busy {
        "正在访问系统钥匙串…"
    } else {
        match ai.key_exists {
            Some(true) => "API Key 已保存在系统钥匙串。",
            Some(false) => "尚未保存 API Key。",
            None => "API Key 状态未知。",
        }
    };
    let key = ui_input("粘贴当前服务商的 API Key", ai.key_draft.expose())
        .secure(true)
        .size(style::type_size(style::Type::Body))
        .padding([5, 8])
        .on_input(|value| Message::EditKey(crate::system::credentials::Secret::new(value)));
    let model = ui_input("输入服务商提供的模型 ID", &ai.model_draft)
        .size(style::type_size(style::Type::Body))
        .padding([5, 8])
        .on_input(Message::EditModel);
    let base_url = ui_input("例如 https://provider.example/v1", &ai.base_url_draft)
        .size(style::type_size(style::Type::Body))
        .padding([5, 8])
        .on_input(Message::EditBaseUrl);
    let configured = !ai.mode_locked() && !ai.key_busy;
    let keys_available =
        configured && !ai.connection_changed() && super::openai::endpoint(&ai.base_url).is_ok();
    let mut controls = column![
        heading("模型接口 · OpenAI 兼容"),
        caption("可使用任意 OpenAI Chat Completions 兼容服务。保留服务商要求的路径前缀（如 /v1）；远程接口使用 HTTPS。"),
        caption("Base URL"),
        base_url.width(Fill),
        caption("模型 ID"),
        row![
            model.width(Fill),
            command_button("保存接口配置", Message::ApplyConnection, configured, true),
        ]
        .spacing(6)
        .align_y(Center),
        caption(key_state).size(style::type_size(style::Type::Small)),
        caption("密钥按接口分别保存在系统钥匙串。本地回环服务不要求鉴权时可留空。"),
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
    ]
    .spacing(7);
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
            "AI 运维助手 · Agent",
            "先排查服务、部署和连接异常。可以审核命令和 SQL、保存笔记及命令、带入已有的监控与实际结果。",
            [
                ("规划服务器巡检", "帮我拟一份 Linux 服务器的日常巡检计划。"),
                (
                    "排查服务启动失败",
                    "请先根据证据给出只读诊断，确定原因后给最小修复、回退和验证步骤。",
                ),
                ("整理部署步骤", "把这些部署步骤整理成检查清单。"),
            ],
        ),
        Mode::Qa => (
            "AI 运维问答",
            "问答模式提供真实、只读诊断及修复建议；独立通道不会影响交互终端，也不会执行任意命令或修复。",
            [
                ("解释终端报错", "帮我解释下面的错误和可能的原因。"),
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
    agent_enabled: bool,
) -> Element<'a, Message> {
    let mut content = column![heading("当前对话").size(style::type_size(style::Type::Section))]
        .spacing(10)
        .width(Fill);
    for (index, turn) in chat.turns.iter().enumerate() {
        content = content.push(chat_bubble(
            if turn.role == "user" { "你" } else { "AI" },
            &turn.content,
        ));
        if index + 1 == chat.turns.len()
            && turn.role == "assistant"
            && agent_enabled
            && chat.mode == Mode::Agent
            && pending.is_none()
        {
            if let Some(command) = proposed_shell(&turn.content) {
                content = content.push(command_button(
                    "填入待执行命令",
                    Message::UseCommand(command),
                    true,
                    false,
                ));
            }
            if let Some(sql) = proposed_sql(&turn.content) {
                content = content.push(command_button(
                    "填入待审核 SQL",
                    Message::Local(tools::Action::UseSql(sql)),
                    true,
                    false,
                ));
            }
        }
    }
    if let Some(pending) = pending {
        content = content.push(chat_bubble("你", &pending.prompt));
        if !pending.partial.is_empty() {
            content = content.push(chat_bubble("AI · 回复中", &pending.partial));
        }
        content = content.push(
            row![
                raw_caption(format!("{} 正在回复…", pending.model))
                    .size(style::type_size(style::Type::Small))
                    .width(Fill),
                command_button("停止回复", Message::Cancel, true, false),
            ]
            .align_y(Center)
            .spacing(6),
        );
    }
    if let Some(failed) = &chat.failed {
        content = content.push(chat_bubble("你 · 未完成的请求", &failed.prompt));
        if !failed.partial.is_empty() {
            content = content.push(chat_bubble("AI · 未完成的回复", &failed.partial));
        }
        content = content.push(
            row![
                caption(failed.error)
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

fn composer<'a>(
    ai: &'a Assistant,
    compact: bool,
    terminal: Option<&TerminalContext>,
    sql: Option<&tools::SqlTarget>,
) -> Element<'a, Message> {
    let ready = !ai.draft.text().trim().is_empty();
    let busy = ai.pending.is_some() || ai.harness_active();
    let note = if ai.harness_active() {
        "Harness 正在规划、调用真实工具并验证结果…"
    } else if busy {
        "正在等待回复…"
    } else if ai.key_exists == Some(false)
        && super::openai::endpoint(&ai.base_url).is_ok_and(|url| !super::openai::loopback(&url))
    {
        "请先在设置 → 基础 → AI 助手设置中保存 API Key。"
    } else {
        "勾选授权目标后，Harness 可自动读取诊断证据；修改必须核准。"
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
        caption("点击发送会把输入和部分对话历史发送给当前配置的模型服务。请勿发送密钥或密码。")
            .size(style::type_size(style::Type::Small)),
        state,
        if !busy {
            harness_scope(ai, terminal, sql)
        } else {
            Space::new().height(0).into()
        },
        ai.request_notice
            .map(|note| caption(note).size(style::type_size(style::Type::Small)))
            .map(Element::from)
            .unwrap_or_else(|| Space::new().height(0).into()),
        editor,
        row![
            if busy {
                button(ui_text("停止回复"))
                    .padding([style::SPACE_SM, style::SPACE_MD])
                    .style(style::secondary)
                    .on_press(if ai.harness_active() {
                        Message::Harness(harness::HarnessMessage::Cancel)
                    } else {
                        Message::Cancel
                    })
            } else {
                button(ui_text("发送"))
                    .padding([style::SPACE_SM, style::SPACE_MD])
                    .style(style::primary)
                    .on_press_maybe((ready && !ai.key_busy).then_some(Message::Submit))
            },
            labeled_icon("新对话", Icon::Plus, Message::New, !ai.operation_running()),
            labeled_icon("清空", Icon::Trash, Message::Clear, ready),
            command_button(
                "带入终端上下文",
                Message::AttachContext,
                terminal.is_some() && !busy,
                false
            ),
            command_button(
                "带入所选输出",
                Message::AttachTerminalSelection,
                terminal.is_some() && !busy,
                false
            ),
        ]
        .spacing(7)
        .align_y(Center)
        .wrap(),
    ]
    .spacing(8)
    .padding([6, 0])
    .width(Fill)
    .into()
}

fn harness_scope<'a>(
    ai: &'a Assistant,
    terminal: Option<&TerminalContext>,
    sql: Option<&tools::SqlTarget>,
) -> Element<'a, Message> {
    let mut controls = column![caption(
        "本轮授权：读取的证据与确认操作的结果会发送给所选模型；修改、保存均需逐项确认。请勿授权读取凭据或敏感数据。"
    )]
    .spacing(4);
    if let Some(terminal) = terminal {
        let target = terminal.clone();
        let selected = ai.harness_ssh.as_ref().is_some_and(|saved| {
            saved.session == terminal.session && saved.label == terminal.label
        });
        controls = controls.push(
            iced::widget::checkbox(selected)
                .label(format!("授权当前终端：{}", terminal.label))
                .on_toggle(move |selected| {
                    Message::Harness(harness::HarnessMessage::ScopeSsh(
                        selected.then(|| target.clone()),
                    ))
                }),
        );
    }
    if let Some(sql) = sql {
        let target = sql.clone();
        let selected = ai.harness_db.as_ref() == Some(sql);
        controls = controls.push(
            iced::widget::checkbox(selected)
                .label(format!("授权当前数据库：{}", sql.name))
                .on_toggle(move |selected| {
                    Message::Harness(harness::HarnessMessage::ScopeDb(
                        selected.then(|| target.clone()),
                    ))
                }),
        );
    }
    if terminal.is_none() && sql.is_none() {
        controls = controls.push(caption("无当前可授权的 SSH / SQL 会话。"));
    }
    controls.into()
}

fn harness_progress<'a>(ai: &'a Assistant, run: &'a harness::Run) -> Element<'a, Message> {
    let mut items = column![
        chat_bubble("你", &run.prompt),
        raw_heading(format!("Harness · {}", run.headline())),
        row![
            command_button(
                if ai.harness_show_trace {
                    "收起轨迹"
                } else {
                    "查看轨迹"
                },
                Message::Harness(harness::HarnessMessage::ToggleTrace),
                true,
                false
            ),
            command_button(
                "停止 Harness",
                Message::Harness(harness::HarnessMessage::Cancel),
                !run.cancelling(),
                false
            )
        ]
        .spacing(6)
        .wrap()
    ]
    .spacing(7);
    if ai.harness_show_trace {
        for (i, step) in run.trace.iter().enumerate() {
            items = items
                .push(raw_heading(format!("步骤 {} · {}", i + 1, step.title)))
                .push(raw_text(&step.feedback).wrapping(Wrapping::WordOrGlyph));
        }
    } else if let Some(last) = run.trace.last() {
        items = items.push(raw_caption(format!(
            "最近步骤：{} · 已返回结果",
            last.title.lines().next().unwrap_or("工具")
        )));
    }
    if let Some(work) = run.review() {
        items = items
            .push(heading(
                "需要确认：以下操作可能修改远程系统或本机资料，结果会发送给模型。",
            ))
            .push(raw_text(work.detail()).wrapping(Wrapping::WordOrGlyph))
            .push(
                row![
                    command_button(
                        "拒绝，继续分析",
                        Message::Harness(harness::HarnessMessage::Reject(work.run, work.step)),
                        true,
                        false
                    ),
                    command_button(
                        "确认执行该操作",
                        Message::Harness(harness::HarnessMessage::Approve(work.run, work.step)),
                        true,
                        true
                    )
                ]
                .spacing(6)
                .wrap(),
            );
    }
    if let Some(detail) = run.running_detail() {
        items = items.push(raw_caption(detail).wrapping(Wrapping::WordOrGlyph));
    }
    container(items)
        .padding(8)
        .style(|t| surface(t, dim(t), 6))
        .into()
}

fn remote_operations<'a>(
    ai: &'a Assistant,
    terminal: Option<&TerminalContext>,
    sql_target: Option<&tools::SqlTarget>,
) -> Element<'a, Message> {
    let ready = terminal.is_some_and(|context| context.remote_ready);
    let busy = ai.running_command.is_some();
    let show_details = ai.execution_mode() == crate::config::ExecutionVisibility::Explicit
        || ai.show_execution_log;
    let status = if busy {
        "执行中"
    } else if !ai.command_log.is_empty() {
        "有执行结果"
    } else {
        "待审核"
    };
    let header = row![
        heading("运维操作").size(style::type_size(style::Type::Body)),
        caption(status)
            .size(style::type_size(style::Type::Small))
            .width(Fill),
        command_button(
            if ai.operations { "收起" } else { "展开" },
            Message::ToggleOperations,
            true,
            false
        ),
    ]
    .spacing(6)
    .align_y(Center);
    if !ai.operations {
        return header.into();
    }
    let mut content = column![header, tools::toolbar(&ai.local_tools, ai.agent_enabled())]
        .spacing(5)
        .width(Fill);
    if ai.local_tools.kind != tools::Kind::Ssh {
        content = content.push(tools::view(
            &ai.local_tools,
            terminal,
            sql_target,
            ai.agent_enabled(),
        ));
        return container(content)
            .padding([6, 8])
            .style(|t| surface(t, dim(t), 6))
            .into();
    }
    content = content.push(
        match terminal {
            Some(context) => raw_caption(format!(
                "当前会话：{} (#{}) · {}",
                context.label,
                context.session,
                if context.remote_ready {
                    "已认证"
                } else {
                    "无 SSH 共享通道"
                }
            )),
            None => caption("请打开已连接 SSH 终端中的 AI 助手。"),
        }
        .size(style::type_size(style::Type::Small)),
    );
    if let Some(running) = &ai.running_command {
        content = content.push(raw_caption(format!(
            "正在执行：{} (#{})",
            running.proposed.label, running.proposed.session
        )));
        if show_details {
            content =
                content.push(raw_text(&running.proposed.command).wrapping(Wrapping::WordOrGlyph));
        }
        content = content.push(command_button(
            if running.cancel_requested {
                "正在取消…"
            } else {
                "停止等待/执行"
            },
            Message::CancelCommand,
            !running.cancel_requested,
            false,
        ));
    } else if let Some(proposed) = &ai.proposed_command {
        content = content.push(caption(match proposed.mode {
            crate::config::ExecutionVisibility::Explicit => "显式：在当前终端真实执行并锁定手动输入，命令可能修改远程服务器。",
            crate::config::ExecutionVisibility::Implicit => "隐式：使用独立 SSH 通道执行，不影响手动终端；不继承当前目录，命令可能修改远程服务器。",
        }));
        content = content.push(raw_heading(format!(
            "{} (#{})",
            proposed.label, proposed.session
        )));
        if proposed.mode == crate::config::ExecutionVisibility::Explicit {
            content = content.push(raw_caption(format!(
                "当前目录：{}",
                proposed.directory.as_deref().unwrap_or("未知")
            )));
            content = content.push(caption(
                "仅在可验证的空白 Bash 5+ 提示符执行单行命令；不支持时请切换隐式或拆分。",
            ));
        }
        content = content.push(
            scrollable(raw_text(&proposed.command).wrapping(Wrapping::WordOrGlyph)).height(72),
        );
        content = content.push(
            row![
                command_button("取消", Message::DismissCommand, true, false),
                command_button("确认执行", Message::ConfirmCommand, ready, true),
            ]
            .spacing(6)
            .wrap(),
        );
    } else {
        if ai.agent_enabled() {
            content = content.push(
                style::ui_editor(&ai.command_draft)
                    .height(58)
                    .placeholder(crate::i18n::localize("粘贴命令，审核后执行"))
                    .on_action(Message::EditCommand),
            );
        } else {
            content = content.push(caption("只读诊断 · 始终使用独立 SSH 通道"));
            if !ai.command_draft.text().trim().is_empty() {
                content = content.push(raw_caption(ai.command_draft.text()));
            }
        }
        content = content.push(
            row(super::READ_ONLY_DIAGNOSTICS.iter().map(|(label, command)| {
                command_button(label, Message::UseCommand((*command).into()), ready, false)
            }))
            .spacing(5)
            .wrap(),
        );
        content = content.push(command_button(
            "审核命令",
            Message::PrepareCommand,
            ready && ai.command_allowed(ai.command_draft.text().trim()),
            true,
        ));
    }
    if let Some(note) = ai.command_notice {
        content = content.push(caption(note));
    }
    if let Some(result) = ai.command_log.get(ai.command_log_index) {
        content = content.push(raw_heading(format!(
            "{} · {} (#{}，{:.1}s)",
            if result.result.is_ok() {
                "成功返回"
            } else {
                "未确认成功"
            },
            result.proposed.label,
            result.proposed.session,
            result.elapsed.as_secs_f32()
        )));
        if show_details {
            content = content.push(raw_caption(format!("命令：{}", result.proposed.command)));
            let output = match &result.result {
                Ok(text) | Err(text) => text,
            };
            content = content
                .push(scrollable(raw_text(output).wrapping(Wrapping::WordOrGlyph)).height(105));
            content = content.push(
                row![
                    command_button(
                        "上一条",
                        Message::SelectExecutionLog(ai.command_log_index.saturating_sub(1)),
                        ai.command_log_index > 0,
                        false
                    ),
                    raw_caption(format!(
                        "{}/{}",
                        ai.command_log_index + 1,
                        ai.command_log.len()
                    )),
                    command_button(
                        "下一条",
                        Message::SelectExecutionLog(ai.command_log_index + 1),
                        ai.command_log_index + 1 < ai.command_log.len(),
                        false
                    ),
                    command_button("将结果带入草稿", Message::AttachResult, true, false),
                ]
                .spacing(6)
                .wrap(),
            );
        }
    }
    if ai.execution_mode() == crate::config::ExecutionVisibility::Implicit
        && (busy || !ai.command_log.is_empty())
    {
        content = content.push(command_button(
            if ai.show_execution_log {
                "隐藏执行日志"
            } else {
                "查看执行日志"
            },
            Message::ToggleExecutionLog,
            true,
            false,
        ));
    }
    container(content)
        .padding([6, 8])
        .style(|t| surface(t, dim(t), 6))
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

pub(super) fn command_button(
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
