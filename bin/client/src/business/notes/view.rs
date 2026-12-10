use super::{Draft, Filter, Message, Note, Notes, SEARCH_ID, TITLE_ID};
use crate::style::{
    self, ACCENT, BORDER, FIELD, GOLD, Icon, MUTED, RED, TEXT, caption, heading, icon, primary,
    quiet, secondary, ui_input, ui_text,
};
use iced::{
    Border, Color, Element, Fill, Length, Padding, Theme, color,
    widget::{
        Space, button, column, container, row, rule, scrollable, sensor, svg, text::Wrapping,
        text_editor, text_input, tooltip,
    },
};

const HELP: &str = "记录服务器配置、部署步骤和服务备注。请勿在笔记中填写密码或密钥。";

pub(super) fn render(notes: &Notes) -> Element<'_, Message> {
    let visible = notes.visible();
    let (nav_width, list_width) = widths(notes.width);
    let body = row![
        container(nav(notes)).width(nav_width).height(Fill),
        divider(),
        container(list(notes, &visible, list_width))
            .width(list_width)
            .height(Fill),
        divider(),
        container(detail(notes)).width(Fill).height(Fill),
    ]
    .width(Fill)
    .height(Fill);

    sensor(container(body).style(|theme| {
        container::Style::default().background(tone(theme, color!(0x171719), color!(0xfafafb)))
    }))
    .key("notes")
    .anticipate(2)
    .on_show(|size| Message::Resize(size.width))
    .on_resize(|size| Message::Resize(size.width))
    .into()
}

fn widths(width: f32) -> (f32, f32) {
    if width >= 1050.0 {
        (216.0, 300.0)
    } else if width >= 760.0 {
        (158.0, 250.0)
    } else {
        (108.0, 184.0)
    }
}

fn tone(theme: &Theme, dark: Color, light: Color) -> Color {
    if style::is_light(theme) { light } else { dark }
}

fn divider() -> Element<'static, Message> {
    rule::vertical(1)
        .style(|theme| rule::Style {
            color: tone(theme, color!(0x252527), color!(0xe0e2e7)),
            radius: 0.0.into(),
            fill_mode: rule::FillMode::Full,
            snap: true,
        })
        .into()
}

fn nav(notes: &Notes) -> Element<'_, Message> {
    let mut entries = column![container(caption("笔记").size(11)).padding([2, 8])]
        .spacing(2)
        .width(Fill);
    for filter in Filter::ALL {
        let symbol = match filter {
            Filter::All => icon(Icon::Notebook, TEXT, 13),
            Filter::Pinned => pin_icon(false, 13),
            Filter::Standalone => icon(Icon::Pencil, TEXT, 13),
        };
        entries = entries.push(
            button(
                row![
                    symbol,
                    heading(filter.label()).size(12).wrapping(Wrapping::None),
                    Space::new().width(Fill),
                    heading(
                        notes
                            .notes
                            .iter()
                            .filter(|note| filter.allows(note))
                            .count()
                            .to_string()
                    )
                    .size(12),
                ]
                .spacing(7)
                .align_y(iced::Center),
            )
            .width(Fill)
            .padding([6, 8])
            .on_press(Message::Filter(filter))
            .style(move |theme, status| row_style(theme, status, notes.filter == filter, false)),
        );
    }
    container(entries).padding([6, 7]).into()
}

fn pin_icon<'a>(active: bool, size: u32) -> Element<'a, Message> {
    let handle = svg::Handle::from_memory(br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round"><path d="M8 3h8l-1 7 4 4v2H5v-2l4-4-1-7Zm4 13v5"/></svg>"#.as_slice());
    svg(handle)
        .width(size)
        .height(size)
        .style(move |theme, _| svg::Style {
            color: Some(if active {
                GOLD.resolve(theme)
            } else {
                TEXT.resolve(theme)
            }),
        })
        .into()
}

fn row_style(theme: &Theme, status: button::Status, active: bool, blue: bool) -> button::Style {
    let mut value = quiet(theme, status);
    if active {
        let fill = if blue {
            tone(theme, color!(0x142437), color!(0xe0ebfa))
        } else {
            tone(theme, color!(0x333336), color!(0xe7e8ec))
        };
        value = value.with_background(fill);
    }
    value.text_color = TEXT.resolve(theme);
    value
}

fn list<'a>(notes: &'a Notes, visible: &[&'a Note], width: f32) -> Element<'a, Message> {
    let compact = width < 220.0;
    let count = caption(format!("{} 篇", visible.len())).size(11);
    let title = column![
        heading(notes.filter.label()).size(if compact { 16 } else { 20 }),
        count
    ]
    .spacing(4)
    .width(Fill);
    let mut header = column![
        row![
            title,
            round_icon(Icon::More, "笔记列表选项", Message::ToggleMenu),
            button(
                row![
                    icon(Icon::Plus, style::ON_PRIMARY, 13),
                    ui_text("新建").size(11)
                ]
                .spacing(3)
                .align_y(iced::Center)
            )
            .padding([6, if compact { 5 } else { 9 }])
            .on_press(Message::New)
            .style(blue_button),
        ]
        .spacing(3)
        .align_y(iced::Center)
    ]
    .spacing(10);
    if notes.show_menu {
        header = header.push(
            button(
                ui_text(if notes.sort_by_title {
                    "切换为按创建时间排序"
                } else {
                    "切换为按标题排序"
                })
                .size(11),
            )
            .width(Fill)
            .padding([6, 8])
            .style(secondary)
            .on_press(Message::ToggleSort),
        );
    }
    let search = ui_input(
        if compact {
            "搜索笔记"
        } else {
            "搜索标题、正文、标签或主机名"
        },
        &notes.query,
    )
    .id(SEARCH_ID)
    .on_input(Message::Search)
    .padding([5, 3])
    .size(12)
    .width(Fill)
    .style(|theme, status| {
        let mut appearance = style::input(theme, status);
        appearance.background = Color::TRANSPARENT.into();
        if !matches!(status, text_input::Status::Focused { .. }) {
            appearance.border.width = 0.0;
        }
        appearance
    });
    let mut search_row = row![icon(Icon::Search, MUTED, 13), search]
        .spacing(4)
        .align_y(iced::Center);
    if !notes.query.is_empty() {
        search_row = search_row.push(round_icon(
            Icon::Close,
            "清空搜索",
            Message::Search(String::new()),
        ));
    }
    header = header.push(
        container(search_row)
            .padding(Padding::ZERO.left(8).right(3))
            .width(Fill)
            .style(|theme| {
                style::surface(theme, tone(theme, color!(0x2c2c2f), color!(0xeceef2)), 7)
            }),
    );

    let mut entries = column![].spacing(2).width(Fill);
    if visible.is_empty() {
        let filtering = !notes.query.trim().is_empty()
            || notes.filter != Filter::All && !notes.notes.is_empty();
        let mut empty = column![
            heading(if filtering {
                "没有匹配的笔记"
            } else {
                "还没有笔记"
            })
            .size(14),
            caption(if filtering {
                "试试其他关键词或切换分类。"
            } else {
                HELP
            })
            .size(12),
        ]
        .spacing(10);
        if !filtering {
            empty = empty.push(control("新建笔记", Message::New));
        }
        entries = entries.push(container(empty).padding(Padding::ZERO.top(24).left(8).right(8)));
    }
    for note in visible {
        let title = row![
            heading(shorten(&note.title, if compact { 11 } else { 17 }))
                .size(13)
                .width(Fill),
            if note.pinned {
                pin_icon(true, 13)
            } else {
                Space::new().into()
            },
        ]
        .spacing(4)
        .align_y(iced::Center);
        let summary = note
            .body
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("暂无正文");
        let descriptor = metadata(note);
        let selected = Some(note.id) == notes.selected;
        entries = entries.push(
            button(
                column![
                    title,
                    caption(shorten(summary, if compact { 11 } else { 17 })).size(11),
                    caption(shorten(&descriptor, if compact { 11 } else { 17 })).size(10),
                ]
                .spacing(2),
            )
            .width(Fill)
            .padding([7, 9])
            .on_press(Message::Select(note.id))
            .style(move |theme, status| row_style(theme, status, selected, true)),
        );
    }
    container(column![header, scrollable(entries).height(Fill)].spacing(11))
        .padding([10, if compact { 7 } else { 12 }])
        .width(Fill)
        .height(Fill)
        .into()
}

fn metadata(note: &Note) -> String {
    match (note.host.is_empty(), note.tags.is_empty()) {
        (true, true) => "独立笔记".into(),
        (true, false) => note.tags.clone(),
        (false, true) => note.host.clone(),
        (false, false) => format!("{} · {}", note.host, note.tags),
    }
}

fn shorten(input: &str, limit: usize) -> String {
    let mut chars = input.chars();
    let mut output: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        output.push('…');
    }
    output
}

fn detail(notes: &Notes) -> Element<'_, Message> {
    if let Some(draft) = &notes.draft {
        return editor(draft);
    }
    let Some(note) = notes.current() else {
        let empty = column![
            icon(Icon::Pencil, MUTED, 37),
            heading(if notes.notes.is_empty() {
                "还没有笔记"
            } else {
                "没有匹配的笔记"
            })
            .size(14),
            container(
                caption(if notes.notes.is_empty() {
                    HELP
                } else {
                    "试试其他关键词或切换分类。"
                })
                .size(12)
                .align_x(iced::Center)
            )
            .max_width(555),
        ]
        .spacing(10)
        .align_x(iced::Center);
        return container(empty)
            .center_x(Fill)
            .padding(Padding::ZERO.top(72).left(18).right(18))
            .into();
    };
    let buttons = row![
        tooltip(
            button(pin_icon(note.pinned, 15))
                .padding(5)
                .style(quiet)
                .on_press(Message::Pin),
            caption(if note.pinned {
                "取消置顶"
            } else {
                "置顶"
            }),
            tooltip::Position::Bottom
        ),
        round_icon(Icon::Pencil, "编辑笔记", Message::Edit),
        round_icon(Icon::Trash, "删除笔记", Message::Delete),
    ]
    .spacing(2)
    .align_y(iced::Center);
    let mut body = column![
        row![heading(&note.title).size(20).width(Fill), buttons].spacing(4),
        caption(metadata(note)).size(12),
    ]
    .spacing(12);
    if notes.confirm_delete {
        body = body.push(
            container(
                column![
                    heading("删除这篇笔记？").size(13),
                    row![
                        control("取消", Message::Cancel),
                        control("确认删除", Message::ConfirmDelete)
                    ]
                    .spacing(6),
                ]
                .spacing(8),
            )
            .padding(10)
            .style(|theme| style::surface(theme, FIELD, 6)),
        );
    }
    body = body.push(
        container(
            ui_text(if note.body.is_empty() {
                "暂无正文"
            } else {
                &note.body
            })
            .wrapping(Wrapping::WordOrGlyph),
        )
        .padding(10)
        .width(Fill)
        .style(|theme| style::card(theme, style::LARGE_PANEL, 8)),
    );
    scrollable(container(body).padding([14, 20]).width(Fill))
        .height(Fill)
        .into()
}

fn editor(draft: &Draft) -> Element<'_, Message> {
    let mut body = column![
        row![
            heading(if draft.id.is_some() {
                "编辑笔记"
            } else {
                "新建笔记"
            })
            .size(20)
            .width(Fill),
            round_icon(Icon::Close, "取消", Message::Cancel),
        ]
        .align_y(iced::Center),
        caption("原型中的笔记仅保存在本次应用会话。").size(11),
        ui_input("标题（必填）", &draft.title)
            .id(TITLE_ID)
            .padding(7)
            .on_input(Message::Title)
            .style(style::input),
        ui_input("标签（可选，用逗号分隔）", &draft.tags)
            .padding(7)
            .on_input(Message::Tags)
            .style(style::input),
        ui_input("主机名称备注（可选，不连接主机）", &draft.host)
            .padding(7)
            .on_input(Message::Host)
            .style(style::input),
        text_editor(&draft.body)
            .placeholder("输入笔记正文")
            .on_action(Message::Body)
            .height(Length::Fixed(154.0))
            .line_height(style::line_height())
            .padding(8)
            .style(|theme, status| {
                let mut value = text_editor::default(theme, status);
                value.background = style::LARGE_PANEL.resolve(theme).into();
                value.border = Border {
                    color: if matches!(status, text_editor::Status::Focused { .. }) {
                        ACCENT.resolve(theme)
                    } else {
                        BORDER.resolve(theme)
                    },
                    width: 1.0,
                    radius: 7.0.into(),
                };
                value.value = TEXT.resolve(theme);
                value.placeholder = MUTED.resolve(theme);
                value
            }),
        caption("不要填写密码、令牌或密钥。").size(11),
    ]
    .spacing(9)
    .width(Fill);
    if draft.error {
        body = body.push(ui_text("请填写笔记标题。").style(RED.text_style()).size(12));
    }
    body = body.push(
        row![
            control("取消", Message::Cancel),
            button(ui_text("保存笔记").size(12))
                .padding([6, 10])
                .style(blue_button)
                .on_press(Message::Save),
        ]
        .spacing(7),
    );
    scrollable(container(body).padding([14, 20]).width(Fill))
        .height(Fill)
        .into()
}

fn round_icon<'a>(symbol: Icon, label: &'static str, message: Message) -> Element<'a, Message> {
    tooltip(
        button(icon(symbol, MUTED, 14))
            .padding(5)
            .style(quiet)
            .on_press(message),
        caption(label).size(11),
        tooltip::Position::Bottom,
    )
    .into()
}

fn control<'a>(label: &'static str, message: Message) -> Element<'a, Message> {
    button(heading(label).size(12))
        .padding([6, 10])
        .style(|theme, status| {
            let mut styles = secondary(theme, status);
            styles.border.width = 1.0;
            styles.border.color = BORDER.resolve(theme);
            styles
        })
        .on_press(message)
        .into()
}

fn blue_button(theme: &Theme, status: button::Status) -> button::Style {
    let value = primary(theme, status);
    let color = if matches!(status, button::Status::Pressed | button::Status::Hovered) {
        color!(0x0065c8)
    } else {
        color!(0x0075de)
    };
    value.with_background(color)
}

#[cfg(test)]
mod tests {
    use super::widths;
    #[test]
    fn compact_columns_leave_room_for_details() {
        for width in [500.0, 650.0, 770.0, 1050.0, 1350.0] {
            let (nav, list) = widths(width);
            assert!(width - nav - list - 2.0 >= 200.0);
        }
    }
}
