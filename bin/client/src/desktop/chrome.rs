use iced::{
    Border, ContentFit, Element, Fill, Length, Size, Task, Theme, color, mouse,
    widget::{
        Space, button, column, container, image, mouse_area, row, scrollable, stack, svg, tooltip,
    },
    window::{self, Direction},
};

use crate::config;

use super::{
    APP_NAME, Message, Page,
    style::{
        ACCENT, ACCENT_SURFACE, BORDER, CANVAS, CLOSE_HOVER, FIELD, GOLD, Icon, MUTED, RED, SIDEBAR,
        SUCCESS, caption, card, heading, icon, is_light, quiet, surface,
    },
};

const OUTLINE_WIDTH: f32 = if cfg!(target_os = "linux") { 1.0 } else { 0.0 };

pub(super) fn window_settings() -> window::Settings {
    let extra = 2.0 * OUTLINE_WIDTH;
    let pixels = super::app_icon(include_bytes!("../../assets/icons/128.png"));
    let (width, height) = pixels.dimensions();
    window::Settings {
        size: Size::new(1400.0 + extra, 900.0 + extra),
        min_size: Some(Size::new(720.0 + extra, 460.0 + extra)),
        decorations: false,
        icon: window::icon::from_rgba(pixels.into_raw(), width, height).ok(),
        // Match the oShell.desktop basename on Wayland and the WM_CLASS on X11.
        #[cfg(target_os = "linux")]
        platform_specific: window::settings::PlatformSpecific {
            application_id: APP_NAME.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

pub(super) fn window_surface(
    content: Element<'_, Message>,
    maximized: bool,
) -> Element<'_, Message> {
    if OUTLINE_WIDTH == 0.0 {
        return content;
    }

    let width = if maximized { 0.0 } else { OUTLINE_WIDTH };
    container(content)
        .padding(width)
        .width(Fill)
        .height(Fill)
        .style(move |theme| {
            surface(theme, CANVAS, 0).border(Border {
                color: BORDER.resolve(theme),
                width,
                ..Border::default()
            })
        })
        .into()
}

#[derive(Debug, Clone, Copy)]
pub(super) enum WindowAction {
    Drag,
    Resize(Direction),
    Minimize,
    Restore,
    Maximize,
    Close,
}

impl WindowAction {
    pub(super) fn run(self) -> Task<Message> {
        window::latest().and_then(move |id| match self {
            Self::Drag => window::drag(id),
            Self::Resize(direction) => window::drag_resize(id, direction),
            Self::Minimize => window::minimize(id, true),
            Self::Restore => window::minimize(id, false).chain(window::gain_focus(id)),
            Self::Maximize => window::toggle_maximize(id),
            Self::Close => window::close(id),
        })
    }
}

const TITLEBAR_HORIZONTAL_PADDING: f32 = 6.0;
const TITLEBAR_LOGO_SIZE: u32 = 26;
const TITLEBAR_HEIGHT: f32 = 35.0;

pub(super) fn titlebar(page: Page, shortcut: &str) -> Element<'static, Message> {
    static LOGO: std::sync::LazyLock<image::Handle> = std::sync::LazyLock::new(|| {
        image::Handle::from_bytes(include_bytes!("../../assets/icons/64.png").as_slice())
    });
    let brand = row![
        image(LOGO.clone())
            .width(TITLEBAR_LOGO_SIZE)
            .height(TITLEBAR_LOGO_SIZE),
        // Center the visible lettering, not just the font's line box.
        container(heading(APP_NAME)).padding(iced::Padding {
            top: 4.0,
            left: 4.0,
            ..iced::Padding::ZERO
        }),
    ]
    .align_y(iced::Center)
    .spacing(4);
    let search_label = match page {
        Page::Settings => "搜索设置",
        Page::CommandTemplates => "搜索命令",
        Page::Notes => "搜索笔记",
        Page::Ai => "搜索会话",
        _ => "搜索主机",
    };
    let mut search_content = row![
        icon(Icon::Search, MUTED, 15),
        caption(search_label).width(Fill),
    ];
    if page.terminal().is_none() {
        search_content = search_content.push(
            container(caption(shortcut.to_owned())).padding([1, 5])
                .style(|theme| surface(theme, SIDEBAR, 4)),
        );
    }
    let search = button(search_content.align_y(iced::Center).spacing(8))
        .padding([4, 8])
        .width(308)
        .style(quiet)
        .on_press(Message::FocusSearch);
    container(
        row![
            drag_region(brand.into()),
            container(search).style(|theme| card(theme, FIELD, 7)),
            drag_region(Space::new().into()),
        ]
        .align_y(iced::Center)
        .spacing(5),
    )
    .padding([0.0, TITLEBAR_HORIZONTAL_PADDING])
    .height(TITLEBAR_HEIGHT)
    .width(Fill)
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

fn window_controls() -> Element<'static, Message> {
    container(
        row![
            window_button(Icon::Minimize, "最小化", WindowAction::Minimize),
            window_button(Icon::Maximize, "最大化 / 还原", WindowAction::Maximize),
            window_button(Icon::Close, "关闭窗口", WindowAction::Close),
        ]
        .spacing(3)
        .align_y(iced::Center),
    )
    .width(Fill)
    .height(TITLEBAR_HEIGHT)
    .align_x(iced::alignment::Horizontal::Right)
    .align_y(iced::Center)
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
            .style(|theme| card(theme, SIDEBAR, 5)),
        tooltip::Position::Bottom,
    )
    .into()
}

fn close_button(theme: &Theme, status: button::Status) -> button::Style {
    let style = quiet(theme, status);
    if matches!(status, button::Status::Hovered | button::Status::Pressed) {
        style.with_background(CLOSE_HOVER.resolve(theme))
    } else {
        style
    }
}

const NAVIGATION_ICON_SIZE: u32 = 20;

pub(super) fn navigation(
    page: Page,
    expanded: bool,
    progress: f32,
    sessions: usize,
    shortcut: &str,
) -> Element<'static, Message> {
    let spacing = 3.0 + progress;
    let header_left = 4.0;
    let right_inset = 6.0;
    let button_inset = 8.0;
    let logo_center = TITLEBAR_HORIZONTAL_PADDING + TITLEBAR_LOGO_SIZE as f32 / 2.0;
    let button_left = logo_center - NAVIGATION_ICON_SIZE as f32 / 2.0 - button_inset;
    let collapsed_button_width = NAVIGATION_ICON_SIZE as f32 + 2.0 * button_inset;
    let expanded_button_width = 209.0;
    let button_width =
        collapsed_button_width + (expanded_button_width - collapsed_button_width) * progress;
    let button_padding = iced::Padding::from([5.0, button_inset]);
    let page_button = |glyph, label, target| {
        navigation_button(
            glyph,
            label,
            Message::ShowPage(target),
            page == target,
            progress,
            button_padding,
            0,
        )
    };
    let modules = column![
        page_button(Icon::Server, "主机库", Page::Hosts),
        navigation_button(
            Icon::Terminal,
            "终端工作区",
            Message::Terminal(crate::business::terminal::Message::OpenWorkspace),
            matches!(page, Page::Terminal(_)),
            progress,
            button_padding,
            sessions,
        ),
        page_button(Icon::Folder, "文件管理", Page::Files),
        page_button(Icon::Code, "命令库", Page::CommandTemplates),
        page_button(Icon::Notebook, "笔记", Page::Notes),
        page_button(Icon::Database, "SQL 管理", Page::Sql),
        page_button(Icon::Sparkles, "AI 助手", Page::Ai),
        page_button(Icon::Tools, "工具", Page::Plugins),
    ]
    .spacing(spacing)
    .width(Fill)
    .align_x(iced::Center);
    let (toggle_icon, toggle_label) = if expanded {
        (Icon::ChevronLeft, "收起侧边栏")
    } else {
        (Icon::Chevron, "展开侧边栏")
    };
    let bottom = column![
        page_button(Icon::Settings, "设置", Page::Settings),
        navigation_button(
            toggle_icon,
            toggle_label,
            Message::ToggleNavigation,
            false,
            progress,
            button_padding,
            0,
        ),
    ]
    .spacing(spacing)
    .width(button_width)
    .align_x(iced::Center);
    let quick_open = if progress == 1.0 {
        quick_open((page.terminal().is_none()).then_some(shortcut))
    } else {
        let font = config::typography();
        let quick_open_height = (font.size * font.line_height).max(16.0) + 16.0;
        Space::new().height(quick_open_height * progress).into()
    };
    // Keep the header slot even at zero height so the scrollable retains its state.
    let items = column![
        container(quick_open)
            .padding(iced::padding::left(header_left - button_left).bottom(8.0 * progress),),
        scrollable(modules)
            .direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::new().width(3).scroller_width(3),
            ))
            .width(button_width)
            .height(Fill),
        Space::new().height(8),
        bottom,
    ]
    .width(Fill);

    container(items)
        .padding(
            iced::Padding::new(8.0)
                .top(2.0)
                .left(button_left)
                .right(right_inset),
        )
        .width(button_left + button_width + right_inset)
        .height(Fill)
        .into()
}


fn quick_open(shortcut: Option<&str>) -> Element<'static, Message> {
    container(
        button(
            row![
                icon(Icon::Search, MUTED, 16),
                caption("快速打开").width(Fill),
                caption(shortcut.unwrap_or_default().to_owned()),
            ]
            .align_y(iced::Center)
            .spacing(8),
        )
        .width(Fill)
        .padding(iced::Padding::new(8.0).left(7.0).right(9.0))
        .style(quiet)
        .on_press(Message::FocusSearch),
    )
    .style(|theme| card(theme, FIELD, 7))
    .into()
}

fn navigation_button(
    glyph: Icon,
    label: &'static str,
    action: Message,
    active: bool,
    progress: f32,
    padding: iced::Padding,
    badge: usize,
) -> Element<'static, Message> {
    let expanded = progress > 0.0;
    let glyph: Element<'static, Message> = if badge == 0 {
        icon(glyph, MUTED, NAVIGATION_ICON_SIZE).into()
    } else {
        let badge = container(
            caption(badge.to_string())
                .size(9)
                .style(ACCENT.text_style()),
        )
        .padding([0, 2])
        .style(|theme| surface(theme, ACCENT_SURFACE, 5));
        stack![
            container(icon(glyph, MUTED, NAVIGATION_ICON_SIZE))
                .height(28)
                .center_y(28),
            container(badge).width(Fill).align_x(iced::Right),
        ]
        .width(NAVIGATION_ICON_SIZE)
        .height(28)
        .into()
    };
    let mut content = row![glyph]
        .height(28.0 + 3.0 * progress)
        .align_y(iced::Center)
        .spacing(8);
    if progress == 1.0 {
        content = content.push(caption(label));
    }
    let entry = button(content)
        .width(Fill)
        .padding(padding)
        .style(move |theme, status| {
            let style = quiet(theme, status);
            if !active {
                return style;
            }
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let background = match (is_light(theme), hovered) {
                (false, false) => color!(0x303135),
                (false, true) => color!(0x37383c),
                (true, false) => color!(0xe5e6e9),
                (true, true) => color!(0xdfe0e3),
            };
            style.with_background(background)
        })
        .on_press(action);
    if expanded {
        return entry.into();
    }
    tooltip(
        entry,
        container(caption(label))
            .padding(6)
            .style(|theme| card(theme, SIDEBAR, 5)),
        tooltip::Position::Right,
    )
    .into()
}

fn status_dot_opacity((total, online): (usize, usize), elapsed: f32) -> f32 {
    let period = match (total, online) {
        (0, _) => return 1.0,
        (_, 0) => 1.2,
        _ => 2.8,
    };
    let wave = (std::f32::consts::TAU * (elapsed % period) / period).cos();
    0.76 + 0.24 * wave
}

pub(super) fn footer(
    hosts: (usize, usize),
    sessions: usize,
    light: bool,
    elapsed: f32,
) -> Element<'static, Message> {
    let (total, online) = hosts;
    let status = match (total, online) {
        (0, _) => MUTED,
        (_, 0) => RED,
        _ => SUCCESS,
    };
    container(
        row![
            container(Space::new())
                .width(6)
                .height(6)
                .style(move |theme| {
                    let tint = status.resolve(theme);
                    surface(
                        theme,
                        iced::Color {
                            a: tint.a * status_dot_opacity(hosts, elapsed),
                            ..tint
                        },
                        4,
                    )
                }),
            caption(format!("{total} 台主机 · {online} 台在线")),
            container(Space::new())
                .width(1)
                .height(12)
                .style(|theme| surface(theme, BORDER, 0)),
            icon(Icon::Terminal, MUTED, 14),
            caption(format!("{sessions} 个活动会话")),
            Space::new().width(Fill),
            theme_button(light),
        ]
        .spacing(8)
        .align_y(iced::Center),
    )
    .padding(iced::Padding {
        left: 10.0,
        ..iced::Padding::ZERO
    })
    .width(Fill)
    .into()
}

fn theme_button(light: bool) -> Element<'static, Message> {
    let (glyph, color, label) = if light {
        (Icon::BulbLit, GOLD, "切换到深色模式")
    } else {
        (Icon::Bulb, MUTED, "切换到浅色模式")
    };
    tooltip(
        button(icon(glyph, color, 18))
            .padding(iced::Padding {
                left: 7.0,
                right: 4.0,
                ..iced::Padding::ZERO
            })
            .style(quiet)
            .on_press(Message::ToggleTheme),
        container(caption(label))
            .padding(6)
            .style(|theme| card(theme, SIDEBAR, 5)),
        tooltip::Position::Top,
    )
    .into()
}

pub(super) fn window_frame(
    content: Element<'_, Message>,
    light: bool,
    wallpaper: Option<super::settings::BackgroundRaster>,
) -> Element<'_, Message> {
    let glow = svg(svg::Handle::from_memory(
        include_bytes!("../../assets/window-glow.svg").as_slice(),
    ))
    .width(Fill)
    .height(Fill)
    .content_fit(ContentFit::Fill)
    .opacity(if light { 0.3_f32 } else { 1.0 });
    let content = container(content).padding(1).width(Fill).height(Fill);
    let frame = stack![content, window_controls()];
    let mut layers = stack![glow];
    if let Some(wallpaper) = wallpaper {
        layers = layers.push(Element::new(wallpaper));
    }
    layers.push(resizable(frame.into())).into()
}

fn resizable(content: Element<'_, Message>) -> Element<'_, Message> {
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

#[cfg(test)]
mod status_dot_tests {
    use super::status_dot_opacity;

    #[test]
    fn red_breathes_faster_green_stays_visible_and_gray_is_static() {
        let red = |time| status_dot_opacity((1, 0), time);
        let green = |time| status_dot_opacity((1, 1), time);
        let gray = |time| status_dot_opacity((0, 0), time);
        assert!(red(0.6) < green(0.6));
        assert!((red(1.2) - 1.0).abs() < 0.001);
        assert!((green(1.4) - 0.52).abs() < 0.001);
        assert!((green(2.8) - 1.0).abs() < 0.001);
        assert_eq!(gray(0.0), gray(1.4));
    }
}
