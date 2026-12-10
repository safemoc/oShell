use std::fmt;

mod overlays;
mod slide_in;

use iced::{
    Border, Color, Element, Fill, Length, Padding, Point, Rectangle, Renderer, Shadow, Shrink,
    Theme, Vector, color, keyboard, mouse, touch,
    widget::{
        Space, button, canvas, checkbox, column, container, grid, hover, mouse_area, opaque,
        pick_list, pin, responsive, row, rule, scrollable, stack, text, text_input, tooltip,
    },
};

use super::{
    Category, CategoryEditor, Collection, CredentialDraft, CredentialEdit, CredentialKind, Dialog,
    Editor, Event, Field, Group, Host, HostDisplay, Library, Message, Scope, Status, WorkspacePage,
    model::host_address, panel,
};
use crate::{
    config,
    style::{
        ACCENT, ACCENT_SURFACE, BORDER, FIELD, GOLD, Icon, LARGE_PANEL, MUTED, ON_PRIMARY, PANEL,
        RED, SCRIM, SIDEBAR, SUCCESS, TEXT, UiColor, caption, card, heading, icon, input,
        line_height, primary, quiet, secondary, section_heading, selected, surface, ui_input,
        ui_text,
    },
    system::{credentials::Secret, ssh::Auth, storage::hosts::SavedCredential},
};

const PAGE_INSET: u32 = 10;
const PAGE_TOP_INSET: u32 = 4;
const PAGE_LEFT_INSET: u32 = 2;
const PAGE_GAP: u32 = 8;
const CONTENT_INSET: u32 = 26;
const HEADER_TOP: u32 = 24;
const ACTION_TOP: u32 = 6;
const ACTION_HEIGHT: u32 = 38;
const HOST_SELECTION: Color = color!(0x24588d);
const CHECKBOX_SIZE: u32 = 16;
const CONTEXT_MENU_WIDTH: u32 = 224;
const CONTEXT_MENU_MAX_HEIGHT: u32 = 350;
const DETAIL_MENU_WIDTH: f32 = 184.0;
const DETAIL_MENU_MAX_HEIGHT: f32 = 196.0;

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
        let host = match self.workspace_page {
            WorkspacePage::Hosts => self.details_host.and_then(|id| self.host(id)),
            WorkspacePage::Credentials => None,
        };
        let progress = if host.is_some() {
            self.details_visibility
                .interpolate(0.0, 1.0, self.animation_frame)
        } else {
            0.0
        };
        let content = responsive(move |size| {
            let (sidebar, workspace, details) = pane_widths(size.width, progress);
            let workspace = match self.workspace_page {
                WorkspacePage::Hosts => self.workspace(workspace),
                WorkspacePage::Credentials => credentials_page(
                    workspace,
                    &self.inventory.credentials,
                    self.error.as_deref(),
                ),
            };
            let work_area = row![self.sidebar(sidebar), workspace]
                .spacing(PAGE_GAP)
                .width(Fill)
                .height(Fill);
            let mut content = row![work_area]
                .height(Fill)
                .spacing(PAGE_GAP as f32 * progress);
            if let Some(host) = host.filter(|_| progress > 0.0) {
                // Reveal a fixed-width panel so its content doesn't reflow during the slide.
                let drawer = scrollable(
                    container(self.host_details(host))
                        .width(details)
                        .height(Fill),
                )
                .direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::hidden(),
                ))
                .width(details * progress)
                .height(Fill);
                content = content.push(drawer);
            }
            container(content)
                .padding(
                    iced::padding::all(PAGE_INSET)
                        .top(PAGE_TOP_INSET)
                        .bottom(PAGE_TOP_INSET)
                        .left(PAGE_LEFT_INSET),
                )
                .into()
        });
        let context_host = match self.dialog {
            Some(Dialog::HostContext(id, _)) => Some(id),
            _ => None,
        };
        let layout = stack![
            content,
            canvas(ContextInput {
                context_host,
                track_detail_clicks: host.is_some() && self.details_open(),
            })
            .width(Fill)
            .height(Fill)
        ];
        match &self.dialog {
            Some(Dialog::Host(editor)) => layout.push(self.host_dialog(editor)).into(),
            Some(Dialog::Credential(draft)) => layout.push(credential_form(draft)).into(),
            Some(Dialog::Category(editor)) => layout.push(self.category_dialog(editor)).into(),
            Some(Dialog::CategoryManager(manager)) => {
                layout.push(self.category_manager(manager)).into()
            }
            Some(Dialog::HostContext(id, position)) => {
                layout.push(host_context(*id, *position)).into()
            }
            Some(Dialog::HostDetailActions(id, position)) => layout
                .push(host_detail_actions(
                    *id,
                    *position,
                    !self.probing_hosts.contains(id),
                ))
                .into(),
            Some(Dialog::HostTags(editor)) => layout.push(self.host_tags(editor)).into(),
            Some(Dialog::HostNotes(id)) => match self.host(*id) {
                Some(host) => layout.push(host_notes_dialog(host)).into(),
                None => layout.into(),
            },
            Some(Dialog::HostActions) => layout
                .push(
                    mouse_area(Space::new().width(Fill).height(Fill))
                        .on_press(Message(Event::CloseDialog)),
                )
                .push(responsive(move |size| {
                    let (_, workspace, details) = pane_widths(size.width, progress);
                    container(opaque(host_actions_menu(
                        self.store.is_some()
                            && !self.inventory.hosts.is_empty()
                            && !self.refreshing_host_status,
                    )))
                    .align_right(Fill)
                    .padding(
                        Padding::ZERO
                            .top(PAGE_TOP_INSET + HEADER_TOP + ACTION_TOP + ACTION_HEIGHT + 6)
                            .right(
                                PAGE_INSET as f32
                                    + workspace_inset(workspace)
                                    + (details + PAGE_GAP as f32) * progress,
                            )
                            .bottom(PAGE_INSET + 8),
                    )
                    .into()
                }))
                .into(),
            None => layout.into(),
        }
    }

    fn sidebar(&self, width: f32) -> View<'_> {
        let compact = width < 150.0;
        let showing_hosts = self.workspace_page == WorkspacePage::Hosts;
        let all = &self.inventory.hosts;
        let offline = all
            .iter()
            .filter(|host| Collection::Offline.includes(host))
            .count();
        let collection_row = |glyph, collection: Collection, count| {
            Self::navigation_row(
                glyph,
                collection.title(),
                Some(count),
                showing_hosts && self.collection == collection,
                Event::SelectCollection(collection),
                compact,
            )
        };
        let library = column![
            container(section_heading("主机库")).padding([5, 10]),
            collection_row(Icon::Server, Collection::All, all.len()),
            collection_row(Icon::Star, Collection::Favorites, 0),
            collection_row(Icon::Clock, Collection::Recent, 0),
            collection_row(Icon::Offline, Collection::Offline, offline),
        ]
        .spacing(3);
        let mut groups =
            column![section_title("分组", Category::Group, self.store.is_some())].spacing(3);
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
            groups = groups.push(self.group_row(group, depth, compact));
        }
        let mut tags =
            column![section_title("标签", Category::Tag, self.store.is_some())].spacing(3);
        for tag in &self.inventory.tags {
            let count = all.iter().filter(|host| host.tags.contains(tag)).count();
            let scope = Scope::Tag(tag.clone());
            tags = tags.push(Self::navigation_row(
                Icon::Tag,
                tag,
                Some(count),
                showing_hosts && self.scope == scope,
                Event::Select(scope),
                compact,
            ));
        }
        if self.inventory.tags.is_empty() {
            tags = tags.push(container(caption("暂无标签")).padding([8, 10]));
        }
        let credentials = Self::navigation_row(
            Icon::Key,
            "凭证库",
            None,
            !showing_hosts,
            Event::ShowCredentials,
            compact,
        );
        let navigation = panel_scroll(column![library, groups, tags].spacing(15), compact);
        container(panel::view(
            container(column![navigation, credentials].spacing(15))
                .padding([10, if compact { 4 } else { 10 }])
                .width(Fill)
                .height(Fill)
                .into(),
        ))
        .width(width)
        .height(Fill)
        .into()
    }

    fn navigation_row<'a>(
        glyph: Icon,
        label: impl text::IntoFragment<'a>,
        count: Option<usize>,
        active: bool,
        event: Event,
        compact: bool,
    ) -> View<'a> {
        let mut content = row![
            icon(glyph, ACCENT, 15),
            caption(label)
                .width(Fill)
                .wrapping(text::Wrapping::WordOrGlyph),
        ]
        .spacing(if compact { 5 } else { 8 })
        .align_y(iced::Center);
        if let Some(count) = count {
            content = content.push(caption(count.to_string()));
        }
        button(content)
            .padding([8, if compact { 5 } else { 11 }])
            .width(Fill)
            .style(if active { selected } else { quiet })
            .on_press(Message(event))
            .into()
    }

    fn group_row(&self, group: &Group, depth: usize, compact: bool) -> View<'static> {
        let active = self.workspace_page == WorkspacePage::Hosts
            && self.scope == Scope::Group(group.clone());
        let total = self
            .inventory
            .hosts
            .iter()
            .filter(|host| self.inventory.in_group(host, group))
            .count();
        let indent = if compact { 8 } else { 12 };
        let mut items =
            row![Space::new().width((depth.min(7) * indent) as u32)].align_y(iced::Center);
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
                button(ui_text(mark).align_x(iced::Center).width(Fill))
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
                        caption(group.name.clone())
                            .width(Fill)
                            .wrapping(text::Wrapping::WordOrGlyph),
                        caption(total.to_string()),
                    ]
                    .align_y(iced::Center)
                    .spacing(if compact { 5 } else { 8 }),
                )
                .width(Fill)
                .padding([8, if compact { 5 } else { 11 }])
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

    fn workspace(&self, width: f32) -> View<'_> {
        let scoped = self
            .inventory
            .hosts
            .iter()
            .filter(|host| self.collection.includes(host))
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
        let compact = width < 270.0;
        let summary = if self.refreshing_host_status {
            "正在刷新主机状态…".to_owned()
        } else {
            format!("{} 台主机", scoped.len())
        };
        let mut add_host = row![icon(Icon::Plus, ON_PRIMARY, 15)]
            .height(ACTION_HEIGHT)
            .align_y(iced::Center)
            .spacing(7);
        if !compact {
            add_host = add_host.push(ui_text("新增主机").color(ON_PRIMARY));
        }
        let header = row![
            column![workspace_heading(self.collection.title()), caption(summary)]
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
                    button(add_host)
                        .padding([0, if compact { 10 } else { 14 }])
                        .style(primary)
                        .on_press(Message(if self.store.is_some() {
                            Event::OpenHost(None)
                        } else {
                            Event::Noop
                        })),
                ]
                .spacing(6)
                .align_y(iced::Center)
            )
            .padding(Padding::ZERO.top(ACTION_TOP)),
        ]
        .spacing(if compact { 6 } else { 12 });
        let mut by_group = std::collections::HashMap::<_, Vec<_>>::new();
        for host in visible.iter().copied() {
            by_group.entry(host.group.id).or_default().push(host);
        }
        let visible_groups = by_group.keys().copied().collect::<Vec<_>>();
        let ids = visible.iter().map(|host| host.id).collect::<Vec<_>>();
        let all_checked = ids.iter().all(|id| self.checked_hosts.contains(id));
        let mut body = column![self.workspace_toolbar(visible_groups)].spacing(15);
        if let Some(error) = &self.error {
            body = body.push(
                container(ui_text(error).style(RED.text_style()))
                    .padding(12)
                    .width(Fill)
                    .style(|theme| card(theme, PANEL, 8)),
            );
        }
        if visible.is_empty() {
            let empty = if !filter.is_empty() {
                column![
                    heading("没有匹配的主机"),
                    caption("试试其他名称、地址或标签。"),
                    button(ui_text("清除筛选"))
                        .style(secondary)
                        .on_press(Message(Event::ClearFilters))
                ]
            } else if self.store.is_some() {
                match self.collection {
                    Collection::All => column![
                        heading("这里还没有主机"),
                        caption("添加一台 SSH 主机，开始管理连接。"),
                        button(labeled(Icon::Plus, "新增第一台主机", ACCENT))
                            .style(secondary)
                            .padding([8, 12])
                            .on_press(Message(Event::OpenHost(None)))
                    ],
                    Collection::Favorites => column![heading("暂无收藏的主机")],
                    Collection::Recent => column![heading("暂无最近使用的主机")],
                    Collection::Offline => column![heading("暂无离线主机")],
                }
            } else {
                column![heading("主机库不可用")]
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
                .style(|theme| card(theme, LARGE_PANEL, 12)),
            );
        } else {
            if self.display == HostDisplay::List {
                body = body.push(host_list_header(
                    ids.clone(),
                    all_checked,
                    !self.checked_hosts.is_empty(),
                ));
            }
            if matches!(&self.scope, Scope::Group(group) if visible.iter().all(|host| host.group.id == group.id))
            {
                body = body.push(self.host_results(visible));
            } else {
                let ungrouped = Group::ungrouped();
                for group in self.inventory.groups.iter().chain([&ungrouped]) {
                    if let Some(hosts) = by_group.remove(&group.id) {
                        body = body.push(self.host_section(group, hosts, compact));
                    }
                }
            }
        }
        let inset = iced::padding::horizontal(workspace_inset(width));
        let results = panel_scroll(
            container(body).padding(inset.bottom(24)).width(Fill),
            compact,
        );
        let mut workspace = column![
            container(header).padding(inset.top(HEADER_TOP).bottom(16)),
            container(results.width(Fill)).padding(Padding::ZERO.right(4).bottom(8)),
        ]
        .width(Fill)
        .height(Fill);
        let checked_count = self.checked_hosts.len();
        if checked_count > 0 {
            let progress = self
                .batch_bar_entry
                .interpolate(0.0, 1.0, self.animation_frame);
            workspace = workspace.push(slide_in::view(
                host_selection_bar(checked_count, ids, all_checked),
                progress,
            ));
        }
        panel::view(workspace.into())
    }

    fn workspace_toolbar(&self, groups: Vec<Option<i64>>) -> View<'_> {
        let all_collapsed =
            !groups.is_empty() && groups.iter().all(|id| self.collapsed_sections.contains(id));
        let toolbar = responsive(move |size| {
            let control = |glyph, action, active| {
                icon_button(glyph, action, active)
                    .padding([5, if size.width < 185.0 { 4 } else { 7 }])
            };
            let find = row![
                icon(Icon::Search, MUTED, 16),
                ui_input(
                    if size.width < 210.0 {
                        "搜索主机"
                    } else {
                        "搜索名称、地址、标签"
                    },
                    &self.search,
                )
                .id("host-search")
                .padding([8, 5])
                .on_input(|value| Message(Event::Search(value)))
                .style(|theme, status| {
                    let mut style = input(theme, status);
                    style.border.width = 0.0;
                    style
                }),
            ]
            .align_y(iced::Center)
            .spacing(4);
            let search = container(find)
                .padding([0, 7])
                .width(Fill)
                .max_width(265)
                .style(|theme| surface(theme, FIELD, 7));
            let mut controls = row![].spacing(6).align_y(iced::Center);
            if self.collection == Collection::All
                && self.scope == Scope::All
                && self.search.trim().is_empty()
            {
                controls = controls.push(control(
                    if all_collapsed {
                        Icon::Unfold
                    } else {
                        Icon::Fold
                    },
                    Event::ToggleSections(groups.clone()),
                    false,
                ));
            }
            let controls = controls.push(control(Icon::Sort, Event::Noop, false)).push(
                container(
                    row![
                        control(
                            Icon::List,
                            Event::SetDisplay(HostDisplay::List),
                            self.display == HostDisplay::List
                        ),
                        control(
                            Icon::Grid,
                            Event::SetDisplay(HostDisplay::Cards),
                            self.display == HostDisplay::Cards
                        ),
                    ]
                    .spacing(2),
                )
                .padding(2)
                .style(|theme| surface(theme, FIELD, 7)),
            );
            if size.width >= 440.0 {
                row![container(search).width(Fill), controls]
                    .align_y(iced::Center)
                    .spacing(8)
                    .into()
            } else {
                column![container(controls).align_right(Fill), search]
                    .spacing(8)
                    .into()
            }
        })
        .height(Shrink);
        let mut content = column![toolbar].spacing(8);
        if let Scope::Group(group) = &self.scope {
            content = content.push(
                button(
                    row![
                        icon(Icon::Close, MUTED, 12),
                        caption(self.inventory.path(group)).wrapping(text::Wrapping::WordOrGlyph),
                    ]
                    .spacing(6)
                    .align_y(iced::Center),
                )
                .style(secondary)
                .padding([4, 8])
                .on_press(Message(Event::Select(Scope::All))),
            );
        }
        content.into()
    }

    fn host_section<'a>(&self, group: &Group, hosts: Vec<&'a Host>, compact: bool) -> View<'a> {
        let online = hosts
            .iter()
            .filter(|host| host.status == Status::Online)
            .count();
        let collapsible = self.scope == Scope::All;
        let collapsed = collapsible && self.collapsed_sections.contains(&group.id);
        let summary = if compact {
            format!("{online}/{}", hosts.len())
        } else {
            format!("{online}/{} 在线", hosts.len())
        };
        let label = row![
            dot(group_color(group.color)),
            heading(self.inventory.path(group)).wrapping(text::Wrapping::WordOrGlyph),
            caption(summary),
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
            HostDisplay::Cards => grid(hosts.into_iter().map(|host| {
                host_card(
                    host,
                    self.selected_host == Some(host.id),
                    self.checked_hosts.contains(&host.id),
                )
            }))
            .fluid(315)
            .spacing(12)
            .height(Shrink)
            .into(),
            HostDisplay::List => column(hosts.into_iter().enumerate().map(|(index, host)| {
                host_list_row(
                    host,
                    index % 2 != 0,
                    self.selected_host == Some(host.id),
                    self.checked_hosts.contains(&host.id),
                )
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
                ui_text(format!("{} {tag}", if active { "✓" } else { "#" }))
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
            button(ui_text("添加"))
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
                    .text_line_height(line_height())
                    .text_shaping(text::Shaping::Advanced)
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
                .text_line_height(line_height())
                .text_shaping(text::Shaping::Advanced)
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
                    ui_input(placeholder, draft.password.expose())
                        .id("host-password")
                        .secure(true)
                        .padding(8)
                        .style(input)
                        .on_input(|value| Message(Event::EditPassword(Secret::new(value))))
                ),
                caption("填写后通过系统凭据库保存。"),
            ]
            .spacing(7);
            if saved {
                password = password.push(
                    button(ui_text(if draft.clear_password {
                        "撤销移除密码"
                    } else {
                        "移除已保存密码"
                    }))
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
                button(ui_text("填充"))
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
            body = body.push(ui_text(error).style(RED.text_style()));
        } else if let Some((endpoint, status, detail)) = &editor.result
            && draft.endpoint().is_ok_and(|current| current == *endpoint)
        {
            body = body.push(ui_text(detail).style(status_color(*status).text_style()));
        }
        let can_submit = editor.pending.is_none() && !editor.saving;
        let footer = row![
            button(ui_text(if editor.pending.is_some() {
                "测试中…"
            } else {
                "测试连接"
            }))
            .style(secondary)
            .padding([9, 12])
            .on_press(Message(if can_submit { Event::Test } else { Event::Noop })),
            Space::new().width(Fill),
            button(ui_text("取消"))
                .style(quiet)
                .padding([9, 12])
                .on_press(Message(Event::CloseDialog)),
            button(ui_text(if editor.saving {
                "保存中…"
            } else if draft.id.is_some() {
                "保存修改"
            } else {
                "创建主机"
            }))
            .style(primary)
            .padding([9, 13])
            .on_press(Message(if can_submit {
                Event::SaveHost
            } else {
                Event::Noop
            })),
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
            ui_input(placeholder, &editor.name)
                .id("category-name")
                .style(input)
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
                    .text_line_height(line_height())
                    .text_shaping(text::Shaping::Advanced)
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
            body = body.push(ui_text(error).style(RED.text_style()));
        }
        let footer = row![
            Space::new().width(Fill),
            button(ui_text("取消"))
                .style(quiet)
                .padding([8, 12])
                .on_press(Message(Event::CloseDialog)),
            button(ui_text("创建"))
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

fn pane_widths(page: f32, progress: f32) -> (f32, f32, f32) {
    let available = page - (PAGE_LEFT_INSET + PAGE_INSET + PAGE_GAP) as f32;
    let details = (page * 0.25).clamp(168.0, 268.0);
    let sidebar = if page < 510.0 { 174.0_f32 } else { 204.0 };
    let compact_sidebar = sidebar.min((available - details - PAGE_GAP as f32 - 194.0).max(114.0));
    let sidebar = sidebar + (compact_sidebar - sidebar) * progress;
    let workspace = available - sidebar - (details + PAGE_GAP as f32) * progress;
    (sidebar, workspace, details)
}

fn workspace_inset(width: f32) -> f32 {
    if width < 270.0 {
        10.0
    } else {
        CONTENT_INSET as f32
    }
}

fn workspace_heading(title: &'static str) -> text::Text<'static> {
    let typography = config::typography();
    heading(title)
        .font(iced::Font {
            weight: iced::font::Weight::Bold,
            ..typography.font()
        })
        .size(typography.size + 5.0)
        .wrapping(text::Wrapping::WordOrGlyph)
}

fn credentials_page<'a>(
    width: f32,
    credentials: &'a [SavedCredential],
    error: Option<&'a str>,
) -> View<'a> {
    let header = row![
        workspace_heading("凭证库").width(Fill),
        button(labeled(Icon::Plus, "新增凭证", ON_PRIMARY.into()))
            .style(primary)
            .padding([8, 14])
            .on_press(Message(Event::OpenCredentialForm)),
    ]
    .align_y(iced::Center)
    .spacing(12);
    let mut body = column![].spacing(6).width(Fill);
    if let Some(error) = error {
        body = body.push(ui_text(error).style(RED.text_style()));
    }
    if credentials.is_empty() && error.is_none() {
        body = body.push(
            container(
                column![
                    container(icon(Icon::Key, ACCENT, 24))
                        .padding(12)
                        .style(|theme| surface(theme, ACCENT_SURFACE, 10)),
                    heading("暂无凭证"),
                ]
                .align_x(iced::Center)
                .spacing(16),
            )
            .center_x(Fill)
            .height(255)
            .align_y(iced::Center)
            .style(|theme| card(theme, LARGE_PANEL, 12)),
        );
    }
    for credential in credentials {
        body = body.push(credential_row(credential));
    }
    panel::view(
        container(column![header, panel_scroll(body, width < 270.0)].spacing(16))
            .padding(
                iced::padding::horizontal(workspace_inset(width))
                    .top(HEADER_TOP)
                    .bottom(24),
            )
            .width(Fill)
            .height(Fill)
            .into(),
    )
}

fn credential_row(credential: &SavedCredential) -> View<'_> {
    let mut details = column![heading(&credential.name).wrapping(text::Wrapping::WordOrGlyph)]
        .spacing(3)
        .width(Fill);
    let (glyph, kind) = if let Some(path) = &credential.key_path {
        details = details.push(caption(path).wrapping(text::Wrapping::WordOrGlyph));
        (Icon::Key, "SSH 私钥")
    } else {
        (Icon::Shield, "密码")
    };
    container(
        row![
            container(icon(glyph, ACCENT, 17))
                .padding(8)
                .style(|theme| surface(theme, ACCENT_SURFACE, 7)),
            details,
            caption(kind),
        ]
        .align_y(iced::Center)
        .spacing(12),
    )
    .width(Fill)
    .padding([10, 12])
    .style(|theme| card(theme, PANEL, 8))
    .into()
}

fn credential_form(draft: &CredentialDraft) -> View<'_> {
    let kind_button = |kind, label| {
        button(container(ui_text(label)).center_x(Fill))
            .width(Fill)
            .padding([7, 10])
            .style(if draft.kind == kind {
                selected
            } else {
                secondary
            })
            .on_press(Message(Event::EditCredential(CredentialEdit::Kind(kind))))
    };
    let kinds = row![
        kind_button(CredentialKind::Password, "密码"),
        kind_button(CredentialKind::SshKey, "SSH 私钥"),
    ]
    .spacing(6);
    let secret_field = match draft.kind {
        CredentialKind::Password => field(
            "密码",
            ui_input("输入密码", draft.password.expose())
                .secure(true)
                .style(input)
                .padding(8)
                .on_input(|value| {
                    Message(Event::EditCredential(CredentialEdit::Password(
                        Secret::new(value),
                    )))
                })
                .on_submit(Message(Event::SaveCredential)),
        ),
        CredentialKind::SshKey => field(
            "私钥文件路径",
            ui_input("例如 ~/.ssh/id_ed25519", &draft.key_path)
                .style(input)
                .padding(8)
                .on_input(|value| Message(Event::EditCredential(CredentialEdit::KeyPath(value))))
                .on_submit(Message(Event::SaveCredential)),
        ),
    };
    let body = column![
        field(
            "凭证名称",
            ui_input("输入名称", &draft.name)
                .id("credential-name")
                .style(input)
                .padding(8)
                .on_input(|value| Message(Event::EditCredential(CredentialEdit::Name(value))))
        ),
        field("凭证类型", kinds),
        secret_field,
    ]
    .spacing(12);
    let actions = row![
        Space::new().width(Fill),
        button(ui_text("取消"))
            .style(quiet)
            .padding([8, 12])
            .on_press_maybe((!draft.saving).then_some(Message(Event::CloseDialog))),
        button(ui_text(if draft.saving {
            "保存中…"
        } else {
            "保存"
        }))
        .style(primary)
        .padding([8, 12])
        .on_press_maybe((!draft.saving).then_some(Message(Event::SaveCredential))),
    ]
    .align_y(iced::Center)
    .spacing(8);
    let mut footer = column![].spacing(8);
    if let Some(error) = &draft.error {
        footer = footer.push(
            ui_text(error)
                .style(RED.text_style())
                .wrapping(text::Wrapping::WordOrGlyph),
        );
    }
    let footer = footer.push(actions);
    dialog("新增凭证", body.into(), footer.into(), 450, 342)
}

fn panel_scroll<'a>(
    content: impl Into<View<'a>>,
    compact: bool,
) -> scrollable::Scrollable<'a, Message> {
    let scroll = scrollable(content).height(Fill);
    if compact {
        scroll.direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new()
                .width(4)
                .scroller_width(4)
                .spacing(4),
        ))
    } else {
        scroll
    }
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
    on_toggle: impl Fn(bool) -> Message + 'a,
) -> checkbox::Checkbox<'a, Message> {
    checkbox(checked)
        .size(CHECKBOX_SIZE)
        .on_toggle(on_toggle)
        .style(move |theme, status| {
            let (background, border) = if checked {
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
            let mut select = selection_checkbox(all_selected || some_selected, move |_| {
                Message(Event::ToggleAllHosts(ids.clone()))
            });
            if some_selected && !all_selected {
                select = select.icon(checkbox::Icon {
                    font: config::typography().font(),
                    code_point: '-',
                    size: None,
                    line_height: line_height(),
                    shaping: text::Shaping::Basic,
                });
            }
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
            hover(
                container(
                    row![Space::new().width(CHECKBOX_SIZE), header]
                        .spacing(12)
                        .align_y(iced::Center),
                )
                .padding([4, 10])
                .width(Fill),
                container(select)
                    .padding([0, 10])
                    .height(Fill)
                    .align_y(iced::Center),
            )
        })
        .height(Shrink),
        divider(),
    ]
    .into()
}

fn host_list_row(host: &Host, alternate: bool, active: bool, checked: bool) -> View<'_> {
    responsive(move |size| {
        let wide = size.width >= 640.0;
        let identity = host_address(host, true);
        let name = row![
            tooltip(
                dot(status_color(host.status)),
                container(caption(host.status.label()))
                    .padding(5)
                    .style(|theme| card(theme, SIDEBAR, 5)),
                tooltip::Position::Top,
            ),
            column![
                heading(host.name.as_str()).wrapping(text::Wrapping::WordOrGlyph),
                caption(if wide {
                    "SSH".to_owned()
                } else {
                    identity.clone()
                })
                .wrapping(text::Wrapping::WordOrGlyph),
            ]
            .width(Fill),
        ]
        .align_y(iced::Center)
        .spacing(8);
        let actions = row![
            button(caption("编辑"))
                .style(quiet)
                .padding([4, 6])
                .on_press(Message(Event::OpenHost(Some(host.id)))),
            button(ui_text("连接").style(ACCENT.text_style()))
                .style(quiet)
                .padding([4, 6])
                .on_press(Message(Event::Connect(host.id))),
        ]
        .spacing(2);
        let line = if wide {
            let tags = row(host.tags.iter().map(|tag| {
                container(caption(tag.as_str()).wrapping(text::Wrapping::WordOrGlyph))
                    .padding([2, 6])
                    .style(|theme| surface(theme, FIELD, 4))
                    .into()
            }))
            .spacing(4)
            .wrap();
            host_list_columns([
                name.into(),
                ui_text(identity)
                    .wrapping(text::Wrapping::WordOrGlyph)
                    .into(),
                tags.into(),
                caption("—").into(),
                caption("—").into(),
                actions.into(),
            ])
        } else {
            row![name, actions].align_y(iced::Center).spacing(6).into()
        };
        let id = host.id;
        let select = selection_checkbox(checked, move |value| {
            Message(Event::SetHostSelected(id, value))
        });
        let content = container(
            row![Space::new().width(CHECKBOX_SIZE), line]
                .spacing(12)
                .align_y(iced::Center)
                .width(Fill),
        )
        .padding([6, 10])
        .width(Fill)
        .style(move |theme| {
            if active || checked {
                surface(theme, ACCENT_SURFACE, 5)
            } else if alternate {
                surface(theme, PANEL, 5)
            } else {
                container::Style::default()
            }
        });
        host_interaction(
            id,
            content.into(),
            container(select)
                .padding([0, 10])
                .height(Fill)
                .align_y(iced::Center)
                .into(),
        )
    })
    .height(Shrink)
    .into()
}

fn host_selection_bar(count: usize, ids: Vec<i64>, all_selected: bool) -> View<'static> {
    let mut actions = row![container(heading(format!("已选择 {count} 台"))).padding([3, 5]),]
        .align_y(iced::Center)
        .spacing(4);
    for (glyph, label, color) in [
        (Icon::Terminal, "连接", TEXT),
        (Icon::Star, "收藏", TEXT),
        (Icon::Folder, "移动到…", TEXT),
        (Icon::Tag, "添加标签…", TEXT),
        (Icon::Trash, "删除", RED),
    ] {
        actions = actions.push(
            button(labeled(glyph, label, color))
                .padding([4, 5])
                .style(quiet)
                .on_press(Message(Event::Noop)),
        );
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

fn host_card(host: &Host, active: bool, checked: bool) -> View<'_> {
    let id = host.id;
    let status = status_color(host.status);
    let content = container(
        column![
            row![
                container(icon(Icon::Server, MUTED, 16))
                    .padding(9)
                    .style(|theme| surface(theme, FIELD, 9)),
                Space::new().width(Fill),
                control_icon(Icon::Sliders, "编辑主机", Event::OpenHost(Some(id)), false),
                Space::new().width(CHECKBOX_SIZE),
            ]
            .spacing(6)
            .align_y(iced::Center),
            column![
                heading(host.name.as_str())
                    .font(iced::Font {
                        weight: iced::font::Weight::Bold,
                        ..config::typography().font()
                    })
                    .wrapping(text::Wrapping::WordOrGlyph),
                caption(host_address(host, false)).wrapping(text::Wrapping::WordOrGlyph),
            ]
            .spacing(2),
            row![
                dot(status),
                caption(host.status.label()),
                Space::new().width(Fill),
                button(caption("连接").style(ACCENT.text_style()))
                    .padding([3, 10])
                    .style(|theme, status| {
                        let mut style = secondary(theme, status);
                        style.border.radius = 12.0.into();
                        style
                    })
                    .on_press(Message(Event::Connect(id))),
            ]
            .spacing(6)
            .align_y(iced::Center),
        ]
        .spacing(8),
    )
    .padding(13)
    .width(Fill)
    .style(move |theme| {
        let mut style = card(theme, PANEL, 10);
        if active || checked {
            style.border.color = HOST_SELECTION;
            style.border.width = 2.0;
        }
        style
    });
    let select = selection_checkbox(checked, move |value| {
        Message(Event::SetHostSelected(id, value))
    });
    host_interaction(
        id,
        content.into(),
        container(select)
            .align_right(Fill)
            .padding(Padding::ZERO.top(22).right(13))
            .into(),
    )
}

fn host_interaction<'a>(id: i64, content: View<'a>, checkbox: View<'a>) -> View<'a> {
    mouse_area(hover(content, checkbox))
        .on_press(Message(Event::SelectHost(id)))
        .on_right_press(Message(Event::OpenHostContext(id)))
        .interaction(mouse::Interaction::Pointer)
        .into()
}

// Capture page-relative coordinates before a button opens a menu.
struct ContextInput {
    context_host: Option<i64>,
    track_detail_clicks: bool,
}

impl canvas::Program<Message> for ContextInput {
    type State = ();

    fn update(
        &self,
        _state: &mut (),
        event: &iced::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        match event {
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                let position = cursor.position_in(bounds)?;
                Some(canvas::Action::publish(Message(Event::ContextPosition(
                    position, true,
                ))))
            }
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                if self.track_detail_clicks =>
            {
                let position = cursor.position_in(bounds)?;
                Some(canvas::Action::publish(Message(Event::ContextPosition(
                    position, false,
                ))))
            }
            iced::Event::Touch(touch::Event::FingerPressed { position, .. })
                if self.track_detail_clicks && bounds.contains(*position) =>
            {
                Some(canvas::Action::publish(Message(Event::ContextPosition(
                    Point::new(position.x - bounds.x, position.y - bounds.y),
                    false,
                ))))
            }
            iced::Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modifiers,
                repeat: false,
                ..
            }) if modifiers.is_empty() => {
                let id = self.context_host?;
                let action = match key {
                    keyboard::Key::Named(keyboard::key::Named::Enter) => Event::Connect(id),
                    keyboard::Key::Character(key) if key.eq_ignore_ascii_case("e") => {
                        Event::OpenHost(Some(id))
                    }
                    _ => return None,
                };
                Some(canvas::Action::publish(Message(action)).and_capture())
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _state: &(),
        _renderer: &Renderer,
        _theme: &Theme,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        Vec::new()
    }
}

fn host_context(id: i64, position: Point) -> View<'static> {
    host_popup(
        Point::new(position.x + 4.0, position.y + 4.0),
        CONTEXT_MENU_WIDTH as f32,
        CONTEXT_MENU_MAX_HEIGHT as f32,
        move |width, height| host_context_menu(id, width, height),
    )
}

fn host_popup(
    position: Point,
    width: f32,
    max_height: f32,
    menu: impl Fn(f32, f32) -> View<'static> + 'static,
) -> View<'static> {
    stack![
        mouse_area(Space::new().width(Fill).height(Fill)).on_press(Message(Event::CloseDialog)),
        responsive(move |size| {
            let margin = 6.0;
            let width = width.min((size.width - 2.0 * margin).max(0.0));
            let height = max_height.min((size.height - 2.0 * margin).max(0.0));
            let x = position
                .x
                .clamp(margin, (size.width - width - margin).max(margin));
            let y = position
                .y
                .clamp(margin, (size.height - height - margin).max(margin));
            pin(opaque(menu(width, height))).x(x).y(y).into()
        }),
    ]
    .into()
}

fn host_detail_actions(id: i64, position: Point, can_probe: bool) -> View<'static> {
    host_popup(
        Point::new(position.x + 14.0 - DETAIL_MENU_WIDTH, position.y + 18.0),
        DETAIL_MENU_WIDTH,
        DETAIL_MENU_MAX_HEIGHT,
        move |width, height| {
            let items = [
                (
                    Icon::Refresh,
                    "重新探测",
                    can_probe.then_some(Event::ProbeHostStatus(id)),
                ),
                (Icon::Copy, "复制连接地址", Some(Event::CopyHostAddress(id))),
                (
                    Icon::Clipboard,
                    "复制主机信息",
                    Some(Event::CopyHostInfo(id)),
                ),
                (Icon::Tag, "设置标签…", Some(Event::EditHostTags)),
                (Icon::Pencil, "编辑", Some(Event::OpenHost(Some(id)))),
                (Icon::Notebook, "查看笔记", Some(Event::ViewHostNotes(id))),
            ];
            let menu = column(items.into_iter().map(|(glyph, label, event)| {
                button(labeled(glyph, label, TEXT))
                    .padding([5, 8])
                    .width(Fill)
                    .style(quiet)
                    .on_press_maybe(event.map(Message))
                    .into()
            }))
            .spacing(1);
            menu_card(menu.into(), width, height)
        },
    )
}

fn host_context_menu(id: i64, width: f32, height: f32) -> View<'static> {
    let items = [
        (Icon::Terminal, "打开终端", "Enter", Event::Connect(id)),
        (Icon::Split, "在新标签分屏打开", "", Event::CloseDialog),
        (Icon::Folder, "打开 SFTP 文件", "", Event::CloseDialog),
        (Icon::Info, "查看详情", "", Event::OpenHostDetails(id)),
        (Icon::Pencil, "编辑", "E", Event::OpenHost(Some(id))),
        (Icon::Star, "收藏主机", "F", Event::CloseDialog),
        (Icon::Clipboard, "复制 SSH 命令", "", Event::CloseDialog),
        (Icon::Copy, "复制主机信息", "", Event::CloseDialog),
        (Icon::CopyPlus, "复制为新主机", "", Event::CloseDialog),
        (Icon::FolderMove, "移动到分组…", "", Event::CloseDialog),
        (Icon::Trash, "删除", "Del", Event::CloseDialog),
    ];
    let mut menu = column![].spacing(1);
    for (glyph, label, key, event) in items {
        if matches!(glyph, Icon::Pencil | Icon::Trash) {
            menu = menu.push(container(divider()).padding([3, 4]));
        }
        let color = if matches!(glyph, Icon::Trash) {
            RED
        } else {
            TEXT
        };
        menu = menu.push(
            button(
                row![
                    labeled(glyph, label, color),
                    Space::new().width(Fill),
                    caption(key).size(12).style(color.text_style())
                ]
                .spacing(6)
                .align_y(iced::Center),
            )
            .padding([3, 8])
            .width(Fill)
            .style(quiet)
            .on_press(Message(event)),
        );
    }
    menu_card(menu.into(), width, height)
}

fn divider() -> rule::Rule<'static, Theme> {
    rule::horizontal(1).style(|theme| rule::Style {
        color: BORDER.resolve(theme),
        radius: 0.0.into(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    })
}

fn menu_card(menu: View<'static>, width: f32, height: f32) -> View<'static> {
    container(scrollable(menu).height(Shrink))
        .width(width)
        .max_height(height)
        .padding(5)
        .style(|theme| {
            card(theme, PANEL, 9).shadow(Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, 0.35),
                offset: Vector::new(0.0, 6.0),
                blur_radius: 16.0,
            })
        })
        .into()
}

fn host_actions_menu(can_refresh: bool) -> View<'static> {
    let items = [
        (Icon::Download, "导入", Some(Event::Noop)),
        (
            Icon::Refresh,
            "刷新主机状态",
            can_refresh.then_some(Event::RefreshHostStatus),
        ),
        (Icon::Cloud, "云同步设置", Some(Event::OpenSyncSettings)),
        (Icon::Shield, "开启隐私模式", Some(Event::Noop)),
        (
            Icon::Tag,
            "管理分组与标签",
            Some(Event::OpenCategoryManager(Category::Group)),
        ),
        (Icon::Download, "导出筛选结果", Some(Event::Noop)),
    ];
    let mut menu = column![].spacing(1);
    for (glyph, label, event) in items {
        if matches!(event, Some(Event::OpenCategoryManager(_))) {
            menu = menu.push(container(rule::horizontal(1)).padding([4, 3]));
        }
        menu = menu.push(
            button(labeled(glyph, label, TEXT))
                .padding([6, 8])
                .width(Fill)
                .style(quiet)
                .on_press_maybe(event.map(Message)),
        );
    }
    menu_card(menu.into(), 224.0, f32::INFINITY)
}

fn control_icon(glyph: Icon, label: &'static str, action: Event, active: bool) -> View<'static> {
    tooltip(
        icon_button(glyph, action, active),
        container(caption(label))
            .padding(5)
            .style(|theme| card(theme, SIDEBAR, 5)),
        tooltip::Position::Top,
    )
    .into()
}

fn icon_button(glyph: Icon, action: Event, active: bool) -> button::Button<'static, Message> {
    button(icon(glyph, if active { TEXT } else { MUTED }, 15))
        .padding([5, 7])
        .style(if active { selected } else { quiet })
        .on_press(Message(action))
}

fn section_title(label: &'static str, kind: Category, enabled: bool) -> View<'static> {
    let mut title = row![
        section_heading(label).width(Fill),
        button(icon(Icon::Plus, MUTED, 14))
            .style(quiet)
            .padding(5)
            .on_press(Message(if enabled {
                Event::OpenCategory(kind, None)
            } else {
                Event::Noop
            }))
    ]
    .align_y(iced::Center)
    .padding([2, 9]);
    if matches!(kind, Category::Group) {
        title = title.push(control_icon(
            Icon::Sliders,
            "分组管理",
            Event::OpenCategoryManager(Category::Group),
            false,
        ));
    }
    title.into()
}

fn host_notes_dialog(host: &Host) -> View<'_> {
    let notes = if host.notes.trim().is_empty() {
        "暂无备注"
    } else {
        host.notes.as_str()
    };
    dialog(
        "主机笔记",
        column![
            heading(&host.name),
            ui_text(notes).wrapping(text::Wrapping::WordOrGlyph)
        ]
        .spacing(8)
        .into(),
        container(
            button(ui_text("关闭"))
                .style(secondary)
                .padding([6, 12])
                .on_press(Message(Event::CloseDialog)),
        )
        .align_right(Fill)
        .into(),
        410,
        280,
    )
}

fn dialog<'a>(
    title: &'static str,
    body: View<'a>,
    footer: View<'a>,
    width: u32,
    height: u32,
) -> View<'a> {
    let heading = row![
        heading(title).width(Fill),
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
    container(column![heading(title), content.into()].spacing(11))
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
    ui_input(placeholder, value)
        .padding(8)
        .style(input)
        .on_input(move |value| Message(Event::EditField(field, value)))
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
        ui_text(label).style(color.text_style())
    ]
    .spacing(6)
    .align_y(iced::Center)
    .width(Shrink)
    .into()
}
