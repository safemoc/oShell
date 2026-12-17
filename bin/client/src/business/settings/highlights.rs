use crate::style::control::animated as animated_button;
use iced::{
    Color, Element, Fill, Length,
    widget::{
        Space, column, container, pick_list, rich_text, row, scrollable, span, text_editor,
        toggler,
    },
};

use super::Message as SettingsMessage;
use crate::{
    business::terminal_highlights::{
        Coverage, Kind, MAX_DOCUMENT, MAX_RULES, Plan, Rule, SAMPLE, Scope, Stored, presets,
    },
    config,
    style::{
        self, PANEL, RED, TEXT, caption, heading, input, primary, quiet, secondary, selected,
        surface, ui_input, ui_text,
    },
};

#[derive(Clone, Debug)]
pub(crate) enum Message {
    Filter(String),
    Select(usize),
    Name(String),
    Pattern(String),
    Kind(Kind),
    Coverage(Coverage),
    Scope(Scope),
    Priority(String),
    Foreground(String),
    Background(String),
    Enabled(bool),
    Case(bool),
    Bold(bool),
    Underline(bool),
    Add,
    Duplicate,
    Delete,
    RestorePresets,
    PreviewEdit(text_editor::Action),
    PreviewMode(PreviewMode),
    PreviewTheme(PreviewTheme),
    PreviewTarget(PreviewTarget),
    ShowImport,
    ImportEdit(text_editor::Action),
    MergeImport,
    Save,
}

macro_rules! preview_choices {
    ($name:ident, $first:ident: $first_label:literal, $($v:ident: $label:literal),+) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub(crate) enum $name {
            #[default]
            $first,
            $($v),+
        }
        impl $name {
            const ALL: &'static [Self] = &[Self::$first, $(Self::$v),+];
        }
        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(match self {
                    Self::$first => $first_label,
                    $(Self::$v => $label),+
                })
            }
        }
    };
}

preview_choices!(PreviewMode, Current: "当前规则", All: "全部规则");
preview_choices!(PreviewTheme, Dark: "深色终端", Light: "浅色终端");
preview_choices!(PreviewTarget, Remote: "远程 · 普通", Local: "本地 · 普通", Alternate: "备用屏幕 · 不高亮");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Swatch {
    Original,
    Red,
    Gold,
    Green,
    Blue,
    Gray,
}

impl Swatch {
    const ALL: &'static [Self] = &[
        Self::Original,
        Self::Red,
        Self::Gold,
        Self::Green,
        Self::Blue,
        Self::Gray,
    ];
    fn value(self) -> String {
        match self {
            Self::Original => "",
            Self::Red => "#E06C75",
            Self::Gold => "#E5C07B",
            Self::Green => "#98C379",
            Self::Blue => "#61AFEF",
            Self::Gray => "#9DA8BC",
        }
        .into()
    }
}

impl std::fmt::Display for Swatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Original => "保留原色",
            Self::Red => "红色",
            Self::Gold => "金色",
            Self::Green => "绿色",
            Self::Blue => "蓝色",
            Self::Gray => "灰色",
        })
    }
}

pub(super) struct Editor {
    saved: Vec<Rule>,
    rules: Vec<Rule>,
    selected: Option<usize>,
    filter: String,
    preview_text: text_editor::Content,
    preview_mode: PreviewMode,
    preview_theme: PreviewTheme,
    preview_target: PreviewTarget,
    preview_plan: Result<Plan, String>,
    notice: Option<String>,
    import_text: Option<text_editor::Content>,
    applied: Option<Plan>,
}

impl Default for Editor {
    fn default() -> Self {
        let saved = config::terminal_highlights();
        let mut editor = Self {
            rules: saved.clone(),
            selected: (!saved.is_empty()).then_some(0),
            saved,
            filter: String::new(),
            preview_text: text_editor::Content::with_text(SAMPLE),
            preview_mode: PreviewMode::default(),
            preview_theme: PreviewTheme::default(),
            preview_target: PreviewTarget::default(),
            preview_plan: Ok(Plan::default()),
            notice: None,
            import_text: None,
            applied: None,
        };
        editor.rebuild();
        editor
    }
}

impl Editor {
    pub(super) fn discard(&mut self) {
        self.rules = self.saved.clone();
        self.selected = (!self.rules.is_empty()).then_some(0);
        self.filter.clear();
        self.notice = None;
        self.import_text = None;
        self.rebuild();
    }

    pub(super) fn take_applied(&mut self) -> Option<Plan> {
        self.applied.take()
    }

    fn rebuild(&mut self) {
        self.preview_plan = if self.preview_mode == PreviewMode::Current {
            self.selected.and_then(|i| self.rules.get(i)).map_or_else(
                || Ok(Plan::default()),
                |rule| Plan::compile(std::slice::from_ref(rule)),
            )
        } else {
            Plan::compile(&self.rules)
        };
    }

    fn merge(&mut self) -> Result<usize, String> {
        let input = self.import_text.as_ref().ok_or("请先贴入规则 JSON")?.text();
        if input.len() > MAX_DOCUMENT {
            return Err("规则文件过大".into());
        }
        let incoming: Stored = serde_json::from_str(&input).map_err(|_| "无法读取规则 JSON")?;
        Plan::compile(&incoming.rules)?;
        let mut merged = self.rules.clone();
        for rule in incoming.rules {
            if !merged
                .iter()
                .any(|old| *old == rule || (rule.preset.is_some() && old.preset == rule.preset))
            {
                merged.push(rule);
            }
        }
        Plan::compile(&merged)?;
        let added = merged.len() - self.rules.len();
        self.rules = merged;
        if self.selected.is_none() && !self.rules.is_empty() {
            self.selected = Some(0);
        }
        self.import_text = None;
        Ok(added)
    }

    pub(super) fn update(&mut self, message: Message) {
        use Message::*;
        self.notice = None;
        match message {
            Filter(value) => {
                self.filter = value.chars().take(128).collect();
                return;
            }
            Select(index) => self.selected = self.rules.get(index).map(|_| index),
            Add | Duplicate if self.rules.len() < MAX_RULES => {
                let mut rule = if matches!(message, Duplicate) {
                    let Some(rule) = self.selected.and_then(|i| self.rules.get(i)) else {
                        return;
                    };
                    rule.clone()
                } else {
                    Rule::default()
                };
                if matches!(message, Duplicate) {
                    rule.name = format!("{} 副本", rule.name.chars().take(58).collect::<String>());
                    rule.preset = None;
                }
                self.filter.clear();
                self.selected = Some(self.rules.len());
                self.rules.push(rule);
            }
            Delete => {
                if let Some(index) = self.selected.filter(|i| *i < self.rules.len()) {
                    self.rules.remove(index);
                    self.selected =
                        (!self.rules.is_empty()).then(|| index.min(self.rules.len() - 1));
                }
            }
            RestorePresets => {
                let missing: Vec<_> = presets()
                    .into_iter()
                    .filter(|rule| !self.rules.iter().any(|old| old.preset == rule.preset))
                    .collect();
                if self.rules.len() + missing.len() > MAX_RULES {
                    self.notice =
                        Some(format!("补齐后会超过 {MAX_RULES} 条，请先减少自定义规则。"));
                    return;
                }
                self.rules.extend(missing);
                if self.selected.is_none() {
                    self.selected = Some(0);
                }
            }
            PreviewEdit(edit) => {
                self.preview_text.perform(edit);
                if self.preview_text.text().len() > 8192 {
                    self.preview_text = text_editor::Content::with_text(SAMPLE);
                    self.notice = Some("测试文本最多 8 KiB。".into());
                }
                return;
            }
            PreviewMode(mode) => self.preview_mode = mode,
            PreviewTheme(theme) => {
                self.preview_theme = theme;
                return;
            }
            PreviewTarget(target) => {
                self.preview_target = target;
                return;
            }
            ShowImport => {
                self.import_text = if self.import_text.is_some() {
                    None
                } else {
                    Some(text_editor::Content::new())
                };
                return;
            }
            ImportEdit(edit) => {
                if let Some(content) = self.import_text.as_mut() {
                    content.perform(edit);
                    if content.text().len() > MAX_DOCUMENT {
                        self.import_text = Some(text_editor::Content::new());
                        self.notice = Some("规则 JSON 超过大小限制。".into());
                    }
                }
                return;
            }
            MergeImport => {
                self.notice = Some(match self.merge() {
                    Ok(count) => format!("已合并 {count} 条，保存后生效。"),
                    Err(error) => error,
                });
            }
            Save => {
                self.notice = Some(match Plan::compile(&self.rules) {
                    Ok(plan) => match config::save_terminal_highlights(&self.rules) {
                        Ok(()) => {
                            self.saved = self.rules.clone();
                            self.applied = Some(plan);
                            "已保存，当前与新开的终端立即生效。".into()
                        }
                        Err(error) => format!("无法保存：{error}"),
                    },
                    Err(error) => error,
                });
                return;
            }
            other => {
                let Some(rule) = self.selected.and_then(|i| self.rules.get_mut(i)) else {
                    return;
                };
                match other {
                    Name(v) => rule.name = v.chars().take(64).collect(),
                    Pattern(v) => rule.pattern = v.chars().take(512).collect(),
                    Kind(v) => rule.kind = v,
                    Coverage(v) => rule.coverage = v,
                    Scope(v) => rule.scope = v,
                    Priority(v) => rule.priority = v.chars().take(8).collect(),
                    Foreground(v) => rule.foreground = v.chars().take(12).collect(),
                    Background(v) => rule.background = v.chars().take(12).collect(),
                    Enabled(v) => rule.enabled = v,
                    Case(v) => rule.case_sensitive = v,
                    Bold(v) => rule.bold = v,
                    Underline(v) => rule.underline = v,
                    _ => return,
                }
            }
        }
        self.rebuild();
    }

    pub(super) fn view(&self) -> Element<'_, SettingsMessage> {
        use Message::*;
        let query = self.filter.trim().to_lowercase();
        let visible = self
            .rules
            .iter()
            .enumerate()
            .filter(|(_, rule)| {
                query.is_empty()
                    || rule.name.to_lowercase().contains(&query)
                    || rule.pattern.to_lowercase().contains(&query)
            })
            .collect::<Vec<_>>();
        let count = self.rules.iter().filter(|rule| rule.enabled).count();
        let list = column(visible.iter().map(|&(index, rule)| {
            animated_button(
                column![
                    ui_text(format!(
                        "{} {}",
                        if rule.enabled { "✓" } else { "○" },
                        rule.name
                    ))
                    .size(13),
                    caption(format!(
                        "{} · {} · {}",
                        if rule.preset.is_some() {
                            "预设"
                        } else {
                            "自定义"
                        },
                        if rule.enabled { "已启用" } else { "停用" },
                        rule.kind
                    )),
                ]
                .spacing(3),
            )
            .width(Fill)
            .padding([5, 8])
            .style(if self.selected == Some(index) {
                selected
            } else {
                quiet
            })
            .on_press(wrap(Select(index)))
            .into()
        }))
        .spacing(2);
        let left = column![
            ui_text("查找高亮规则"),
            field_input("搜索规则名称或内容", &self.filter, Filter),
            caption(format!(
                "{} / {} 条规则 · {count} 条启用",
                visible.len(),
                self.rules.len()
            )),
            scrollable(list).height(Fill),
            row![
                action("＋ 新建", (self.rules.len() < MAX_RULES).then_some(Add)),
                action(
                    "复制",
                    (self.selected.is_some() && self.rules.len() < MAX_RULES).then_some(Duplicate)
                ),
                action("删除", self.selected.map(|_| Delete)),
            ]
            .spacing(4)
            .wrap(),
            action("＋ 补回缺失预设", Some(RestorePresets)),
            caption("保留已有规则的修改与停用状态"),
        ]
        .spacing(7)
        .height(Fill);
        let form: Element<'_, SettingsMessage> = if let Some(rule) =
            self.selected.and_then(|i| self.rules.get(i))
        {
            column![
                row![
                    field("规则名称", field_input("名称", &rule.name, Name)),
                    field(
                        "匹配内容",
                        field_input("正则或普通文本", &rule.pattern, Pattern)
                    )
                ]
                .spacing(7),
                row![
                    field(
                        "匹配方式",
                        pick_list(self::Kind::ALL, Some(rule.kind), |v| wrap(Kind(v))).width(Fill)
                    ),
                    field(
                        "高亮范围",
                        pick_list(self::Coverage::ALL, Some(rule.coverage), |v| wrap(
                            Coverage(v)
                        ))
                        .width(Fill)
                    ),
                    field(
                        "应用范围",
                        pick_list(self::Scope::ALL, Some(rule.scope), |v| wrap(Scope(v)))
                            .width(Fill)
                    ),
                ]
                .spacing(7),
                caption("普通终端生效；Vim、top 等备用屏幕保留原样。"),
                row![
                    field("优先级", field_input("0", &rule.priority, Priority)),
                    field(
                        "文字颜色",
                        field_input("保留原色 / #RRGGBB", &rule.foreground, Foreground)
                    ),
                    field(
                        "背景颜色",
                        field_input("保留原色 / #RRGGBB", &rule.background, Background)
                    ),
                ]
                .spacing(7),
                row![
                    caption("常用颜色").width(Fill),
                    pick_list(Swatch::ALL, None::<Swatch>, |v: Swatch| wrap(Foreground(
                        v.value()
                    )))
                    .placeholder("文字颜色")
                    .width(Fill),
                    pick_list(Swatch::ALL, None::<Swatch>, |v: Swatch| wrap(Background(
                        v.value()
                    )))
                    .placeholder("背景颜色")
                    .width(Fill),
                ]
                .spacing(7)
                .align_y(iced::Center)
                .wrap(),
                caption("优先级越大越先匹配；颜色留空则保留终端原色。"),
                row![
                    column![
                        switch("启用", rule.enabled, Enabled),
                        switch("粗体", rule.bold, Bold)
                    ]
                    .width(Fill)
                    .spacing(5),
                    column![
                        switch("区分大小写", rule.case_sensitive, Case),
                        switch("下划线", rule.underline, Underline)
                    ]
                    .width(Fill)
                    .spacing(5),
                ]
                .spacing(8),
            ]
            .spacing(8)
            .into()
        } else {
            caption("还没有规则。可以新建或补回预设。").into()
        };
        let (preview, matches) = self.preview();
        let mut right = column![
            form,
            heading("测试文本").size(15),
            caption("仅预览，不发送到终端"),
            text_editor(&self.preview_text)
                .height(91)
                .on_action(|a| wrap(PreviewEdit(a))),
            heading("实时效果预览").size(15),
            row![
                pick_list(self::PreviewMode::ALL, Some(self.preview_mode), |m| wrap(
                    PreviewMode(m)
                ))
                .width(Fill),
                pick_list(self::PreviewTheme::ALL, Some(self.preview_theme), |m| wrap(
                    PreviewTheme(m)
                ))
                .width(Fill),
                pick_list(self::PreviewTarget::ALL, Some(self.preview_target), |m| {
                    wrap(PreviewTarget(m))
                })
                .width(Fill),
            ]
            .spacing(5)
            .wrap(),
            preview,
            caption(format!("可见样例命中 {matches} 处 · 保存后应用到终端")),
        ]
        .spacing(8);
        if let Err(error) = &self.preview_plan {
            right = right.push(ui_text(error).style(RED.text_style()));
        }
        if let Some(import) = &self.import_text {
            right = right.push(
                column![
                    caption("粘贴导出的规则 JSON；保留现有规则"),
                    text_editor(import)
                        .height(100)
                        .on_action(|a| wrap(ImportEdit(a))),
                    action("合并到草稿", Some(MergeImport)),
                ]
                .spacing(6),
            );
        }
        let copy = serde_json::to_string_pretty(&Stored {
            rules: self.rules.clone(),
        })
        .ok();
        let footer = row![
            action("合并导入", Some(ShowImport)),
            animated_button(ui_text("复制 JSON").size(13))
                .style(secondary)
                .padding([4, 7])
                .on_press_maybe(copy.map(SettingsMessage::Copy)),
            Space::new().width(Fill),
            animated_button(ui_text("取消").size(13))
                .style(secondary)
                .padding([4, 8])
                .on_press(SettingsMessage::Back),
            animated_button(ui_text("保存并应用").size(13))
                .style(primary)
                .padding([4, 8])
                .on_press(wrap(Save)),
        ]
        .spacing(6)
        .align_y(iced::Center)
        .wrap();
        let mut page = column![
            heading("终端自定义高亮"),
            caption("选择规则、调整样式并预览。保存后才会改变终端输出。"),
            row![
                style::panel::card(
                    container(left)
                        .padding(9)
                        .width(Length::Fixed(217.0))
                        .height(Fill),
                    PANEL,
                    9.0
                ),
                style::panel::card(
                    container(scrollable(right).height(Fill))
                        .padding(10)
                        .width(Fill)
                        .height(Fill),
                    PANEL,
                    9.0
                ),
            ]
            .spacing(8)
            .height(Fill),
            footer,
        ]
        .spacing(8);
        if let Some(notice) = &self.notice {
            page = page.push(caption(notice));
        }
        style::panel::card(
            container(page).width(Fill).height(Fill).padding(12),
            PANEL,
            12.0,
        )
    }

    fn preview(&self) -> (Element<'_, SettingsMessage>, usize) {
        let sample = self.preview_text.text();
        let font = config::typography().font();
        let (background, fg) = if self.preview_theme == PreviewTheme::Dark {
            (Color::from_rgb8(9, 16, 25), Color::from_rgb8(217, 225, 236))
        } else {
            (
                Color::from_rgb8(240, 244, 249),
                Color::from_rgb8(36, 48, 62),
            )
        };
        let mut count = 0;
        let lines = sample
            .lines()
            .take(80)
            .map(|line| {
                let matches = if self.preview_target == PreviewTarget::Alternate {
                    Vec::new()
                } else {
                    self.preview_plan.as_ref().map_or_else(
                        |_| Vec::new(),
                        |plan| plan.spans(line, self.preview_target == PreviewTarget::Remote),
                    )
                };
                count += matches.len();
                let mut bytes = 0;
                let mut chunks = Vec::new();
                for matched in matches {
                    if matched.range.start > bytes {
                        chunks.push(
                            span(line[bytes..matched.range.start].to_owned())
                                .font(font)
                                .color(fg),
                        );
                    }
                    let style = matched.style;
                    bytes = matched.range.end;
                    let bold_font = iced::Font {
                        weight: iced::font::Weight::Bold,
                        ..font
                    };
                    chunks.push(
                        span(line[matched.range].to_owned())
                            .color(style.foreground.unwrap_or(fg))
                            .background_maybe(style.background)
                            .font(if style.bold { bold_font } else { font })
                            .underline(style.underline),
                    );
                }
                chunks.push(span(line[bytes..].to_owned()).font(font).color(fg));
                rich_text::<(), _, _, _>(chunks).size(13).into()
            })
            .collect::<Vec<Element<'_, SettingsMessage>>>();
        (
            container(scrollable(column(lines).spacing(1)).height(112))
                .padding(8)
                .width(Fill)
                .style(move |theme| surface(theme, background, 5))
                .into(),
            count,
        )
    }
}

fn wrap(message: Message) -> SettingsMessage {
    SettingsMessage::Highlight(message)
}

fn action<'a>(label: &'static str, message: Option<Message>) -> Element<'a, SettingsMessage> {
    animated_button(ui_text(label).size(13))
        .style(secondary)
        .padding([4, 7])
        .on_press_maybe(message.map(wrap))
        .into()
}

fn field_input<'a>(
    placeholder: &'static str,
    value: &'a str,
    on_input: impl Fn(String) -> Message + 'a,
) -> Element<'a, SettingsMessage> {
    ui_input(placeholder, value)
        .padding(6)
        .style(input)
        .width(Fill)
        .on_input(move |value| wrap(on_input(value)))
        .into()
}

fn field<'a>(
    label: &'static str,
    widget: impl Into<Element<'a, SettingsMessage>>,
) -> Element<'a, SettingsMessage> {
    column![caption(label).style(TEXT.text_style()), widget.into()]
        .spacing(4)
        .width(Fill)
        .into()
}

fn switch<'a>(
    label: &'static str,
    value: bool,
    on_toggle: impl Fn(bool) -> Message + 'a,
) -> Element<'a, SettingsMessage> {
    toggler(value)
        .label(label)
        .size(16)
        .text_size(13)
        .on_toggle(move |value| wrap(on_toggle(value)))
        .into()
}
