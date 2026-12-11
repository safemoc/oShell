use crate::config::MultilinePaste;
use crate::style::{self as style, control::button};
mod appearance;

pub(crate) use appearance::Edit as AppearanceEdit;
use appearance::Preferences;

use iced::{
    Element, Fill, Task,
    widget::{column, container, operation, row, rule, scrollable},
};

use super::sync;
use crate::style::{
    ACCENT, ACCENT_SURFACE, BORDER, FIELD, HOSTS_PANEL, Icon, MUTED, PANEL, TEXT, caption, card,
    heading, icon, input, quiet, secondary, selected, surface, ui_input, ui_text,
};

const SEARCH_ID: &str = "settings-search";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Section {
    #[default]
    Basic,
    Terminal,
    Shortcuts,
    Security,
    Account,
    Sync,
    About,
}

impl Section {
    const ALL: [Self; 7] = [
        Self::Basic,
        Self::Terminal,
        Self::Shortcuts,
        Self::Security,
        Self::Account,
        Self::Sync,
        Self::About,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Basic => "基础",
            Self::Terminal => "终端",
            Self::Shortcuts => "快捷键",
            Self::Security => "安全",
            Self::Account => "账号",
            Self::Sync => "云同步",
            Self::About => "关于",
        }
    }

    fn glyph(self) -> Icon {
        match self {
            Self::Basic => Icon::Sliders,
            Self::Terminal => Icon::Terminal,
            Self::Shortcuts => Icon::Keyboard,
            Self::Security => Icon::Shield,
            Self::Account => Icon::Account,
            Self::Sync => Icon::Cloud,
            Self::About => Icon::Info,
        }
    }

    fn matches(self, query: &str) -> bool {
        let alias = match self {
            Self::Basic => "常规 外观 general appearance",
            Self::Terminal => "ssh shell terminal",
            Self::Shortcuts => "快捷 shortcut hotkey keyboard",
            Self::Security => "ssh 安全密钥 security",
            Self::Account => "账户 account",
            Self::Sync => "同步 sync",
            Self::About => "版本 about version",
        };
        self.name().contains(query) || alias.contains(query)
    }
}

const BASIC_GROUPS: &[(&str, &[&str])] = &[
    ("主题与语言", &["应用主题", "界面强调色", "界面语言"]),
    (
        "启动与功能入口",
        &["开机启动", "启动后收起到托盘", "GPU 硬件加速", "笔记入口"],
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
    Sync(sync::Message),
    MultilinePaste(MultilinePaste),
}

#[derive(Default)]
pub(crate) struct Settings {
    section: Section,
    search: String,
    entry: Option<&'static str>,
    appearance: Preferences,
    sync: sync::Settings,
}

impl Settings {
    pub(crate) fn appearance(&self) -> crate::config::Appearance {
        self.appearance.palette
    }

    pub(crate) fn update(&mut self, message: Message) {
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
            }
            Message::Back => {
                self.entry = None;
                self.sync.discard_input();
            }
            Message::Appearance(edit) => self.appearance.edit(edit),
            Message::Sync(_) | Message::MultilinePaste(_) => {}
        }
    }

    pub(crate) fn update_sync(&mut self, message: sync::Message) -> Task<Message> {
        self.sync.update(message).map(Message::Sync)
    }

    pub(crate) fn leave(&mut self) {
        self.sync.discard_input();
    }

    pub(crate) fn focus_search(&self) -> Task<Message> {
        operation::focus(iced::widget::Id::new(SEARCH_ID))
    }

    pub(crate) fn view(&self, paste: MultilinePaste) -> Element<'_, Message> {
        row![self.sidebar(), self.workspace(paste)]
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

    fn workspace(&self, paste: MultilinePaste) -> Element<'_, Message> {
        let query = self.search.trim().to_lowercase();
        let title = if !query.is_empty() {
            "搜索设置".to_owned()
        } else if self.section == Section::About {
            "关于 oShell".to_owned()
        } else {
            format!("{}设置", self.section.name())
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
                "软件字体" => self.appearance.font_view().map(Message::Appearance),
                _ => column![heading(entry), caption("此选项待接入。")]
                    .spacing(12)
                    .into(),
            };
            content = content.push(style::panel::card(
                container(
                    column![
                        details,
                        button(ui_text("返回基础设置"))
                            .padding([7, 10])
                            .style(secondary)
                            .on_press(Message::Back),
                    ]
                    .spacing(14),
                )
                .padding(style::SPACE_LG)
                .width(Fill),
                PANEL,
                12.0,
            ));
        } else if self.section == Section::Sync {
            content = content.push(self.sync.view().map(Message::Sync));
        } else if self.section == Section::Terminal {
            let choices = row(MultilinePaste::ALL.map(|choice| {
                button(ui_text(choice.title()))
                    .style(if choice == paste { selected } else { secondary })
                    .padding([7, 10])
                    .on_press(Message::MultilinePaste(choice))
                    .into()
            }))
            .spacing(8);
            content = content.push(style::panel::card(
                container(
                    column![
                        heading("多行粘贴"),
                        caption("含换行的内容可能立即执行命令。选「每次确认」可清除记住的选择。"),
                        choices,
                    ]
                    .spacing(12),
                )
                .padding(style::SPACE_LG)
                .width(Fill),
                PANEL,
                12.0,
            ));
        } else if self.section == Section::Basic {
            for &(group, entries) in BASIC_GROUPS {
                content = content.push(option_group(group, entries));
            }
        } else {
            content = content.push(empty_panel("此分类的选项待接入。"));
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

fn matched_entries(query: &str) -> impl Iterator<Item = (&'static str, &'static str)> + '_ {
    BASIC_GROUPS.iter().flat_map(move |&(group, entries)| {
        entries
            .iter()
            .copied()
            .filter(move |entry| group.contains(query) || entry.to_lowercase().contains(query))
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
        caption(group),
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

fn option_row(label: &'static str, message: Message) -> Element<'static, Message> {
    button(
        row![
            ui_text(label).style(TEXT.text_style()).width(Fill),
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
    fn finds_category_aliases_and_nested_settings() {
        assert!(Section::Terminal.matches("ssh"));
        assert!(Section::Sync.matches("同步"));
        assert!(matched_entries("gpu").any(|(_, name)| name == "GPU 硬件加速"));
        assert!(matched_entries("自定义背景").any(|(_, name)| name == "背景位置"));
        assert_eq!(matched_entries("字体").count(), 4);
    }
}
