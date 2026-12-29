use crate::config::{CloseBehavior, MultilinePaste};
use crate::i18n::Language;
use crate::shortcuts::{Action as ShortcutAction, Bindings as ShortcutBindings};
use crate::style::{self as style, control::button};
mod appearance;
mod background;
mod highlights;
pub(crate) use background::{Edit as BackgroundEdit, Raster as BackgroundRaster};

pub(crate) use appearance::Edit as AppearanceEdit;
use appearance::Preferences;

use iced::{
    Element, Fill, Task,
    widget::{column, container, row, rule, scrollable},
};

use super::sync;
use crate::style::{
    ACCENT, ACCENT_SURFACE, BORDER, FIELD, HOSTS_PANEL, Icon, MUTED, PANEL, TEXT, caption, card,
    heading, icon, input, quiet, secondary, selected, surface, ui_input, ui_text,
};
use crate::system::autostart::{self, Startup};

const SEARCH_ID: &str = "settings-search";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Section {
    #[default]
    Basic,
    Shortcuts,
    Security,
    Sync,
    About,
}

impl Section {
    const ALL: [Self; 5] = [
        Self::Basic,
        Self::Shortcuts,
        Self::Security,
        Self::Sync,
        Self::About,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Basic => "基础",
            Self::Shortcuts => "快捷键",
            Self::Security => "安全",
            Self::Sync => "云同步",
            Self::About => "关于",
        }
    }

    fn glyph(self) -> Icon {
        match self {
            Self::Basic => Icon::Sliders,
            Self::Shortcuts => Icon::Keyboard,
            Self::Security => Icon::Shield,
            Self::Sync => Icon::Cloud,
            Self::About => Icon::Info,
        }
    }

    fn matches(self, query: &str) -> bool {
        let alias = match self {
            Self::Basic => "常规 外观 general appearance",
            Self::Shortcuts => "快捷 shortcut hotkey keyboard",
            Self::Security => "ssh 安全密钥 security",
            Self::Sync => "同步 sync",
            Self::About => "版本 about version",
        };
        let name = crate::i18n::search_terms(self.name());
        name.contains(query) || alias.contains(query)
    }
}

const BASIC_GROUPS: &[(&str, &[&str])] = &[
    ("终端", &["多行粘贴", "高亮设置"]),
    ("AI 助手", &["AI 助手设置"]),
    ("主题与语言", &["应用主题", "界面强调色", "界面语言"]),
    (
        "启动与功能入口",
        &["显示应用内容", "开机启动", "直接退出", "GPU 硬件加速"],
    ),
    (
        "字体与配置",
        &["软件字体", "编辑器字体", "导入配置文件", "导出配置文件"],
    ),
    (
        "自定义背景",
        &[
            "背景媒体",
            "背景不透明度",
            "内容底色不透明度",
            "填充方式",
            "背景位置",
        ],
    ),
    ("恢复默认", &["恢复应用设置"]),
];

#[derive(Debug, Clone)]
pub(crate) enum Message {
    Section(Section),
    Search(String),
    Open(&'static str),
    Back,
    Appearance(AppearanceEdit),
    Background(BackgroundEdit),
    Sync(sync::Message),
    MultilinePaste(MultilinePaste),
    Highlight(highlights::Message),
    Startup(Startup),
    Gpu(crate::config::GpuMode),
    Language(Language),
    ShowContent(bool),
    AiVisibility(crate::config::ExecutionVisibility),
    AiMode(crate::business::ai::Mode),
    Mcp(crate::business::mcp::Message),
    AiConnection(crate::business::ai::Message),
    CloseBehavior(CloseBehavior),
    ConfigPath(String),
    ShortcutEdited(ShortcutAction, String),
    SaveShortcuts,
    ResetShortcuts,
    ConfirmConfig,
    ApplyConfig,
    CancelConfig,
    Copy(String),
}

pub(crate) struct Settings {
    section: Section,
    search: String,
    entry: Option<&'static str>,
    appearance: Preferences,
    background: background::Background,
    highlights: highlights::Editor,
    sync: sync::Settings,
    startup: Result<Startup, String>,
    gpu: crate::config::GpuMode,
    language: Language,
    show_content: bool,
    config_path: String,
    config_pending: bool,
    config_notice: String,
    imported_paste: Option<MultilinePaste>,
    close_behavior: CloseBehavior,
    shortcuts: ShortcutBindings,
    shortcut_draft: ShortcutBindings,
    shortcut_notice: String,
}

impl Default for Settings {
    fn default() -> Self {
        let shortcuts = crate::config::shortcut_bindings();
        let show_content = crate::config::show_content();
        Self {
            section: Section::default(),
            search: String::new(),
            entry: (!show_content).then_some("显示应用内容"),
            appearance: Preferences::default(),
            background: background::Background::default(),
            highlights: highlights::Editor::default(),
            sync: sync::Settings::default(),
            startup: autostart::get().map_err(|error| error.to_string()),
            gpu: crate::config::gpu_mode(),
            language: crate::config::language(),
            show_content,
            config_path: String::new(),
            config_pending: false,
            config_notice: String::new(),
            imported_paste: None,
            close_behavior: crate::config::close_behavior(),
            shortcut_draft: shortcuts.clone(),
            shortcuts,
            shortcut_notice: String::new(),
        }
    }
}

impl Settings {
    pub(crate) fn ai_mode_feedback(&mut self, result: Result<(), String>) {
        self.config_notice = match result {
            Ok(()) => "已保存，立即生效。".into(),
            Err(error) => error,
        };
    }

    pub(crate) fn reload_from_config(&mut self) {
        self.appearance = Preferences::default();
        self.highlights = highlights::Editor::default();
        self.gpu = crate::config::gpu_mode();
        self.language = crate::config::language();
        self.show_content = crate::config::show_content();
        crate::i18n::set_language(self.language);
        self.close_behavior = crate::config::close_behavior();
        let shortcuts = crate::config::shortcut_bindings();
        self.shortcuts = shortcuts.clone();
        self.shortcut_draft = shortcuts;
        self.imported_paste = Some(crate::config::multiline_paste());
    }

    pub(crate) fn take_highlight_plan(&mut self) -> Option<super::terminal_highlights::Plan> {
        self.highlights.take_applied()
    }

    pub(crate) fn shortcuts(&self) -> &ShortcutBindings {
        &self.shortcuts
    }

    pub(crate) fn show_content(&self) -> bool {
        self.show_content
    }

    pub(crate) fn appearance(&self) -> crate::config::Appearance {
        self.appearance.palette
    }

    pub(crate) fn background_layer(&self) -> Option<BackgroundRaster> {
        self.background.layer()
    }

    pub(crate) fn panel_opacity(&self) -> u8 {
        self.background.panel_opacity().unwrap_or_else(|| {
            let appearance = self.appearance();
            if appearance.light && appearance.tone == crate::config::PaletteTone::Neutral {
                // Reveal the single window-wide gradient behind workspace panes.
                0
            } else {
                100
            }
        })
    }

    pub(crate) fn import_background(&mut self, picker: bool) -> Task<Message> {
        self.background.import(picker).map(Message::Background)
    }

    pub(crate) fn close_behavior(&self) -> CloseBehavior {
        self.close_behavior
    }

    pub(crate) fn save_close_behavior(&mut self, value: CloseBehavior) -> bool {
        self.config_notice = match crate::config::save_close_behavior(value) {
            Ok(()) => {
                self.close_behavior = value;
                "已保存，下次点叉号时生效。".into()
            }
            Err(error) => {
                self.config_notice = format!("未保存：{error}");
                return false;
            }
        };
        true
    }

    pub(crate) fn update(&mut self, message: Message) {
        if matches!(
            message,
            Message::Section(_) | Message::Search(_) | Message::Open(_) | Message::Back
        ) {
            self.config_pending = false;
            self.config_notice.clear();
            self.background.abandon_draft();
            if self.entry == Some("高亮设置") && !matches!(message, Message::Open("高亮设置"))
            {
                self.highlights.discard();
            }
        }
        match message {
            Message::Section(section) => {
                if section != Section::Sync {
                    self.sync.discard_input();
                }
                self.section = section;
                self.search.clear();
                self.entry = None;
            }
            Message::Search(query) => {
                if !query.trim().is_empty() {
                    self.sync.discard_input();
                }
                self.search = query;
                self.entry = None;
            }
            Message::Open(entry) => {
                self.section = Section::Basic;
                self.search.clear();
                self.entry = Some(entry);
                if entry == "开机启动" {
                    self.startup = autostart::get().map_err(|error| error.to_string());
                }
            }
            Message::Highlight(message) => self.highlights.update(message),
            Message::Back => {
                self.entry = None;
                self.sync.discard_input();
            }
            Message::Appearance(edit) => self.appearance.edit(edit),
            Message::Background(edit) => self.background.update(edit),
            Message::CloseBehavior(value) => {
                self.save_close_behavior(value);
            }
            Message::Startup(value) => {
                self.config_notice = match autostart::set(value) {
                    Ok(()) => {
                        self.startup = Ok(value);
                        "已保存，下次登录系统时生效。".into()
                    }
                    Err(error) => format!("未保存：{error}"),
                };
            }
            Message::Language(value) => {
                self.config_notice = match crate::config::save_language(value) {
                    Ok(()) => {
                        self.language = value;
                        crate::i18n::set_language(value);
                        "已保存，立即生效。".into()
                    }
                    Err(error) => format!("未保存：{error}"),
                };
            }
            Message::ShowContent(value) => {
                self.config_notice = match crate::config::save_show_content(value) {
                    Ok(()) => {
                        self.show_content = value;
                        "已保存，立即生效。".into()
                    }
                    Err(error) => format!("未保存：{error}"),
                };
            }
            Message::AiMode(_) | Message::AiConnection(_) | Message::Mcp(_) => {}
            Message::AiVisibility(value) => {
                self.config_notice = match crate::config::save_ai_visibility(value) {
                    Ok(()) => "已保存，立即生效。".into(),
                    Err(error) => format!("未保存：{error}"),
                };
            }
            Message::Gpu(value) => {
                self.config_notice = match crate::config::save_gpu_mode(value) {
                    Ok(()) => {
                        self.gpu = value;
                        "已保存，重启 oShell 后生效；硬件不可用时会自动回退。".into()
                    }
                    Err(error) => format!("未保存：{error}"),
                };
            }
            Message::ShortcutEdited(action, value) => {
                self.shortcut_draft
                    .change(action, value.chars().take(64).collect());
                self.shortcut_notice.clear();
            }
            Message::SaveShortcuts | Message::ResetShortcuts => {
                let candidate = if matches!(message, Message::ResetShortcuts) {
                    Ok(ShortcutBindings::default())
                } else {
                    self.shortcut_draft.validated()
                };
                self.shortcut_notice = match candidate {
                    Ok(bindings) => match crate::config::save_shortcut_bindings(&bindings) {
                        Ok(()) => {
                            self.shortcut_draft = bindings.clone();
                            self.shortcuts = bindings;
                            "已保存，立即生效。".into()
                        }
                        Err(error) => format!("未保存：{error}"),
                    },
                    Err(message) => message,
                };
            }
            Message::ConfigPath(value) => {
                self.config_path = value;
                self.config_pending = false;
                self.config_notice.clear();
            }
            Message::ConfirmConfig => self.config_pending = true,
            Message::CancelConfig => self.config_pending = false,
            Message::ApplyConfig if std::mem::take(&mut self.config_pending) => self.apply_config(),
            Message::Sync(_)
            | Message::MultilinePaste(_)
            | Message::ApplyConfig
            | Message::Copy(_) => {}
        }
    }

    fn apply_config(&mut self) {
        use crate::config;
        use std::path::Path;
        let path = Path::new(self.config_path.trim());
        let result = match self.entry {
            Some("恢复应用设置") => config::reset_preferences(),
            Some("导入配置文件") if path.is_absolute() => config::import_preferences(path),
            Some("导出配置文件") if path.is_absolute() => config::export_preferences(path),
            _ => {
                self.config_notice = "请输入 TOML 文件的完整路径。".into();
                return;
            }
        };
        self.config_notice = match result {
            Ok(()) if self.entry == Some("导出配置文件") => "配置已导出。".into(),
            Ok(()) => {
                if self.entry == Some("恢复应用设置") {
                    self.background.cleared();
                    self.shortcuts = config::shortcut_bindings();
                    self.shortcut_draft = self.shortcuts.clone();
                    self.shortcut_notice.clear();
                }
                let (palette, font, paste, close_behavior, gpu) = config::saved_preferences();
                self.close_behavior = close_behavior;
                self.gpu = gpu;
                self.language = config::language();
                self.show_content = config::show_content();
                crate::i18n::set_language(self.language);
                self.appearance.replace_saved(palette, &font);
                self.imported_paste = Some(paste);
                "已保存。主题与粘贴规则即刻生效，字体重启后生效。".into()
            }
            Err(error) => format!("未完成：{error}"),
        };
    }

    pub(crate) fn take_imported_paste(&mut self) -> Option<MultilinePaste> {
        self.imported_paste.take()
    }

    fn startup_view(&self) -> Element<'_, Message> {
        let mut view = column![
            heading("开机启动"),
            caption("在你登录系统时启动 oShell。静默模式只用于开机启动，不影响手动打开。")
        ]
        .spacing(12);
        match &self.startup {
            Ok(state) => {
                for (label, checked, enabled) in [
                    ("开机启动", state.enabled, true),
                    (
                        "静默启动（启动后最小化）",
                        state.enabled && state.silent,
                        state.enabled,
                    ),
                ] {
                    let is_silent = label.starts_with("静默");
                    let mut setting = iced::widget::toggler(checked)
                        .label(label)
                        .font(crate::config::typography().font())
                        .text_shaping(iced::widget::text::Shaping::Advanced)
                        .text_line_height(style::line_height());
                    if enabled {
                        let prior = *state;
                        setting = setting.on_toggle(move |value| {
                            Message::Startup(if is_silent {
                                Startup {
                                    silent: value,
                                    ..prior
                                }
                            } else {
                                Startup {
                                    enabled: value,
                                    silent: prior.silent && value,
                                }
                            })
                        });
                    }
                    view = view.push(setting);
                }
            }
            Err(error) => view = view.push(caption(error.as_str())),
        }
        if !self.config_notice.is_empty() {
            view = view.push(caption(&self.config_notice));
        }
        view.into()
    }

    fn close_behavior_view(&self) -> Element<'_, Message> {
        let mut view = column![
            heading("直接退出"),
            caption(
                "开启后，点右上角叉号会直接退出并结束会话；关闭后，点叉号只收起窗口，终端继续运行。"
            ),
            iced::widget::toggler(self.close_behavior == CloseBehavior::Exit)
                .label(crate::i18n::localize("点叉号时直接退出"))
                .font(crate::config::typography().font())
                .text_shaping(iced::widget::text::Shaping::Advanced)
                .text_line_height(style::line_height())
                .on_toggle(|enabled| Message::CloseBehavior(if enabled {
                    CloseBehavior::Exit
                } else {
                    CloseBehavior::Tray
                })),
            action(
                "下次关闭时再询问",
                Message::CloseBehavior(CloseBehavior::Ask)
            ),
        ]
        .spacing(12);
        if !self.config_notice.is_empty() {
            view = view.push(caption(&self.config_notice));
        }
        view.into()
    }

    fn config_view(&self, entry: &'static str) -> Element<'_, Message> {
        let reset = entry == "恢复应用设置";
        let export = entry == "导出配置文件";
        let explanation = match entry {
            "恢复应用设置" => {
                "恢复主题、背景、字体、多行粘贴、界面显示等应用设置，不删除原始图片、主机、笔记或凭据。"
            }
            "导出配置文件" => {
                "导出主题、字体、多行粘贴、界面显示等设置，不含凭据或业务数据；不会覆盖已有文件。"
            }
            _ => {
                "先检查 TOML 是否有效，再替换主题、字体、多行粘贴、界面显示等设置。不导入凭据或业务数据。"
            }
        };
        let mut view = column![heading(entry), caption(explanation)].spacing(12);
        if !reset {
            view = view.push(
                ui_input("TOML 文件的完整路径", &self.config_path)
                    .on_input(Message::ConfigPath)
                    .padding([8, 10])
                    .style(input),
            );
        }
        if self.config_pending {
            view = view.push(
                row![
                    action("确认", Message::ApplyConfig),
                    action("取消", Message::CancelConfig),
                ]
                .spacing(8),
            );
        } else if export {
            view = view.push(
                button(ui_text("导出"))
                    .style(secondary)
                    .padding([7, 10])
                    .on_press(Message::ConfirmConfig),
            );
        } else {
            view = view.push(action(
                if reset { "恢复默认" } else { "导入" },
                Message::ConfirmConfig,
            ));
        }
        if !self.config_notice.is_empty() {
            view = view.push(caption(&self.config_notice));
        }
        view.into()
    }

    pub(crate) fn update_sync(&mut self, message: sync::Message) -> Task<Message> {
        self.sync.update(message).map(Message::Sync)
    }

    pub(crate) fn auto_sync_enabled(&self) -> bool {
        self.sync.auto_sync_enabled()
    }

    pub(crate) fn leave(&mut self) {
        if self.entry == Some("高亮设置") {
            self.highlights.discard();
            self.entry = None;
        }
        self.sync.discard_input();
        self.config_pending = false;
    }

    pub(crate) fn ai_connection_open(&self) -> bool {
        self.entry == Some("AI 助手设置") && self.search.trim().is_empty()
    }

    pub(crate) fn view<'a>(&'a self, paste: MultilinePaste, mcp: &'a crate::business::mcp::Hub, hosts: Vec<crate::business::mcp::Host>, assistant: &'a crate::business::ai::Assistant) -> Element<'a, Message> {
        if self.entry == Some("高亮设置") {
            return self.highlights.view();
        }
        row![
            self.sidebar(),
            container(style::panel::continuous(
                self.workspace(paste, mcp, hosts, assistant),
                HOSTS_PANEL,
            ))
            .padding(iced::Padding { right: 8.0, ..iced::Padding::ZERO })
            .width(Fill)
            .height(Fill),
        ]
            .spacing(8)
            .height(Fill)
            .width(Fill)
            .into()
    }

    fn sidebar(&self) -> Element<'_, Message> {
        let navigation = column(Section::ALL.map(|section| {
            let active = self.section == section && self.search.trim().is_empty();
            button(
                row![
                    icon(section.glyph(), if active { ACCENT } else { MUTED }, 16),
                    ui_text(section.name()).width(Fill),
                ]
                .align_y(iced::Center)
                .spacing(9),
            )
            .on_press(Message::Section(section))
            .style(if active { selected } else { quiet })
            .width(Fill)
            .padding([7, 10])
            .into()
        }))
        .spacing(2);
        container(style::panel::continuous(
            container(
                column![
                    container(heading("设置")).padding([0, 7]),
                    ui_input("搜索设置", &self.search)
                        .id(SEARCH_ID)
                        .on_input(Message::Search)
                        .padding([8, 10])
                        .style(input),
                    scrollable(navigation).height(Fill),
                ]
                .spacing(14),
            )
            .padding([19, 12])
            .width(Fill)
            .height(Fill)
            .into(),
            HOSTS_PANEL,
        ))
        .width(204)
        .height(Fill)
        .into()
    }

    fn shortcuts_editor(&self) -> iced::widget::Column<'_, Message> {
        let mut view = column![
            heading("快捷键"),
            caption("输入组合键，例如 Ctrl+Shift+K 或 Cmd+K，保存后立即生效。"),
        ];
        for action in ShortcutAction::ALL {
            view = view.push(
                row![
                    container(ui_text(action.title())).width(160),
                    ui_input("例如 Ctrl+K", self.shortcut_draft.text(action))
                        .on_input(move |value| Message::ShortcutEdited(action, value))
                        .width(180),
                ]
                .spacing(12)
                .align_y(iced::Center),
            );
        }
        view.push(row![action("保存", Message::SaveShortcuts),
                       action("恢复默认快捷键", Message::ResetShortcuts)].spacing(8))
            .push(ui_text(&self.shortcut_notice))
            .push(caption("终端无选区时 Ctrl+C 仍可中断命令。多行粘贴继续遵循安全设置；↑ / ↓ 和 Tab 保留原有补全行为。"))
    }

    fn details(&self, paste: MultilinePaste) -> Element<'_, Message> {
        let children = match self.section {
            Section::Shortcuts => self.shortcuts_editor(),
            Section::Security => column![
                heading("连接与终端安全"),
                caption(
                    "首次 SSH 连接需核对主机指纹。已保存的 SSH 密码和 AI API Key 使用操作系统凭据库。"
                ),
                ui_text(format!(
                    "当前多行粘贴规则：{}",
                    crate::i18n::localize(paste.title())
                )),
                action("调整多行粘贴", Message::Open("多行粘贴")),
                action("查看加密备份设置", Message::Section(Section::Sync)),
            ],
            Section::About => column![
                heading("oShell"),
                ui_text(concat!("版本 ", env!("CARGO_PKG_VERSION"))),
                caption(format!(
                    "当前系统：{} / {} · {}版",
                    std::env::consts::OS,
                    std::env::consts::ARCH,
                    crate::i18n::localize(if cfg!(debug_assertions) {
                        "调试"
                    } else {
                        "正式"
                    })
                )),
                action(
                    "复制版本信息",
                    Message::Copy(format!(
                        "oShell {} · {} / {}",
                        env!("CARGO_PKG_VERSION"),
                        std::env::consts::OS,
                        std::env::consts::ARCH
                    ))
                ),
            ],
            _ => column![],
        };
        style::panel::card(
            container(children.spacing(12))
                .padding(style::SPACE_LG)
                .width(Fill),
            PANEL,
            12.0,
        )
    }

    fn workspace<'a>(&'a self, paste: MultilinePaste, mcp: &'a crate::business::mcp::Hub, hosts: Vec<crate::business::mcp::Host>, assistant: &'a crate::business::ai::Assistant) -> Element<'a, Message> {
        let query = self.search.trim().to_lowercase();
        let title = if !query.is_empty() {
            "搜索设置".to_owned()
        } else if self.section == Section::About {
            "关于 oShell".to_owned()
        } else {
            format!("{}设置", crate::i18n::localize(self.section.name()))
        };
        let glyph = if query.is_empty() {
            self.section.glyph()
        } else {
            Icon::Search
        };
        let subtitle = (self.section == Section::Basic && query.is_empty() && self.entry.is_none())
            .then(|| caption("外观、启动方式及本地配置"));
        let mut content = column![
            row![
                container(icon(glyph, ACCENT, 23))
                    .padding(11)
                    .style(|theme| surface(theme, ACCENT_SURFACE, 9)),
                column![heading(title)]
                    .extend(subtitle.map(Into::into))
                    .spacing(4),
            ]
            .spacing(12)
            .align_y(iced::Center)
        ]
        .spacing(19);
        if !query.is_empty() {
            if Section::Sync.matches(&query) {
                content = content.push(
                    button(ui_text("云同步 · 自建服务器"))
                        .style(secondary)
                        .on_press(Message::Section(Section::Sync)),
                );
            }
            content = content.push(search_results(&query));
        } else if let Some(entry) = self.entry {
            let details = match entry {
                "应用主题" => self.appearance.theme_view().map(Message::Appearance),
                "界面强调色" => self.appearance.accent_view().map(Message::Appearance),
                "软件字体" | "编辑器字体" => {
                    self.appearance.font_view().map(Message::Appearance)
                }
                "导入配置文件" | "导出配置文件" | "恢复应用设置" => {
                    self.config_view(entry)
                }
                "背景媒体" | "背景不透明度" | "内容底色不透明度" | "填充方式" | "背景位置" => {
                    self.background.view(entry).map(Message::Background)
                }
                "多行粘贴" => paste_view(paste),
                "AI 助手设置" => {
                    use crate::{business::ai::Mode, config::{ExecutionVisibility, ai_mode, ai_visibility}};
                    column![
                        heading("助手模式"),
                        caption("问答模式：基于真实只读诊断分析问题、给出建议，不修改系统，始终隐式执行。Agent 模式：可以诊断、审核后执行修复并验证结果。"),
                        row![
                            button(ui_text("问答模式")).style(if ai_mode() == Mode::Qa { selected } else { secondary })
                                .padding([7,10]).on_press(Message::AiMode(Mode::Qa)),
                            button(ui_text("Agent 模式")).style(if ai_mode() == Mode::Agent { selected } else { secondary })
                                .padding([7,10]).on_press(Message::AiMode(Mode::Agent)),
                        ].spacing(8),
                        heading("执行过程显示"),
                        caption("Agent 显式模式在当前终端真实执行，并暂时锁定手动输入；隐式模式使用独立 SSH 通道，不干扰交互终端。问答模式的只读诊断始终隐式。两种模式均保留操作确认。"),
                        row![
                            button(ui_text("显式模式")).style(if ai_visibility() == ExecutionVisibility::Explicit { selected } else { secondary })
                                .padding([7,10]).on_press(Message::AiVisibility(ExecutionVisibility::Explicit)),
                            button(ui_text("隐式模式")).style(if ai_visibility() == ExecutionVisibility::Implicit { selected } else { secondary })
                                .padding([7,10]).on_press(Message::AiVisibility(ExecutionVisibility::Implicit)),
                        ].spacing(8),
                        caption(&self.config_notice),
                        assistant.connection_view().map(Message::AiConnection),
                        mcp.settings_view(hosts).map(Message::Mcp),
                    ].spacing(12).into()
                }
                "开机启动" => self.startup_view(),
                "显示应用内容" => column![
                    heading("显示应用内容"),
                    caption("关闭后只保留右下角灯泡，左键切换深浅；右键灯泡或使用搜索快捷键可重新打开设置，关闭弹层快捷键可再次隐藏设置。现有会话会继续运行。"),
                    iced::widget::toggler(self.show_content)
                        .label(crate::i18n::localize("显示应用内容"))
                        .font(crate::config::typography().font())
                        .text_shaping(iced::widget::text::Shaping::Advanced)
                        .text_line_height(style::line_height())
                        .style(content_toggler_style)
                        .on_toggle(Message::ShowContent),
                    caption(&self.config_notice),
                ]
                .spacing(12)
                .into(),
                "直接退出" => self.close_behavior_view(),
                "GPU 硬件加速" => column![
                    heading("GPU 硬件加速"),
                    caption("开启时优先使用 GPU，硬件不可用时自动回退软件渲染；关闭后使用软件渲染。修改需要重启 oShell 生效。"),
                    iced::widget::toggler(self.gpu == crate::config::GpuMode::Auto)
                        .label(crate::i18n::localize("启用 GPU 硬件加速"))
                        .font(crate::config::typography().font())
                        .text_shaping(iced::widget::text::Shaping::Advanced)
                        .text_line_height(style::line_height())
                        .on_toggle(|enabled| Message::Gpu(if enabled {
                            crate::config::GpuMode::Auto
                        } else {
                            crate::config::GpuMode::Software
                        })),
                    caption(&self.config_notice),
                ]
                .spacing(12)
                .into(),
                "界面语言" => column![
                    heading("界面语言"),
                    caption("选择界面语言，切换立即生效并保存到本机配置。"),
                    row(Language::ALL.map(|language| {
                        button(ui_text(language.name()))
                            .style(if language == self.language { selected } else { secondary })
                            .padding([7, 10])
                            .on_press(Message::Language(language))
                            .into()
                    }))
                    .spacing(8),
                    caption(&self.config_notice),
                ]
                .spacing(12)
                .into(),
                _ => column![
                    settings_label(entry).style(TEXT.text_style()),
                    caption("此选项待接入。")
                ]
                .spacing(12)
                .into(),
            };
            content = content.push(style::panel::card(
                container(details).padding(style::SPACE_LG).width(Fill),
                PANEL,
                12.0,
            ));
        } else if self.section == Section::Sync {
            content = content.push(self.sync.view().map(Message::Sync));
        } else if self.section == Section::Basic {
            for &(group, entries) in BASIC_GROUPS {
                content = content.push(option_group(group, entries));
            }
        } else {
            content = content.push(self.details(paste));
        }
        container(
            scrollable(
                container(content)
                    .padding(style::SPACE_XL)
                    .max_width(1160)
                    .width(Fill),
            )
            .height(Fill),
        )
        .width(Fill)
        .height(Fill)
        .into()
    }
}

fn content_toggler_style(
    theme: &iced::Theme,
    status: iced::widget::toggler::Status,
) -> iced::widget::toggler::Style {
    use iced::widget::toggler::{self, Status};

    let on = match status {
        Status::Active { is_toggled }
        | Status::Hovered { is_toggled }
        | Status::Disabled { is_toggled } => is_toggled,
    };
    let mut appearance = toggler::default(theme, status);
    appearance.background = if on { ACCENT } else { BORDER }.resolve(theme).into();
    appearance.foreground = if on {
        iced::Color {
            a: 1.0,
            ..theme.extended_palette().primary.base.text
        }
    } else {
        MUTED.resolve(theme)
    }
    .into();
    appearance.text_color = Some(TEXT.resolve(theme));
    appearance
}

fn paste_view(paste: MultilinePaste) -> Element<'static, Message> {
    let choices = row(MultilinePaste::ALL.map(|choice| {
        button(ui_text(choice.title()))
            .style(if choice == paste { selected } else { secondary })
            .padding([7, 10])
            .on_press(Message::MultilinePaste(choice))
            .into()
    }))
    .spacing(8);
    column![
        heading("多行粘贴"),
        caption("含换行的内容可能立即执行命令。选「每次确认」可清除记住的选择。"),
        choices,
    ]
    .spacing(12)
    .into()
}

fn action(label: &'static str, message: Message) -> Element<'static, Message> {
    button(ui_text(label))
        .padding([7, 10])
        .style(secondary)
        .on_press(message)
        .into()
}

fn matched_entries(query: &str) -> impl Iterator<Item = (&'static str, &'static str)> + '_ {
    BASIC_GROUPS.iter().flat_map(move |&(group, entries)| {
        entries
            .iter()
            .copied()
            .filter(move |entry| {
                crate::i18n::search_terms(group).contains(query)
                    || crate::i18n::search_terms(entry)
                        .to_lowercase()
                        .contains(query)
                    || (*entry == "AI 助手设置"
                        && ["助手模式", "执行过程显示", "本地 MCP", "问答模式", "Agent 模式", "openai", "api key", "模型"]
                            .iter()
                            .any(|alias| crate::i18n::search_terms(alias).to_lowercase().contains(query)))
            })
            .map(move |entry| (group, entry))
    })
}

fn search_results(query: &str) -> Element<'static, Message> {
    let mut results = Section::ALL
        .into_iter()
        .filter(|section| section.matches(query))
        .map(|section| option_row(section.name(), Message::Section(section)))
        .chain(matched_entries(query).map(|(_, entry)| option_row(entry, Message::Open(entry))))
        .peekable();
    if results.peek().is_none() {
        empty_panel("没有找到匹配的设置。")
    } else {
        option_panel(results)
    }
}

fn option_group(
    group: &'static str,
    entries: &'static [&'static str],
) -> Element<'static, Message> {
    column![
        settings_label(group).style(MUTED.text_style()),
        option_panel(
            entries
                .iter()
                .map(|&entry| option_row(entry, Message::Open(entry)))
        )
    ]
    .spacing(8)
    .width(Fill)
    .into()
}

fn option_panel(
    items: impl IntoIterator<Item = Element<'static, Message>>,
) -> Element<'static, Message> {
    let contents = items
        .into_iter()
        .enumerate()
        .fold(column![], |contents, (index, item)| {
            let contents = if index == 0 {
                contents
            } else {
                contents.push(rule::horizontal(1).style(|theme| rule::Style {
                    color: BORDER.resolve(theme),
                    radius: 0.0.into(),
                    fill_mode: rule::FillMode::Full,
                    snap: true,
                }))
            };
            contents.push(item)
        });
    style::panel::card(
        container(contents).width(Fill).padding(style::SPACE_XS),
        PANEL,
        12.0,
    )
}

fn settings_label(label: &'static str) -> iced::widget::Text<'static> {
    if crate::i18n::language() == Language::Chinese && label.contains("背景") {
        // Shape these plain Han labels directly with the bundled CJK font.
        // The advanced shaping path on the variable face can overlap 背 and 景.
        ui_text(label)
            .font(iced::Font::with_name(crate::config::DEFAULT_CJK_FAMILY))
            .shaping(iced::widget::text::Shaping::Basic)
    } else {
        ui_text(label)
    }
}

fn option_row(label: &'static str, message: Message) -> Element<'static, Message> {
    button(
        row![
            settings_label(label).style(TEXT.text_style()).width(Fill),
            icon(Icon::Chevron, MUTED, 15)
        ]
        .spacing(9)
        .align_y(iced::Center),
    )
    .padding([11, 13])
    .width(Fill)
    .style(quiet)
    .on_press(message)
    .into()
}

fn empty_panel(label: &'static str) -> Element<'static, Message> {
    container(
        row![icon(Icon::Info, MUTED, 16), caption(label)]
            .align_y(iced::Center)
            .spacing(9),
    )
    .padding(14)
    .width(Fill)
    .style(|theme| card(theme, FIELD, 9))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retired_entries_are_absent_from_navigation_and_search() {
        assert_eq!(
            Section::ALL.map(Section::name),
            ["基础", "快捷键", "安全", "云同步", "关于"]
        );
        assert!(!Section::ALL.iter().any(|section| section.matches("账号")));
        assert!(matched_entries("笔记入口").next().is_none());
        assert!(matched_entries("启动后收起到托盘").next().is_none());
        assert_eq!(
            matched_entries("开机启动").next().map(|(_, entry)| entry),
            Some("开机启动")
        );
    }

    #[test]
    fn finds_category_aliases_and_nested_settings() {
        assert_eq!(
            matched_entries("终端").collect::<Vec<_>>(),
            vec![("终端", "多行粘贴"), ("终端", "高亮设置")]
        );
        assert!(Section::Sync.matches("同步"));
        assert!(matched_entries("gpu").any(|(_, name)| name == "GPU 硬件加速"));
        assert!(matched_entries("应用内容").any(|(_, name)| name == "显示应用内容"));
        assert!(
            matched_entries("show application content").any(|(_, name)| name == "显示应用内容")
        );
        assert!(matched_entries("自定义背景").any(|(_, name)| name == "背景位置"));
        assert_eq!(matched_entries("字体").count(), 4);
    }

    #[test]
    fn content_switch_remains_visible_with_transparent_light_panels() {
        let theme = style::theme_with_panel_opacity(
            crate::config::Appearance {
                light: true,
                ..Default::default()
            },
            0,
        );
        for on in [false, true] {
            let appearance = content_toggler_style(
                &theme,
                iced::widget::toggler::Status::Active { is_toggled: on },
            );
            let (iced::Background::Color(track), iced::Background::Color(thumb)) =
                (appearance.background, appearance.foreground)
            else {
                panic!("expected solid switch colors");
            };
            assert_eq!(track.a, 1.0);
            assert_eq!(thumb.a, 1.0);
            assert_ne!(track, thumb);
        }
    }
}
