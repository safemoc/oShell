use super::{Draft, Filter, Message, Note, Notes, SEARCH_ID, TITLE_ID};
use crate::style::control::button;
use crate::style::{
    self, BORDER, FIELD, GOLD, Icon, MUTED, RED, TEXT, caption, heading, icon, quiet, raw_caption,
    raw_heading, raw_text, secondary, ui_input, ui_text,
};
use iced::{
    Color, Element, Fill, Length, Padding, Theme, color,
    widget::{
        Space, button as native_button, column, container, row, scrollable, sensor, svg,
        text::Wrapping, tooltip,
    },
};

pub(super) fn render(notes: &Notes) -> Element<'_, Message> {
    let visible = notes.visible();
    let (nav_width, list_width) = style::panel::library_widths(notes.width);
    let details = if let Some(message) = notes.storage_message {
        column![container(caption(message)).padding([6, 12]), detail(notes)]
    } else {
        column![detail(notes)]
    };
    let page = style::panel::workspace(row![
        nav(notes, nav_width),
        style::panel::pane(
            container(list(notes, &visible, list_width))
                .width(list_width)
                .height(Fill)
        ),
        style::panel::pane(container(details).width(Fill).height(Fill)),
    ]);

    sensor(page)
        .key("notes")
        .anticipate(2)
        .on_show(|size| Message::Resize(size.width))
        .on_resize(|size| Message::Resize(size.width))
        .into()
}

pub(super) fn terminal(notes: &Notes, theme: Theme) -> Element<'_, Message> {
    use iced::widget::{markdown, responsive};
    style::panel::pane(
        container(responsive(move |size| {
            let search = ui_input("搜索笔记", &notes.query)
                .id(SEARCH_ID)
                .on_input(Message::Search)
                .padding([5, 3])
                .size(style::type_size(style::Type::Body))
                .width(Fill)
                .style(style::inline_input);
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
            let search = container(search_row)
                .padding(Padding::ZERO.left(8).right(3))
                .width(Fill)
                .style(|theme| {
                    style::surface(theme, tone(theme, color!(0x2c2c2f), color!(0xeceef2)), 7)
                });

            let visible = notes.visible();
            let mut entries = column![].spacing(2).width(Fill);
            for note in &visible {
                let selected = Some(note.id) == notes.selected;
                entries = entries.push(
                    button(
                        row![
                            icon(
                                Icon::Notebook,
                                if selected { style::ACCENT } else { MUTED },
                                15
                            ),
                            raw_text(note.title.clone())
                                .width(Fill)
                                .wrapping(Wrapping::WordOrGlyph),
                            if note.pinned {
                                pin_icon(true, 13)
                            } else {
                                Space::new().into()
                            },
                        ]
                        .spacing(7)
                        .align_y(iced::Center),
                    )
                    .padding([7, 8])
                    .width(Fill)
                    .style(move |theme, status| row_style(theme, status, selected, true))
                    .on_press(Message::Select(note.id)),
                );
            }
            if visible.is_empty() {
                entries = entries.push(
                    container(caption(if notes.query.trim().is_empty() {
                        "还没有笔记"
                    } else {
                        "没有匹配的笔记"
                    }))
                    .padding(8),
                );
            }
            // Keep the list at 256 logical pixels unless the window is very short.
            let list_height = 256.0_f32.min((size.height - 104.0).max(48.0));
            let list = container(scrollable(entries).width(Fill).height(Fill))
                .padding(6)
                .width(Fill)
                .height(list_height)
                .style(|t| style::card(t, style::TERMINAL_MONITOR_PANEL, 9));

            let preview: Element<'_, Message> =
                if notes.current().is_some_and(|n| !n.body.trim().is_empty()) {
                    let mut md_style = markdown::Style::from(&theme);
                    md_style.font = crate::config::typography().font();
                    let settings = markdown::Settings::with_text_size(
                        style::type_size(style::Type::Body),
                        md_style,
                    );
                    markdown::view(notes.markdown_items(), settings).map(|_| Message::MarkdownLink)
                } else {
                    caption(if notes.current().is_some() {
                        "暂无正文"
                    } else {
                        "请选择笔记"
                    })
                    .into()
                };
            column![
                search,
                list,
                scrollable(container(preview).padding(8).width(Fill))
                    .width(Fill)
                    .height(Fill),
            ]
            .spacing(8)
            .width(Fill)
            .height(Fill)
            .into()
        }))
        .padding(6)
        .width(Fill)
        .height(Fill),
    )
}

fn tone(theme: &Theme, dark: Color, light: Color) -> Color {
    if style::is_light(theme) { light } else { dark }
}

fn nav(notes: &Notes, width: f32) -> Element<'_, Message> {
    use style::panel as layout;
    let compact = layout::navigation_compact(width);
    let mut entries = column![layout::navigation_header(
        style::section_heading("笔记"),
        compact
    )]
    .spacing(layout::NAV_ITEM_GAP)
    .width(Fill);
    for filter in Filter::ALL {
        if notes.scope.is_some() && filter == Filter::Standalone {
            continue;
        }
        let active = notes.filter == filter;
        let tint = if active { style::ACCENT } else { MUTED };
        let symbol = match filter {
            Filter::All => icon(Icon::Notebook, tint, layout::NAV_ICON_SIZE),
            Filter::Pinned => pin_icon(active, layout::NAV_ICON_SIZE),
            Filter::Standalone => icon(Icon::Pencil, tint, layout::NAV_ICON_SIZE),
        };
        let label = if notes.scope.is_some() && filter == Filter::All {
            "主机笔记"
        } else {
            filter.label()
        };
        let count = notes.scoped().filter(|note| filter.allows(note)).count();
        let label = if active {
            heading(label)
        } else {
            ui_text(label)
        }
        .width(Fill)
        .wrapping(Wrapping::WordOrGlyph);
        entries = entries.push(layout::navigation_item(
            row![
                container(symbol)
                    .width(layout::NAV_ICON_SIZE)
                    .height(layout::NAV_ICON_SIZE)
                    .center_x(layout::NAV_ICON_SIZE)
                    .center_y(layout::NAV_ICON_SIZE),
                label,
                layout::navigation_badge(count, active)
            ]
            .spacing(layout::navigation_row_spacing(compact))
            .align_y(iced::Center),
            compact,
            active,
            Some(Message::Filter(filter)),
        ));
    }
    let scroll = scrollable(entries).height(Fill);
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
    layout::navigation_pane(scroll, width)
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

fn row_style(
    theme: &Theme,
    status: native_button::Status,
    active: bool,
    blue: bool,
) -> native_button::Style {
    let mut value = quiet(theme, status);
    if active {
        let fill = if blue {
            style::ACCENT_SURFACE.resolve(theme)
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
    let count = caption(format!("{} 篇", visible.len())).size(style::type_size(style::Type::Small));
    let title = column![
        heading(if notes.scope.as_deref() == Some(super::LOCAL_HOST) {
            "本机笔记"
        } else if notes.scope.is_some() && notes.filter == Filter::All {
            "主机笔记"
        } else {
            notes.filter.label()
        })
        .size(style::type_size(if compact {
            style::Type::Section
        } else {
            style::Type::Title
        })),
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
                    heading("新建")
                        .size(style::type_size(style::Type::Body))
                        .style(|_| iced::widget::text::Style {
                            color: Some(style::ON_PRIMARY)
                        })
                ]
                .spacing(4)
                .align_y(iced::Center)
            )
            .compact()
            .padding([4, 8])
            .style(style::primary)
            .on_press(Message::New),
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
                .size(style::type_size(style::Type::Small)),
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
    .size(style::type_size(style::Type::Body))
    .width(Fill)
    .style(style::inline_input);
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
            || notes.filter != Filter::All && notes.scoped().next().is_some();
        let mut empty = column![
            heading(if filtering {
                "没有匹配的笔记"
            } else {
                "还没有笔记"
            })
            .size(style::type_size(style::Type::Body))
            .align_x(iced::Center),
        ]
        .align_x(iced::Center)
        .spacing(14);
        if !filtering {
            empty = empty.push(control("新建笔记", Message::New));
        }
        return container(
            column![
                header,
                container(empty)
                    .center_x(Fill)
                    .center_y(Fill)
                    .padding([12, 12])
            ]
            .spacing(11),
        )
        .padding([10, if compact { 7 } else { 12 }])
        .width(Fill)
        .height(Fill)
        .into();
    }
    for note in visible {
        let title = row![
            raw_heading(shorten(&note.title, if compact { 11 } else { 17 }))
                .size(style::type_size(style::Type::Body))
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
                    raw_caption(shorten(summary, if compact { 11 } else { 17 }))
                        .size(style::type_size(style::Type::Small)),
                    raw_caption(shorten(&descriptor, if compact { 11 } else { 17 }))
                        .size(style::type_size(style::Type::Small)),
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
        (true, true) => crate::i18n::localize("独立笔记"),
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
        return editor(notes, draft);
    }
    let Some(note) = notes.current() else {
        let empty = column![
            note_pencil(36),
            caption("笔记内容将在这里显示")
                .size(style::type_size(style::Type::Body))
                .align_x(iced::Center),
        ]
        .spacing(16)
        .align_x(iced::Center);
        return container(empty)
            .center_x(Fill)
            .center_y(Fill)
            .padding([18, 18])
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
        row![
            raw_heading(&note.title)
                .size(style::type_size(style::Type::Title))
                .width(Fill),
            buttons
        ]
        .spacing(4),
        raw_caption(metadata(note)).size(style::type_size(style::Type::Body)),
    ]
    .spacing(12);
    if notes.confirm_delete {
        body = body.push(
            container(
                column![
                    heading("删除这篇笔记？").size(style::type_size(style::Type::Body)),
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
    body = body.push(style::panel::card(
        container(
            if note.body.is_empty() {
                caption("暂无正文")
            } else {
                raw_text(&note.body)
            }
            .wrapping(Wrapping::WordOrGlyph),
        )
        .padding(style::SPACE_MD)
        .width(Fill),
        FIELD,
        12.0,
    ));
    scrollable(
        container(body)
            .padding([style::SPACE_LG, style::SPACE_XL])
            .width(Fill),
    )
    .height(Fill)
    .into()
}

fn editor<'a>(notes: &'a Notes, draft: &'a Draft) -> Element<'a, Message> {
    let (choices, host) = notes.picker(draft);
    let mut body = column![
        row![
            heading(if draft.id.is_some() {
                "编辑笔记"
            } else {
                "新建笔记"
            })
            .size(style::type_size(style::Type::Title))
            .width(Fill),
            round_icon(Icon::Close, "取消", Message::Cancel),
        ]
        .align_y(iced::Center),
        caption(
            notes
                .storage_message
                .unwrap_or("笔记保存在本机。关联主机不会发起连接。")
        )
        .size(style::type_size(style::Type::Small)),
        ui_input("标题（必填）", &draft.title)
            .id(TITLE_ID)
            .padding(7)
            .on_input(Message::Title)
            .style(style::input),
        ui_input("标签（可选，用逗号分隔）", &draft.tags)
            .padding(7)
            .on_input(Message::Tags)
            .style(style::input),
        iced::widget::pick_list(choices, Some(host), Message::Host)
            .width(Fill)
            .padding(7),
        style::ui_editor(&draft.body)
            .placeholder(crate::i18n::localize("输入笔记正文"))
            .on_action(Message::Body)
            .height(Length::Fixed(154.0)),
        caption("不要填写密码、令牌或密钥。").size(style::type_size(style::Type::Small)),
    ]
    .spacing(9)
    .width(Fill);
    if draft.error {
        body = body.push(
            ui_text("请填写笔记标题。")
                .style(RED.text_style())
                .size(style::type_size(style::Type::Body)),
        );
    }
    body = body.push(
        row![
            control("取消", Message::Cancel),
            button(ui_text("保存笔记").size(style::type_size(style::Type::Body)))
                .padding([6, 10])
                .style(style::primary)
                .on_press(Message::Save),
        ]
        .spacing(7),
    );
    scrollable(
        container(body)
            .padding([style::SPACE_LG, style::SPACE_XL])
            .width(Fill),
    )
    .height(Fill)
    .into()
}

fn note_pencil<'a>(size: u32) -> Element<'a, Message> {
    // A simple, rounded vector outline, rasterized with geometric precision.
    let markup = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" shape-rendering="geometricPrecision"><path d="M4 20l4.5-1 12-12a2.12 2.12 0 0 0-3-3l-12 12L4 20zM15.5 6 18.5 9" stroke="white" fill="none" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"/></svg>"#;
    svg(svg::Handle::from_memory(markup.as_bytes().to_vec()))
        .width(size)
        .height(size)
        .style(|theme, _| svg::Style {
            color: Some(MUTED.resolve(theme)),
        })
        .into()
}

fn round_icon<'a>(symbol: Icon, label: &'static str, message: Message) -> Element<'a, Message> {
    tooltip(
        button(if matches!(symbol, Icon::Pencil) {
            note_pencil(14)
        } else {
            icon(symbol, MUTED, 14)
        })
        .compact()
        .padding(5)
        .style(quiet)
        .on_press(message),
        caption(label).size(style::type_size(style::Type::Small)),
        tooltip::Position::Bottom,
    )
    .into()
}

fn control<'a>(label: &'static str, message: Message) -> Element<'a, Message> {
    button(heading(label).size(style::type_size(style::Type::Body)))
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

#[cfg(test)]
mod tests {
    use crate::style::panel::{PAGE_GAP, library_widths, page_padding};
    #[test]
    fn compact_columns_leave_room_for_details() {
        for width in [560.0, 650.0, 770.0, 1050.0, 1350.0] {
            let (nav, list) = library_widths(width);
            let column_space = width - page_padding().x() - 2.0 * PAGE_GAP as f32;
            assert!(column_space - nav - list >= 192.0);
            assert!(nav <= list);
        }
    }
}
