use iced::{
    Color, Element, Fill, Length,
    widget::{
        Space, column, container, responsive, rich_text, row, scrollable, span, text_editor,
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
        self, ACCENT, ACCENT_SURFACE, FIELD, HOSTS_PANEL, Icon, LARGE_PANEL, MUTED, PANEL, RED,
        SPACE_LG, SPACE_MD, SPACE_SM, TEXT, Type, caption, control::button, heading, icon, input,
        line_height, primary, quiet, raw_text, secondary, selected, type_size, ui_editor, ui_input,
        ui_pick_list, ui_text,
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
                f.write_str(&crate::i18n::localize(match self {
                    Self::$first => $first_label,
                    $(Self::$v => $label),+
                }))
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
        f.write_str(&crate::i18n::localize(match self {
            Self::Original => "保留原色",
            Self::Red => "红色",
            Self::Gold => "金色",
            Self::Green => "绿色",
            Self::Blue => "蓝色",
            Self::Gray => "灰色",
        }))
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
                    rule.name = crate::i18n::localize(&format!(
                        "{} 副本",
                        rule.name.chars().take(58).collect::<String>()
                    ));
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
        responsive(move |size| {
            let layout = EditorLayout::for_width(size.width);
            style::panel::workspace(row![self.rule_panel(layout), self.workspace_panel(layout),])
        })
        .into()
    }

    fn rule_panel(&self, layout: EditorLayout) -> Element<'_, SettingsMessage> {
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
            let active = self.selected == Some(index);
            button(
                row![
                    style::leading_icon(
                        if rule.enabled {
                            Icon::Check
                        } else {
                            Icon::Code
                        },
                        if rule.enabled && active {
                            ACCENT
                        } else {
                            MUTED
                        },
                    ),
                    column![
                        raw_text(&rule.name).wrapping(iced::widget::text::Wrapping::WordOrGlyph),
                        caption(format!(
                            "{} · {} · {}",
                            crate::i18n::localize(if rule.preset.is_some() {
                                "预设"
                            } else {
                                "自定义"
                            }),
                            crate::i18n::localize(if rule.enabled {
                                "已启用"
                            } else {
                                "停用"
                            }),
                            crate::i18n::localize(&rule.kind.to_string()),
                        ))
                        .size(type_size(Type::Small)),
                    ]
                    .spacing(2)
                    .width(Fill),
                ]
                .align_y(iced::Alignment::Start)
                .spacing(u32::from(SPACE_SM)),
            )
            .padding([SPACE_SM, SPACE_SM])
            .width(Fill)
            .style(if active { selected } else { quiet })
            .on_press(wrap(Select(index)))
            .into()
        }))
        .spacing(2);
        let search = style::panel::card(
            container(
                row![
                    icon(Icon::Search, MUTED, 14),
                    ui_input("搜索规则", &self.filter)
                        .style(style::inline_input)
                        .padding([6, 4])
                        .on_input(|value| wrap(Filter(value))),
                ]
                .align_y(iced::Center)
                .spacing(4),
            )
            .padding([0, SPACE_SM])
            .width(Fill),
            FIELD,
            8.0,
        );
        let listing: Element<'_, _> = if visible.is_empty() {
            caption(if self.rules.is_empty() {
                "暂无规则"
            } else {
                "没有匹配的规则"
            })
            .into()
        } else {
            list.into()
        };
        container(style::panel::continuous(
            container(
                column![
                    row![
                        heading("高亮规则")
                            .size(type_size(Type::Section))
                            .width(Fill),
                        command(
                            Icon::Plus,
                            "新建",
                            (self.rules.len() < MAX_RULES).then_some(wrap(Add)),
                            false
                        ),
                    ]
                    .spacing(4)
                    .align_y(iced::Center),
                    search,
                    caption(format!(
                        "{} / {} 条 · {count} 条启用",
                        visible.len(),
                        self.rules.len()
                    ))
                    .size(type_size(Type::Small)),
                    scrollable(listing).height(Fill).width(Fill),
                    row![
                        command(
                            Icon::Copy,
                            "复制",
                            (self.selected.is_some() && self.rules.len() < MAX_RULES)
                                .then_some(wrap(Duplicate)),
                            false
                        ),
                        command(
                            Icon::Trash,
                            "删除",
                            self.selected.map(|_| wrap(Delete)),
                            false
                        ),
                    ]
                    .spacing(4)
                    .wrap(),
                    command(
                        Icon::Plus,
                        "补回缺失预设",
                        Some(wrap(RestorePresets)),
                        false
                    ),
                    caption("不会覆盖已编辑或停用的规则").size(type_size(Type::Small)),
                ]
                .spacing(u32::from(SPACE_SM))
                .height(Fill),
            )
            .padding(layout.inset)
            .width(Fill)
            .height(Fill)
            .into(),
            HOSTS_PANEL,
        ))
        .width(Length::Fixed(layout.sidebar))
        .height(Fill)
        .into()
    }

    fn workspace_panel(&self, layout: EditorLayout) -> Element<'_, SettingsMessage> {
        use Message::*;
        let form: Element<'_, SettingsMessage> =
            if let Some(rule) = self.selected.and_then(|i| self.rules.get(i)) {
                let name = field("规则名称", field_input("名称", &rule.name, Name));
                let pattern = field(
                    "匹配内容",
                    field_input("正则或普通文本", &rule.pattern, Pattern),
                );
                let kind = field(
                    "匹配方式",
                    ui_pick_list(self::Kind::ALL, Some(rule.kind), |v| wrap(Kind(v))),
                );
                let coverage = field(
                    "高亮范围",
                    ui_pick_list(self::Coverage::ALL, Some(rule.coverage), |v| {
                        wrap(Coverage(v))
                    }),
                );
                let scope = field(
                    "应用范围",
                    ui_pick_list(self::Scope::ALL, Some(rule.scope), |v| wrap(Scope(v))),
                );
                let match_fields = if layout.compact {
                    column![
                        row![name, kind].spacing(u32::from(SPACE_SM)),
                        pattern,
                        row![coverage, scope].spacing(u32::from(SPACE_SM))
                    ]
                } else {
                    column![
                        row![name, pattern].spacing(u32::from(SPACE_SM)),
                        row![kind, coverage, scope].spacing(u32::from(SPACE_SM))
                    ]
                };
                let priority = field("优先级", field_input("0", &rule.priority, Priority));
                let fg = field(
                    "文字颜色",
                    column![
                        field_input("保留原色 / #RRGGBB", &rule.foreground, Foreground),
                        ui_pick_list(Swatch::ALL, None::<Swatch>, |v| wrap(Foreground(v.value())))
                            .placeholder(crate::i18n::localize("常用文字颜色")),
                    ]
                    .spacing(4),
                );
                let bg = field(
                    "背景颜色",
                    column![
                        field_input("保留原色 / #RRGGBB", &rule.background, Background),
                        ui_pick_list(Swatch::ALL, None::<Swatch>, |v| wrap(Background(v.value())))
                            .placeholder(crate::i18n::localize("常用背景颜色")),
                    ]
                    .spacing(4),
                );
                let color_fields = if layout.compact {
                    column![priority, row![fg, bg].spacing(u32::from(SPACE_SM))]
                        .spacing(u32::from(SPACE_SM))
                } else {
                    column![row![priority, fg, bg].spacing(u32::from(SPACE_SM))]
                };
                column![
                    section(
                        Icon::Search,
                        "匹配规则",
                        match_fields
                            .spacing(u32::from(SPACE_SM))
                            .push(caption("适用于普通终端；Vim、top 等备用屏幕保留原样。"))
                    ),
                    section(
                        Icon::Pencil,
                        "高亮样式",
                        column![
                            color_fields,
                            caption("优先级越大越先匹配，留空保留终端原色。"),
                            row![
                                column![
                                    switch("启用", rule.enabled, Enabled),
                                    switch("粗体", rule.bold, Bold)
                                ]
                                .width(Fill)
                                .spacing(u32::from(SPACE_SM)),
                                column![
                                    switch("区分大小写", rule.case_sensitive, Case),
                                    switch("下划线", rule.underline, Underline)
                                ]
                                .width(Fill)
                                .spacing(u32::from(SPACE_SM)),
                            ]
                            .spacing(u32::from(SPACE_SM)),
                        ]
                        .spacing(u32::from(SPACE_SM))
                    ),
                ]
                .spacing(u32::from(SPACE_MD))
                .into()
            } else {
                section(
                    Icon::Search,
                    "匹配规则",
                    caption("还没有规则。可以新建或补回预设。"),
                )
            };
        let (preview, matches) = self.preview();
        let preview_mode = ui_pick_list(self::PreviewMode::ALL, Some(self.preview_mode), |m| {
            wrap(PreviewMode(m))
        });
        let preview_theme = ui_pick_list(self::PreviewTheme::ALL, Some(self.preview_theme), |m| {
            wrap(PreviewTheme(m))
        });
        let preview_target =
            ui_pick_list(self::PreviewTarget::ALL, Some(self.preview_target), |m| {
                wrap(PreviewTarget(m))
            });
        let preview_controls: Element<'_, _> = if layout.compact {
            column![
                row![preview_mode, preview_theme].spacing(u32::from(SPACE_SM)),
                preview_target
            ]
            .spacing(u32::from(SPACE_SM))
            .into()
        } else {
            row![preview_mode, preview_theme, preview_target]
                .spacing(u32::from(SPACE_SM))
                .into()
        };
        let mut body = column![
            form,
            section(
                Icon::Terminal,
                "实时预览",
                column![
                    caption("测试文本仅用于预览，不会发送到终端。"),
                    ui_editor(&self.preview_text)
                        .height(94)
                        .on_action(|a| wrap(PreviewEdit(a))),
                    preview_controls,
                    preview,
                    caption(format!("样例命中 {matches} 处 · 保存后应用到终端"))
                        .size(type_size(Type::Small)),
                ]
                .spacing(u32::from(SPACE_SM))
            ),
        ]
        .spacing(u32::from(SPACE_MD));
        if let Err(error) = &self.preview_plan {
            body = body.push(ui_text(error).style(RED.text_style()));
        }
        if let Some(import) = &self.import_text {
            body = body.push(section(
                Icon::Download,
                "合并导入",
                column![
                    caption("粘贴导出的规则 JSON；保留现有规则。"),
                    ui_editor(import)
                        .height(100)
                        .on_action(|a| wrap(ImportEdit(a))),
                    command(Icon::Plus, "合并到草稿", Some(wrap(MergeImport)), false),
                ]
                .spacing(u32::from(SPACE_SM)),
            ));
        }
        let copy = serde_json::to_string_pretty(&Stored {
            rules: self.rules.clone(),
        })
        .ok();
        let footer = row![
            row![
                command(Icon::Download, "合并导入", Some(wrap(ShowImport)), false),
                command(
                    Icon::Copy,
                    "复制 JSON",
                    copy.map(SettingsMessage::Copy),
                    false
                ),
            ]
            .spacing(4),
            Space::new().width(Fill),
            row![
                command(Icon::Close, "取消", Some(SettingsMessage::Back), false),
                command(Icon::Check, "保存并应用", Some(wrap(Save)), true),
            ]
            .spacing(4),
        ]
        .spacing(4)
        .align_y(iced::Center);
        let header = row![
            style::panel::card(
                container(icon(Icon::Code, ACCENT, 21)).padding(9),
                ACCENT_SURFACE,
                9.0
            ),
            column![
                caption("设置 / 终端").size(type_size(Type::Small)),
                heading("终端自定义高亮").size(type_size(Type::Title)),
            ]
            .spacing(3)
            .width(Fill),
        ]
        .spacing(u32::from(SPACE_MD))
        .align_y(iced::Center);
        let mut page = column![header, scrollable(body).height(Fill).width(Fill), footer,]
            .spacing(u32::from(SPACE_MD))
            .height(Fill);
        if let Some(notice) = &self.notice {
            page = page.push(caption(notice));
        }
        style::panel::continuous(
            container(page)
                .padding(layout.inset)
                .width(Fill)
                .height(Fill)
                .into(),
            LARGE_PANEL,
        )
    }

    fn preview(&self) -> (Element<'_, SettingsMessage>, usize) {
        let sample = self.preview_text.text();
        let font = config::typography().font();
        let palette =
            crate::system::terminal::color_palette(self.preview_theme == PreviewTheme::Light);
        let background = preview_color(&palette.background, Color::BLACK);
        let fg = preview_color(&palette.foreground, Color::WHITE);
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
                rich_text::<(), _, _, _>(chunks)
                    .size(type_size(Type::Body))
                    .line_height(line_height())
                    .into()
            })
            .collect::<Vec<Element<'_, SettingsMessage>>>();
        (
            style::panel::card(
                container(
                    scrollable(column(lines).spacing(1).width(Fill))
                        .height(116)
                        .width(Fill),
                )
                .padding(SPACE_SM)
                .width(Fill),
                background.into(),
                8.0,
            ),
            count,
        )
    }
}

fn preview_color(hex: &str, fallback: Color) -> Color {
    hex.strip_prefix('#')
        .and_then(|digits| u32::from_str_radix(digits, 16).ok())
        .map_or(fallback, |rgb| {
            Color::from_rgb8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
        })
}

fn wrap(message: Message) -> SettingsMessage {
    SettingsMessage::Highlight(message)
}

#[derive(Clone, Copy)]
struct EditorLayout {
    compact: bool,
    inset: u16,
    sidebar: f32,
}

impl EditorLayout {
    fn for_width(width: f32) -> Self {
        let compact = width < 840.0;
        Self {
            compact,
            inset: if compact { SPACE_MD } else { SPACE_LG },
            sidebar: if compact { 166.0 } else { 220.0 },
        }
    }
}

fn section<'a>(
    glyph: Icon,
    title: &'static str,
    body: impl Into<Element<'a, SettingsMessage>>,
) -> Element<'a, SettingsMessage> {
    style::panel::card(
        container(
            column![
                row![
                    icon(glyph, ACCENT, 16),
                    heading(title).size(type_size(Type::Section))
                ]
                .align_y(iced::Center)
                .spacing(u32::from(SPACE_SM)),
                body.into(),
            ]
            .spacing(u32::from(SPACE_MD)),
        )
        .padding(SPACE_MD)
        .width(Fill),
        PANEL,
        10.0,
    )
}

fn command<'a>(
    glyph: Icon,
    label: &'static str,
    message: Option<SettingsMessage>,
    emphasis: bool,
) -> Element<'a, SettingsMessage> {
    button(
        row![
            icon(
                glyph,
                if emphasis {
                    style::ON_PRIMARY.into()
                } else {
                    MUTED
                },
                13
            ),
            ui_text(label).size(type_size(Type::Body)),
        ]
        .align_y(iced::Center)
        .spacing(4),
    )
    .compact()
    .style(if emphasis { primary } else { secondary })
    .padding([4, SPACE_SM])
    .on_press_maybe(message)
    .into()
}

fn field_input<'a>(
    placeholder: &'static str,
    value: &'a str,
    on_input: impl Fn(String) -> Message + 'a,
) -> Element<'a, SettingsMessage> {
    ui_input(placeholder, value)
        .padding([6, SPACE_SM])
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
        .font(config::typography().font())
        .text_size(type_size(Type::Body))
        .text_line_height(line_height())
        .text_shaping(iced::widget::text::Shaping::Advanced)
        .on_toggle(move |value| wrap(on_toggle(value)))
        .into()
}
