use iced::{
    Fill, Length, Padding, Shrink,
    widget::{
        Space, button, column, container, mouse_area, opaque, pick_list, pin, responsive, row,
        scrollable, stack, text,
    },
};

use super::{
    GROUP_COLORS, GroupChoice, PAGE_INSET, View, control_icon, dialog, divider, dot, field,
    group_color, icon_button, labeled, panel, panel_scroll, selection_checkbox, status_light,
};
use crate::{
    business::hosts::{
        Category, CategoryManager, Dialog, Event, Group, Host, Library, Message, TagEditor,
        model::{ssh_command, valid_name},
    },
    style::{
        ACCENT, BORDER, FIELD, Icon, MUTED, ON_PRIMARY, PANEL, RED, SCRIM, SIDEBAR, TEXT, UiColor,
        caption, card, heading, icon, input, line_height, primary, quiet, raw_caption, raw_heading,
        raw_text, secondary, selected, surface, ui_input, ui_text,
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
            manager.group.as_ref().map(|group| {
                self.managed_group(group, manager, manager.group_color_error.as_deref())
            })
        } else {
            manager
                .tag
                .as_ref()
                .map(|tag| self.managed_tag(tag, manager))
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

    fn managed_group<'a>(
        &'a self,
        draft: &'a Group,
        manager: &'a CategoryManager,
        color_error: Option<&'a str>,
    ) -> View<'a> {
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
        let mut form = column![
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
            field("颜色（选择后自动保存）", swatches),
        ]
        .spacing(10);
        if let Some(error) = color_error {
            form = form.push(ui_text(error).style(RED.text_style()));
        }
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
        let delete = if let Some(group_id) = group.id {
            if manager.confirming_group_delete {
                column![
                    caption(if host_count + children == 0 {
                        "确认删除这个空分组？".to_owned()
                    } else {
                        format!(
                            "非空分组不能删除：仍包含 {host_count} 台主机、{children} 个子分组。"
                        )
                    }),
                    row![
                        outline_action(Icon::Close, "取消", TEXT, Event::ConfirmGroupDelete(false)),
                        outline_action(
                            Icon::Trash,
                            "确认删除",
                            RED,
                            Event::DeleteManagedGroup(group_id)
                        ),
                    ]
                    .spacing(6),
                ]
                .spacing(6)
            } else if host_count + children == 0 {
                column![outline_action(
                    Icon::Trash,
                    "删除…",
                    RED,
                    Event::ConfirmGroupDelete(true)
                )]
            } else {
                column![
                    caption(format!(
                        "非空分组不能删除：仍包含 {host_count} 台主机、{children} 个子分组。"
                    )),
                    button(labeled(Icon::Trash, "删除", MUTED))
                        .style(quiet)
                        .padding([5, 8]),
                ]
                .spacing(6)
            }
        } else {
            column![]
        };
        let delete = if let Some(error) = &manager.delete_error {
            delete.push(ui_text(error).style(RED.text_style()))
        } else {
            delete
        };
        column![
            panel_scroll(form, true),
            row![navigation, container(delete).align_right(Fill)]
                .align_y(iced::Center)
                .spacing(6)
        ]
        .spacing(8)
        .height(Fill)
        .into()
    }

    fn managed_tag<'a>(&self, tag: &str, manager: &'a CategoryManager) -> View<'a> {
        let count = self
            .inventory
            .hosts
            .iter()
            .filter(|host| host.tags.iter().any(|entry| entry == tag))
            .count();
        let actions = if manager.confirming_tag_delete {
            column![
                caption(format!(
                    "删除「{tag}」会解除 {count} 台主机的标签关联，不会删除主机。"
                )),
                row![
                    outline_action(Icon::Close, "取消", TEXT, Event::ConfirmTagDelete(false)),
                    outline_action(
                        Icon::Trash,
                        "确认删除",
                        RED,
                        Event::DeleteManagedTag(tag.to_owned())
                    ),
                ]
                .spacing(6),
            ]
            .spacing(6)
        } else {
            column![outline_action(
                Icon::Trash,
                "删除…",
                RED,
                Event::ConfirmTagDelete(true)
            )]
        };
        let actions = if let Some(error) = &manager.delete_error {
            actions.push(caption(error))
        } else {
            actions
        };
        let name = &manager.tag_name;
        column![
            category_summary(Icon::Tag, ACCENT, name, format!("{count} 台主机")),
            field(
                "名称",
                category_input("标签名称", name, Event::EditCategory)
            ),
            Space::new().height(Fill),
            container(actions).align_right(Fill),
        ]
        .spacing(10)
        .height(Fill)
        .into()
    }

    pub(super) fn host_tags<'a>(&'a self, editor: &'a TagEditor) -> View<'a> {
        stack![
            mouse_area(Space::new().width(Fill).height(Fill)).on_press(Message(Event::CloseDialog)),
            responsive(move |size| {
                let inset = PAGE_INSET as f32;
                let width = 320.0_f32.min((size.width - 2.0 * inset).max(0.0));
                let latest_top = (size.height - 200.0 - inset).max(inset);
                let top = (editor.anchor.y + 24.0).clamp(inset, latest_top);
                let height = 400.0_f32.min((size.height - top - inset).max(0.0));
                pin(opaque(self.host_tags_panel(editor, width, height)))
                    .x(size.width - width - inset)
                    .y(top)
                    .into()
            }),
        ]
        .into()
    }

    fn host_tags_panel<'a>(&'a self, editor: &'a TagEditor, width: f32, height: f32) -> View<'a> {
        let query = editor.query.trim();
        let filter = query.to_lowercase();
        let mut tags: Vec<_> = self
            .inventory
            .tags
            .iter()
            .chain(
                editor
                    .selected
                    .iter()
                    .filter(|tag| !self.inventory.tags.contains(tag)),
            )
            .filter(|tag| tag.to_lowercase().contains(&filter))
            .collect();
        tags.sort_unstable();

        let mut choices = column![].spacing(2);
        for tag in tags {
            let checked = editor.selected.contains(tag);
            let count = self
                .inventory
                .hosts
                .iter()
                .filter(|host| host.tags.contains(tag))
                .count();
            let entry = row![
                selection_checkbox(checked, |_| Message(Event::ToggleHostTag(tag.clone())))
                    .size(14),
                dot(MUTED),
                raw_text(tag.as_str())
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
                caption(count.to_string()),
            ]
            .spacing(8)
            .align_y(iced::Center);
            choices = choices.push(
                mouse_area(container(entry).width(Fill).padding([5, 4]))
                    .on_press(Message(Event::ToggleHostTag(tag.clone())))
                    .interaction(iced::mouse::Interaction::Pointer),
            );
        }
        let new_tag = editor.new_tag(&self.inventory.tags);
        if let Some(name) = new_tag {
            choices = choices.push(
                button(
                    row![
                        icon(Icon::Plus, ACCENT, 14),
                        ui_text(format!("新建「{name}」")).wrapping(text::Wrapping::WordOrGlyph)
                    ]
                    .spacing(8)
                    .align_y(iced::Center),
                )
                .style(quiet)
                .padding([5, 4])
                .width(Fill)
                .on_press(Message(Event::CreateHostTag)),
            );
        } else if !query.is_empty() && !valid_name(query) {
            choices = choices.push(
                caption("标签名称需要 1–40 个字符，且不能包含控制字符。").style(RED.text_style()),
            );
        } else if self.inventory.tags.is_empty() && editor.selected.is_empty() {
            choices = choices.push(caption("暂无标签"));
        }

        let title = row![
            heading("设置标签").width(Fill),
            control_icon(Icon::Close, "关闭", Event::CloseDialog, false),
        ]
        .align_y(iced::Center);
        let search = container(
            row![
                icon(Icon::Search, MUTED, 14),
                ui_input("搜索或新建标签", &editor.query)
                    .id("host-tag-search")
                    .padding([6, 2])
                    .style(|theme, status| {
                        let mut style = input(theme, status);
                        style.border.width = 0.0;
                        style
                    })
                    .on_input(|query| Message(Event::SearchHostTags(query)))
                    .on_submit_maybe(new_tag.map(|_| Message(Event::CreateHostTag))),
            ]
            .align_y(iced::Center)
            .spacing(6),
        )
        .padding([0, 8])
        .style(|theme| card(theme, FIELD, 7));
        let changed = editor.initial != editor.selected;
        let status = if let Some(error) = &editor.error {
            caption(error).style(RED.text_style())
        } else {
            caption(if changed {
                "更改未应用"
            } else {
                "还没有修改"
            })
        };
        let footer = row![
            status.width(Fill).wrapping(text::Wrapping::WordOrGlyph),
            button(ui_text("取消"))
                .style(quiet)
                .padding([6, 8])
                .on_press(Message(Event::CloseDialog)),
            button(ui_text("应用"))
                .style(primary)
                .padding([6, 12])
                .on_press_maybe(changed.then_some(Message(Event::ApplyHostTags))),
        ]
        .align_y(iced::Center)
        .spacing(6);
        container(
            column![
                title,
                caption("1 台主机"),
                search,
                panel_scroll(choices, true),
                footer
            ]
            .spacing(6),
        )
        .width(width)
        .height(height)
        .padding(12)
        .style(|theme| card(theme, PANEL, 10))
        .into()
    }

    pub(super) fn host_details<'a>(&'a self, host: &'a Host) -> View<'a> {
        let endpoint = &host.endpoint;
        let id = host.id;
        let command = ssh_command(host, &self.inventory);
        let (status, color) = if self.probing_hosts.contains(&id) {
            ("正在探测", MUTED)
        } else {
            (host.status.label(), status_light(host.status).color())
        };
        let status = crate::i18n::localize(status);
        let actions_open = matches!(
            self.dialog,
            Some(Dialog::HostDetailActions(..) | Dialog::HostTags(_))
        );
        let overview = column![
            container(icon(Icon::Server, MUTED, 22))
                .padding(10)
                .style(|theme| card(theme, PANEL, 12)),
            raw_heading(&host.name)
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
                    .on_press(Message(Event::OpenHostFiles(id))),
                outline_action(
                    if host.favorite {
                        Icon::StarFilled
                    } else {
                        Icon::Star
                    },
                    "",
                    TEXT,
                    Event::ToggleFavorite(id),
                ),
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
        let chain = match super::super::resolve_route(
            &self.inventory,
            Some(id),
            endpoint,
            &host.jump_ids,
            &host.options,
        ) {
            Ok(route) if route.is_direct() => crate::i18n::localize("直连"),
            Ok(route) => match route.proxy {
                Some(proxy) => format!("{} · {}:{}", proxy.kind, proxy.address, proxy.port),
                None => route
                    .hops
                    .iter()
                    .map(|hop| hop.endpoint.address.as_str())
                    .collect::<Vec<_>>()
                    .join(" → "),
            },
            Err(_) => crate::i18n::localize("连接链路配置无效。"),
        };
        let connection = detail_box(
            [
                ("地址", endpoint.address.clone()),
                ("端口", endpoint.port.to_string()),
                (
                    "用户",
                    if endpoint.user.is_empty() {
                        crate::i18n::localize("系统默认")
                    } else {
                        endpoint.user.clone()
                    },
                ),
                ("认证", endpoint.auth.to_string()),
                ("连接链路", chain),
            ],
            command.map(|command| (command, Event::CopyHostSshCommand(id))),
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
                ("配置", crate::i18n::localize("未采集")),
                ("运行时间", crate::i18n::localize("未采集")),
            ],
            None,
        );
        let notes = container(
            if host.notes.trim().is_empty() {
                caption("暂无备注")
            } else {
                raw_caption(&host.notes)
            }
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
        let header = container(control_icon(
            Icon::Close,
            "收起",
            Event::CloseHostDetails,
            false,
        ))
        .align_right(Fill);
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

    pub(super) fn move_hosts_dialog<'a>(
        &'a self,
        ids: &'a [i64],
        error: Option<&'a str>,
    ) -> View<'a> {
        let mut choices = column![].spacing(4);
        for group in self
            .inventory
            .groups
            .iter()
            .filter(|group| group.id.is_some())
        {
            let group_id = group.id;
            choices = choices.push(
                button(
                    row![
                        icon(Icon::Folder, TEXT, 15),
                        raw_text(group.name.clone()).style(TEXT.text_style()),
                    ]
                    .spacing(6)
                    .align_y(iced::Center),
                )
                .padding([5, 8])
                .width(Fill)
                .style(quiet)
                .on_press(Message(Event::MoveHostsToGroup(group_id))),
            );
        }
        choices = choices.push(
            button(labeled(Icon::Folder, "未分组", TEXT))
                .padding([5, 8])
                .width(Fill)
                .style(quiet)
                .on_press(Message(Event::MoveHostsToGroup(None))),
        );
        let mut body =
            column![caption(format!("将 {} 台主机移动到：", ids.len())), choices].spacing(8);
        if let Some(error) = error {
            body = body.push(ui_text(error).style(RED.text_style()));
        }
        dialog(
            "移动主机",
            body.into(),
            container(
                button(ui_text("取消"))
                    .style(secondary)
                    .padding([6, 12])
                    .on_press(Message(Event::CloseDialog)),
            )
            .align_right(Fill)
            .into(),
            360,
            340,
        )
    }

    pub(super) fn delete_hosts_dialog<'a>(
        &'a self,
        ids: Vec<i64>,
        error: Option<&'a str>,
    ) -> View<'a> {
        let names = ids
            .iter()
            .filter_map(|id| self.inventory.hosts.iter().find(|host| host.id == *id))
            .map(|host| host.name.as_str())
            .collect::<Vec<_>>()
            .join("、");
        let mut body = column![
            ui_text(format!("确定删除选中的 {} 台主机吗？", ids.len())),
            raw_caption(names),
            caption("此操作会同时移除这些主机的标签和跳板关联，但不会删除系统凭据。"),
        ]
        .spacing(8);
        if let Some(error) = error {
            body = body.push(ui_text(error).style(RED.text_style()));
        }
        dialog(
            "删除主机",
            body.into(),
            row![
                button(ui_text("取消"))
                    .style(secondary)
                    .padding([6, 12])
                    .on_press(Message(Event::CloseDialog)),
                button(ui_text("确认删除").color(ON_PRIMARY))
                    .style(primary)
                    .padding([6, 12])
                    .on_press(Message(Event::ConfirmDeleteHosts)),
            ]
            .spacing(6)
            .into(),
            400,
            260,
        )
    }

    pub(super) fn batch_tags_dialog<'a>(
        &'a self,
        ids: Vec<i64>,
        tag: &'a str,
        error: Option<&'a str>,
    ) -> View<'a> {
        let input = ui_input("标签名称", tag)
            .id("batch-tag")
            .padding([6, 8])
            .style(input)
            .on_input(|value| Message(Event::BatchTagInput(value)));
        let mut body = column![
            caption(format!("为选中的 {} 台主机添加标签：", ids.len())),
            input,
        ]
        .spacing(8);
        if let Some(error) = error {
            body = body.push(ui_text(error).style(RED.text_style()));
        }
        dialog(
            "添加标签",
            body.into(),
            row![
                button(ui_text("取消"))
                    .style(secondary)
                    .padding([6, 12])
                    .on_press(Message(Event::CloseDialog)),
                button(ui_text("添加"))
                    .style(primary)
                    .padding([6, 12])
                    .on_press(Message(Event::ApplyBatchTag)),
            ]
            .spacing(6)
            .into(),
            360,
            230,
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
            raw_text(name)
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
            raw_heading(name)
                .size(17)
                .wrapping(text::Wrapping::WordOrGlyph),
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
    command: Option<(String, Event)>,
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
                    raw_heading(value)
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
    if let Some((command, copy)) = command {
        content = content.push(divider()).push(
            container(
                row![
                    raw_caption(command)
                        .size(12)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                    icon_button(Icon::Copy, copy, false),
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
