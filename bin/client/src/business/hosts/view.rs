use std::fmt;

mod connection_icons;
mod group_badge;
mod host_editor;
mod overlays;
mod slide_in;
mod test_animation;

use iced::{
    Border, Color, Element, Fill, Length, Padding, Point, Rectangle, Renderer, Shadow, Shrink,
    Theme, Vector, color, keyboard, mouse, touch,
    widget::{
        Space, button, canvas, checkbox, column, container, grid, hover, mouse_area, opaque,
        pick_list, pin, responsive, row, rule, scrollable, stack, text, tooltip,
    },
};

use super::{
    Category, CategoryEditor, Collection, CredentialDraft, CredentialEdit, CredentialKind, Dialog,
    Event, Group, Host, HostDisplay, Library, Message, NewHostButton, Scope, Status, WorkspacePage,
    model::host_address, panel,
};
use crate::config::HostSortKey;
use crate::{
    config,
    style::{
        ACCENT, ACCENT_SURFACE, BORDER, FIELD, Icon, LARGE_PANEL, MUTED, ON_PRIMARY, PANEL, RED,
        SCRIM, SIDEBAR, TEXT, UiColor, caption, card, heading, icon, input, line_height,
        panel::{PAGE_GAP, PAGE_INSET, PAGE_TOP_INSET, page_padding},
        primary, quiet, raw_caption, raw_heading, raw_text, secondary, section_heading, selected,
        status_dot::Light,
        surface, ui_input, ui_text,
    },
    system::{credentials::Secret, storage::hosts::SavedCredential},
};

const CONTENT_INSET: u32 = 20;
const HEADER_TOP: u32 = 20;
const ACTION_TOP: u32 = 6;
const ACTION_HEIGHT: u32 = 38;
const SIDEBAR_INSET: u16 = 8;
const SIDEBAR_SECTION_GAP: u32 = 16;
const SIDEBAR_FOOTER_GAP: u32 = 8;
const SIDEBAR_ITEM_GAP: u32 = 2;
const SIDEBAR_SECTION_HEIGHT: u32 = 40;
const SIDEBAR_ITEM_HEIGHT: u32 = 32;
const SIDEBAR_ROW_PAD_X: u16 = 8;
const SIDEBAR_ROW_PAD_X_COMPACT: u16 = 6;
const SIDEBAR_ROW_SPACING: u32 = 8;
const SIDEBAR_ROW_SPACING_COMPACT: u32 = 6;
const SIDEBAR_GROUP_INDENT: usize = 12;
const SIDEBAR_GROUP_BADGE_SIZE: u32 = 16;
const SIDEBAR_GROUP_BADGE_GAP: u32 = 7;
const SIDEBAR_ACTION_GAP: u32 = 4;
const SIDEBAR_ACTION_SIZE: u32 = 24;
const FAVORITE_BLUE: UiColor = UiColor::new(color!(0x60a5fa), color!(0x2563eb));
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
    pub(super) fn page(&self, status_elapsed: f32) -> View<'_> {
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
                WorkspacePage::Hosts => self.workspace(workspace, status_elapsed),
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
            container(content).padding(page_padding()).into()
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
            Some(Dialog::HostContext(id, position)) => layout
                .push(host_context(
                    *id,
                    *position,
                    self.host(*id).is_some_and(|host| host.favorite),
                ))
                .into(),
            Some(Dialog::HostDetailActions(id, position)) => layout
                .push(host_detail_actions(
                    *id,
                    *position,
                    !self.probing_hosts.contains(id),
                ))
                .into(),
            Some(Dialog::HostTags(editor)) => layout.push(self.host_tags(editor)).into(),
            Some(Dialog::MoveHosts { ids, error }) => layout
                .push(self.move_hosts_dialog(ids, error.as_deref()))
                .into(),
            Some(Dialog::DeleteHosts { ids, error }) => layout
                .push(self.delete_hosts_dialog(ids.clone(), error.as_deref()))
                .into(),
            Some(Dialog::BatchTags { ids, tag, error }) => layout
                .push(self.batch_tags_dialog(ids.clone(), tag, error.as_deref()))
                .into(),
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
                        self.store.is_some() && !self.inventory.hosts.is_empty(),
                        self.store.is_some(),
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
            Some(Dialog::HostSort) => layout
                .push(
                    mouse_area(Space::new().width(Fill).height(Fill))
                        .on_press(Message(Event::CloseDialog)),
                )
                .push(responsive(move |size| {
                    let (_, workspace, details) = pane_widths(size.width, progress);
                    container(opaque(host_sort_menu(self.sort, self.collection)))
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
        let collection_row = |glyph, collection: Collection| {
            Self::navigation_row(
                glyph,
                collection.title(),
                Some(all.iter().filter(|host| collection.includes(host)).count()),
                showing_hosts && self.collection == collection,
                Event::SelectCollection(collection),
                compact,
            )
        };
        let row_pad_x = if compact {
            SIDEBAR_ROW_PAD_X_COMPACT
        } else {
            SIDEBAR_ROW_PAD_X
        };
        let library = column![
            container(section_heading("主机库"))
                .padding([0, row_pad_x])
                .width(Fill)
                .height(SIDEBAR_SECTION_HEIGHT)
                .align_y(iced::Center),
            collection_row(Icon::Server, Collection::All),
            collection_row(Icon::Star, Collection::Favorites),
            collection_row(Icon::Clock, Collection::Recent),
            collection_row(Icon::Offline, Collection::Offline),
        ]
        .spacing(SIDEBAR_ITEM_GAP);
        let mut groups = column![section_title(
            "分组",
            Category::Group,
            self.store.is_some(),
            row_pad_x,
        )]
        .spacing(SIDEBAR_ITEM_GAP);
        let ungrouped = Group::ungrouped();
        for (group, depth) in self
            .inventory
            .group_tree()
            .into_iter()
            .chain([(&ungrouped, 0)])
        {
            let visibility = self
                .inventory
                .ancestors(group)
                .skip(1)
                .filter_map(|parent| parent.id)
                .map(|id| self.group_expand_progress(id))
                .fold(1.0_f32, f32::min);
            if visibility <= 0.001 {
                continue;
            }
            let row = self.group_row(group, depth, compact);
            groups = groups.push(if visibility < 0.999 {
                slide_in::view(row, visibility)
            } else {
                row
            });
        }
        let mut tags = column![section_title(
            "标签",
            Category::Tag,
            self.store.is_some(),
            row_pad_x,
        )]
        .spacing(SIDEBAR_ITEM_GAP);
        for tag in &self.inventory.tags {
            let count = all.iter().filter(|host| host.tags.contains(tag)).count();
            let scope = Scope::Tag(tag.clone());
            tags = tags.push(Self::navigation_row(
                Icon::Tag,
                tag,
                Some(count),
                showing_hosts && self.scope.tag() == Some(tag.as_str()),
                Event::Select(scope),
                compact,
            ));
        }
        if self.inventory.tags.is_empty() {
            tags = tags.push(
                container(caption("暂无标签"))
                    .padding([0, row_pad_x])
                    .height(SIDEBAR_ITEM_HEIGHT)
                    .align_y(iced::Center),
            );
        }
        let credentials = Self::navigation_row(
            Icon::Key,
            "凭证库",
            None,
            !showing_hosts,
            Event::ShowCredentials,
            compact,
        );
        let navigation = panel_scroll(
            column![library, groups, tags].spacing(SIDEBAR_SECTION_GAP),
            compact,
        );
        container(panel::view(
            container(column![navigation, credentials].spacing(SIDEBAR_FOOTER_GAP))
                .padding([SIDEBAR_INSET, if compact { 4 } else { SIDEBAR_INSET }])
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
        label: impl Into<String>,
        count: Option<usize>,
        active: bool,
        event: Event,
        compact: bool,
    ) -> View<'a> {
        let label_text = if active {
            heading(label)
                .width(Fill)
                .wrapping(text::Wrapping::WordOrGlyph)
        } else {
            ui_text(label)
                .width(Fill)
                .wrapping(text::Wrapping::WordOrGlyph)
        };
        let mut content = row![
            icon(glyph, if active { ACCENT } else { MUTED }, 15),
            label_text,
        ]
        .spacing(if compact {
            SIDEBAR_ROW_SPACING_COMPACT
        } else {
            SIDEBAR_ROW_SPACING
        })
        .align_y(iced::Center);
        if let Some(count) = count {
            content = content.push(sidebar_count_badge(count, active));
        }
        button(
            container(content)
                .width(Fill)
                .height(Fill)
                .align_y(iced::Center),
        )
        .padding([
            0,
            if compact {
                SIDEBAR_ROW_PAD_X_COMPACT
            } else {
                SIDEBAR_ROW_PAD_X
            },
        ])
        .width(Fill)
        .height(SIDEBAR_ITEM_HEIGHT)
        .style(if active { selected } else { quiet })
        .on_press(Message(event))
        .into()
    }

    fn group_row(&self, group: &Group, depth: usize, compact: bool) -> View<'static> {
        let active = self.workspace_page == WorkspacePage::Hosts
            && self
                .scope
                .group()
                .is_some_and(|current| current.id == group.id);
        let total = self
            .inventory
            .hosts
            .iter()
            .filter(|host| self.inventory.in_group(host, group))
            .count();
        let color = group_color(group.color);
        let toggle_id = group.id.filter(|&id| {
            self.inventory
                .groups
                .iter()
                .any(|entry| entry.parent_id == Some(id))
        });
        let badge: View<'static> = if let Some(id) = toggle_id {
            let expand_progress = self.group_expand_progress(id);
            button(group_badge::chevron(color, expand_progress, active))
                .style(|_, _| button::Style::default())
                .padding(0)
                .width(SIDEBAR_GROUP_BADGE_SIZE)
                .height(SIDEBAR_GROUP_BADGE_SIZE)
                .on_press(Message(Event::ToggleGroup(id)))
                .into()
        } else {
            container(group_badge::dot(color, active))
                .width(SIDEBAR_GROUP_BADGE_SIZE)
                .height(SIDEBAR_GROUP_BADGE_SIZE)
                .into()
        };
        let name_text = if active {
            raw_heading(group.name.clone())
                .width(Fill)
                .wrapping(text::Wrapping::WordOrGlyph)
        } else {
            raw_text(group.name.clone())
                .width(Fill)
                .wrapping(text::Wrapping::WordOrGlyph)
        };
        row![
            Space::new().width((depth.min(7) * SIDEBAR_GROUP_INDENT) as u32),
            button(
                container(
                    row![
                        row![badge, name_text]
                            .align_y(iced::Center)
                            .spacing(if compact {
                                SIDEBAR_ROW_SPACING_COMPACT
                            } else {
                                SIDEBAR_GROUP_BADGE_GAP
                            })
                            .width(Fill),
                        sidebar_count_badge(total, active),
                    ]
                    .align_y(iced::Center)
                    .spacing(if compact {
                        SIDEBAR_ROW_SPACING_COMPACT
                    } else {
                        SIDEBAR_ROW_SPACING
                    }),
                )
                .width(Fill)
                .height(Fill)
                .align_y(iced::Center),
            )
            .width(Fill)
            .height(SIDEBAR_ITEM_HEIGHT)
            .padding([
                0,
                if compact {
                    SIDEBAR_ROW_PAD_X_COMPACT
                } else {
                    SIDEBAR_ROW_PAD_X
                },
            ])
            .style(if active { selected } else { quiet })
            .on_press(Message(Event::Select(Scope::Group(group.clone())))),
        ]
        .height(SIDEBAR_ITEM_HEIGHT)
        .align_y(iced::Center)
        .into()
    }

    fn group_choices(&self, label: &str) -> Vec<GroupChoice> {
        std::iter::once(GroupChoice {
            group: Group::ungrouped(),
            label: crate::i18n::localize(label),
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

    fn workspace(&self, width: f32, status_elapsed: f32) -> View<'_> {
        let scoped = self
            .inventory
            .hosts
            .iter()
            .filter(|host| self.collection.includes(host))
            .filter(|host| self.scope.matches(&self.inventory, host))
            .count();
        let filter = self.search.trim().to_lowercase();
        let visible = self.filtered_hosts();
        let compact = width < 270.0;
        let summary = if self.refreshing_host_status {
            "正在刷新主机状态…".to_owned()
        } else {
            format!("{scoped} 台主机")
        };
        let add_elapsed = self.new_host_elapsed(NewHostButton::Toolbar);
        let add_host = if compact {
            connection_icons::add(ON_PRIMARY.into(), 18, add_elapsed)
        } else {
            add_host_label("新建主机", ON_PRIMARY.into(), add_elapsed)
        };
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
                    button(
                        container(add_host)
                            .height(ACTION_HEIGHT)
                            .center_y(ACTION_HEIGHT),
                    )
                    .padding([0, if compact { 10 } else { 14 }])
                    .style(primary)
                    .on_press(Message(if self.store.is_some() {
                        Event::AnimateNewHost(NewHostButton::Toolbar)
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
        if let Some(notice) = &self.notice {
            body = body.push(
                container(ui_text(notice).wrapping(text::Wrapping::WordOrGlyph))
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
                        button(add_host_label(
                            "新建第一台主机",
                            ACCENT,
                            self.new_host_elapsed(NewHostButton::EmptyState),
                        ))
                        .style(secondary)
                        .padding([8, 12])
                        .on_press(Message(Event::AnimateNewHost(NewHostButton::EmptyState)))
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
            if self.collection == Collection::Recent
                || self
                    .scope
                    .group()
                    .is_some_and(|group| visible.iter().all(|host| host.group.id == group.id))
            {
                body = body.push(self.host_results(visible, status_elapsed));
            } else {
                let ungrouped = Group::ungrouped();
                for group in self.inventory.groups.iter().chain([&ungrouped]) {
                    if let Some(hosts) = by_group.remove(&group.id) {
                        body = body.push(self.host_section(group, hosts, compact, status_elapsed));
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
            let all_favorite = self
                .checked_hosts
                .iter()
                .all(|id| self.host(*id).is_some_and(|host| host.favorite));
            workspace = workspace.push(slide_in::view(
                host_selection_bar(checked_count, ids, all_checked, all_favorite),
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
                .padding([0, 8])
                .width(Fill)
                .max_width(280)
                .style(|theme| card(theme, FIELD, 8));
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
            let controls = controls
                .push(control(
                    Icon::Sort,
                    Event::OpenSortMenu,
                    matches!(self.dialog, Some(Dialog::HostSort)),
                ))
                .push(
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
        if let Some(group) = self.scope.group() {
            content = content.push(
                button(
                    row![
                        icon(Icon::Close, MUTED, 12),
                        raw_caption(self.inventory.path(group))
                            .wrapping(text::Wrapping::WordOrGlyph),
                    ]
                    .spacing(6)
                    .align_y(iced::Center),
                )
                .style(secondary)
                .padding([4, 8])
                .on_press(Message(Event::ClearGroupFilter)),
            );
        }
        if let Some(tag) = self.scope.tag() {
            content = content.push(
                button(
                    row![
                        icon(Icon::Close, MUTED, 12),
                        caption(format!("标签：{tag}"))
                    ]
                    .spacing(6)
                    .align_y(iced::Center),
                )
                .style(secondary)
                .padding([4, 8])
                .on_press(Message(Event::ClearTagFilter)),
            );
        }
        content.into()
    }

    fn host_section<'a>(
        &self,
        group: &Group,
        hosts: Vec<&'a Host>,
        compact: bool,
        status_elapsed: f32,
    ) -> View<'a> {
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
            raw_heading(self.inventory.path(group)).wrapping(text::Wrapping::WordOrGlyph),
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
            section = section.push(self.host_results(hosts, status_elapsed));
        }
        section.into()
    }

    fn host_results<'a>(&self, hosts: Vec<&'a Host>, status_elapsed: f32) -> View<'a> {
        match self.display {
            HostDisplay::Cards => grid(hosts.into_iter().map(|host| {
                host_card(
                    host,
                    self.selected_host == Some(host.id),
                    self.checked_hosts.contains(&host.id),
                    status_elapsed,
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
                    status_elapsed,
                )
            }))
            .into(),
        }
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
            .spacing(3)
            .wrap();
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
                        raw_caption(preview)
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
    const SIDEBAR_MAX: f32 = 256.0;
    const SIDEBAR_MIN: f32 = 160.0;
    const WORKSPACE_MIN: f32 = 192.0;
    const DETAILS_MAX: f32 = 288.0;
    const DETAILS_MIN: f32 = 192.0;

    let gap = PAGE_GAP as f32;
    let available = page - page_padding().x() - gap;
    let open_total = available - gap;
    // Shrink details once workspace would dip below details; keep details >= 192.
    let details = ((open_total - SIDEBAR_MAX) / 2.0)
        .max(open_total / 3.0)
        .clamp(DETAILS_MIN, DETAILS_MAX);
    let remaining = available - (details + gap) * progress;
    // Shrink sidebar once workspace would dip below sidebar or its 192px minimum.
    let sidebar = (remaining / 2.0)
        .min(remaining - WORKSPACE_MIN)
        .clamp(SIDEBAR_MIN, SIDEBAR_MAX);
    let workspace = (remaining - sidebar).max(0.0);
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
    let mut details = column![raw_heading(&credential.name).wrapping(text::Wrapping::WordOrGlyph)]
        .spacing(3)
        .width(Fill);
    if !credential.username.is_empty() {
        details =
            details.push(raw_caption(&credential.username).wrapping(text::Wrapping::WordOrGlyph));
    }
    let (glyph, kind) = if let Some(path) = &credential.key_path {
        details = details.push(caption(if super::identity::managed(path) {
            "由 oShell 管理"
        } else {
            "旧版文件引用"
        }));
        (
            Icon::Key,
            if credential.secret_id.is_some() {
                "SSH 私钥 · 已存口令"
            } else {
                "SSH 私钥"
            },
        )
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
    let entry = |label, placeholder, passphrase| {
        let secret = if passphrase {
            &draft.passphrase
        } else {
            &draft.password
        };
        field(
            label,
            ui_input(placeholder, secret.expose())
                .secure(true)
                .style(input)
                .padding(8)
                .on_input(move |value| {
                    let secret = Secret::new(value);
                    Message(Event::EditCredential(if passphrase {
                        CredentialEdit::Passphrase(secret)
                    } else {
                        CredentialEdit::Password(secret)
                    }))
                })
                .on_submit(Message(Event::SaveCredential)),
        )
    };
    let secret_field = match draft.kind {
        CredentialKind::Password => entry("密码", "输入密码", false),
        CredentialKind::SshKey => column![
            field(
                "私钥",
                private_key_input(
                    if draft.private_key.is_some() {
                        "已选私钥"
                    } else {
                        "尚未选择私钥"
                    },
                    !draft.saving
                )
            ),
            entry("私钥口令", "可选", true),
        ]
        .spacing(12)
        .into(),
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
        field(
            "用户名",
            ui_input("留空则不替换主机用户名", &draft.username)
                .style(input)
                .padding(8)
                .on_input(|value| Message(Event::EditCredential(CredentialEdit::Username(value))))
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

fn private_key_input(label: &str, enabled: bool) -> View<'_> {
    column![
        row![
            button(ui_text("选择文件"))
                .style(secondary)
                .padding([7, 10])
                .on_press_maybe(enabled.then_some(Message(Event::ChoosePrivateKey))),
            button(ui_text("粘贴私钥"))
                .style(secondary)
                .padding([7, 10])
                .on_press_maybe(enabled.then_some(Message(Event::PastePrivateKey))),
        ]
        .align_y(iced::Center)
        .spacing(6),
        caption(label),
    ]
    .spacing(4)
    .into()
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
                let accent = ACCENT.resolve(theme);
                (accent, accent)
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

fn host_list_row(
    host: &Host,
    alternate: bool,
    active: bool,
    checked: bool,
    status_elapsed: f32,
) -> View<'_> {
    responsive(move |size| {
        let wide = size.width >= 640.0;
        let identity = host_address(host, true);
        let name = row![
            tooltip(
                status_light(host.status).dot(status_elapsed),
                container(caption(host.status.label()))
                    .padding(5)
                    .style(|theme| card(theme, SIDEBAR, 5)),
                tooltip::Position::Top,
            ),
            column![
                raw_heading(host.name.as_str()).wrapping(text::Wrapping::WordOrGlyph),
                if wide {
                    caption("SSH")
                } else {
                    raw_caption(identity.clone())
                }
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
                container(raw_caption(tag.as_str()).wrapping(text::Wrapping::WordOrGlyph))
                    .padding([2, 6])
                    .style(|theme| surface(theme, FIELD, 4))
                    .into()
            }))
            .spacing(4)
            .wrap();
            host_list_columns([
                name.into(),
                raw_text(identity)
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

fn host_selection_bar(
    count: usize,
    ids: Vec<i64>,
    all_selected: bool,
    all_favorite: bool,
) -> View<'static> {
    let mut actions = row![container(heading(format!("已选择 {count} 台"))).padding([3, 5]),]
        .align_y(iced::Center)
        .spacing(4);
    for (glyph, label, color, action) in [
        (Icon::Terminal, "连接", TEXT, Event::ConnectSelected),
        (
            favorite_icon(all_favorite),
            favorite_action(all_favorite),
            TEXT,
            Event::ToggleCheckedFavorites,
        ),
        (
            Icon::Folder,
            "移动到…",
            TEXT,
            Event::OpenMoveHosts(ids.clone()),
        ),
        (
            Icon::Tag,
            "添加标签…",
            TEXT,
            Event::OpenBatchTags(ids.clone()),
        ),
        (
            Icon::Trash,
            "删除",
            RED,
            Event::RequestDeleteHosts(ids.clone()),
        ),
    ] {
        actions = actions.push(
            button(labeled(glyph, label, color))
                .padding([4, 5])
                .style(quiet)
                .on_press(Message(action)),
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

fn host_card(host: &Host, active: bool, checked: bool, status_elapsed: f32) -> View<'_> {
    let id = host.id;
    let online = host.status == Status::Online;
    let mut card_body = column![
        row![
            container(icon(
                Icon::Server,
                if online || active { ACCENT } else { MUTED },
                16,
            ))
            .padding(8)
            .style(move |theme| surface(
                theme,
                if online || active {
                    ACCENT_SURFACE
                } else {
                    FIELD
                },
                8,
            )),
            Space::new().width(Fill),
            control_icon(
                favorite_icon(host.favorite),
                favorite_action(host.favorite),
                Event::ToggleFavorite(id),
                false,
            ),
            control_icon(Icon::Sliders, "编辑主机", Event::OpenHost(Some(id)), false),
            Space::new().width(CHECKBOX_SIZE),
        ]
        .spacing(4)
        .align_y(iced::Center),
        column![
            raw_heading(host.name.as_str())
                .font(iced::Font {
                    weight: iced::font::Weight::Semibold,
                    ..config::typography().font()
                })
                .wrapping(text::Wrapping::WordOrGlyph),
            raw_caption(host_address(host, false)).wrapping(text::Wrapping::WordOrGlyph),
        ]
        .spacing(4),
    ]
    .spacing(10);
    if !host.tags.is_empty() {
        let mut tags = row![].spacing(4);
        for tag in host.tags.iter().take(3) {
            tags = tags.push(
                container(
                    raw_caption(tag.as_str())
                        .size(crate::style::type_size(crate::style::Type::Small)),
                )
                .padding([2, 6])
                .style(|theme| surface(theme, FIELD, 6)),
            );
        }
        card_body = card_body.push(tags.wrap());
    }
    card_body = card_body.push(
        row![
            status_light(host.status).dot(status_elapsed),
            caption(host.status.label())
                .size(crate::style::type_size(crate::style::Type::Small)),
            Space::new().width(Fill),
            button(
                caption("连接")
                    .size(crate::style::type_size(crate::style::Type::Small))
                    .style(ACCENT.text_style()),
            )
            .padding([4, 12])
            .style(|theme, status| {
                let mut style = selected(theme, status);
                style.border.radius = 8.0.into();
                style
            })
            .on_press(Message(Event::Connect(id))),
        ]
        .spacing(6)
        .align_y(iced::Center),
    );
    let content = container(card_body)
        .padding(12)
        .width(Fill)
        .style(move |theme| {
            let mut style = card(theme, PANEL, 12);
            if active || checked {
                style.border.color = ACCENT.resolve(theme);
                style.border.width = 1.5;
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
            .padding(Padding::ZERO.top(18).right(12))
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
                    keyboard::Key::Character(key) if key.eq_ignore_ascii_case("f") => {
                        Event::ToggleFavorite(id)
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

fn host_context(id: i64, position: Point, favorite: bool) -> View<'static> {
    host_popup(
        Point::new(position.x + 4.0, position.y + 4.0),
        CONTEXT_MENU_WIDTH as f32,
        CONTEXT_MENU_MAX_HEIGHT as f32,
        move |width, height| host_context_menu(id, favorite, width, height),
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

fn favorite_icon(favorite: bool) -> Icon {
    if favorite {
        Icon::StarFilled
    } else {
        Icon::Star
    }
}

fn favorite_action(favorite: bool) -> &'static str {
    if favorite {
        "取消收藏"
    } else {
        "收藏主机"
    }
}

fn host_context_menu(id: i64, favorite: bool, width: f32, height: f32) -> View<'static> {
    let items = [
        (Icon::Terminal, "打开终端", "Enter", Event::Connect(id)),
        (Icon::Split, "在新标签分屏打开", "", Event::ConnectSplit(id)),
        (Icon::Folder, "打开 SFTP 文件", "", Event::OpenHostFiles(id)),
        (Icon::Info, "查看详情", "", Event::OpenHostDetails(id)),
        (Icon::Pencil, "编辑", "E", Event::OpenHost(Some(id))),
        (
            favorite_icon(favorite),
            favorite_action(favorite),
            "F",
            Event::ToggleFavorite(id),
        ),
        (
            Icon::Clipboard,
            "复制 SSH 命令",
            "",
            Event::CopyHostSshCommand(id),
        ),
        (Icon::Copy, "复制主机信息", "", Event::CopyHostInfo(id)),
        (Icon::CopyPlus, "复制为新主机", "", Event::DuplicateHost(id)),
        (
            Icon::FolderMove,
            "移动到分组…",
            "",
            Event::OpenMoveHosts(vec![id]),
        ),
        (
            Icon::Trash,
            "删除",
            "Del",
            Event::RequestDeleteHosts(vec![id]),
        ),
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

fn divider<'a>() -> rule::Rule<'a, Theme> {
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

fn host_actions_menu(can_refresh: bool, can_export: bool, can_import: bool) -> View<'static> {
    let items = [
        (
            Icon::Download,
            "导入",
            can_import.then_some(Event::ImportHosts),
        ),
        (
            Icon::Download,
            "导入 SSH 配置",
            Some(Event::ImportSshConfig),
        ),
        (
            Icon::Refresh,
            "刷新主机状态",
            can_refresh.then_some(Event::RefreshHostStatus),
        ),
        (Icon::Cloud, "云同步设置", Some(Event::OpenSyncSettings)),
        (
            Icon::Tag,
            "管理分组与标签",
            Some(Event::OpenCategoryManager(Category::Group)),
        ),
        (
            Icon::Download,
            "导出筛选结果",
            can_export.then_some(Event::ExportHosts),
        ),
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

fn host_sort_menu(
    preferences: crate::config::HostPreferences,
    collection: Collection,
) -> View<'static> {
    let default_label = if collection == Collection::Recent {
        "默认排序（最近使用）"
    } else {
        "默认排序（名称）"
    };
    let mut menu = column![].spacing(1);
    for (label, key) in [
        (default_label, HostSortKey::Default),
        ("名称", HostSortKey::Name),
        ("地址", HostSortKey::Address),
        ("连接状态", HostSortKey::Status),
        ("最近使用", HostSortKey::Recent),
    ] {
        let selected_key = preferences.sort == key;
        menu = menu.push(
            button(
                row![ui_text(label).width(Fill), icon(Icon::Check, ACCENT, 14),]
                    .align_y(iced::Center),
            )
            .padding([5, 8])
            .width(Fill)
            .style(if selected_key { selected } else { quiet })
            .on_press(Message(Event::SetSortKey(key))),
        );
    }
    menu = menu
        .push(container(divider()).padding([3, 4]))
        .push(
            button(
                row![
                    ui_text("升序").width(Fill),
                    icon(
                        Icon::Check,
                        if preferences.descending {
                            MUTED
                        } else {
                            ACCENT
                        },
                        14,
                    ),
                ]
                .align_y(iced::Center),
            )
            .padding([5, 8])
            .width(Fill)
            .style(if preferences.descending {
                quiet
            } else {
                selected
            })
            .on_press(Message(Event::SetSortDescending(false))),
        )
        .push(
            button(
                row![
                    ui_text("降序").width(Fill),
                    icon(
                        Icon::Check,
                        if preferences.descending {
                            ACCENT
                        } else {
                            MUTED
                        },
                        14,
                    ),
                ]
                .align_y(iced::Center),
            )
            .padding([5, 8])
            .width(Fill)
            .style(if preferences.descending {
                selected
            } else {
                quiet
            })
            .on_press(Message(Event::SetSortDescending(true))),
        );
    menu_card(menu.into(), 232.0, f32::INFINITY)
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
    let tint = if matches!(glyph, Icon::StarFilled) {
        FAVORITE_BLUE
    } else if active {
        TEXT
    } else {
        MUTED
    };
    button(icon(glyph, tint, 15))
        .padding([5, 7])
        .style(if active { selected } else { quiet })
        .on_press(Message(action))
}

fn blend(base: Color, tint: Color, amount: f32) -> Color {
    Color::from_rgb(
        base.r + (tint.r - base.r) * amount,
        base.g + (tint.g - base.g) * amount,
        base.b + (tint.b - base.b) * amount,
    )
}

fn sidebar_icon_button_style(theme: &Theme, status: button::Status) -> button::Style {
    let mut style = quiet(theme, status);
    style.border.radius = 6.0.into();
    style
}

fn sidebar_action_button(glyph: Icon, action: Event) -> button::Button<'static, Message> {
    button(
        container(icon(glyph, MUTED, 14))
            .width(Fill)
            .height(Fill)
            .center_x(Fill)
            .center_y(Fill),
    )
    .style(sidebar_icon_button_style)
    .padding(0)
    .width(SIDEBAR_ACTION_SIZE)
    .height(SIDEBAR_ACTION_SIZE)
    .on_press(Message(action))
}

fn sidebar_count_badge<'a>(count: usize, active: bool) -> View<'a> {
    container(
        caption(count.to_string())
            .size(crate::style::type_size(crate::style::Type::Small))
            .style(if active {
                ACCENT.text_style()
            } else {
                MUTED.text_style()
            }),
    )
    .padding([1, 6])
    .style(move |theme| {
        let light = !theme.extended_palette().is_dark;
        let fill = if active {
            blend(
                ACCENT_SURFACE.resolve(theme),
                ACCENT.resolve(theme),
                if light { 0.14 } else { 0.16 },
            )
        } else if light {
            blend(PANEL.resolve(theme), BORDER.resolve(theme), 0.35)
        } else {
            blend(PANEL.resolve(theme), FIELD.resolve(theme), 0.35)
        };
        container::Style::default()
            .background(fill)
            .border(Border {
                radius: 6.0.into(),
                ..Border::default()
            })
    })
    .into()
}

fn section_title(label: &'static str, kind: Category, enabled: bool, pad_x: u16) -> View<'static> {
    let add_action = if enabled {
        Event::OpenCategory(kind, None)
    } else {
        Event::Noop
    };
    let mut actions = row![sidebar_action_button(Icon::Plus, add_action)]
        .spacing(SIDEBAR_ACTION_GAP)
        .align_y(iced::Center);
    if matches!(kind, Category::Group) {
        actions = actions.push(tooltip(
            sidebar_action_button(Icon::Sliders, Event::OpenCategoryManager(Category::Group)),
            container(caption("分组管理"))
                .padding(5)
                .style(|theme| card(theme, SIDEBAR, 5)),
            tooltip::Position::Top,
        ));
    }
    row![section_heading(label).width(Fill), actions]
        .align_y(iced::Center)
        .padding([0, pad_x])
        .height(SIDEBAR_SECTION_HEIGHT)
        .into()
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
            raw_heading(&host.name),
            raw_text(notes).wrapping(text::Wrapping::WordOrGlyph)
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

fn field<'a>(title: &'static str, content: impl Into<View<'a>>) -> View<'a> {
    column![caption(title), content.into()]
        .spacing(5)
        .width(Fill)
        .into()
}

fn dot<'a>(color: impl Into<UiColor>) -> View<'a> {
    let color = color.into();
    container(Space::new())
        .width(7)
        .height(7)
        .style(move |theme| surface(theme, color, 5))
        .into()
}

fn status_light(status: Status) -> Light {
    match status {
        Status::Online => Light::Online,
        Status::Offline => Light::Offline,
        Status::Unknown => Light::Neutral,
    }
}

fn add_host_label(
    label: &'static str,
    color: UiColor,
    elapsed: Option<iced::time::Duration>,
) -> View<'static> {
    row![
        connection_icons::add(color, 15, elapsed),
        ui_text(label).style(color.text_style())
    ]
    .spacing(6)
    .align_y(iced::Center)
    .width(Shrink)
    .into()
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

#[cfg(test)]
#[test]
fn host_status_uses_the_shared_indicator_states() {
    assert_eq!(status_light(Status::Unknown), Light::Neutral);
    assert_eq!(status_light(Status::Online), Light::Online);
    assert_eq!(status_light(Status::Offline), Light::Offline);
}

#[cfg(test)]
#[test]
fn pane_widths_shrink_details_then_sidebar_against_workspace() {
    let overhead_open = page_padding().x() + 2.0 * PAGE_GAP as f32;
    // Wide: all panes keep preferred widths.
    let (s, w, d) = pane_widths(overhead_open + 900.0, 1.0);
    assert_eq!((s, w, d), (256.0, 356.0, 288.0));
    // Workspace dips below details (288) while still above sidebar (256): only details shrinks.
    let (s, w, d) = pane_widths(overhead_open + 800.0, 1.0);
    assert_eq!((s, w, d), (256.0, 272.0, 272.0));
    // Workspace dips below 256: sidebar, workspace, and details shrink equally down to 192.
    let (s, w, d) = pane_widths(overhead_open + 720.0, 1.0);
    assert_eq!((s, w, d), (240.0, 240.0, 240.0));
    let (s, w, d) = pane_widths(overhead_open + 576.0, 1.0);
    assert_eq!((s, w, d), (192.0, 192.0, 192.0));
    // Below 576: details and workspace hold at 192 while sidebar gives up space down to 160.
    let (s, w, d) = pane_widths(overhead_open + 560.0, 1.0);
    assert_eq!((s, w, d), (176.0, 192.0, 192.0));
    let (s, w, d) = pane_widths(overhead_open + 544.0, 1.0);
    assert_eq!((s, w, d), (160.0, 192.0, 192.0));
}
