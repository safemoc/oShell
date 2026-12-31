use crate::style::control::button;
use iced::{
    Center, Element, Fill, color,
    widget::{Space, column, container, row, scrollable, sensor, text::Wrapping, tooltip},
};

use super::{CATEGORIES, Commands, Filter, Menu, Message, QUERY_ID, Snippet, variable_names};
use crate::style::{
    self, ACCENT, FIELD, GOLD, Icon, MUTED, UiColor, caption, heading, icon, quiet, raw_caption,
    raw_heading, raw_text, secondary, selected, surface, ui_input, ui_text,
};

const PREVIEW: UiColor = UiColor::new(color!(0x1e1e21), color!(0xf2f4f8));
const BLUE_BAR: UiColor = UiColor::new(color!(0x17263b), color!(0xe9f1ff));
const ACTIVE: UiColor = style::ACCENT_SURFACE;
const SIDEBAR_ICON_BLUE: UiColor = UiColor::new(color!(0x82b7ff), color!(0x285ca8));

pub(super) fn render(state: &Commands) -> Element<'_, Message> {
    let narrow = state.width < 870.0;
    let (sidebar_width, listing_width) = style::panel::library_widths(state.width);
    let page = style::panel::workspace(row![
        sidebar(state, sidebar_width),
        style::panel::pane(listing(state, listing_width < 270.0, listing_width)),
        style::panel::pane(detail(state, narrow)),
    ]);
    sensor(page)
        .key("command-library")
        .anticipate(2)
        .on_show(|size| Message::Resize(size.width))
        .on_resize(|size| Message::Resize(size.width))
        .into()
}

pub(super) fn picker(state: &Commands, width: f32) -> Element<'_, Message> {
    let compact = width < 300.0;
    let mut list = column![].spacing(3).width(Fill);
    let visible = state.visible();
    for snippet in &visible {
        list = list.push(snippet_card(state, snippet, false));
    }
    if visible.is_empty() {
        list = list.push(caption("没有匹配的命令"));
    }
    let heading: Element<'_, Message> = if compact {
        column![
            heading("命令库"),
            row![
                plain("收藏", Message::Filter(Filter::Favorites)),
                plain("最近使用", Message::Filter(Filter::Recent)),
                plain("全部命令", Message::Filter(Filter::Library)),
            ]
            .spacing(3)
            .wrap(),
        ]
        .spacing(5)
        .into()
    } else {
        row![
            heading("命令库").width(Fill),
            plain("收藏", Message::Filter(Filter::Favorites)),
            plain("最近使用", Message::Filter(Filter::Recent)),
            plain("全部命令", Message::Filter(Filter::Library))
        ]
        .align_y(Center)
        .spacing(3)
        .into()
    };
    let mut body = column![
        heading,
        field("搜索命令", &state.query, Message::Search),
        scrollable(list).height(Fill),
    ]
    .spacing(9)
    .width(Fill)
    .height(Fill);
    if let Some(s) = state.current() {
        let mut preview = column![raw_heading(&s.name)].spacing(7);
        for (i, (name, value)) in state.variables.iter().enumerate() {
            preview = preview.push(
                row![
                    raw_heading(name).width(88),
                    field(name, value, move |value| Message::Variable(i, value))
                ]
                .align_y(Center)
                .spacing(6),
            );
        }
        preview = preview.push(
            container(raw_text(state.preview(&s.command)).wrapping(Wrapping::WordOrGlyph))
                .padding(10)
                .width(Fill)
                .style(|t| surface(t, PREVIEW, 7)),
        );
        body = body.push(container(scrollable(preview).height(iced::Shrink)).max_height(224));
        if let Some(notice) = state.notice {
            body = body.push(caption(notice));
        }
        let actions = row![action("复制", Message::Copy, state.ready(), false)]
            .extend((!compact).then(|| Space::new().width(Fill).into()))
            .push(action(
                "粘贴到终端",
                Message::TerminalAction(false),
                state.ready(),
                false,
            ))
            .push(action(
                "直接执行",
                Message::TerminalAction(true),
                state.ready(),
                true,
            ))
            .spacing(6)
            .align_y(Center);
        let actions: Element<'_, Message> = if compact {
            actions.wrap().into()
        } else {
            actions.into()
        };
        body = body.push(actions);
    }
    style::panel::pane(container(body).padding(12))
}

fn sidebar(state: &Commands, width: f32) -> Element<'_, Message> {
    use style::panel as layout;
    let compact = layout::navigation_compact(width);
    let nav = |label: String, symbol, filter| {
        let count = state
            .snippets
            .iter()
            .filter(|s| state.scope(s, filter))
            .count();
        let shown = truncate(
            &label,
            if width < 192.0 {
                8
            } else if width < 224.0 {
                10
            } else {
                14
            },
        );
        let active = state.filter == filter;
        let content = row![
            icon(
                symbol,
                if active { ACCENT } else { SIDEBAR_ICON_BLUE },
                layout::NAV_ICON_SIZE
            ),
            raw_text(shown)
                .size(style::type_size(style::Type::Body))
                .width(Fill),
            layout::navigation_badge(count, active)
        ]
        .spacing(layout::navigation_row_spacing(compact))
        .align_y(Center);
        layout::navigation_item(content, compact, active, Some(Message::Filter(filter)))
    };
    let header =
        |name: &'static str| layout::navigation_header(style::section_heading(name), compact);
    let mut groups = column![layout::navigation_header(
        row![
            style::section_heading("分组").width(Fill),
            icon_button(Icon::Plus, "新建分组", Message::Group, MUTED),
        ]
        .align_y(Center),
        compact
    )]
    .spacing(layout::NAV_ITEM_GAP);
    for (index, name) in state.groups.iter().enumerate() {
        groups = groups.push(nav(name.clone(), Icon::Folder, Filter::Group(index)));
    }
    let mut categories = column![
        header("内置模板"),
        nav(
            crate::i18n::localize("全部模板"),
            Icon::Tools,
            Filter::Templates
        )
    ]
    .spacing(layout::NAV_ITEM_GAP);
    for (index, name) in CATEGORIES.iter().enumerate() {
        categories = categories.push(nav(
            crate::i18n::localize(name),
            Icon::Tools,
            Filter::Category(index),
        ));
    }
    let snippets = column![
        header("命令片段"),
        nav(crate::i18n::localize("全部片段"), Icon::Code, Filter::All),
        nav(crate::i18n::localize("收藏"), Icon::Star, Filter::Favorites),
        nav(
            crate::i18n::localize("最近使用"),
            Icon::Clock,
            Filter::Recent
        )
    ]
    .spacing(layout::NAV_ITEM_GAP);
    layout::navigation_pane(
        scrollable(column![snippets, groups, categories].spacing(layout::NAV_SECTION_GAP))
            .height(Fill),
        width,
    )
}

fn title(state: &Commands) -> String {
    match state.filter {
        Filter::Library => crate::i18n::localize("命令库"),
        Filter::All => crate::i18n::localize("全部片段"),
        Filter::Favorites => crate::i18n::localize("收藏"),
        Filter::Recent => crate::i18n::localize("最近使用"),
        Filter::Group(group) => state.groups[group].clone(),
        Filter::Templates => crate::i18n::localize("全部模板"),
        Filter::Category(cat) => crate::i18n::localize(CATEGORIES[cat]),
    }
}

fn listing(state: &Commands, narrow: bool, width: f32) -> Element<'_, Message> {
    let items = state.visible();
    let mut list = column![].spacing(2).width(Fill);
    if items.is_empty() {
        let (name, hint) = if !state.query.trim().is_empty() {
            ("没有匹配的命令", "试试其他关键词。")
        } else {
            ("还没有命令片段", "新建片段，或从内置模板另存。")
        };
        list = list.push(
            container(
                column![
                    heading(name),
                    caption(hint).size(style::type_size(style::Type::Body))
                ]
                .spacing(7),
            )
            .padding(9),
        );
    }
    for s in &items {
        list = list.push(snippet_card(state, s, narrow));
    }
    let count = caption(format!("{} 个", items.len())).size(style::type_size(style::Type::Body));
    let controls = row![
        column![
            raw_heading(truncate(&title(state), if narrow { 6 } else { 11 })).size(if narrow {
                17
            } else {
                20
            }),
            count
        ]
        .spacing(3)
        .width(Fill),
        icon_button(Icon::More, "列表选项", Message::Menu(Menu::List), MUTED),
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
            .align_y(Center)
        )
        .compact()
        .padding([4, 8])
        .style(style::primary)
        .on_press(Message::New),
    ]
    .align_y(Center)
    .spacing(5);
    let search = ui_input("搜索名称、命令、标签或变量", &state.query)
        .id(QUERY_ID)
        .size(style::type_size(style::Type::Body))
        .width(Fill)
        .padding([5, 4])
        .on_input(Message::Search)
        .style(style::inline_input);
    let searchbar = row![icon(Icon::Search, MUTED, 13), search]
        .push_optional((!state.query.is_empty()).then(|| {
            icon_button(
                Icon::Close,
                "清除搜索",
                Message::Search(String::new()),
                MUTED,
            )
        }))
        .padding([0, 7])
        .align_y(Center);
    let mut content = column![
        controls,
        style::panel::card(container(searchbar).width(Fill), FIELD, 8.0)
    ]
    .spacing(8);
    if state.menu == Some(Menu::List) {
        content = content.push(bar(row![
            plain(
                if state.sort {
                    "恢复默认排序"
                } else {
                    "按名称排序"
                },
                Message::Sort
            ),
            plain("关闭", Message::Dismiss),
        ]
        .spacing(6)));
    }
    let list = scrollable(list)
        .height(Fill)
        .direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new()
                .width(4)
                .scroller_width(4)
                .spacing(3),
        ));
    container(content.push(list))
        .padding([10, 8])
        .width(width)
        .height(Fill)
        .into()
}

fn snippet_card<'a>(state: &'a Commands, s: &'a Snippet, narrow: bool) -> Element<'a, Message> {
    let count = variable_names(&s.command).len();
    let mut category = if s.builtin {
        crate::i18n::localize(state.category(s))
    } else {
        state.category(s).to_owned()
    };
    if count > 0 {
        category.push_str(&crate::i18n::localize(&format!(" · {count} 个变量")));
    }
    if state.recent.contains(&s.id) {
        category.push_str(&crate::i18n::localize(" · 最近使用"));
    }
    let label = row![
        raw_heading(truncate(&s.name, if narrow { 10 } else { 15 }))
            .size(style::type_size(style::Type::Body))
            .width(Fill)
    ]
    .push_optional(s.builtin.then(|| {
        container(caption("模板").size(style::type_size(style::Type::Small)))
            .padding([2, 4])
            .style(|t| surface(t, FIELD, 4))
    }))
    .push_optional(s.favorite.then(|| icon(Icon::Star, GOLD, 12)))
    .spacing(4)
    .align_y(Center);
    button(
        column![
            label,
            raw_caption(truncate(
                s.command.lines().next().unwrap_or_default(),
                if narrow { 21 } else { 34 }
            ))
            .size(style::type_size(style::Type::Body)),
            raw_caption(category).size(style::type_size(style::Type::Small)),
        ]
        .width(Fill)
        .spacing(1),
    )
    .width(Fill)
    .padding([5, 8])
    .on_press(Message::Select(s.id))
    .style(move |theme, status| {
        if state.selected == Some(s.id) {
            selected(theme, status).with_background(ACTIVE.resolve(theme))
        } else {
            quiet(theme, status)
        }
    })
    .into()
}

fn detail(state: &Commands, narrow: bool) -> Element<'_, Message> {
    let mut content = column![].spacing(10).width(Fill);
    if let Some(group) = &state.group_name {
        content = content
            .push(heading("新建分组").size(style::type_size(style::Type::Title)))
            .push(field("分组名称", group, Message::GroupName).on_submit(Message::Save))
            .push(form_buttons());
    } else if let Some(d) = &state.draft {
        content = content
            .push(
                heading(if d.id.is_some() {
                    "编辑命令片段"
                } else {
                    "新建命令片段"
                })
                .size(style::type_size(style::Type::Title)),
            )
            .push(
                caption(format!("分组：{} · 仅当前会话", state.groups[d.group]))
                    .size(style::type_size(style::Type::Body)),
            )
            .push(field("名称", &d.name, Message::Name))
            .push(field(
                "用途说明（可选）",
                &d.description,
                Message::Description,
            ))
            .push(
                style::ui_editor(&d.command)
                    .height(170)
                    .placeholder(crate::i18n::localize("输入命令，变量可写成 {{name}}"))
                    .on_action(Message::Command),
            )
            .push(form_buttons());
    } else if let Some(s) = state.current() {
        let symbol = if s.favorite { GOLD } else { MUTED };
        content = content.push(
            row![
                raw_heading(&s.name)
                    .size(style::type_size(style::Type::Title))
                    .width(Fill),
                icon_button(
                    Icon::Star,
                    if s.favorite { "取消收藏" } else { "收藏" },
                    Message::Favorite,
                    symbol
                ),
                icon_button(Icon::More, "片段选项", Message::Menu(Menu::Detail), MUTED),
            ]
            .spacing(8)
            .align_y(Center),
        );
        if state.menu == Some(Menu::Detail) {
            content = content.push(bar(row![plain("另存为片段", Message::Duplicate),]
                .push_optional((!s.builtin).then(|| plain("编辑", Message::Edit)))
                .spacing(6)));
        }
        if s.builtin {
            content = content.push(
                container(
                    row![
                        icon(Icon::Tools, ACCENT, 15),
                        heading("内置模板只读，适用于 Linux / POSIX Shell；另存后可修改。")
                            .size(style::type_size(style::Type::Body)),
                    ]
                    .spacing(8)
                    .align_y(Center),
                )
                .padding([7, 10])
                .width(Fill)
                .style(|t| surface(t, BLUE_BAR, 6)),
            );
        }
        if !s.description.is_empty() {
            content =
                content.push(raw_caption(&s.description).size(style::type_size(style::Type::Body)));
        }
        content = content
            .push(caption("命令").size(style::type_size(style::Type::Small)))
            .push(style::panel::card(
                container(
                    raw_text(&s.command)
                        .size(style::type_size(style::Type::Body))
                        .wrapping(Wrapping::WordOrGlyph),
                )
                .width(Fill)
                .height(if narrow { 120 } else { 184 })
                .padding([style::SPACE_SM, style::SPACE_MD]),
                style::FIELD,
                12.0,
            ));
        if !state.variables.is_empty() {
            content = content.push(
                caption("变量 · 填写后可查看完整命令").size(style::type_size(style::Type::Small)),
            );
            for (index, (name, value)) in state.variables.iter().enumerate() {
                let idx = index;
                content = content.push(
                    row![
                        raw_heading(name)
                            .size(style::type_size(style::Type::Body))
                            .width(72),
                        field(name, value, move |v| Message::Variable(idx, v)),
                    ]
                    .align_y(Center)
                    .spacing(8),
                );
            }
        }
        content = content
            .push(Space::new().height(4))
            .push(
                row![
                    heading("完整命令").size(style::type_size(style::Type::Small)),
                    caption("填入不执行；执行需再确认。")
                        .size(style::type_size(style::Type::Small))
                ]
                .spacing(10)
                .align_y(Center),
            )
            .push(
                container(
                    raw_text(state.preview(&s.command))
                        .size(style::type_size(style::Type::Body))
                        .wrapping(Wrapping::WordOrGlyph),
                )
                .padding([10, 12])
                .width(Fill)
                .style(|t| surface(t, PREVIEW, 6)),
            );
        let target = button(
            row![
                icon(Icon::Terminal, MUTED, 14),
                caption(if state.use_new_local {
                    "新建本地终端"
                } else {
                    state
                        .current_terminal
                        .as_ref()
                        .map_or("当前终端不可用", |(_, title)| title.as_str())
                })
                .size(style::type_size(style::Type::Small)),
                icon(Icon::ChevronDown, MUTED, 12),
            ]
            .spacing(4)
            .align_y(Center),
        )
        .style(quiet)
        .padding([4, 5])
        .on_press(Message::Menu(Menu::Target));
        let buttons = row![
            action("复制", Message::Copy, state.ready(), false),
            action(
                "填入终端",
                Message::TerminalAction(false),
                state.ready(),
                false
            ),
            action(
                "终端执行",
                Message::TerminalAction(true),
                state.ready(),
                true
            ),
        ]
        .spacing(5);
        content = if narrow {
            content.push(target).push(buttons)
        } else {
            content.push(row![target, Space::new().width(Fill), buttons].align_y(Center))
        };
        if state.armed {
            content = content.push(bar(row![
                caption("确认在上方选定的本地终端执行？").width(Fill),
                plain("取消", Message::Dismiss),
                action("确认执行", Message::ConfirmRun, true, true),
            ]
            .spacing(6)
            .align_y(Center)));
        }
        if state.menu == Some(Menu::Target) {
            content = content.push(bar(row![
                action(
                    "当前本地终端",
                    Message::Target(false),
                    state.current_terminal.is_some(),
                    false
                ),
                plain("新建本地终端", Message::Target(true)),
            ]
            .spacing(6)));
        }
    } else {
        content = content.push(
            container(
                column![
                    icon(Icon::Code, MUTED, 28),
                    heading("没有选中的命令"),
                    caption("选择左边的片段，或新建一条。")
                        .size(style::type_size(style::Type::Body)),
                ]
                .align_x(Center)
                .spacing(9),
            )
            .center_x(Fill)
            .padding([54, 0]),
        );
    }
    if let Some(notice) = state.notice.or(state
        .store_failed
        .then_some("本地存储不可用，本次修改不会保存"))
    {
        content = content.push(caption(notice).size(style::type_size(style::Type::Body)));
    }
    container(scrollable(content).height(Fill))
        .padding(if narrow {
            style::SPACE_MD
        } else {
            style::SPACE_XL
        })
        .height(Fill)
        .width(Fill)
        .into()
}

fn form_buttons<'a>() -> Element<'a, Message> {
    row![
        action("保存", Message::Save, true, true),
        plain("取消", Message::Dismiss)
    ]
    .spacing(7)
    .into()
}

fn field<'a>(
    label: &str,
    value: &str,
    on_input: impl Fn(String) -> Message + 'a,
) -> iced::widget::text_input::TextInput<'a, Message> {
    ui_input(label, value)
        .width(Fill)
        .padding([7, 9])
        .size(style::type_size(style::Type::Body))
        .style(style::input)
        .on_input(on_input)
}

fn icon_button<'a>(
    symbol: Icon,
    label: &'a str,
    msg: Message,
    tone: UiColor,
) -> Element<'a, Message> {
    tooltip(
        button(icon(symbol, tone, 15))
            .compact()
            .padding(4)
            .style(quiet)
            .on_press(msg),
        container(caption(label).size(style::type_size(style::Type::Small)))
            .padding(5)
            .style(|t| surface(t, FIELD, 5)),
        tooltip::Position::Bottom,
    )
    .into()
}

fn action<'a>(label: &'a str, msg: Message, enabled: bool, accent: bool) -> Element<'a, Message> {
    button(ui_text(label).size(style::type_size(style::Type::Body)))
        .padding([6, 8])
        .style(if accent { style::primary } else { secondary })
        .on_press_maybe(enabled.then_some(msg))
        .into()
}

fn plain<'a>(label: &'a str, msg: Message) -> Element<'a, Message> {
    action(label, msg, true, false)
}

fn bar<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(content)
        .width(Fill)
        .padding(5)
        .style(|t| surface(t, PREVIEW, 6))
        .into()
}

fn truncate(value: &str, max: usize) -> String {
    let mut chars = value.chars();
    let mut result: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        result.push('…');
    }
    result
}

trait OptionalRow<'a> {
    fn push_optional(self, child: Option<impl Into<Element<'a, Message>>>) -> Self;
}

impl<'a> OptionalRow<'a> for iced::widget::Row<'a, Message> {
    fn push_optional(self, child: Option<impl Into<Element<'a, Message>>>) -> Self {
        if let Some(child) = child {
            self.push(child)
        } else {
            self
        }
    }
}
