use super::{Edit, Field, Kind, Message, Profile, QueryResult, Workspace, age};
use crate::style::control::button;
use crate::style::{
    self, ACCENT, FIELD, Icon, MUTED, PANEL, RED, SUCCESS, caption, heading, icon, primary, quiet,
    secondary, selected, surface, ui_input, ui_text,
};
use iced::{
    Center, Element, Fill, Length,
    widget::{
        Space, checkbox, column, container, pick_list, row, rule, scrollable, text::Wrapping,
    },
};

type View<'a> = Element<'a, Message>;

pub(super) fn render(ws: &Workspace) -> View<'_> {
    let mut hosts = column![
        row![
            heading("连接")
                .size(style::type_size(style::Type::Section))
                .width(Fill),
            button(icon(Icon::Plus, ACCENT, 15))
                .compact()
                .padding(5)
                .style(quiet)
                .on_press_maybe(ws.busy.is_none().then_some(Message::New)),
        ]
        .align_y(Center)
    ]
    .spacing(6);
    if ws.profiles.is_empty() {
        hosts = hosts.push(caption("还没有数据库连接").size(style::type_size(style::Type::Body)));
    }
    for profile in &ws.profiles {
        let chosen = ws.selected.as_deref() == Some(&profile.id);
        let state = if chosen && ws.session.is_some() {
            SUCCESS
        } else {
            MUTED
        };
        hosts = hosts.push(
            button(
                row![
                    style::leading_icon(Icon::Database, state),
                    column![
                        heading(short(&profile.name, 15)).size(style::type_size(style::Type::Body)),
                        caption(profile.kind.to_string())
                            .size(style::type_size(style::Type::Small)),
                    ]
                    .spacing(3),
                ]
                .spacing(u32::from(style::SPACE_SM))
                .align_y(iced::Top),
            )
            .width(Fill)
            .padding([7, 8])
            .style(if chosen { selected } else { quiet })
            .on_press_maybe(ws.busy.is_none().then(|| Message::Pick(profile.id.clone()))),
        );
    }
    let connections = style::panel::card(
        container(scrollable(hosts).height(Fill))
            .width(192)
            .padding(style::SPACE_MD)
            .height(Fill),
        PANEL,
        12.0,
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
        main = main.push(
            container(
                column![
                    icon(Icon::Database, MUTED, 37),
                    heading("还没有数据库连接").size(style::type_size(style::Type::Section)),
                    caption("新增一个 PostgreSQL、MySQL 或 SQLite 连接开始使用。"),
                    action("新建连接", Message::New, ws.busy.is_none(), true),
                ]
                .align_x(Center)
                .spacing(10),
            )
            .center_x(Fill)
            .padding([64, 12]),
        );
        if let Some(status) = &ws.status {
            main = main.push(caption(status));
        }
    }
    let main = container(main).padding([0, 10]).width(Fill).height(Fill);
    container(
        column![
            row![
                heading("SQL 管理")
                    .size(style::type_size(style::Type::Title))
                    .width(Fill),
                action("新建连接", Message::New, ws.busy.is_none(), true)
            ]
            .align_y(Center),
            row![connections, main].spacing(8).height(Fill)
        ]
        .spacing(10),
    )
    .padding(12)
    .width(Fill)
    .height(Fill)
    .into()
}

fn profile_form(edit: &Edit, enabled: bool) -> View<'_> {
    let p = &edit.profile;
    let mut form = column![
        heading("数据库连接").size(style::type_size(style::Type::Section)),
        field("名称", &p.name, Field::Name),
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
                    .label("回环测试允许关闭 TLS")
                    .on_toggle(Message::Loopback),
            );
    }
    form = form
        .push(
            checkbox(p.read_only)
                .label("只读连接（默认）")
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
                heading(&p.name).size(style::type_size(style::Type::Section)),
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
        Space::new().width(Fill),
    ]
    .spacing(6)
    .align_y(Center);
    column![
        switch,
        rule::horizontal(1),
        if ws.show_history {
            history(ws)
        } else {
            result(ws.result.as_ref())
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
            if item.ok { "成功" } else { "失败" },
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

fn result(output: Option<&QueryResult>) -> View<'_> {
    let Some(output) = output else {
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
            if output.truncated || columns < output.columns.len() {
                "（结果已截断）"
            } else {
                ""
            }
        )
    };
    let mut area =
        column![caption(caption_text).size(style::type_size(style::Type::Small))].spacing(5);
    if columns > 0 {
        let header = output
            .columns
            .iter()
            .take(columns)
            .fold(row![].spacing(1), |row, name| {
                row.push(
                    container(
                        heading(short(name, 26))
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
                            ui_text(short(value, 120))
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
