use super::{Assistant, Message, Mode, Model, PROMPT_ID, Pane, SEARCH_ID, Target};
use crate::{
    config,
    style::{
        self, ACCENT, BORDER, FIELD, Icon, MUTED, SUCCESS, TEXT, caption, heading, icon, quiet,
        secondary, surface, ui_input, ui_text,
    },
};
use iced::{
    Border, Center, Color, Element, Fill, Theme, color,
    widget::{
        Space, button, checkbox, column, container, pick_list, row, rule, scrollable, sensor,
        text::Wrapping, text_editor, text_input, tooltip,
    },
};

fn workspace_color(theme: &Theme) -> Color {
    if style::is_light(theme) {
        color!(0xffffff)
    } else {
        color!(0x171719)
    }
}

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

pub(super) fn render(ai: &Assistant) -> Element<'_, Message> {
    let compact = ai.width < 940.;
    let mut layout = row![].width(Fill).height(Fill);
    if ai.history {
        layout = layout
            .push(sidebar(ai, compact))
            .push(rule::vertical(1).style(divider));
    }
    let body = container(layout.push(workspace(ai, compact)))
        .width(Fill)
        .height(Fill)
        .style(|t| surface(t, workspace_color(t), 0));
    sensor(body)
        .key("ai-assistant")
        .anticipate(2)
        .on_show(|s| Message::Resize(s.width))
        .on_resize(|s| Message::Resize(s.width))
        .into()
}

fn sidebar(ai: &Assistant, compact: bool) -> Element<'_, Message> {
    let width = if compact { 212 } else { 280 };
    let heading_row = row![
        column![heading("AI").size(22), caption("对话工作区").size(11)]
            .spacing(2)
            .width(Fill),
        action_icon(
            Icon::Trash,
            "清空对话历史",
            (!ai.chats.is_empty()).then_some(Message::RequestClearHistory)
        ),
    ]
    .align_y(Center)
    .padding([0, 4]);
    let create = button(
        container(
            row![icon(Icon::Plus, TEXT, 14), heading("新建对话").size(12)]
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
        .size(12)
        .padding([5, 4])
        .on_input(Message::Search)
        .style(|t, s| text_input::Style {
            background: FIELD.resolve(t).into(),
            border: Border::default(),
            ..style::input(t, s)
        });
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
                row![icon(Icon::Notebook, leading, 14), heading(title).size(12)]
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
        items = items.push(container(caption("没有匹配的会话").size(11)).padding([6, 5]));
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
        caption("当前没有正在生成的回答").size(11).width(Fill),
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

fn workspace(ai: &Assistant, compact: bool) -> Element<'_, Message> {
    let tools_toggle = checkbox(ai.tools)
        .label(if compact {
            "内置工具"
        } else {
            "oShell 内置工具"
        })
        .on_toggle(Message::SetTools)
        .size(14)
        .text_size(11)
        .spacing(5);
    let controls = row![
        icon(Icon::Sparkles, MUTED, 17),
        heading("AI 助手").size(13),
        action_icon(
            Icon::Clock,
            if ai.history {
                "隐藏会话"
            } else {
                "显示会话"
            },
            Some(Message::ToggleHistory)
        ),
        action_icon(Icon::Plus, "新对话", Some(Message::New)),
    ]
    .spacing(7)
    .align_y(Center);
    let target = pick_list(
        [Target::None, Target::LocalPreview],
        Some(ai.target),
        Message::SetTarget,
    )
    .padding([5, 8])
    .width(if compact { 161 } else { 206 })
    .text_size(12);
    let tools = row![target, Space::new().width(Fill), tools_toggle]
        .align_y(Center)
        .spacing(6);
    let header = if compact {
        column![controls, tools].spacing(4)
    } else {
        column![row![controls, tools].spacing(10).align_y(Center)]
    };
    let header = container(header)
        .padding([8, 16])
        .width(Fill)
        .style(|t| surface(t, workspace_color(t), 0));
    let thread = match ai.active.and_then(|index| ai.chats.get(index)) {
        Some(chat) => transcript(chat),
        None => prompts(ai.mode),
    };
    let middle = scrollable(centered(thread, 848, [7, 16]))
        .height(Fill)
        .id("ai-preview-thread");
    column![
        header,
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
        Pane::Options => container(
            column![
                row![
                    heading("AI 选项").width(Fill),
                    action_icon(Icon::Close, "关闭", Some(Message::Dismiss))
                ]
                .align_y(Center),
                caption("当前仅为界面预览。模型、终端与工具都未接入。").size(11)
            ]
            .spacing(3),
        )
        .padding([5, 9])
        .width(Fill)
        .style(|t| surface(t, dim(t), 6))
        .into(),
        Pane::ConfirmClearHistory => container(
            column![
                heading("清空本次会话历史？").size(13),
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

fn prompts(mode: Mode) -> Element<'static, Message> {
    let (title, explanation, samples) = match mode {
        Mode::Agent => (
            "让 Agent 调用 oShell 工具",
            "选择建议开始对话。当前为原型，不会查询已保存的服务器或访问终端。",
            [
                (
                    "核对已保存的服务器",
                    "帮我核对这些服务器哪些已经保存在主机库中。",
                ),
                ("解释命令或报错", "帮我解释这条命令或报错。"),
                ("整理说明或翻译", "帮我整理这段说明，并给出一版清晰的翻译。"),
            ],
        ),
        Mode::Ops => (
            "让 AI 协助运维",
            "从排查问题或整理命令开始。当前为原型，不会在任何终端运行命令。",
            [
                ("排查服务启动失败", "给我一份排查服务启动失败的检查清单。"),
                ("解释命令参数", "帮我解释下面的命令及参数。"),
                ("整理部署步骤", "把这些部署步骤整理成检查清单。"),
            ],
        ),
        Mode::General => (
            "和 AI 聊一聊",
            "试试从总结、解释或翻译开始。当前为原型，模型尚未接入。",
            [
                ("总结一段内容", "将这段内容提炼成三个要点。"),
                ("解释一个概念", "用简单的话解释这个概念。"),
                ("整理说明或翻译", "帮我整理这段说明，并给出一版清晰的翻译。"),
            ],
        ),
    };
    let mut content = column![
        heading(title).size(16),
        container(caption(explanation).size(12)).padding([6, 0]),
    ]
    .spacing(7)
    .width(Fill);
    for (label, prompt) in samples {
        content = content.push(
            button(heading(label).size(12))
                .padding([9, 12])
                .width(Fill)
                .on_press(Message::UsePrompt(prompt))
                .style(|t, s| {
                    if matches!(s, button::Status::Hovered | button::Status::Pressed) {
                        secondary(t, s)
                    } else {
                        quiet(t, s).with_background(dim(t))
                    }
                }),
        );
    }
    content.into()
}

fn transcript(chat: &super::Chat) -> Element<'_, Message> {
    let mut content = column![heading("当前对话").size(15)]
        .spacing(12)
        .width(Fill);
    for prompt in &chat.prompts {
        content = content.push(
            container(
                column![
                    heading("你").size(11),
                    ui_text(prompt).size(12).wrapping(Wrapping::WordOrGlyph),
                ]
                .spacing(6),
            )
            .padding([8, 12])
            .width(Fill)
            .style(|t| surface(t, dim(t), 8)),
        );
    }
    content
        .push(caption("已记录到本次会话。原型未接入模型，不会发送请求。").size(11))
        .into()
}

fn composer(ai: &Assistant, compact: bool) -> Element<'_, Message> {
    let ready = !ai.draft.text().trim().is_empty();
    let model = pick_list(
        [Model::Default, Model::Custom],
        Some(ai.model),
        Message::SetModel,
    )
    .padding([4, 8])
    .text_size(11);
    let current = match ai.target {
        Target::None => "当前未选择终端。原型不会读取或写入终端，也不会发送问题。",
        Target::LocalPreview => "当前选择了本地终端（演示）。原型不会建立连接或发送问题。",
    };
    let note = if compact {
        "未接入模型"
    } else {
        "AI 与 Agent 暂未接入模型"
    };
    let state = row![
        ui_text("●").size(9).style(MUTED.text_style()),
        caption(note).size(11).width(Fill),
        model
    ]
    .align_y(Center)
    .spacing(5);
    let editor = text_editor(&ai.draft)
        .id(PROMPT_ID)
        .placeholder("例如：核对这些服务器哪些已经保存在主机库中")
        .height(if compact { 64 } else { 84 })
        .size(12)
        .padding([8, 10])
        .font(config::typography().font())
        .line_height(style::line_height())
        .on_action(Message::Edit)
        .style(|t, s| text_editor::Style {
            background: dim(t).into(),
            border: Border {
                color: BORDER.resolve(t).scale_alpha(0.55),
                width: 1.,
                radius: 10.0.into(),
            },
            value: TEXT.resolve(t),
            placeholder: MUTED.resolve(t),
            ..text_editor::default(t, s)
        });
    column![
        rule::horizontal(1).style(divider),
        caption(current).size(11),
        state,
        editor,
        row![
            command_button("生成建议", Message::Submit, ready, true),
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
    button(container(label.size(11)).center_x(Fill))
        .width(Fill)
        .padding([5, 2])
        .style(if active { secondary } else { quiet })
        .on_press(Message::SwitchMode(mode))
        .into()
}

fn bordered(theme: &Theme, status: button::Status, regular: bool) -> button::Style {
    let base = if regular {
        secondary(theme, status)
    } else {
        quiet(theme, status)
    };
    button::Style {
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
            .padding(5)
            .style(quiet)
            .on_press_maybe(msg),
        container(caption(label).size(11))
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
        row![icon(kind, MUTED, 13), caption(label).size(11)]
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
    button(ui_text(label).size(12))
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
