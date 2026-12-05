use std::fmt;

use iced::{
    Border, Color, Element, Fill, Font, Length, Padding, Shadow, Shrink, Vector, color, mouse,
    widget::{
        Space, button, checkbox, column, container, grid, mouse_area, opaque, pick_list,
        responsive, row, rule, scrollable, stack, text, text_input, tooltip,
    },
};

use super::{
    Category, CategoryEditor, Dialog, Editor, Event, Field, Group, Host, HostDisplay, Library,
    Message, Scope, Status,
};
use crate::{
    desktop::style::{
        ACCENT, ACCENT_SURFACE, BORDER, CANVAS, FIELD, GOLD, Icon, MUTED, ON_PRIMARY, PANEL, RED,
        SCRIM, SIDEBAR, SMALL_TEXT_SIZE, SUCCESS, TEXT, UI_TEXT_SIZE, UiColor, caption, card,
        heading, icon, input, primary, quiet, secondary, selected, surface,
    },
    hosts::{Auth, credentials::Secret},
};

const CONTENT_INSET: u32 = 26;
const HEADER_TOP: u32 = 24;
const ACTION_TOP: u32 = 6;
const ACTION_HEIGHT: u32 = 38;
const HOST_SELECTION: Color = color!(0x076fce);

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
            .style(|theme| surface(theme, CANVAS, 0));
        match &self.dialog {
            Some(Dialog::Host(editor)) => stack![layout, self.host_dialog(editor)].into(),
            Some(Dialog::Category(editor)) => stack![layout, self.category_dialog(editor)].into(),
            Some(Dialog::HostActions) => stack![
                layout,
                mouse_area(Space::new().width(Fill).height(Fill))
                    .on_press(Message(Event::CloseDialog)),
                container(opaque(host_actions_menu()))
                    .align_right(Fill)
                    .padding(
                        Padding::ZERO
                            .top(HEADER_TOP + ACTION_TOP + ACTION_HEIGHT + 6)
                            .right(CONTENT_INSET)
                            .bottom(8)
                    ),
            ]
            .into(),
            None => layout.into(),
        }
    }

    fn sidebar(&self) -> View<'_> {
        let all = &self.inventory.hosts;
        let offline = all
            .iter()
            .filter(|host| host.status == Status::Offline)
            .count();
        let library = column![
            container(heading("主机库", SMALL_TEXT_SIZE).style(MUTED.text_style())).padding([3, 8]),
            self.scope_row(Icon::Server, "全部主机", all.len(), Some(Scope::All)),
            self.scope_row(Icon::Star, "收藏", 0, None),
            self.scope_row(Icon::Clock, "最近使用", 0, None),
            self.scope_row(Icon::Offline, "离线", offline, None),
        ]
        .spacing(1);
        let mut groups =
            column![section_title("分组", Category::Group, self.store.is_some())].spacing(1);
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
            column![section_title("标签", Category::Tag, self.store.is_some())].spacing(1);
        for tag in &self.inventory.tags {
            let count = all.iter().filter(|host| host.tags.contains(tag)).count();
            tags = tags.push(self.scope_row(Icon::Tag, tag, count, Some(Scope::Tag(tag.clone()))));
        }
        if self.inventory.tags.is_empty() {
            tags = tags.push(container(caption("暂无标签")).padding([8, 10]));
        }
        let navigation = column![library, groups, tags].spacing(15);
        container(scrollable(navigation).height(Fill))
            .padding([10, 10])
            .width(204)
            .height(Fill)
            .style(|theme| {
                container::Style::default()
                    .background(SIDEBAR.resolve(theme))
                    .border(Border {
                        color: BORDER.resolve(theme),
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
        scope: Option<Scope>,
    ) -> View<'a> {
        let content = row![
            icon(glyph, ACCENT, 15),
            heading(label, UI_TEXT_SIZE)
                .width(Fill)
                .wrapping(text::Wrapping::WordOrGlyph),
            caption(count.to_string()),
        ]
        .spacing(8)
        .align_y(iced::Center);
        match scope {
            Some(scope) => button(content)
                .padding([5, 8])
                .width(Fill)
                .style(if self.scope == scope { selected } else { quiet })
                .on_press(Message(Event::Select(scope)))
                .into(),
            None => container(content).padding([5, 8]).width(Fill).into(),
        }
    }

    fn group_row(&self, group: &Group, depth: usize) -> View<'static> {
        let active = self.scope == Scope::Group(group.clone());
        let total = self
            .inventory
            .hosts
            .iter()
            .filter(|host| self.inventory.in_group(host, group))
            .count();
        let mut items = row![Space::new().width((depth.min(7) * 12) as u32)].align_y(iced::Center);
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
                button(text(mark).size(13).align_x(iced::Center).width(Fill))
                    .style(quiet)
                    .padding([2, 0])
                    .width(14)
                    .on_press(Message(Event::ToggleGroup(id))),
            );
        }
        items
            .push(
                button(
                    row![
                        container(dot(group_color(group.color))).center_x(15),
                        heading(group.name.clone(), UI_TEXT_SIZE)
                            .width(Fill)
                            .wrapping(text::Wrapping::WordOrGlyph),
                        caption(total.to_string()),
                    ]
                    .align_y(iced::Center)
                    .spacing(8),
                )
                .width(Fill)
                .padding([5, 8])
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
                filter.is_empty()
                    || [&host.name, &host.endpoint.address, &host.endpoint.user]
                        .into_iter()
                        .chain(host.tags.iter())
                        .any(|value| value.to_lowercase().contains(&filter))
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
            container(
                row![
                    tooltip(
                        button(icon(Icon::More, TEXT, 18))
                            .padding([0, 10])
                            .height(ACTION_HEIGHT)
                            .style(if matches!(self.dialog, Some(Dialog::HostActions)) {
                                selected
                            } else {
                                secondary
                            })
                            .on_press(Message(Event::OpenHostActions)),
                        container(caption("更多操作"))
                            .padding(5)
                            .style(|theme| card(theme, SIDEBAR, 5)),
                        tooltip::Position::Top,
                    ),
                    button(
                        row![
                            text("+").size(18).color(ON_PRIMARY),
                            text("新增主机").size(13).color(ON_PRIMARY),
                        ]
                        .height(ACTION_HEIGHT)
                        .align_y(iced::Center)
                        .spacing(7),
                    )
                    .padding([0, 14])
                    .style(primary)
                    .on_press_maybe(self.store.as_ref().map(|_| Message(Event::OpenHost(None)))),
                ]
                .spacing(6)
                .align_y(iced::Center)
            )
            .padding(Padding::ZERO.top(ACTION_TOP)),
        ]
        .spacing(12);
        let mut by_group = std::collections::HashMap::<_, Vec<_>>::new();
        for host in visible.iter().copied() {
            by_group.entry(host.group.id).or_default().push(host);
        }
        let visible_groups = by_group.keys().copied().collect::<Vec<_>>();
        let list_selection =
            (self.display == HostDisplay::List && !visible.is_empty()).then(|| {
                let ids = visible.iter().map(|host| host.id).collect::<Vec<_>>();
                let all = ids.iter().all(|id| self.selected_hosts.contains(id));
                (ids, all)
            });
        let mut body = column![self.workspace_toolbar(visible_groups)].spacing(15);
        if let Some(error) = &self.error {
            body = body.push(
                container(text(error).style(RED.text_style()).size(13))
                    .padding(12)
                    .width(Fill)
                    .style(|theme| card(theme, PANEL, 8)),
            );
        }
        if visible.is_empty() {
            let empty = if !filter.is_empty() {
                column![
                    heading_small("没有匹配的主机"),
                    caption("试试其他名称、地址或标签。"),
                    button(text("清除筛选").size(13))
                        .style(secondary)
                        .on_press(Message(Event::ClearFilters))
                ]
            } else if self.store.is_some() {
                column![
                    heading_small("这里还没有主机"),
                    caption("添加一台 SSH 主机，开始管理连接。"),
                    button(labeled(Icon::Plus, "新增第一台主机", ACCENT))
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
                        container(icon(Icon::Server, ACCENT, 24))
                            .padding(12)
                            .style(|theme| surface(theme, ACCENT_SURFACE, 10)),
                        empty.align_x(iced::Center).spacing(10),
                    ]
                    .align_x(iced::Center)
                    .spacing(16),
                )
                .center_x(Fill)
                .height(255)
                .align_y(iced::Center)
                .style(|theme| card(theme, CANVAS, 12)),
            );
        } else {
            if let Some((ids, all)) = &list_selection {
                body = body.push(host_list_header(
                    ids.clone(),
                    *all,
                    !self.selected_hosts.is_empty(),
                ));
            }
            if matches!(&self.scope, Scope::Group(group) if visible.iter().all(|host| host.group.id == group.id))
            {
                body = body.push(self.host_results(visible));
            } else {
                let ungrouped = Group::ungrouped();
                for group in self.inventory.groups.iter().chain([&ungrouped]) {
                    if let Some(hosts) = by_group.remove(&group.id) {
                        body = body.push(self.host_section(group, hosts));
                    }
                }
            }
        }
        let inset = iced::padding::horizontal(CONTENT_INSET);
        let mut workspace = column![
            container(header).padding(inset.top(HEADER_TOP).bottom(16)),
            scrollable(container(body).padding(inset.bottom(24)).width(Fill))
                .width(Fill)
                .height(Fill),
        ]
        .width(Fill)
        .height(Fill);
        if let Some((ids, all)) = list_selection
            && !self.selected_hosts.is_empty()
        {
            workspace = workspace.push(host_selection_bar(self.selected_hosts.len(), ids, all));
        }
        workspace.into()
    }

    fn workspace_toolbar(&self, groups: Vec<Option<i64>>) -> View<'_> {
        let all_collapsed =
            !groups.is_empty() && groups.iter().all(|id| self.collapsed_sections.contains(id));
        responsive(move |size| {
            let find = row![
                icon(Icon::Search, MUTED, 16),
                text_input("搜索名称、地址、标签", &self.search)
                    .id("host-search")
                    .padding([8, 5])
                    .size(UI_TEXT_SIZE)
                    .on_input(|value| Message(Event::Search(value)))
                    .style(input),
            ]
            .align_y(iced::Center)
            .spacing(4);
            let search = container(find)
                .padding([0, 7])
                .width(265)
                .style(|theme| surface(theme, FIELD, 7));
            let mut controls = row![].spacing(6).align_y(iced::Center);
            if self.scope == Scope::All {
                let (glyph, label) = if all_collapsed {
                    (Icon::Unfold, "全部展开")
                } else {
                    (Icon::Fold, "全部折叠")
                };
                controls = controls.push(control_icon(
                    glyph,
                    label,
                    (!groups.is_empty()).then(|| Message(Event::ToggleSections(groups.clone()))),
                    false,
                ));
            }
            let controls = controls
                .push(control_icon(Icon::Sort, "排序", None, false))
                .push(
                    container(
                        row![
                            control_icon(
                                Icon::List,
                                "列表展示",
                                Some(Message(Event::SetDisplay(HostDisplay::List))),
                                self.display == HostDisplay::List
                            ),
                            control_icon(
                                Icon::Grid,
                                "卡片展示",
                                Some(Message(Event::SetDisplay(HostDisplay::Cards))),
                                self.display == HostDisplay::Cards
                            ),
                        ]
                        .spacing(2),
                    )
                    .padding(2)
                    .style(|theme| surface(theme, FIELD, 7)),
                )
                .push(control_icon(Icon::Info, "性能指标监控", None, false));
            if size.width >= 440.0 {
                row![search, Space::new().width(Fill), controls]
                    .align_y(iced::Center)
                    .spacing(8)
                    .into()
            } else {
                column![container(controls).align_right(Fill), search]
                    .spacing(8)
                    .into()
            }
        })
        .height(Shrink)
        .into()
    }

    fn host_section<'a>(&self, group: &Group, hosts: Vec<&'a Host>) -> View<'a> {
        let online = hosts
            .iter()
            .filter(|host| host.status == Status::Online)
            .count();
        let collapsible = self.scope == Scope::All;
        let collapsed = collapsible && self.collapsed_sections.contains(&group.id);
        let label = row![
            dot(group_color(group.color)),
            heading(self.inventory.path(group), 13).wrapping(text::Wrapping::WordOrGlyph),
            caption(format!("{online}/{} 在线", hosts.len())),
        ]
        .spacing(7)
        .align_y(iced::Center);
        let header: View<'a> = if collapsible {
            button(
                row![
                    icon(
                        if collapsed {
                            Icon::Chevron
                        } else {
                            Icon::ChevronDown
                        },
                        MUTED,
                        14
                    ),
                    label,
                ]
                .spacing(5)
                .align_y(iced::Center),
            )
            .padding([4, 5])
            .style(quiet)
            .on_press(Message(Event::ToggleSection(group.id)))
            .into()
        } else {
            container(label).padding([4, 5]).into()
        };
        let mut section = column![header].spacing(6);
        if !collapsed {
            section = section.push(self.host_results(hosts));
        }
        section.into()
    }

    fn host_results<'a>(&self, hosts: Vec<&'a Host>) -> View<'a> {
        match self.display {
            HostDisplay::Cards => host_grid(hosts),
            HostDisplay::List => column(hosts.into_iter().enumerate().map(|(index, host)| {
                host_list_row(host, index % 2 != 0, self.selected_hosts.contains(&host.id))
            }))
            .into(),
        }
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
                    .size(SMALL_TEXT_SIZE)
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
            button(text("添加").size(SMALL_TEXT_SIZE))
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
                        .size(SMALL_TEXT_SIZE),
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
            body = body.push(text(error).size(13).style(RED.text_style()));
        } else if let Some((endpoint, status, detail)) = &editor.result
            && draft.endpoint().is_ok_and(|current| current == *endpoint)
        {
            body = body.push(
                text(detail)
                    .size(13)
                    .style(status_color(*status).text_style()),
            );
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
                                .style(move |theme| surface(theme, color, 5)),
                        )
                        .padding(5)
                        .style(if active { selected } else { quiet })
                        .on_press(Message(Event::GroupColor(index as u8))),
                        container(caption(name))
                            .padding(5)
                            .style(|theme| card(theme, PANEL, 5)),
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
            body = body.push(text(error).size(13).style(RED.text_style()));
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

fn host_address(host: &Host) -> String {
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
    format!("{user}{address}:{}", endpoint.port)
}

fn host_list_columns<'a>(cells: [View<'a>; 6]) -> View<'a> {
    row(cells
        .into_iter()
        .zip([28, 26, 18, 9, 13, 16])
        .map(|(cell, width)| container(cell).width(Length::FillPortion(width)).into()))
    .align_y(iced::Center)
    .spacing(8)
    .width(Fill)
    .into()
}

fn selection_checkbox<'a>(
    checked: bool,
    on_blue: bool,
    on_toggle: impl Fn(bool) -> Message + 'a,
) -> checkbox::Checkbox<'a, Message> {
    checkbox(checked)
        .size(16)
        .on_toggle(on_toggle)
        .style(move |theme, status| {
            let (background, border) = if on_blue {
                (Color::TRANSPARENT, Color::TRANSPARENT)
            } else if checked {
                (HOST_SELECTION, HOST_SELECTION)
            } else if matches!(status, checkbox::Status::Hovered { .. }) {
                (FIELD.resolve(theme), MUTED.resolve(theme))
            } else {
                (FIELD.resolve(theme), BORDER.resolve(theme))
            };
            checkbox::Style {
                background: background.into(),
                icon_color: ON_PRIMARY,
                border: Border {
                    color: border,
                    width: 1.0,
                    radius: 4.0.into(),
                },
                text_color: None,
            }
        })
}

fn host_list_header(ids: Vec<i64>, all_selected: bool, some_selected: bool) -> View<'static> {
    column![
        responsive(move |size| {
            let ids = ids.clone();
            let mut select = selection_checkbox(all_selected || some_selected, false, move |_| {
                Message(Event::ToggleAllHosts(ids.clone()))
            });
            if some_selected && !all_selected {
                select = select.icon(checkbox::Icon {
                    font: Font::DEFAULT,
                    code_point: '-',
                    size: None,
                    line_height: text::LineHeight::default(),
                    shaping: text::Shaping::Basic,
                });
            }
            let select = tooltip(
                select,
                container(caption(if all_selected {
                    "取消全选"
                } else {
                    "全选当前结果"
                }))
                .padding(5)
                .style(|theme| card(theme, SIDEBAR, 5)),
                tooltip::Position::Top,
            );
            let header = if size.width >= 640.0 {
                host_list_columns([
                    container(caption("名称"))
                        .padding(Padding::ZERO.left(15))
                        .into(),
                    caption("地址").into(),
                    caption("标签").into(),
                    caption("延迟").into(),
                    caption("上次连接").into(),
                    Space::new().into(),
                ])
            } else {
                container(caption("名称 / 地址"))
                    .padding(Padding::ZERO.left(15))
                    .into()
            };
            container(row![select, header].spacing(12).align_y(iced::Center))
                .padding([4, 10])
                .width(Fill)
                .into()
        })
        .height(Shrink),
        rule::horizontal(1).style(|theme| rule::Style {
            color: BORDER.resolve(theme),
            radius: 0.0.into(),
            fill_mode: rule::FillMode::Full,
            snap: true,
        }),
    ]
    .into()
}

fn host_list_row(host: &Host, alternate: bool, checked: bool) -> View<'_> {
    responsive(move |size| {
        let wide = size.width >= 640.0;
        let identity = host_address(host);
        let foreground = if checked { ON_PRIMARY.into() } else { TEXT };
        let subdued = if checked {
            color!(0xd9edff).into()
        } else {
            MUTED
        };
        let name = row![
            tooltip(
                dot(if checked {
                    ON_PRIMARY.into()
                } else {
                    status_color(host.status)
                }),
                container(caption(host.status.label()))
                    .padding(5)
                    .style(|theme| card(theme, SIDEBAR, 5)),
                tooltip::Position::Top,
            ),
            column![
                heading(host.name.as_str(), 13)
                    .style(foreground.text_style())
                    .wrapping(text::Wrapping::WordOrGlyph),
                caption(if wide {
                    "SSH".to_owned()
                } else {
                    identity.clone()
                })
                .style(subdued.text_style())
                .wrapping(text::Wrapping::WordOrGlyph),
            ]
            .width(Fill),
        ]
        .align_y(iced::Center)
        .spacing(8);
        let actions = row![
            button(
                text("编辑")
                    .size(SMALL_TEXT_SIZE)
                    .style(subdued.text_style())
            )
            .style(quiet)
            .padding([4, 6])
            .on_press(Message(Event::OpenHost(Some(host.id)))),
            button(
                text("连接")
                    .size(SMALL_TEXT_SIZE)
                    .style(if checked { ON_PRIMARY.into() } else { ACCENT }.text_style())
            )
            .style(quiet)
            .padding([4, 6])
            .on_press(Message(Event::Connect(host.id))),
        ]
        .spacing(2);
        let line = if wide {
            let tags = row(host.tags.iter().map(|tag| {
                container(
                    caption(tag.as_str())
                        .style(subdued.text_style())
                        .wrapping(text::Wrapping::WordOrGlyph),
                )
                .padding([2, 6])
                .style(move |theme| {
                    surface(
                        theme,
                        if checked {
                            color!(0x125ea8).into()
                        } else {
                            FIELD
                        },
                        4,
                    )
                })
                .into()
            }))
            .spacing(4)
            .wrap();
            host_list_columns([
                name.into(),
                text(identity)
                    .size(SMALL_TEXT_SIZE)
                    .style(foreground.text_style())
                    .wrapping(text::Wrapping::WordOrGlyph)
                    .into(),
                tags.into(),
                caption("—").style(subdued.text_style()).into(),
                caption("—").style(subdued.text_style()).into(),
                actions.into(),
            ])
        } else {
            row![name, actions].align_y(iced::Center).spacing(6).into()
        };
        let id = host.id;
        let select = selection_checkbox(checked, checked, move |value| {
            Message(Event::SetHostSelected(id, value))
        });
        mouse_area(
            container(
                row![select, line]
                    .spacing(12)
                    .align_y(iced::Center)
                    .width(Fill),
            )
            .padding([6, 10])
            .width(Fill)
            .style(move |theme| {
                if checked {
                    surface(theme, HOST_SELECTION, 5)
                } else if alternate {
                    surface(theme, PANEL, 5)
                } else {
                    container::Style::default()
                }
            }),
        )
        .on_press(Message(Event::SetHostSelected(id, !checked)))
        .interaction(mouse::Interaction::Pointer)
        .into()
    })
    .height(Shrink)
    .into()
}

fn host_selection_bar(count: usize, ids: Vec<i64>, all_selected: bool) -> View<'static> {
    let mut actions =
        row![container(heading(format!("已选择 {count} 台"), SMALL_TEXT_SIZE)).padding([3, 5]),]
            .align_y(iced::Center)
            .spacing(4);
    for (glyph, label, color) in [
        (Icon::Terminal, "连接", TEXT),
        (Icon::Star, "收藏", TEXT),
        (Icon::Folder, "移动到…", TEXT),
        (Icon::Tag, "添加标签…", TEXT),
        (Icon::Trash, "删除", RED),
    ] {
        actions = actions.push(container(labeled(glyph, label, color)).padding([4, 5]));
    }
    let actions = actions
        .push(
            button(labeled(
                Icon::Tasks,
                if all_selected {
                    "取消全选"
                } else {
                    "全选"
                },
                TEXT,
            ))
            .padding([4, 5])
            .style(quiet)
            .on_press(Message(Event::ToggleAllHosts(ids))),
        )
        .push(
            button(labeled(Icon::Close, "取消", MUTED))
                .padding([4, 5])
                .style(quiet)
                .on_press(Message(Event::ClearHostSelection)),
        );
    container(container(actions.wrap()).padding([5, 7]).style(|theme| {
        card(theme, PANEL, 10).shadow(Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.35),
            offset: Vector::new(0.0, 3.0),
            blur_radius: 12.0,
        })
    }))
    .center_x(Fill)
    .padding([7, 12])
    .into()
}

fn host_card(host: &Host) -> View<'_> {
    let mut labels = vec![
        container(
            text(host.group.name.as_str())
                .size(SMALL_TEXT_SIZE)
                .style(MUTED.text_style())
                .wrapping(text::Wrapping::WordOrGlyph),
        )
        .padding([3, 6])
        .style(|theme| surface(theme, FIELD, 4))
        .into(),
    ];
    labels.extend(host.tags.iter().map(|tag| {
        container(
            text(format!("# {tag}"))
                .size(SMALL_TEXT_SIZE)
                .style(ACCENT.text_style())
                .wrapping(text::Wrapping::WordOrGlyph),
        )
        .padding([3, 6])
        .style(|theme| surface(theme, ACCENT_SURFACE, 4))
        .into()
    }));
    let mut details = column![
        row![
            container(icon(Icon::Server, MUTED, 17))
                .padding(8)
                .style(|theme| surface(theme, FIELD, 8)),
            Space::new().width(Fill),
            row![
                dot(status_color(host.status)),
                text(host.status.label())
                    .size(SMALL_TEXT_SIZE)
                    .style(status_color(host.status).text_style())
            ]
            .spacing(5)
            .align_y(iced::Center),
        ]
        .align_y(iced::Center),
        column![
            heading(host.name.as_str(), 16).wrapping(text::Wrapping::WordOrGlyph),
            text(host_address(host))
                .size(SMALL_TEXT_SIZE)
                .font(Font::MONOSPACE)
                .style(MUTED.text_style())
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
            rule::horizontal(1).style(|theme| rule::Style {
                color: BORDER.resolve(theme),
                radius: 0.0.into(),
                fill_mode: rule::FillMode::Full,
                snap: true
            }),
            row![
                button(text("编辑").size(SMALL_TEXT_SIZE))
                    .style(quiet)
                    .padding([6, 9])
                    .on_press(Message(Event::OpenHost(Some(host.id)))),
                Space::new().width(Fill),
                button(labeled(Icon::Arrow, "连接", ACCENT))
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
    .style(|theme| card(theme, PANEL, 10))
    .into()
}

fn host_actions_menu() -> View<'static> {
    let items = [
        (Icon::Download, "导入"),
        (Icon::Key, "凭证管理"),
        (Icon::Refresh, "刷新主机状态"),
        (Icon::Tag, "标签"),
        (Icon::Cloud, "云同步设置"),
        (Icon::Shield, "开启隐私模式"),
        (Icon::Tag, "管理分组与标签"),
        (Icon::Download, "导出筛选结果"),
        (Icon::Grid, "切换列表视图"),
        (Icon::Account, "账户与登录"),
    ];
    let mut menu = column![].spacing(1);
    for (index, (glyph, label)) in items.into_iter().enumerate() {
        if index == 6 {
            menu = menu.push(container(rule::horizontal(1)).padding([4, 3]));
        }
        menu = menu.push(
            container(labeled(glyph, label, TEXT))
                .padding([6, 8])
                .width(Fill),
        );
    }
    container(scrollable(menu).height(Shrink))
        .width(224)
        .padding(5)
        .style(|theme| {
            card(theme, PANEL, 7).shadow(Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, 0.35),
                offset: Vector::new(0.0, 6.0),
                blur_radius: 16.0,
            })
        })
        .into()
}

fn control_icon(
    glyph: Icon,
    label: &'static str,
    action: Option<Message>,
    active: bool,
) -> View<'static> {
    tooltip(
        button(icon(glyph, if active { TEXT } else { MUTED }, 15))
            .padding([5, 7])
            .style(move |theme, status| {
                if active {
                    selected(theme, status)
                } else if status == button::Status::Disabled {
                    quiet(theme, button::Status::Active)
                } else {
                    quiet(theme, status)
                }
            })
            .on_press_maybe(action),
        container(caption(label))
            .padding(5)
            .style(|theme| card(theme, SIDEBAR, 5)),
        tooltip::Position::Top,
    )
    .into()
}

fn section_title(label: &'static str, kind: Category, enabled: bool) -> View<'static> {
    let mut title = row![
        heading(label, SMALL_TEXT_SIZE)
            .style(MUTED.text_style())
            .width(Fill),
        button(icon(Icon::Plus, MUTED, 14))
            .style(quiet)
            .padding(5)
            .on_press_maybe(enabled.then_some(Message(Event::OpenCategory(kind))))
    ]
    .align_y(iced::Center)
    .padding([0, 7]);
    if matches!(kind, Category::Group) {
        title = title.push(control_icon(Icon::Sliders, "分组管理", None, false));
    }
    title.into()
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
            .style(|theme| surface(theme, SIDEBAR, 10)),
    ])
    .width(Fill)
    .height(Fill)
    .max_width(width)
    .max_height(height)
    .style(|theme| card(theme, PANEL, 12));
    opaque(
        container(card)
            .padding(17)
            .center(Fill)
            .style(|theme| surface(theme, SCRIM, 0)),
    )
}

fn section<'a>(title: &'static str, content: impl Into<View<'a>>) -> View<'a> {
    container(column![heading(title, 14), content.into()].spacing(11))
        .padding(12)
        .width(Fill)
        .style(|theme| card(theme, SIDEBAR, 8))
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

fn dot<'a>(color: impl Into<UiColor>) -> View<'a> {
    let color = color.into();
    container(Space::new())
        .width(7)
        .height(7)
        .style(move |theme| surface(theme, color, 5))
        .into()
}

fn status_color(status: Status) -> UiColor {
    match status {
        Status::Online => SUCCESS,
        Status::Offline => RED,
        Status::Unknown => GOLD,
    }
}

fn labeled(kind: Icon, label: &'static str, color: UiColor) -> View<'static> {
    row![
        icon(kind, color, 15),
        text(label).size(13).style(color.text_style())
    ]
    .spacing(6)
    .align_y(iced::Center)
    .width(Shrink)
    .into()
}
