use super::{Edit, ExportFormat, Field, Kind, Message, Profile, Workspace, age};
use crate::style::control::button;
use crate::style::{
    self, FIELD, Icon, MUTED, PANEL, RED, SUCCESS, caption, heading, icon, primary, quiet,
    raw_caption, raw_heading, raw_text, secondary, selected, surface, ui_input, ui_text,
};
use iced::{
    Center, Element, Fill, Length,
    widget::{
        Space, checkbox, column, container, pick_list, responsive, row, rule, scrollable,
        text::Wrapping,
    },
};

type View<'a> = Element<'a, Message>;

pub(super) fn render(ws: &Workspace) -> View<'_> {
    responsive(move |size| render_at_width(ws, size.width)).into()
}

fn render_at_width(ws: &Workspace, width: f32) -> View<'_> {
    use style::panel as layout;
    let sidebar_width = layout::sidebar_width(
        width - layout::page_padding().x(),
        layout::NAV_WIDTH,
        layout::NAV_MIN_WIDTH,
        layout::NAV_MAIN_MIN,
    );
    let compact = layout::navigation_compact(sidebar_width);
    let header = layout::navigation_header(
        row![
            style::section_heading("连接").width(Fill),
            new_connection(ws.busy.is_none(), false)
        ]
        .align_y(Center),
        compact,
    );
    let mut hosts = column![].spacing(layout::NAV_SECTION_GAP);
    if ws.profiles.is_empty() {
        hosts = hosts.push(
            container(caption("还没有数据库连接"))
                .padding([0, layout::navigation_row_padding(compact)])
                .height(layout::NAV_ITEM_HEIGHT)
                .align_y(Center),
        );
    }
    let mut grouped: std::collections::BTreeMap<&str, Vec<&Profile>> =
        std::collections::BTreeMap::new();
    for profile in &ws.profiles {
        grouped
            .entry(profile.group.as_str())
            .or_default()
            .push(profile);
    }
    let ungrouped = grouped.remove("").unwrap_or_default();
    for (group, profiles) in grouped {
        let mut entries = column![layout::navigation_header(
            raw_heading(group)
                .font(iced::Font {
                    weight: iced::font::Weight::Bold,
                    ..crate::config::typography().font()
                })
                .style(MUTED.text_style()),
            compact
        )]
        .spacing(layout::NAV_ITEM_GAP);
        for profile in profiles {
            entries = entries.push(profile_row(ws, profile, compact));
        }
        hosts = hosts.push(entries);
    }
    if !ungrouped.is_empty() {
        let mut entries = column![].spacing(layout::NAV_ITEM_GAP);
        if !ws.profiles.iter().all(|p| p.group.is_empty()) {
            entries = entries.push(layout::navigation_header(
                style::section_heading("未分组"),
                compact,
            ));
        }
        for profile in ungrouped {
            entries = entries.push(profile_row(ws, profile, compact));
        }
        hosts = hosts.push(entries);
    }
    let scroll = scrollable(hosts).height(Fill);
    let scroll = if compact {
        scroll.direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new()
                .width(4)
                .scroller_width(4)
                .spacing(4),
        ))
    } else {
        scroll
    };
    let connections = layout::navigation_pane(
        column![header, scroll].spacing(layout::NAV_ITEM_GAP),
        sidebar_width,
    );
    let mut main = column![].spacing(9).width(Fill).height(Fill);
    if let Some(edit) = &ws.edit {
        if let Some(status) = &ws.status {
            main = main.push(
                ui_text(status)
                    .size(style::type_size(style::Type::Body))
                    .style(if ws.warning { RED } else { MUTED }.text_style()),
            );
        }
        main = main.push(profile_form(edit, ws.busy.is_none()));
    } else if let Some(profile) = ws.current() {
        main = main.push(connection_bar(ws, profile));
        if let Some(status) = &ws.status {
            main = main.push(
                ui_text(status)
                    .size(style::type_size(style::Type::Body))
                    .style(if ws.warning { RED } else { MUTED }.text_style()),
            );
        }
        main = main.push(editor(ws)).push(output(ws));
    } else {
        main = main.push(empty_connection_panel(ws.busy.is_none()));
        if let Some(status) = &ws.status {
            main = main.push(caption(status));
        }
    }
    let main = style::panel::pane(
        container(main)
            .padding(style::SPACE_MD)
            .width(Fill)
            .height(Fill),
    );
    style::panel::workspace(row![connections, main])
}

#[cfg(test)]
#[test]
fn connection_sidebar_shrinks_against_the_main_card() {
    use iced::{
        Font, Pixels, Renderer, Size,
        advanced::{layout::Limits, renderer::Headless, widget::Tree},
    };

    let renderer = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(Renderer::new(
            Font::DEFAULT,
            Pixels(13.0),
            Some("tiny-skia"),
        ))
        .unwrap();
    let workspace = Workspace::default();
    for (width, expected_sidebar) in [(1200.0, 256.0), (390.0, 182.0), (320.0, 160.0)] {
        let mut view = render_at_width(&workspace, width);
        let mut tree = Tree::new(view.as_widget());
        let size = Size::new(width, 600.0);
        let layout = view
            .as_widget_mut()
            .layout(&mut tree, &renderer, &Limits::new(size, size));
        let [sidebar, main] = layout.children() else {
            panic!("expected connection and workspace cards");
        };
        let (sidebar, main) = (sidebar.bounds(), main.bounds());
        assert_eq!(sidebar.width, expected_sidebar);
        assert_eq!(sidebar.x, style::panel::PAGE_INSET as f32);
        assert_eq!(
            main.x - sidebar.x - sidebar.width,
            style::panel::PAGE_GAP as f32
        );
        assert_eq!(width - main.x - main.width, style::panel::PAGE_INSET as f32);
        if width >= 368.0 {
            assert!(main.width >= sidebar.width);
        }
    }
}

fn profile_form(edit: &Edit, enabled: bool) -> View<'_> {
    let p = &edit.profile;
    let mut form = column![
        heading("数据库连接").size(style::type_size(style::Type::Section)),
        field("名称", &p.name, Field::Name),
        field("分组（可选）", &p.group, Field::Group),
        caption("数据库类型").size(style::type_size(style::Type::Body)),
        pick_list(
            [Kind::Pg, Kind::MySql, Kind::Sqlite],
            Some(p.kind),
            Message::Kind
        )
        .width(Fill)
        .padding([7, 9]),
    ]
    .spacing(8)
    .width(Fill);
    if p.kind == Kind::Sqlite {
        form = form
            .push(field("本地 SQLite 文件路径", &p.file, Field::File))
            .push(
                caption("填写已有文件的绝对路径。不会自动创建空数据库。")
                    .size(style::type_size(style::Type::Small)),
            );
    } else {
        form = form
            .push(
                row![
                    field("主机地址", &p.host, Field::Host),
                    field("端口", &edit.port, Field::Port)
                ]
                .spacing(9),
            )
            .push(field("数据库名称", &p.db, Field::Database))
            .push(field("用户名", &p.user, Field::User))
            .push(
                checkbox(p.loopback)
                    .label(crate::i18n::localize("回环测试允许关闭 TLS"))
                    .on_toggle(Message::Loopback),
            );
    }
    form = form
        .push(
            checkbox(p.read_only)
                .label(crate::i18n::localize("只读连接（默认）"))
                .on_toggle(Message::ReadOnly),
        )
        .push(
            caption("保存配置不会自动连接。数据库密码只在连接时输入，不写入配置。")
                .size(style::type_size(style::Type::Small)),
        )
        .push(
            row![
                action("保存连接", Message::Save, enabled, true),
                action("取消", Message::Cancel, enabled, false)
            ]
            .spacing(8),
        );
    scrollable(container(form).max_width(540).padding(12))
        .height(Fill)
        .into()
}

fn connection_bar<'a>(ws: &'a Workspace, p: &'a Profile) -> View<'a> {
    let connected = ws.session.is_some();
    let idle = ws.busy.is_none();
    let status = if connected {
        "已连接"
    } else {
        ws.busy.unwrap_or("未连接")
    };
    let label = if p.kind == Kind::Sqlite {
        format!("SQLite · {}", p.file)
    } else {
        format!("{} · {}:{} / {}", p.kind, p.host, p.port, p.db)
    };
    let mut actions = row![
        action("编辑", Message::EditProfile, idle && !connected, false),
        if connected {
            action("断开", Message::Disconnect, idle, false)
        } else {
            action("连接", Message::Connect, idle, true)
        },
    ]
    .spacing(6);
    if p.read_only {
        actions = actions.push(caption("只读").size(style::type_size(style::Type::Small)));
    }
    let mut area = column![
        row![
            column![
                raw_heading(&p.name).size(style::type_size(style::Type::Section)),
                caption(label).size(style::type_size(style::Type::Small))
            ]
            .width(Fill)
            .spacing(3),
            heading(status)
                .size(style::type_size(style::Type::Body))
                .style(if connected { SUCCESS } else { MUTED }.text_style()),
        ]
        .align_y(Center)
        .spacing(6),
    ]
    .spacing(7);
    if !connected && p.kind != Kind::Sqlite {
        area = area.push(
            row![
                ui_input("数据库密码（不保存）", ws.password.expose())
                    .secure(true)
                    .style(style::input)
                    .padding([5, 8])
                    .on_input(
                        move |s| Message::Password(crate::system::credentials::Secret::new(s))
                    ),
                actions,
            ]
            .align_y(Center)
            .spacing(7),
        );
    } else {
        area = area.push(actions.align_y(Center));
    }
    area.into()
}

fn editor(ws: &Workspace) -> View<'_> {
    let can_execute = ws.session.is_some() && ws.busy.is_none();
    let top = row![
        heading("SQL 编辑器").width(Fill),
        caption("每次运行一条 SQL").size(style::type_size(style::Type::Small)),
        action("格式化", Message::Format, ws.busy.is_none(), false),
        action("执行 SQL", Message::Execute, can_execute, true),
    ]
    .spacing(8)
    .align_y(Center);
    let input = style::ui_editor(&ws.editor)
        .placeholder("SELECT …")
        .height(Length::Fill)
        .on_action(Message::Sql);
    column![top, input]
        .spacing(6)
        .height(Length::FillPortion(2))
        .into()
}

fn output(ws: &Workspace) -> View<'_> {
    let switch = row![
        button(heading("结果").size(style::type_size(style::Type::Body)))
            .style(if ws.show_history { quiet } else { selected })
            .on_press(Message::ShowHistory(false)),
        button(
            heading(format!("历史 · {}", ws.log.len())).size(style::type_size(style::Type::Body))
        )
        .style(if ws.show_history { selected } else { quiet })
        .on_press(Message::ShowHistory(true)),
        button(heading("结构").size(style::type_size(style::Type::Body)))
            .style(if ws.show_schema { selected } else { quiet })
            .on_press(Message::ShowSchema(true)),
        Space::new().width(Fill),
    ]
    .spacing(6)
    .align_y(Center);
    column![
        switch,
        rule::horizontal(1),
        if ws.show_schema {
            schema(ws)
        } else if ws.show_history {
            history(ws)
        } else {
            result(ws)
        }
    ]
    .spacing(5)
    .height(Length::FillPortion(3))
    .into()
}

fn history(ws: &Workspace) -> View<'_> {
    let mut history = column![
        caption("历史保存在本机，每个连接最多 100 条。点击只载入编辑器。")
            .size(style::type_size(style::Type::Small))
    ]
    .spacing(5);
    if ws.confirm_clear {
        history = history.push(
            row![
                caption("确定清空当前连接的 SQL 历史？").width(Fill),
                action("清空", Message::Clear, ws.busy.is_none(), false),
                action("取消", Message::ShowHistory(true), true, false),
            ]
            .align_y(Center)
            .spacing(5),
        );
    } else if !ws.log.is_empty() {
        history = history.push(action(
            "清空当前历史",
            Message::RequestClear,
            ws.busy.is_none(),
            false,
        ));
    }
    if ws.log.is_empty() {
        history = history.push(caption("这条连接还没有执行记录。"));
    }
    for (i, item) in ws.log.iter().enumerate() {
        let info = format!(
            "{} · {}",
            crate::i18n::localize(if item.ok { "成功" } else { "失败" }),
            age(item.timestamp)
        );
        history = history.push(
            button(
                row![
                    ui_text(short(item.sql.lines().next().unwrap_or(""), 70))
                        .width(Fill)
                        .wrapping(Wrapping::None),
                    caption(info).size(style::type_size(style::Type::Small)),
                ]
                .spacing(6)
                .align_y(Center),
            )
            .width(Fill)
            .padding([5, 7])
            .style(quiet)
            .on_press(Message::Restore(i)),
        );
    }
    scrollable(history).height(Fill).into()
}

fn result(ws: &Workspace) -> View<'_> {
    let Some(output) = ws.result.as_ref() else {
        return caption("执行后查看结果，或切到历史。").into();
    };
    let columns = output.columns.len().min(32);
    let caption_text = if columns == 0 {
        format!("受影响行数：{}", output.affected)
    } else {
        format!(
            "显示 {} 行 · {} 列{}",
            output.rows.len(),
            columns,
            crate::i18n::localize(if output.truncated || columns < output.columns.len() {
                "（结果已截断）"
            } else {
                ""
            })
        )
    };
    let mut area = column![
        row![
            caption(caption_text).size(style::type_size(style::Type::Small)),
            Space::new().width(Fill),
            action(
                "导出 CSV",
                Message::Export(ExportFormat::Csv),
                ws.busy.is_none() && columns > 0,
                false
            ),
            action(
                "导出 JSON",
                Message::Export(ExportFormat::Json),
                ws.busy.is_none() && columns > 0,
                false
            ),
        ]
        .spacing(6)
        .align_y(Center)
    ]
    .spacing(5);
    if columns > 0 {
        let header = output
            .columns
            .iter()
            .take(columns)
            .fold(row![].spacing(1), |row, name| {
                row.push(
                    container(
                        raw_heading(short(name, 26))
                            .size(style::type_size(style::Type::Small))
                            .wrapping(Wrapping::None),
                    )
                    .width(136)
                    .padding([5, 7])
                    .clip(true)
                    .style(|t| surface(t, FIELD, 2)),
                )
            });
        let mut body = column![header].spacing(1);
        for (i, cells) in output.rows.iter().enumerate() {
            let line = cells
                .iter()
                .take(columns)
                .fold(row![].spacing(1), |line, value| {
                    line.push(
                        container(
                            raw_text(short(value, 120))
                                .size(style::type_size(style::Type::Small))
                                .wrapping(Wrapping::None),
                        )
                        .width(136)
                        .padding([4, 7])
                        .clip(true)
                        .style(move |t| surface(t, if i % 2 == 0 { PANEL } else { FIELD }, 2)),
                    )
                });
            body = body.push(line);
        }
        let narrow_bar = || scrollable::Scrollbar::new().width(5).scroller_width(5);
        area = area.push(
            scrollable(body)
                .direction(scrollable::Direction::Both {
                    vertical: narrow_bar(),
                    horizontal: narrow_bar(),
                })
                .width(Fill)
                .height(Fill),
        );
    }
    area.height(Fill).into()
}

fn schema(ws: &Workspace) -> View<'_> {
    let connected = ws.session.is_some();
    let mut area = column![
        row![
            caption(if connected {
                "结构按需读取，只读展示数据库、表/视图和列。"
            } else {
                "连接数据库后可查看数据库、表/视图和列。"
            })
            .size(style::type_size(style::Type::Small))
            .width(Fill),
            action(
                "刷新结构",
                Message::LoadSchema,
                connected && ws.busy.is_none(),
                false
            ),
        ]
        .spacing(6)
        .align_y(Center)
    ]
    .spacing(5);
    if !connected {
        return area.into();
    }
    let Some(schema) = &ws.schema else {
        area = area.push(caption(ws.busy.unwrap_or("尚未读取结构。")));
        return area.into();
    };
    if schema.truncated {
        area = area.push(caption("结构条目超过单次上限，仅显示前 2000 列。"));
    }
    if schema.namespaces.is_empty() {
        area = area.push(caption("当前没有可浏览的表或视图。"));
        return area.into();
    }
    let mut listing = column![].spacing(6);
    for namespace in &schema.namespaces {
        listing = listing.push(
            raw_heading(short(&namespace.name, 50)).size(style::type_size(style::Type::Body)),
        );
        if namespace.tables.is_empty() {
            listing = listing.push(caption("（无表）"));
        }
        for table in &namespace.tables {
            listing = listing.push(
                column![
                    raw_text(short(&table.name, 60))
                        .size(style::type_size(style::Type::Body))
                        .wrapping(Wrapping::None),
                    if table.columns.is_empty() {
                        caption("（无列）")
                    } else {
                        raw_caption(table.columns.join(", "))
                    }
                    .size(style::type_size(style::Type::Small)),
                ]
                .spacing(2),
            );
        }
    }
    area = area.push(scrollable(listing).height(Fill));
    area.height(Fill).into()
}

fn profile_row<'a>(ws: &'a Workspace, profile: &'a Profile, compact: bool) -> View<'a> {
    use style::panel as layout;
    let chosen = ws.selected.as_deref() == Some(&profile.id);
    let state = if chosen && ws.session.is_some() {
        SUCCESS
    } else if chosen {
        style::ACCENT
    } else {
        MUTED
    };
    let name = if chosen {
        raw_heading(short(&profile.name, 15))
    } else {
        raw_text(short(&profile.name, 15))
    }
    .width(Fill)
    .wrapping(Wrapping::WordOrGlyph);
    layout::navigation_item(
        row![
            container(icon(Icon::Database, state, layout::NAV_ICON_SIZE))
                .width(layout::NAV_ICON_SIZE)
                .height(layout::NAV_ICON_SIZE)
                .center_x(layout::NAV_ICON_SIZE)
                .center_y(layout::NAV_ICON_SIZE),
            name,
            caption(profile.kind.to_string()).size(style::type_size(style::Type::Small))
        ]
        .spacing(layout::navigation_row_spacing(compact))
        .align_y(Center),
        compact,
        chosen,
        ws.busy.is_none().then(|| Message::Pick(profile.id.clone())),
    )
}

fn field<'a>(label: &'static str, value: &str, kind: Field) -> View<'a> {
    column![
        caption(label).size(style::type_size(style::Type::Small)),
        ui_input(label, value)
            .padding([6, 8])
            .style(style::input)
            .on_input(move |v| Message::EditField(kind, v))
    ]
    .spacing(3)
    .width(Fill)
    .into()
}

fn empty_connection_panel(enabled: bool) -> View<'static> {
    container(
        column![
            icon(Icon::Database, style::ACCENT, 56),
            heading("还没有数据库连接")
                .size(style::type_size(style::Type::Section))
                .align_x(Center),
            caption("连接 PostgreSQL、MySQL 或 SQLite")
                .align_x(Center)
                .wrapping(Wrapping::WordOrGlyph),
            new_connection(enabled, true),
        ]
        .align_x(Center)
        .spacing(18),
    )
    .center_x(Fill)
    .center_y(Fill)
    .padding(8)
    .into()
}

fn connection_button_style(
    theme: &iced::Theme,
    status: iced::widget::button::Status,
    main: bool,
) -> iced::widget::button::Style {
    use iced::widget::button::Status;
    if main {
        let mut look = primary(theme, status);
        look.border.radius = 22.0.into();
        return look;
    }
    let mut look = secondary(theme, status);
    if status != Status::Disabled {
        if status == Status::Active {
            look.background = None;
        }
        look.text_color = style::ACCENT.resolve(theme);
        look.border.color = style::ACCENT.resolve(theme);
        look.border.width = 1.0;
    }
    look
}

fn new_connection(enabled: bool, main: bool) -> View<'static> {
    let font_size = style::type_size(style::Type::Body);
    let line_box = (font_size * crate::config::typography().line_height)
        .ceil()
        .max(if main { 20.0 } else { 16.0 });
    let glyph_color = if !enabled {
        MUTED
    } else if main {
        style::ON_PRIMARY.into()
    } else {
        style::ACCENT
    };
    let content = row![
        icon(Icon::Plus, glyph_color, if main { 16 } else { 12 }),
        ui_text("新建连接")
            .font(iced::Font {
                weight: iced::font::Weight::Semibold,
                ..crate::config::typography().font()
            })
            .size(font_size)
            .height(line_box)
            .align_y(Center),
    ]
    .spacing(4)
    .align_y(Center);
    let content: Element<'_, Message> = if main {
        container(content).center_x(Fill).into()
    } else {
        content.into()
    };
    let control = button(content)
        .style(move |theme, status| connection_button_style(theme, status, main))
        .on_press_maybe(enabled.then_some(Message::New));
    if main {
        control.width(132).padding([12, 12]).into()
    } else {
        control.compact().padding([4, 8]).into()
    }
}

#[cfg(test)]
#[test]
fn empty_connection_panel_centers_and_primary_button_has_contrast() {
    use iced::{
        Font, Pixels, Renderer, Size,
        advanced::{layout::Limits, renderer::Headless, widget::Tree},
        widget::button::Status,
    };

    let renderer = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(Renderer::new(
            Font::DEFAULT,
            Pixels(13.0),
            Some("tiny-skia"),
        ))
        .unwrap();
    let mut view = empty_connection_panel(true);
    let mut tree = Tree::new(view.as_widget());
    let size = Size::new(600.0, 400.0);
    let layout = view
        .as_widget_mut()
        .layout(&mut tree, &renderer, &Limits::new(size, size));
    let block = layout.children()[0].bounds();
    assert!((block.center_y() - 200.0).abs() < 1.0);
    assert!((block.center_x() - 300.0).abs() < 1.0);
    for theme in [iced::Theme::Light, iced::Theme::Dark] {
        let main = connection_button_style(&theme, Status::Active, true);
        assert_eq!(main.text_color, style::ON_PRIMARY);
        let secondary = connection_button_style(&theme, Status::Active, false);
        assert!(secondary.background.is_none());
        assert_eq!(secondary.border.width, 1.0);
        assert_eq!(secondary.text_color, style::ACCENT.resolve(&theme));
    }
}

fn action(label: &str, msg: Message, enabled: bool, blue: bool) -> View<'_> {
    button(ui_text(label).size(style::type_size(style::Type::Body)))
        .padding([5, 8])
        .style(if blue { primary } else { secondary })
        .on_press_maybe(enabled.then_some(msg))
        .into()
}

fn short(value: &str, limit: usize) -> String {
    let mut chars = value.chars();
    let mut out = chars.by_ref().take(limit).collect::<String>();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}
