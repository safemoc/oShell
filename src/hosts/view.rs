use std::fmt;

use iced::{
    Border, Color, Element, Fill, Font, Shrink, color,
    widget::{
        Space, button, column, container, grid, opaque, pick_list, row, rule, scrollable, stack,
        text, text_input,
    },
};

use super::{
    Category, CategoryEditor, Dialog, Editor, Event, Field, Group, Host, Library, Message, Scope,
    Status,
};
use crate::{
    desktop::style::{
        BORDER, CANVAS, FIELD, GOLD, Icon, MUTED, PANEL, RED, SIDEBAR, TEAL, TEAL_SURFACE, caption,
        card, heading, icon, input, primary, quiet, secondary, selected, surface,
    },
    hosts::{Auth, credentials::Secret},
};

const GROUP_COLORS: [(&str, Color); 10] = [
    ("灰色", color!(0x94a5ad)),
    ("珊瑚红", color!(0xfb7d83)),
    ("橙色", color!(0xffa461)),
    ("金色", color!(0xf1c658)),
    ("绿色", color!(0x64cf91)),
    ("青色", color!(0x53c6c2)),
    ("蓝色", color!(0x78afff)),
    ("靛蓝", color!(0x9da8f2)),
    ("紫色", color!(0xbe9af2)),
    ("粉色", color!(0xf28dbe)),
];

fn group_color(index: u8) -> Color {
    GROUP_COLORS
        .get(usize::from(index))
        .unwrap_or(&GROUP_COLORS[0])
        .1
}

#[derive(Clone, PartialEq, Eq)]
struct GroupChoice {
    group: Group,
    label: String,
}

impl fmt::Display for GroupChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

type View<'a> = Element<'a, Message>;

impl Library {
    pub(super) fn page(&self) -> View<'_> {
        let layout = container(row![self.sidebar(), self.workspace()].height(Fill))
            .style(|_| surface(CANVAS, 0));
        match &self.dialog {
            Some(Dialog::Host(editor)) => stack![layout, self.host_dialog(editor)].into(),
            Some(Dialog::Category(editor)) => stack![layout, self.category_dialog(editor)].into(),
            None => layout.into(),
        }
    }

    fn sidebar(&self) -> View<'_> {
        let all = &self.inventory.hosts;
        let mut groups =
            column![section_title("分组", Category::Group, self.store.is_some())].spacing(4);
        let ungrouped = Group::ungrouped();
        for (group, depth) in self
            .inventory
            .group_tree()
            .into_iter()
            .chain([(&ungrouped, 0)])
        {
            if self
                .inventory
                .ancestors(group)
                .skip(1)
                .any(|parent| parent.id.is_some_and(|id| self.collapsed.contains(&id)))
            {
                continue;
            }
            groups = groups.push(self.group_row(group, depth));
        }
        let mut tags =
            column![section_title("标签", Category::Tag, self.store.is_some())].spacing(4);
        for tag in &self.inventory.tags {
            let count = all.iter().filter(|host| host.tags.contains(tag)).count();
            tags = tags.push(self.scope_row(Icon::Tag, tag, count, Scope::Tag(tag.clone())));
        }
        if self.inventory.tags.is_empty() {
            tags = tags.push(container(caption("暂无标签")).padding([8, 10]));
        }
        let navigation = column![
            self.scope_row(Icon::Server, "全部主机", all.len(), Scope::All),
            groups,
            tags,
        ]
        .spacing(22);
        container(
            column![
                container(heading("主机库", 17)).padding([2, 10]),
                scrollable(navigation).height(Fill),
            ]
            .spacing(18),
        )
        .padding([22, 12])
        .width(204)
        .height(Fill)
        .style(|_| {
            container::Style::default()
                .background(SIDEBAR)
                .border(Border {
                    color: BORDER,
                    width: 1.0,
                    ..Border::default()
                })
        })
        .into()
    }

    fn scope_row<'a>(
        &self,
        glyph: Icon,
        label: impl text::IntoFragment<'a>,
        count: usize,
        scope: Scope,
    ) -> View<'a> {
        let active = self.scope == scope;
        button(
            row![
                icon(glyph, if active { TEAL } else { MUTED }, 16),
                text(label)
                    .size(13)
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
                text(count.to_string())
                    .size(11)
                    .color(if active { TEAL } else { MUTED }),
            ]
            .spacing(9)
            .align_y(iced::Center),
        )
        .padding([8, 9])
        .width(Fill)
        .style(if active { selected } else { quiet })
        .on_press(Message(Event::Select(scope)))
        .into()
    }

    fn group_row(&self, group: &Group, depth: usize) -> View<'static> {
        let active = self.scope == Scope::Group(group.clone());
        let total = self
            .inventory
            .hosts
            .iter()
            .filter(|host| self.inventory.in_group(host, group))
            .count();
        let mut items = row![Space::new().width((depth.min(7) * 13) as u32)]
            .align_y(iced::Center)
            .spacing(2);
        if let Some(id) = group.id
            && self
                .inventory
                .groups
                .iter()
                .any(|entry| entry.parent_id == Some(id))
        {
            let mark = if self.collapsed.contains(&id) {
                "›"
            } else {
                "⌄"
            };
            items = items.push(
                button(text(mark).size(14))
                    .style(quiet)
                    .padding(2)
                    .width(19)
                    .on_press(Message(Event::ToggleGroup(id))),
            );
        } else {
            items = items.push(Space::new().width(19));
        }
        items
            .push(
                button(
                    row![
                        dot(group_color(group.color)),
                        text(group.name.clone())
                            .size(13)
                            .width(Fill)
                            .wrapping(text::Wrapping::WordOrGlyph),
                        text(total.to_string())
                            .size(11)
                            .color(if active { TEAL } else { MUTED }),
                    ]
                    .align_y(iced::Center)
                    .spacing(8),
                )
                .width(Fill)
                .padding([7, 8])
                .style(if active { selected } else { quiet })
                .on_press(Message(Event::Select(Scope::Group(group.clone())))),
            )
            .into()
    }

    fn group_choices(&self, label: &str) -> Vec<GroupChoice> {
        std::iter::once(GroupChoice {
            group: Group::ungrouped(),
            label: label.to_owned(),
        })
        .chain(
            self.inventory
                .group_tree()
                .into_iter()
                .map(|(group, _)| GroupChoice {
                    group: group.clone(),
                    label: self.inventory.path(group),
                }),
        )
        .collect()
    }

    fn workspace(&self) -> View<'_> {
        let scoped = self
            .inventory
            .hosts
            .iter()
            .filter(|host| match &self.scope {
                Scope::All => true,
                Scope::Group(group) => self.inventory.in_group(host, group),
                Scope::Tag(tag) => host.tags.contains(tag),
            })
            .collect::<Vec<_>>();
        let filter = self.search.trim().to_lowercase();
        let visible = scoped
            .iter()
            .copied()
            .filter(|host| {
                self.status.is_none_or(|status| host.status == status)
                    && (filter.is_empty()
                        || [&host.name, &host.endpoint.address, &host.endpoint.user]
                            .into_iter()
                            .chain(host.tags.iter())
                            .any(|value| value.to_lowercase().contains(&filter)))
            })
            .collect::<Vec<_>>();
        let title = match &self.scope {
            Scope::All => "全部主机".to_owned(),
            Scope::Group(group) => self.inventory.path(group),
            Scope::Tag(tag) => format!("# {tag}"),
        };
        let header = row![
            column![
                heading(title, 30).wrapping(text::Wrapping::WordOrGlyph),
                caption(format!("{} 台主机 · 状态取自上次 SSH 连接", scoped.len()))
            ]
            .spacing(5)
            .width(Fill),
            button(labeled(Icon::Plus, "新增主机", color!(0x112d25)))
                .padding([10, 14])
                .style(primary)
                .on_press_maybe(self.store.as_ref().map(|_| Message(Event::OpenHost(None)))),
        ]
        .align_y(iced::Center)
        .spacing(12);
        let status_tabs = row(std::iter::once(None)
            .chain(Status::ALL.map(Some))
            .map(|status| {
                button(text(status.map_or("全部", Status::label)).size(12))
                    .padding([6, 8])
                    .style(if status == self.status {
                        selected
                    } else {
                        quiet
                    })
                    .on_press(Message(Event::Filter(status)))
                    .into()
            }))
        .spacing(2);
        let find = row![
            icon(Icon::Search, MUTED, 16),
            text_input("搜索名称、地址、标签", &self.search)
                .id("host-search")
                .padding([8, 5])
                .size(13)
                .on_input(|value| Message(Event::Search(value)))
                .style(input),
        ]
        .align_y(iced::Center)
        .spacing(4);
        let toolbar = row![
            container(find)
                .padding([0, 7])
                .width(265)
                .style(|_| surface(FIELD, 7)),
            container(status_tabs).padding(3).style(|_| card(PANEL, 8))
        ]
        .spacing(10)
        .align_y(iced::Center)
        .wrap();
        let toolbar_block = column![header, toolbar].spacing(18);
        let mut body = column![toolbar_block].spacing(19);
        if let Some(error) = &self.error {
            body = body.push(
                container(text(error).color(RED).size(13))
                    .padding(12)
                    .width(Fill)
                    .style(|_| card(PANEL, 8)),
            );
        }
        if visible.is_empty() {
            let has_filters = !filter.is_empty() || self.status.is_some();
            let empty = if has_filters {
                column![
                    heading_small("没有匹配的主机"),
                    caption("调整关键词或连接状态筛选。"),
                    button(text("清除筛选").size(13))
                        .style(secondary)
                        .on_press(Message(Event::ClearFilters))
                ]
            } else if self.store.is_some() {
                column![
                    heading_small("这里还没有主机"),
                    caption("添加一台 SSH 主机，开始管理连接。"),
                    button(labeled(Icon::Plus, "新增第一台主机", TEAL))
                        .style(secondary)
                        .padding([8, 12])
                        .on_press(Message(Event::OpenHost(None)))
                ]
            } else {
                column![heading_small("主机库不可用")]
            };
            body = body.push(
                container(
                    column![
                        container(icon(Icon::Server, TEAL, 24))
                            .padding(12)
                            .style(|_| surface(TEAL_SURFACE, 10)),
                        empty.align_x(iced::Center).spacing(10),
                    ]
                    .align_x(iced::Center)
                    .spacing(16),
                )
                .center_x(Fill)
                .height(255)
                .align_y(iced::Center)
                .style(|_| card(CANVAS, 12)),
            );
        } else if matches!(&self.scope, Scope::Group(group) if visible.iter().all(|host| host.group.id == group.id))
        {
            body = body.push(host_grid(visible));
        } else {
            let mut by_group = std::collections::HashMap::<_, Vec<_>>::new();
            for host in visible {
                by_group.entry(host.group.id).or_default().push(host);
            }
            for group in self
                .inventory
                .groups
                .iter()
                .cloned()
                .chain([Group::ungrouped()])
            {
                if let Some(hosts) = by_group.remove(&group.id) {
                    let online = hosts
                        .iter()
                        .filter(|host| host.status == Status::Online)
                        .count();
                    body = body.push(
                        column![
                            row![
                                dot(group_color(group.color)),
                                heading(self.inventory.path(&group), 14).width(Shrink),
                                caption(format!("{online}/{} 在线", hosts.len()))
                            ]
                            .spacing(8)
                            .align_y(iced::Center),
                            host_grid(hosts),
                        ]
                        .spacing(10),
                    );
                }
            }
        }
        scrollable(container(body).padding([24, 26]).width(Fill))
            .width(Fill)
            .height(Fill)
            .into()
    }

    fn host_dialog<'a>(&'a self, editor: &'a Editor) -> View<'a> {
        let draft = &editor.draft;
        let groups = self.group_choices("未分组");
        let group = groups
            .iter()
            .find(|choice| choice.group.id == draft.group.id)
            .cloned();
        let tags = self
            .inventory
            .tags
            .iter()
            .chain(draft.tags.iter().filter(|tag| {
                !self
                    .inventory
                    .tags
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(tag))
            }));
        let chips = row(tags.map(|tag| {
            let active = draft
                .tags
                .iter()
                .any(|value| value.eq_ignore_ascii_case(tag));
            button(
                text(format!("{} {tag}", if active { "✓" } else { "#" }))
                    .size(12)
                    .wrapping(text::Wrapping::WordOrGlyph),
            )
            .padding([5, 7])
            .style(if active { selected } else { secondary })
            .on_press(Message(Event::ToggleTag(tag.clone())))
            .into()
        }))
        .spacing(5)
        .wrap();
        let tag_input = row![
            entry(Field::NewTag, "输入标签名", &draft.new_tag).on_submit(Message(Event::AddTag)),
            button(text("添加").size(12))
                .style(secondary)
                .padding([8, 10])
                .on_press(Message(Event::AddTag)),
        ]
        .spacing(6)
        .align_y(iced::Center);
        let basic = section(
            "基本信息",
            column![
                field(
                    "显示名称",
                    entry(Field::Name, "留空时使用主机地址", &draft.name).id("host-name")
                ),
                field(
                    "分组",
                    pick_list(groups, group, |choice| Message(Event::SelectGroup(
                        choice.group
                    )))
                    .width(Fill)
                    .text_size(13)
                    .padding(8)
                ),
                field("标签", column![tag_input, chips].spacing(6)),
                field("备注", entry(Field::Notes, "用途或其他说明", &draft.notes)),
            ]
            .spacing(12),
        );
        let address = row![
            field(
                "主机地址 *",
                entry(Field::Address, "IP 地址或域名", &draft.address).id("host-address")
            ),
            container(field(
                "端口",
                entry(Field::Port, "22", &draft.port).id("host-port")
            ))
            .width(72),
        ]
        .spacing(9);
        let mut connection = column![
            address,
            field(
                "用户名",
                entry(Field::User, "留空时使用系统默认", &draft.user)
            ),
            field(
                "认证方式",
                pick_list(Auth::ALL, Some(draft.auth), |auth| Message(
                    Event::SelectAuth(auth)
                ))
                .width(Fill)
                .text_size(13)
                .padding(8)
            ),
        ]
        .spacing(12);
        if draft.auth == Auth::IdentityFile {
            connection = connection.push(field(
                "私钥路径 *",
                entry(Field::KeyPath, "~/.ssh/id_ed25519", &draft.key_path),
            ));
        } else if draft.auth == Auth::Password {
            let saved = draft.id.and_then(|id| self.host(id)).is_some_and(|host| {
                host.credential_id.is_some()
                    && draft
                        .endpoint()
                        .is_ok_and(|endpoint| endpoint == host.endpoint)
            });
            let placeholder = if saved && !draft.clear_password {
                "留空保留已保存密码"
            } else {
                "留空则连接时提示输入"
            };
            let mut password = column![
                field(
                    "密码",
                    text_input(placeholder, draft.password.expose())
                        .id("host-password")
                        .secure(true)
                        .size(13)
                        .padding(8)
                        .style(input)
                        .on_input(|value| Message(Event::EditPassword(Secret::new(value))))
                ),
                caption("填写后通过系统凭据库保存。"),
            ]
            .spacing(7);
            if saved {
                password = password.push(
                    button(
                        text(if draft.clear_password {
                            "撤销移除密码"
                        } else {
                            "移除已保存密码"
                        })
                        .size(12),
                    )
                    .style(quiet)
                    .padding([4, 6])
                    .on_press(Message(Event::ClearPassword)),
                );
            }
            connection = connection.push(password);
        }
        let connection = section("SSH 连接", connection);
        let paste = column![
            caption("从 SSH 命令填充"),
            row![
                entry(
                    Field::Command,
                    "ssh deploy@10.0.0.5 -p 2222",
                    &draft.command
                )
                .on_submit(Message(Event::Import)),
                button(text("填充").size(13))
                    .style(secondary)
                    .padding([8, 13])
                    .on_press(Message(Event::Import)),
            ]
            .spacing(8)
            .align_y(iced::Center)
        ]
        .spacing(6);
        let mut body = column![paste, row![basic, connection].spacing(12)].spacing(15);
        if let Some(error) = &editor.error {
            body = body.push(text(error).size(13).color(RED));
        } else if let Some((endpoint, status, detail)) = &editor.result
            && draft.endpoint().is_ok_and(|current| current == *endpoint)
        {
            body = body.push(text(detail).size(13).color(status_color(*status)));
        }
        let footer = row![
            button(
                text(if editor.pending.is_some() {
                    "测试中…"
                } else {
                    "测试连接"
                })
                .size(13)
            )
            .style(secondary)
            .padding([9, 12])
            .on_press_maybe(
                (editor.pending.is_none() && !editor.saving).then_some(Message(Event::Test))
            ),
            Space::new().width(Fill),
            button(text("取消").size(13))
                .style(quiet)
                .padding([9, 12])
                .on_press(Message(Event::CloseDialog)),
            button(
                text(if editor.saving {
                    "保存中…"
                } else if draft.id.is_some() {
                    "保存修改"
                } else {
                    "创建主机"
                })
                .size(13)
            )
            .style(primary)
            .padding([9, 13])
            .on_press_maybe(
                (editor.pending.is_none() && !editor.saving).then_some(Message(Event::SaveHost))
            ),
        ]
        .align_y(iced::Center)
        .spacing(6);
        let title = if draft.id.is_some() {
            "编辑主机"
        } else {
            "新增主机"
        };
        dialog(title, body.into(), footer.into(), 735, 575)
    }
    fn category_dialog<'a>(&'a self, editor: &'a CategoryEditor) -> View<'a> {
        let (title, placeholder) = match editor.kind {
            Category::Group => ("新建分组", "例如：工作环境"),
            Category::Tag => ("新建标签", "例如：生产环境"),
        };
        let mut body = column![field(
            "名称",
            text_input(placeholder, &editor.name)
                .id("category-name")
                .style(input)
                .size(14)
                .padding(10)
                .on_input(|value| Message(Event::EditCategory(value)))
                .on_submit(Message(Event::SaveCategory))
        )]
        .spacing(9);
        if matches!(editor.kind, Category::Group) {
            let choices = self.group_choices("顶层（无上级）");
            let parent = choices
                .iter()
                .find(|option| option.group.id == editor.parent)
                .cloned();
            let swatches = row(GROUP_COLORS
                .iter()
                .enumerate()
                .map(|(index, &(name, color))| {
                    let active = usize::from(editor.color) == index;
                    iced::widget::tooltip(
                        button(
                            container(Space::new())
                                .width(13)
                                .height(13)
                                .style(move |_| surface(color, 5)),
                        )
                        .padding(5)
                        .style(if active { selected } else { quiet })
                        .on_press(Message(Event::GroupColor(index as u8))),
                        container(caption(name))
                            .padding(5)
                            .style(|_| card(PANEL, 5)),
                        iced::widget::tooltip::Position::Top,
                    )
                    .into()
                }))
            .spacing(3);
            let preview = if editor.name.trim().is_empty() {
                "输入名称后预览"
            } else {
                editor.name.trim()
            };
            body = body
                .push(field(
                    "上级分组",
                    pick_list(choices, parent, |choice| {
                        Message(Event::GroupParent(choice.group.id))
                    })
                    .width(Fill)
                    .text_size(13)
                    .padding(8),
                ))
                .push(field("颜色", swatches))
                .push(
                    row![
                        caption("预览"),
                        dot(group_color(editor.color)),
                        caption(preview)
                    ]
                    .align_y(iced::Center)
                    .spacing(9),
                );
        }
        if let Some(error) = &editor.error {
            body = body.push(text(error).size(13).color(RED));
        }
        let footer = row![
            Space::new().width(Fill),
            button(text("取消").size(13))
                .style(quiet)
                .padding([8, 12])
                .on_press(Message(Event::CloseDialog)),
            button(text("创建").size(13))
                .style(primary)
                .padding([8, 12])
                .on_press(Message(Event::SaveCategory)),
        ]
        .spacing(8);
        dialog(
            title,
            body.into(),
            footer.into(),
            380,
            if matches!(editor.kind, Category::Group) {
                345
            } else {
                205
            },
        )
    }
}

fn host_grid(hosts: Vec<&Host>) -> View<'_> {
    grid(hosts.into_iter().map(host_card))
        .fluid(315)
        .spacing(12)
        .height(Shrink)
        .into()
}

fn host_card(host: &Host) -> View<'_> {
    let endpoint = &host.endpoint;
    let address = if endpoint.address.contains(':') {
        format!("[{}]", endpoint.address)
    } else {
        endpoint.address.clone()
    };
    let user = if endpoint.user.is_empty() {
        String::new()
    } else {
        format!("{}@", endpoint.user)
    };
    let identity = format!("{user}{address}:{}", endpoint.port);
    let mut labels = vec![
        container(
            text(host.group.name.as_str())
                .size(11)
                .color(MUTED)
                .wrapping(text::Wrapping::WordOrGlyph),
        )
        .padding([3, 6])
        .style(|_| surface(FIELD, 4))
        .into(),
    ];
    labels.extend(host.tags.iter().map(|tag| {
        container(
            text(format!("# {tag}"))
                .size(11)
                .color(TEAL)
                .wrapping(text::Wrapping::WordOrGlyph),
        )
        .padding([3, 6])
        .style(|_| surface(TEAL_SURFACE, 4))
        .into()
    }));
    let mut details = column![
        row![
            container(icon(Icon::Server, TEAL, 17))
                .padding(8)
                .style(|_| surface(TEAL_SURFACE, 8)),
            Space::new().width(Fill),
            row![
                dot(status_color(host.status)),
                text(host.status.label())
                    .size(11)
                    .color(status_color(host.status))
            ]
            .spacing(5)
            .align_y(iced::Center),
        ]
        .align_y(iced::Center),
        column![
            heading(host.name.as_str(), 16).wrapping(text::Wrapping::WordOrGlyph),
            text(identity)
                .size(12)
                .font(Font::MONOSPACE)
                .color(MUTED)
                .wrapping(text::Wrapping::WordOrGlyph),
        ]
        .spacing(3),
        row(labels).spacing(5).wrap(),
    ]
    .spacing(10);
    if !host.notes.is_empty() {
        details = details.push(caption(host.notes.as_str()).wrapping(text::Wrapping::WordOrGlyph));
    }
    container(
        column![
            details,
            rule::horizontal(1).style(|_| rule::Style {
                color: BORDER,
                radius: 0.0.into(),
                fill_mode: rule::FillMode::Full,
                snap: true
            }),
            row![
                button(text("编辑").size(12))
                    .style(quiet)
                    .padding([6, 9])
                    .on_press(Message(Event::OpenHost(Some(host.id)))),
                Space::new().width(Fill),
                button(labeled(Icon::Arrow, "连接", TEAL))
                    .style(secondary)
                    .padding([6, 9])
                    .on_press(Message(Event::Connect(host.id))),
            ]
            .align_y(iced::Center),
        ]
        .spacing(9),
    )
    .padding(13)
    .width(Fill)
    .style(|_| card(PANEL, 10))
    .into()
}

fn section_title(label: &'static str, kind: Category, enabled: bool) -> View<'static> {
    row![
        caption(label).width(Fill),
        button(icon(Icon::Plus, MUTED, 14))
            .style(quiet)
            .padding(5)
            .on_press_maybe(enabled.then_some(Message(Event::OpenCategory(kind))))
    ]
    .align_y(iced::Center)
    .padding([0, 7])
    .into()
}

fn dialog<'a>(
    title: &'static str,
    body: View<'a>,
    footer: View<'a>,
    width: u32,
    height: u32,
) -> View<'a> {
    let heading = row![
        heading(title, 21).width(Fill),
        button(icon(Icon::Close, MUTED, 16))
            .style(quiet)
            .padding(6)
            .on_press(Message(Event::CloseDialog))
    ]
    .align_y(iced::Center);
    let card = container(column![
        container(heading).padding([13, 18]),
        scrollable(container(body).padding([8, 18])).height(Fill),
        container(footer)
            .width(Fill)
            .padding([12, 18])
            .style(|_| surface(SIDEBAR, 10)),
    ])
    .width(Fill)
    .height(Fill)
    .max_width(width)
    .max_height(height)
    .style(|_| card(PANEL, 12));
    opaque(container(card).padding(17).center(Fill).style(|_| {
        surface(
            Color {
                a: 0.73,
                ..color!(0x090e12)
            },
            0,
        )
    }))
}

fn section<'a>(title: &'static str, content: impl Into<View<'a>>) -> View<'a> {
    container(column![heading(title, 14), content.into()].spacing(11))
        .padding(12)
        .width(Fill)
        .style(|_| card(SIDEBAR, 8))
        .into()
}

fn field<'a>(title: &'static str, content: impl Into<View<'a>>) -> View<'a> {
    column![caption(title), content.into()]
        .spacing(5)
        .width(Fill)
        .into()
}

fn entry<'a>(field: Field, placeholder: &str, value: &str) -> text_input::TextInput<'a, Message> {
    text_input(placeholder, value)
        .size(13)
        .padding(8)
        .style(input)
        .on_input(move |value| Message(Event::EditField(field, value)))
}

fn heading_small(value: &'static str) -> text::Text<'static> {
    heading(value, 19)
}

fn dot<'a>(color: Color) -> View<'a> {
    container(Space::new())
        .width(7)
        .height(7)
        .style(move |_| surface(color, 5))
        .into()
}

fn status_color(status: Status) -> Color {
    match status {
        Status::Online => TEAL,
        Status::Offline => RED,
        Status::Unknown => GOLD,
    }
}

fn labeled(kind: Icon, label: &'static str, color: Color) -> View<'static> {
    row![icon(kind, color, 15), text(label).size(13)]
        .spacing(6)
        .align_y(iced::Center)
        .width(Shrink)
        .into()
}
