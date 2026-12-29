use iced::{
    Border, ContentFit, Element, Fill, Length, Pixels, Size, Task, Theme, color, mouse,
    widget::{
        Space, button, column, container, image, mouse_area, row, scrollable, stack, svg, tooltip,
    },
    window::{self, Direction},
};

use super::{
    APP_NAME, Message, Page,
    style::{
        ACCENT, ACCENT_SURFACE, BORDER, CLOSE_HOVER, FIELD, GOLD, Icon, MUTED, SIDEBAR,
        caption, card, heading, icon, is_light, quiet, selected, status_dot::Light, surface,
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
        transparent: true,
        blur: true,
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

pub(super) fn application_style(theme: &Theme) -> iced::theme::Style {
    let palette = theme.palette();
    let background = if is_light(theme) {
        // Keep z0 nearly white with just a hint of soft gray-violet.
        // A little of the selected palette is retained for light presets.
        let frost = color!(0xf1eff4);
        iced::Color {
            r: frost.r * 0.85 + palette.background.r * 0.15,
            g: frost.g * 0.85 + palette.background.g * 0.15,
            b: frost.b * 0.85 + palette.background.b * 0.15,
            a: 0.92,
        }
    } else {
        iced::Color {
            a: 1.0,
            ..palette.background
        }
    };
    iced::theme::Style {
        // The palette's alpha controls workspace panels; z0 is independent.
        background_color: background,
        text_color: palette.text,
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
    let outline = container(Space::new().width(Fill).height(Fill))
        .width(Fill)
        .height(Fill)
        .style(move |theme| {
            container::Style::default().border(Border {
                color: BORDER.resolve(theme),
                width,
                ..Border::default()
            })
        });
    stack![content, outline].into()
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

const TITLEBAR_HORIZONTAL_PADDING: f32 = 4.0;
const TITLEBAR_LOGO_SIZE: u32 = 32;
const TITLEBAR_HEIGHT: f32 = 32.0;

pub(super) fn titlebar(page: Page, shortcut: Option<&str>) -> Element<'static, Message> {
    static LOGO: std::sync::LazyLock<image::Handle> = std::sync::LazyLock::new(|| {
        image::Handle::from_bytes(include_bytes!("../../assets/icons/32.png").as_slice())
    });
    let brand = row![
        container(image(LOGO.clone()).width(24).height(24))
            .width(TITLEBAR_LOGO_SIZE)
            .height(TITLEBAR_LOGO_SIZE)
            .padding(4),
        heading(APP_NAME)
            .size(16)
            .line_height(iced::widget::text::LineHeight::Absolute(Pixels(24.0))),
    ]
    .align_y(iced::Center)
    .spacing(4);
    let mut contents = row![drag_region(brand.into())];
    if let Some(shortcut) = shortcut {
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
                container(caption(shortcut.to_owned()))
                    .padding([1, 5])
                    .style(|theme| surface(theme, SIDEBAR, 4)),
            );
        }
        let search = button(search_content.align_y(iced::Center).spacing(8))
            .padding([4, 8])
            .width(308)
            .style(|theme, status| interaction_background(theme, quiet(theme, status), status))
            .on_press(Message::FocusSearch);
        contents = contents.push(container(search).style(|theme| card(theme, FIELD, 7)));
    }
    contents = contents.push(drag_region(Space::new().into()));
    contents = contents.push(window_controls());
    let titlebar = container(contents.align_y(iced::Center))
        .height(TITLEBAR_HEIGHT)
        .width(Fill);
    let titlebar = container(titlebar)
        .padding(iced::Padding {
            top: 4.0,
            left: TITLEBAR_HORIZONTAL_PADDING,
            right: TITLEBAR_HORIZONTAL_PADDING,
            bottom: 0.0,
        })
        .width(Fill);
    column![
        titlebar,
        container(Space::new().height(1))
            .width(Fill)
            .style(|theme| surface(theme, BORDER, 0)),
        Space::new().height(2),
    ]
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
    row![
        window_button(Icon::Minimize, WindowAction::Minimize),
        window_button(Icon::Maximize, WindowAction::Maximize),
        window_button(Icon::WindowClose, WindowAction::Close),
    ]
    .spacing(4)
    .align_y(iced::Center)
    .into()
}

fn window_button(
    glyph: Icon,
    action: WindowAction,
) -> Element<'static, Message> {
    button(icon(glyph, MUTED, 16))
        .width(32)
        .height(32)
        .padding(8)
        .on_press(Message::Window(action))
        .style(move |theme, status| {
            if matches!(action, WindowAction::Close) {
                close_button(theme, status)
            } else {
                interaction_background(theme, quiet(theme, status), status)
            }
        })
    .into()
}

fn interaction_background(
    theme: &Theme,
    style: button::Style,
    status: button::Status,
) -> button::Style {
    if !is_light(theme) {
        return style;
    }
    match status {
        button::Status::Hovered => style.with_background(color!(0xe3e3e3)),
        button::Status::Pressed => style.with_background(color!(0xdddddd)),
        _ => style,
    }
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
    highlight_active: bool,
) -> Element<'static, Message> {
    let spacing = 4.0;
    let right_inset = 4.0;
    let button_inset = 6.0;
    let logo_center = TITLEBAR_HORIZONTAL_PADDING + TITLEBAR_LOGO_SIZE as f32 / 2.0;
    let button_left = logo_center - NAVIGATION_ICON_SIZE as f32 / 2.0 - button_inset;
    let collapsed_button_width = NAVIGATION_ICON_SIZE as f32 + 2.0 * button_inset;
    let expanded_button_width = 192.0;
    let button_width =
        collapsed_button_width + (expanded_button_width - collapsed_button_width) * progress;
    let button_padding = iced::Padding::new(button_inset);
    let page_button = |glyph, label, target| {
        navigation_button(
            glyph,
            label,
            Message::ShowPage(target),
            highlight_active && page == target,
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
            highlight_active && matches!(page, Page::Terminal(_)),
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
        navigation_button(
            Icon::Search,
            "搜索",
            Message::FocusSearch,
            false,
            progress,
            button_padding,
            0,
        ),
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
    let items = column![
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
                .height(NAVIGATION_ICON_SIZE)
                .center_y(NAVIGATION_ICON_SIZE),
            container(badge).width(Fill).align_x(iced::Right),
        ]
        .width(NAVIGATION_ICON_SIZE)
        .height(NAVIGATION_ICON_SIZE)
        .into()
    };
    let mut content = row![glyph]
        .height(NAVIGATION_ICON_SIZE)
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
                return interaction_background(theme, style, status);
            }
            if is_light(theme) {
                return interaction_background(theme, selected(theme, status), status);
            }
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let background = if hovered {
                color!(0x37383c)
            } else {
                color!(0x303135)
            };
            interaction_background(theme, style.with_background(background), status)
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

pub(super) fn footer(
    hosts: (usize, usize),
    sessions: usize,
    light: bool,
    elapsed: f32,
) -> Element<'static, Message> {
    let (total, online) = hosts;
    let status = container(Light::aggregate(total, online).dot_with_size(elapsed, 8.0))
        .padding(iced::Padding {
            left: 2.0,
            right: 2.0,
            ..iced::Padding::ZERO
        })
        .height(18)
        .align_y(iced::Center);
    let contents = row![status]
        .push(footer_item(footer_caption(format!("{total}台主机"))))
        .push(footer_item(footer_separator()))
        .push(footer_item(footer_caption(format!("{online}台在线"))))
        .push(footer_item(footer_separator()))
        .push(footer_item(icon(Icon::Terminal, MUTED, 18)))
        .push(footer_item(footer_caption(format!("{sessions}会话活跃"))))
        .push(Space::new().width(Fill))
        .push(theme_button(light, false))
        .spacing(0)
        .align_y(iced::Center);

    container(contents)
        .padding(iced::Padding::new(2.0))
        .height(Length::Fixed(22.0))
        .width(Fill)
        .into()
}

fn footer_item(content: Element<'static, Message>) -> Element<'static, Message> {
    container(content).padding([0, 2]).into()
}

fn footer_separator() -> Element<'static, Message> {
    container(Space::new())
        .width(1)
        .height(12)
        .style(|theme| surface(theme, BORDER, 0))
        .into()
}

fn footer_caption(value: String) -> Element<'static, Message> {
    let font = crate::config::typography();
    let free_height = 18.0 - font.size * font.line_height;
    // Bias the glyphs downward slightly without squeezing larger text.
    container(caption(value))
        .padding(iced::padding::top(free_height.clamp(0.0, 2.0)))
        .into()
}

/// Leave navigation and footer heights untouched; only the workspace ends
/// above this separator, so navigation button coordinates remain stable.
pub(super) fn workspace_footer_separator() -> Element<'static, Message> {
    column![
        Space::new().height(2),
        container(Space::new())
            .width(Fill)
            .height(1)
            .style(|theme| surface(theme, BORDER, 0)),
    ]
    .width(Fill)
    .into()
}

fn theme_button(light: bool, recover_settings: bool) -> Element<'static, Message> {
    let (glyph, color, label) = if light {
        (Icon::BulbLit, GOLD, "深色")
    } else {
        (Icon::Bulb, MUTED, "浅色")
    };
    let button = button(icon(glyph, color, 18))
        .padding(iced::Padding {
            left: 2.0,
            right: 2.0,
            ..iced::Padding::ZERO
        })
        .style(quiet)
        .on_press(Message::ToggleTheme);
    let control: Element<'static, Message> = if recover_settings {
        mouse_area(button)
            .on_right_press(Message::OpenHiddenSettings)
            .into()
    } else {
        button.into()
    };
    tooltip(
        control,
        container(caption(label))
            .padding(6)
            .style(|theme| card(theme, SIDEBAR, 5)),
        tooltip::Position::Top,
    )
    .into()
}

pub(super) fn hidden_footer(light: bool) -> Element<'static, Message> {
    container(theme_button(light, true))
        .align_x(iced::alignment::Horizontal::Right)
        .width(Fill)
        .into()
}

pub(super) fn hidden_frame(
    light: bool,
    navigation: Element<'static, Message>,
    footer: Element<'static, Message>,
) -> Element<'static, Message> {
    let content = column![
        titlebar(Page::Settings, None),
        row![navigation, drag_region(Space::new().into())].height(Fill),
        container(Space::new().height(1))
            .width(Fill)
            .style(|theme| surface(theme, BORDER, 0)),
        footer,
    ]
    .width(Fill)
    .height(Fill);
    window_frame(content.into(), light, None)
}

fn window_backdrop(light: bool) -> Element<'static, Message> {
    let asset = if light {
        include_bytes!("../../assets/window-frost.svg").as_slice()
    } else {
        include_bytes!("../../assets/window-glow.svg").as_slice()
    };
    svg(svg::Handle::from_memory(asset))
        .width(Fill)
        .height(Fill)
        .content_fit(ContentFit::Fill)
        .into()
}

pub(super) fn window_frame(
    content: Element<'_, Message>,
    light: bool,
    wallpaper: Option<super::settings::BackgroundRaster>,
) -> Element<'_, Message> {
    let mut layers = stack![window_backdrop(light)];
    if let Some(wallpaper) = wallpaper {
        layers = layers.push(Element::new(wallpaper));
    }
    layers.push(resizable(content)).into()
}

fn resizable(content: Element<'_, Message>) -> Element<'_, Message> {
    use Direction::{East, North, NorthEast, NorthWest, South, SouthEast, SouthWest, West};
    use mouse::Interaction as Cursor;
    const HANDLE: Length = Length::Fixed(4.0);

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
    let edges = column![
        top,
        row![
            edge(West, Cursor::ResizingHorizontally, HANDLE, Fill),
            Space::new().width(Fill).height(Fill),
            edge(East, Cursor::ResizingHorizontally, HANDLE, Fill)
        ]
        .height(Fill),
        bottom,
    ]
    .width(Fill)
    .height(Fill);
    stack![content, edges].into()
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
