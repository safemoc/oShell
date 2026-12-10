use iced::{
    Fill, Length, Padding, Shrink,
    widget::{Space, button, column, container, opaque, pick_list, row, scrollable, text},
};

use super::{
    GROUP_COLORS, GroupChoice, View, control_icon, divider, dot, field, group_color, icon_button,
    labeled, panel, panel_scroll, status_color,
};
use crate::{
    business::hosts::{Category, CategoryManager, Dialog, Event, Group, Host, Library, Message},
    style::{
        ACCENT, BORDER, FIELD, Icon, MUTED, ON_PRIMARY, PANEL, RED, SCRIM, SIDEBAR, TEXT, UiColor,
        caption, card, heading, icon, input, line_height, primary, quiet, secondary, selected,
        surface, ui_input, ui_text,
    },
};

impl Library {
    pub(super) fn category_manager<'a>(&'a self, manager: &'a CategoryManager) -> View<'a> {
        let groups = manager.kind == Category::Group;
        let tabs = row([("分组", Category::Group), ("标签", Category::Tag)].map(
            |(label, kind)| {
                let active = manager.kind == kind;
                button(container(ui_text(label)).center_x(Fill))
                    .width(Fill)
                    .padding([3, 8])
                    .style(if active { secondary } else { quiet })
                    .on_press(Message(Event::SetCategoryManagerTab(kind)))
                    .into()
            },
        ))
        .spacing(3);
        let search = category_input(
            if groups {
                "搜索分组"
            } else {
                "搜索标签"
            },
            &manager.search,
            Event::SearchCategories,
        )
        .style(|theme, status| {
            let mut style = input(theme, status);
            style.border.width = 0.0;
            style
        });
        let controls = row![
            container(row![icon(Icon::Search, MUTED, 13), search].align_y(iced::Center))
                .padding([0, 7])
                .style(|theme| card(theme, FIELD, 6)),
            outline_action(
                Icon::Plus,
                "",
                TEXT,
                Event::OpenCategory(manager.kind, None)
            ),
        ]
        .spacing(5)
        .align_y(iced::Center);
        let filter = manager.search.trim().to_lowercase();
        let mut entries = column![].spacing(3);
        if groups {
            for (group, depth) in self.inventory.group_tree() {
                if self.inventory.path(group).to_lowercase().contains(&filter) {
                    let draft = manager.group.as_ref().filter(|draft| draft.id == group.id);
                    let shown = draft.unwrap_or(group);
                    let count = self
                        .inventory
                        .hosts
                        .iter()
                        .filter(|host| self.inventory.in_group(host, group))
                        .count();
                    entries = entries.push(category_row(
                        &shown.name,
                        group_color(shown.color).into(),
                        count,
                        depth,
                        draft.is_some(),
                        Event::ManageGroup(group.clone()),
                    ));
                }
            }
        } else {
            for tag in &self.inventory.tags {
                if tag.to_lowercase().contains(&filter) {
                    let active = manager.tag.as_ref() == Some(tag);
                    let name = if active { &manager.tag_name } else { tag };
                    let count = self
                        .inventory
                        .hosts
                        .iter()
                        .filter(|host| host.tags.contains(tag))
                        .count();
                    entries = entries.push(category_row(
                        name,
                        ACCENT,
                        count,
                        0,
                        active,
                        Event::ManageTag(tag.clone()),
                    ));
                }
            }
        }
        let list = container(column![controls, panel_scroll(entries, true)].spacing(5))
            .padding(6)
            .height(Fill)
            .width(Length::FillPortion(2))
            .style(|theme| card(theme, PANEL, 9));
        let details = if groups {
            manager
                .group
                .as_ref()
                .map(|group| self.managed_group(group))
        } else {
            manager
                .tag
                .as_ref()
                .map(|tag| self.managed_tag(tag, &manager.tag_name))
        };
        let details = details.unwrap_or_else(|| {
            container(caption(if groups {
                "暂无分组"
            } else {
                "暂无标签"
            }))
            .center(Fill)
            .into()
        });
        let panels = row![
            list,
            container(details)
                .height(Fill)
                .width(Length::FillPortion(3))
                .padding(14)
                .style(|theme| card(theme, FIELD, 9)),
        ]
        .spacing(10)
        .height(Fill);
        let content = column![
            row![
                heading("分组与标签").width(Fill),
                icon_button(Icon::Close, Event::CloseDialog, false)
            ]
            .align_y(iced::Center),
            caption("修改仅在此窗口预览").size(12),
            container(tabs)
                .padding(2)
                .style(|theme| surface(theme, SIDEBAR, 7)),
            panels,
            container(
                button(labeled(Icon::Check, "完成", ON_PRIMARY.into()))
                    .style(primary)
                    .padding([6, 10])
                    .on_press(Message(Event::CloseDialog))
            )
            .align_right(Fill),
        ]
        .spacing(9)
        .height(Fill);
        opaque(
            container(
                container(content)
                    .padding(16)
                    .width(Fill)
                    .height(Fill)
                    .max_width(780)
                    .max_height(600)
                    .style(|theme| card(theme, PANEL, 12)),
            )
            .padding(12)
            .center(Fill)
            .style(|theme| surface(theme, SCRIM, 0)),
        )
    }

    fn managed_group<'a>(&'a self, draft: &'a Group) -> View<'a> {
        let group = self
            .inventory
            .groups
            .iter()
            .find(|group| group.id == draft.id)
            .unwrap_or(draft);
        let host_count = self
            .inventory
            .hosts
            .iter()
            .filter(|host| self.inventory.in_group(host, group))
            .count();
        let children = self
            .inventory
            .groups
            .iter()
            .filter(|entry| entry.parent_id == group.id)
            .count();
        let choices = self
            .group_choices("顶层（无上级）")
            .into_iter()
            .filter(|choice| {
                !self
                    .inventory
                    .ancestors(&choice.group)
                    .any(|entry| entry.id == group.id)
            })
            .collect::<Vec<_>>();
        let parent = choices
            .iter()
            .find(|choice| choice.group.id == draft.parent_id)
            .cloned();
        let swatches = row(GROUP_COLORS.iter().enumerate().map(|(index, &(_, color))| {
            let active = usize::from(draft.color) == index;
            button(
                container(Space::new().width(15).height(15))
                    .style(move |theme| surface(theme, color, 5)),
            )
            .style(move |theme, status| {
                let mut style = quiet(theme, status);
                if active {
                    style.border.color = ACCENT.resolve(theme);
                    style.border.width = 1.0;
                }
                style
            })
            .padding(3)
            .on_press(Message(Event::GroupColor(index as u8)))
            .into()
        }))
        .spacing(3)
        .wrap();
        let form = column![
            category_summary(
                Icon::Folder,
                group_color(draft.color).into(),
                &draft.name,
                format!("{host_count} 台主机 · {children} 个子分组")
            ),
            field(
                "名称",
                category_input("分组名称", &draft.name, Event::EditCategory)
            ),
            field(
                "上级分组",
                pick_list(choices, parent, |choice: GroupChoice| Message(
                    Event::GroupParent(choice.group.id)
                ))
                .width(Fill)
                .text_line_height(line_height())
                .text_shaping(text::Shaping::Advanced)
                .padding(7)
            ),
            field("颜色", swatches),
        ]
        .spacing(10);
        let navigation = row![
            outline_action(
                Icon::Server,
                "查看主机",
                TEXT,
                Event::ViewGroupHosts(group.clone())
            ),
            outline_action(
                Icon::Plus,
                "新建子分组",
                TEXT,
                Event::OpenCategory(Category::Group, group.id)
            ),
        ]
        .spacing(6)
        .width(Fill)
        .wrap();
        let actions = row![
            navigation,
            outline_action(Icon::Trash, "删除…", RED, Event::Noop)
        ]
        .align_y(iced::Center)
        .spacing(6);
        column![panel_scroll(form, true), actions]
            .spacing(8)
            .height(Fill)
            .into()
    }

    fn managed_tag<'a>(&self, tag: &str, name: &'a str) -> View<'a> {
        let count = self
            .inventory
            .hosts
            .iter()
            .filter(|host| host.tags.iter().any(|entry| entry == tag))
            .count();
        column![
            category_summary(Icon::Tag, ACCENT, name, format!("{count} 台主机")),
            field(
                "名称",
                category_input("标签名称", name, Event::EditCategory)
            ),
            Space::new().height(Fill),
            container(outline_action(Icon::Trash, "删除…", RED, Event::Noop)).align_right(Fill),
        ]
        .spacing(10)
        .height(Fill)
        .into()
    }

    pub(super) fn host_details<'a>(&'a self, host: &'a Host) -> View<'a> {
        let endpoint = &host.endpoint;
        let id = host.id;
        let destination = if endpoint.user.is_empty() {
            endpoint.address.clone()
        } else {
            format!("{}@{}", endpoint.user, endpoint.address)
        };
        let destination = shell_words::quote(&destination);
        let command = if endpoint.port == 22 {
            format!("ssh {destination}")
        } else {
            format!("ssh -p {} {destination}", endpoint.port)
        };
        let (status, color) = if self.probing_hosts.contains(&id) {
            ("正在探测", MUTED)
        } else {
            (host.status.label(), status_color(host.status))
        };
        let actions_open = matches!(self.dialog, Some(Dialog::HostDetailActions(_, _)));
        let overview = column![
            container(icon(Icon::Server, MUTED, 22))
                .padding(10)
                .style(|theme| card(theme, PANEL, 12)),
            heading(&host.name)
                .size(18)
                .align_x(iced::Center)
                .wrapping(text::Wrapping::WordOrGlyph),
            row![dot(color), caption(format!("{status} · SSH"))]
                .align_y(iced::Center)
                .spacing(6),
            row![
                button(ui_text("打开终端").color(ON_PRIMARY))
                    .style(primary)
                    .padding([5, 9])
                    .on_press(Message(Event::Connect(id))),
                button(ui_text("文件"))
                    .style(secondary)
                    .padding([5, 9])
                    .on_press(Message(Event::Noop)),
                outline_action(Icon::Star, "", TEXT, Event::Noop),
                button(icon(Icon::More, TEXT, 17))
                    .style(if actions_open { selected } else { secondary })
                    .padding([4, 7])
                    .on_press(Message(Event::OpenHostDetailActions(id))),
            ]
            .spacing(5)
            .align_y(iced::Center)
            .wrap(),
        ]
        .spacing(6)
        .align_x(iced::Center)
        .width(Fill);
        let availability = container(
            column![
                row![
                    heading("—").size(18),
                    caption("ms").size(12),
                    Space::new().width(Fill),
                    caption("暂无延迟数据").size(12)
                ]
                .spacing(5)
                .align_y(iced::Center),
                Space::new().height(25),
                divider(),
            ]
            .spacing(4),
        )
        .padding(10)
        .width(Fill)
        .style(|theme| card(theme, PANEL, 10));
        let connection = detail_box(
            [
                ("地址", endpoint.address.clone()),
                ("端口", endpoint.port.to_string()),
                (
                    "用户",
                    if endpoint.user.is_empty() {
                        "系统默认".to_owned()
                    } else {
                        endpoint.user.clone()
                    },
                ),
                ("认证", endpoint.auth.to_string()),
                ("连接链路", "直连".to_owned()),
            ],
            Some(command),
        );
        let info = detail_box(
            [
                ("分组", self.inventory.path(&host.group)),
                (
                    "标签",
                    if host.tags.is_empty() {
                        "—".to_owned()
                    } else {
                        host.tags.join(" · ")
                    },
                ),
                ("配置", "未采集".to_owned()),
                ("运行时间", "未采集".to_owned()),
            ],
            None,
        );
        let notes = container(
            caption(if host.notes.trim().is_empty() {
                "暂无备注"
            } else {
                &host.notes
            })
            .wrapping(text::Wrapping::WordOrGlyph),
        )
        .padding(10)
        .width(Fill)
        .style(|theme| card(theme, PANEL, 10));
        let content = column![
            field("可达性", availability),
            field("连接", connection),
            field("信息", info),
            field("备注", notes),
            field("最近会话", detail_box([("上次连接", "—".to_owned())], None)),
        ]
        .spacing(9)
        .padding(Padding::ZERO.bottom(4));
        let header = row![
            button(ui_text("编辑").style(ACCENT.text_style()))
                .style(quiet)
                .padding([4, 6])
                .on_press(Message(Event::OpenHost(Some(id)))),
            Space::new().width(Fill),
            control_icon(Icon::Close, "收起", Event::CloseHostDetails, false),
        ]
        .align_y(iced::Center);
        let details = scrollable(content)
            .direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::hidden(),
            ))
            .height(Fill);
        panel::view(
            container(column![header, overview, details].spacing(9))
                .padding(10)
                .height(Fill)
                .width(Fill)
                .into(),
        )
    }
}

fn category_input<'a>(
    placeholder: &str,
    value: &str,
    event: fn(String) -> Event,
) -> iced::widget::TextInput<'a, Message> {
    ui_input(placeholder, value)
        .padding([6, 8])
        .style(input)
        .on_input(move |value| Message(event(value)))
}

fn category_row<'a>(
    name: &'a str,
    color: UiColor,
    count: usize,
    depth: usize,
    active: bool,
    event: Event,
) -> View<'a> {
    button(
        row![
            Space::new().width((depth.min(6) * 11) as u32),
            dot(color),
            ui_text(name)
                .style(TEXT.text_style())
                .wrapping(text::Wrapping::WordOrGlyph)
                .width(Fill),
            caption(count.to_string()),
        ]
        .spacing(5)
        .align_y(iced::Center),
    )
    .style(if active { selected } else { quiet })
    .padding([6, 8])
    .width(Fill)
    .on_press(Message(event))
    .into()
}

fn category_summary<'a>(glyph: Icon, color: UiColor, name: &'a str, count: String) -> View<'a> {
    row![
        container(icon(glyph, color, 17))
            .padding(9)
            .style(move |theme| {
                let mut style = card(theme, PANEL, 9);
                style.border.color = color.resolve(theme);
                style
            }),
        column![
            heading(name).size(17).wrapping(text::Wrapping::WordOrGlyph),
            caption(count)
        ]
        .spacing(3),
    ]
    .spacing(9)
    .align_y(iced::Center)
    .into()
}

fn outline_action(glyph: Icon, label: &'static str, color: UiColor, event: Event) -> View<'static> {
    let content = if label.is_empty() {
        icon(glyph, color, 15)
    } else {
        labeled(glyph, label, color)
    };
    button(content)
        .style(|theme, status| {
            let mut style = secondary(theme, status);
            style.border.width = 1.0;
            style.border.color = BORDER.resolve(theme);
            style
        })
        .padding([5, 8])
        .on_press(Message(event))
        .into()
}

fn detail_box<'a>(
    fields: impl IntoIterator<Item = (&'static str, String)>,
    command: Option<String>,
) -> View<'a> {
    let mut content = column![];
    for (index, (label, value)) in fields.into_iter().enumerate() {
        if index > 0 {
            content = content.push(divider());
        }
        content = content.push(
            container(
                row![
                    caption(label),
                    heading(value)
                        .width(Fill)
                        .align_x(iced::Right)
                        .wrapping(text::Wrapping::WordOrGlyph),
                ]
                .spacing(6)
                .align_y(iced::Center),
            )
            .padding([4, 9]),
        );
    }
    if let Some(command) = command {
        content = content.push(divider()).push(
            container(
                row![
                    caption(command)
                        .size(12)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                    icon_button(Icon::Copy, Event::Noop, false),
                ]
                .align_y(iced::Center),
            )
            .padding(iced::padding::vertical(1).left(9).right(4)),
        );
    }
    container(content)
        .width(Fill)
        .height(Shrink)
        .style(|theme| card(theme, PANEL, 10))
        .into()
}
