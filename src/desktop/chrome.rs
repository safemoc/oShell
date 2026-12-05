use iced::{
    Element, Fill, Length, Task, Theme, color, mouse,
    widget::{Space, button, column, container, mouse_area, row, scrollable, text, tooltip},
    window::{self, Direction},
};

use super::{
    Message, Page,
    style::{
        ACCENT, BORDER, FIELD, Icon, MUTED, SIDEBAR, SUCCESS, TEXT, caption, card, heading, icon,
        quiet, selected, surface,
    },
};

#[derive(Debug, Clone, Copy)]
pub(super) enum WindowAction {
    Drag,
    Resize(Direction),
    Minimize,
    Maximize,
    Close,
}

impl WindowAction {
    pub(super) fn run(self) -> Task<Message> {
        window::latest().and_then(move |id| match self {
            Self::Drag => window::drag(id),
            Self::Resize(direction) => window::drag_resize(id, direction),
            Self::Minimize => window::minimize(id, true),
            Self::Maximize => window::toggle_maximize(id),
            Self::Close => window::close(id),
        })
    }
}

pub(super) fn titlebar(page: Page) -> Element<'static, Message> {
    let brand = row![
        container(icon(Icon::Logo, TEXT, 17))
            .padding(5)
            .style(|_| surface(FIELD, 6)),
        heading("oShell", 14),
    ]
    .align_y(iced::Center)
    .spacing(8);
    let search_label = if page == Page::Settings {
        "搜索设置"
    } else {
        "搜索主机"
    };
    let search = button(
        row![
            icon(Icon::Search, MUTED, 15),
            caption(search_label).width(Fill),
            container(text(search_shortcut()).size(10).color(MUTED))
                .padding([3, 5])
                .style(|_| surface(SIDEBAR, 4)),
        ]
        .align_y(iced::Center)
        .spacing(8),
    )
    .padding([4, 8])
    .width(308)
    .style(quiet)
    .on_press(Message::FocusSearch);
    let controls = row![
        window_button(Icon::Minimize, "最小化", WindowAction::Minimize),
        window_button(Icon::Maximize, "最大化 / 还原", WindowAction::Maximize),
        window_button(Icon::Close, "关闭窗口", WindowAction::Close),
    ]
    .spacing(3)
    .align_y(iced::Center);
    container(
        row![
            drag_region(brand.into()),
            container(search).style(|_| card(FIELD, 7)),
            row![drag_region(Space::new().into()), controls]
                .width(Fill)
                .align_y(iced::Center),
        ]
        .align_y(iced::Center)
        .spacing(5),
    )
    .padding([0, 6])
    .height(35)
    .width(Fill)
    .style(|_| surface(SIDEBAR, 0))
    .into()
}

fn drag_region(content: Element<'static, Message>) -> Element<'static, Message> {
    mouse_area(
        container(content)
            .width(Fill)
            .height(Fill)
            .align_y(iced::Center),
    )
    .on_press(Message::Window(WindowAction::Drag))
    .on_double_click(Message::Window(WindowAction::Maximize))
    .into()
}

fn window_button(
    glyph: Icon,
    label: &'static str,
    action: WindowAction,
) -> Element<'static, Message> {
    let style = if matches!(action, WindowAction::Close) {
        close_button
    } else {
        quiet
    };
    tooltip(
        button(icon(glyph, MUTED, 16))
            .padding([6, 9])
            .on_press(Message::Window(action))
            .style(style),
        container(caption(label))
            .padding(5)
            .style(|_| card(SIDEBAR, 5)),
        tooltip::Position::Bottom,
    )
    .into()
}

fn close_button(theme: &Theme, status: button::Status) -> button::Style {
    let style = quiet(theme, status);
    if matches!(status, button::Status::Hovered | button::Status::Pressed) {
        style.with_background(color!(0x63383a))
    } else {
        style
    }
}

pub(super) fn navigation(page: Page, expanded: bool) -> Element<'static, Message> {
    let spacing = if expanded { 3 } else { 2 };
    let modules = [
        (
            Icon::Server,
            "主机库",
            Some(Message::ShowHosts),
            page == Page::Hosts,
        ),
        (
            Icon::Terminal,
            "终端工作区",
            Some(Message::OpenTerminal),
            matches!(page, Page::Terminal(_)),
        ),
        (Icon::Folder, "文件管理", None, false),
        (Icon::Code, "命令库", None, false),
        (Icon::Notebook, "笔记", None, false),
        (Icon::Database, "SQL 管理", None, false),
        (Icon::Sparkles, "AI 助手", None, false),
        (Icon::Tools, "工具", None, false),
    ];
    let modules = column(modules.into_iter().map(|(glyph, label, action, active)| {
        navigation_button(glyph, label, action, active, expanded)
    }))
    .spacing(spacing)
    .width(Fill)
    .align_x(iced::Center);
    let (toggle_icon, toggle_label) = if expanded {
        (Icon::ChevronLeft, "收起侧边栏")
    } else {
        (Icon::Chevron, "展开侧边栏")
    };
    let bottom = column![
        navigation_button(Icon::Tasks, "运行任务", None, false, expanded),
        navigation_button(
            Icon::Settings,
            "设置",
            Some(Message::ShowSettings),
            page == Page::Settings,
            expanded,
        ),
        navigation_button(
            toggle_icon,
            toggle_label,
            Some(Message::ToggleNavigation),
            false,
            expanded,
        ),
    ]
    .spacing(spacing)
    .width(Fill)
    .align_x(iced::Center);
    let mut items = column![].spacing(8).width(Fill);
    if expanded {
        items = items.push(quick_open());
    }
    items = items
        .push(
            scrollable(modules)
                .direction(scrollable::Direction::Vertical(
                    scrollable::Scrollbar::new().width(3).scroller_width(3),
                ))
                .width(Fill)
                .height(Fill),
        )
        .push(bottom);

    row![
        container(items)
            .padding(8)
            .width(if expanded { 219 } else { 51 })
            .height(Fill)
            .style(|_| surface(SIDEBAR, 0)),
        container(Space::new())
            .width(1)
            .height(Fill)
            .style(|_| surface(BORDER, 0)),
    ]
    .height(Fill)
    .into()
}

fn search_shortcut() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘ K"
    } else {
        "Ctrl K"
    }
}

fn quick_open() -> Element<'static, Message> {
    container(
        button(
            row![
                icon(Icon::Search, MUTED, 16),
                text("快速打开").size(13).color(MUTED).width(Fill),
                caption(search_shortcut()),
            ]
            .align_y(iced::Center)
            .spacing(8),
        )
        .width(Fill)
        .padding([8, 9])
        .style(quiet)
        .on_press(Message::FocusSearch),
    )
    .style(|_| card(FIELD, 7))
    .into()
}

fn navigation_button(
    glyph: Icon,
    label: &'static str,
    action: Option<Message>,
    active: bool,
    expanded: bool,
) -> Element<'static, Message> {
    let mut content = row![icon(glyph, if active { ACCENT } else { MUTED }, 19)]
        .height(if expanded { 33 } else { 30 })
        .align_y(iced::Center)
        .spacing(8);
    if expanded {
        content = content.push(if active {
            heading(label, 13)
        } else {
            text(label).size(13).color(MUTED)
        });
    }
    let entry = button(content)
        .width(if expanded {
            Length::Fill
        } else {
            Length::Shrink
        })
        .padding([0, 8])
        .style(move |theme, status| {
            if active {
                selected(theme, status)
            } else if status == button::Status::Disabled {
                quiet(theme, button::Status::Active)
            } else {
                quiet(theme, status)
            }
        })
        .on_press_maybe(action);
    if expanded {
        return entry.into();
    }
    tooltip(
        entry,
        container(caption(label))
            .padding(6)
            .style(|_| card(SIDEBAR, 5)),
        tooltip::Position::Right,
    )
    .into()
}

pub(super) fn footer(hosts: (usize, usize), sessions: usize) -> Element<'static, Message> {
    let (total, online) = hosts;
    container(
        row![
            container(Space::new())
                .width(6)
                .height(6)
                .style(|_| surface(SUCCESS, 4)),
            caption(format!("本地主机库 · {total} 台主机 · {online} 台在线")),
            container(Space::new())
                .width(1)
                .height(12)
                .style(|_| surface(BORDER, 0)),
            icon(Icon::Terminal, MUTED, 14),
            caption(format!("{sessions} 个会话")),
        ]
        .spacing(8)
        .align_y(iced::Center),
    )
    .padding([7, 10])
    .width(Fill)
    .style(|_| surface(SIDEBAR, 0))
    .into()
}

pub(super) fn resizable(content: Element<'_, Message>) -> Element<'_, Message> {
    use Direction::{East, North, NorthEast, NorthWest, South, SouthEast, SouthWest, West};
    use mouse::Interaction as Cursor;
    const HANDLE: Length = Length::Fixed(5.0);

    // AppKit handles its resizable borderless window edges directly.
    if cfg!(target_os = "macos") {
        return content;
    }

    let top = row![
        edge(NorthWest, Cursor::ResizingDiagonallyDown, HANDLE, HANDLE),
        edge(North, Cursor::ResizingVertically, Fill, HANDLE),
        edge(NorthEast, Cursor::ResizingDiagonallyUp, HANDLE, HANDLE),
    ];
    let bottom = row![
        edge(SouthWest, Cursor::ResizingDiagonallyUp, HANDLE, HANDLE),
        edge(South, Cursor::ResizingVertically, Fill, HANDLE),
        edge(SouthEast, Cursor::ResizingDiagonallyDown, HANDLE, HANDLE),
    ];
    container(column![
        top,
        row![
            edge(West, Cursor::ResizingHorizontally, HANDLE, Fill),
            content,
            edge(East, Cursor::ResizingHorizontally, HANDLE, Fill)
        ]
        .height(Fill),
        bottom,
    ])
    .width(Fill)
    .height(Fill)
    .style(|_| surface(SIDEBAR, 0))
    .into()
}

fn edge(
    direction: Direction,
    cursor: mouse::Interaction,
    width: Length,
    height: Length,
) -> Element<'static, Message> {
    mouse_area(Space::new().width(width).height(height))
        .interaction(cursor)
        .on_press(Message::Window(WindowAction::Resize(direction)))
        .into()
}
