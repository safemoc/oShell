use iced::{
    Border, ContentFit, Element, Fill, Length, Pixels, Size, Task, Theme, color, mouse,
    widget::{
        Space, button, column, container, image, mouse_area, row, scrollable, stack, tooltip,
    },
    window::{self, Direction},
};

use super::{
    APP_NAME, Message, Page,
    style::{
        ACCENT, ACCENT_SURFACE, BORDER, CLOSE_HOVER, FIELD, GOLD, Icon, MUTED, SIDEBAR, TEXT,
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
        min_size: Some(Size::new(592.0 + extra, 364.0 + extra)),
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
        // Cool frosted slate Z0 so pure-white Z3 cards lift crisply.
        let frost = color!(0xedf2f7);
        iced::Color {
            r: frost.r * 0.85 + palette.background.r * 0.15,
            g: frost.g * 0.85 + palette.background.g * 0.15,
            b: frost.b * 0.85 + palette.background.b * 0.15,
            a: 0.94,
        }
    } else {
        // Deep midnight slate Z0 (#090e1a) so Z3 cards (#131b2e) elevate clearly.
        let base = color!(0x090e1a);
        iced::Color {
            r: base.r * 0.85 + palette.background.r * 0.15,
            g: base.g * 0.85 + palette.background.g * 0.15,
            b: base.b * 0.85 + palette.background.b * 0.15,
            a: 1.0,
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
        button::Status::Hovered => style.with_background(color!(0xe2e8f0)),
        button::Status::Pressed => style.with_background(color!(0xcbd5e1)),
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
    let icon_tint = if active { ACCENT } else { MUTED };
    let glyph: Element<'static, Message> = if badge == 0 {
        icon(glyph, icon_tint, NAVIGATION_ICON_SIZE).into()
    } else {
        let badge = container(
            caption(badge.to_string())
                .size(9)
                .style(ACCENT.text_style()),
        )
        .padding([0, 2])
        .style(|theme| surface(theme, ACCENT_SURFACE, 5));
        stack![
            container(icon(glyph, icon_tint, NAVIGATION_ICON_SIZE))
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
        content = content.push(if active {
            heading(label)
        } else {
            caption(label).style(TEXT.text_style())
        });
    }
    let entry = button(content)
        .width(Fill)
        .padding(padding)
        .style(move |theme, status| {
            if active {
                return selected(theme, status);
            }
            interaction_background(theme, quiet(theme, status), status)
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
    container(Space::new())
        .width(Fill)
        .height(1)
        .style(|theme| surface(theme, BORDER, 0))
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

pub(super) fn hidden_frame<'a>(
    page: Page,
    light: bool,
    navigation: Element<'static, Message>,
    body: Element<'a, Message>,
    footer: Element<'static, Message>,
) -> Element<'a, Message> {
    let content = column![
        titlebar(page, None),
        row![navigation, body].height(Fill),
        container(Space::new().height(1))
            .width(Fill)
            .style(|theme| surface(theme, BORDER, 0)),
        footer,
    ]
    .width(Fill)
    .height(Fill);
    window_frame(content.into(), light, None)
}

struct GlowStop {
    offset: f32,
    rgb: [f32; 3],
    alpha: f32,
}

struct RadialGlow {
    center: (f32, f32),
    radius: (f32, f32),
    stops: &'static [GlowStop],
}

impl RadialGlow {
    fn sample(&self, x: f32, y: f32) -> ([f32; 3], f32) {
        let dx = (x - self.center.0) / self.radius.0;
        let dy = (y - self.center.1) / self.radius.1;
        let t = (dx * dx + dy * dy).sqrt().min(1.0);
        for pair in self.stops.windows(2) {
            let [a, b] = pair else { continue };
            if t <= b.offset {
                let span = (b.offset - a.offset).max(f32::EPSILON);
                let factor = ((t - a.offset) / span).clamp(0.0, 1.0);
                let lerp = |u: f32, v: f32| u + (v - u) * factor;
                return (
                    [
                        lerp(a.rgb[0], b.rgb[0]),
                        lerp(a.rgb[1], b.rgb[1]),
                        lerp(a.rgb[2], b.rgb[2]),
                    ],
                    lerp(a.alpha, b.alpha),
                );
            }
        }
        let last = self.stops.last().expect("radial glow stops");
        (last.rgb, last.alpha)
    }
}

const fn stop(offset: f32, hex: u32, alpha: f32) -> GlowStop {
    GlowStop {
        offset,
        rgb: [
            ((hex >> 16) & 0xff) as f32 / 255.0,
            ((hex >> 8) & 0xff) as f32 / 255.0,
            (hex & 0xff) as f32 / 255.0,
        ],
        alpha,
    }
}

const DARK_GLOWS: &[RadialGlow] = &[
    RadialGlow {
        center: (60.0, 40.0),
        radius: (1320.0, 960.0),
        stops: &[
            stop(0.0, 0x818cf8, 0.34),
            stop(0.32, 0x6366f1, 0.20),
            stop(0.68, 0x4f46e5, 0.08),
            stop(1.0, 0x4f46e5, 0.0),
        ],
    },
    RadialGlow {
        center: (1040.0, 80.0),
        radius: (1160.0, 860.0),
        stops: &[
            stop(0.0, 0x38bdf8, 0.28),
            stop(0.38, 0x0ea5e9, 0.16),
            stop(0.72, 0x0284c7, 0.05),
            stop(1.0, 0x0284c7, 0.0),
        ],
    },
    RadialGlow {
        center: (160.0, 720.0),
        radius: (1080.0, 820.0),
        stops: &[
            stop(0.0, 0xc084fc, 0.22),
            stop(0.40, 0xa855f7, 0.12),
            stop(0.75, 0x7e22ce, 0.04),
            stop(1.0, 0x7e22ce, 0.0),
        ],
    },
    RadialGlow {
        center: (1060.0, 720.0),
        radius: (1140.0, 840.0),
        stops: &[
            stop(0.0, 0x22c55e, 0.22),
            stop(0.42, 0x14b8a6, 0.12),
            stop(0.75, 0x0f766e, 0.04),
            stop(1.0, 0x0f766e, 0.0),
        ],
    },
];

const LIGHT_GLOWS: &[RadialGlow] = &[
    RadialGlow {
        center: (60.0, 40.0),
        radius: (1320.0, 960.0),
        stops: &[
            stop(0.0, 0x818cf8, 0.30),
            stop(0.32, 0xa5b4fc, 0.18),
            stop(0.68, 0xc7d2fe, 0.07),
            stop(1.0, 0xc7d2fe, 0.0),
        ],
    },
    RadialGlow {
        center: (1040.0, 80.0),
        radius: (1160.0, 860.0),
        stops: &[
            stop(0.0, 0x38bdf8, 0.28),
            stop(0.38, 0x7dd3fc, 0.16),
            stop(0.72, 0xbae6fd, 0.06),
            stop(1.0, 0xbae6fd, 0.0),
        ],
    },
    RadialGlow {
        center: (160.0, 720.0),
        radius: (1080.0, 820.0),
        stops: &[
            stop(0.0, 0xe879f9, 0.20),
            stop(0.40, 0xf0abfc, 0.11),
            stop(0.75, 0xf5d0fe, 0.04),
            stop(1.0, 0xf5d0fe, 0.0),
        ],
    },
    RadialGlow {
        center: (1060.0, 720.0),
        radius: (1140.0, 840.0),
        stops: &[
            stop(0.0, 0x2dd4bf, 0.24),
            stop(0.42, 0x5eead4, 0.13),
            stop(0.75, 0x99f6e4, 0.05),
            stop(1.0, 0x99f6e4, 0.0),
        ],
    },
];

fn rasterize_backdrop(glows: &[RadialGlow]) -> image::Handle {
    // A compact texture fits in a single GPU atlas slot and scales smoothly at any window size,
    // avoiding full-window SVG re-rasterization and atlas fragmentation artifacts during resize.
    const WIDTH: u32 = 256;
    const HEIGHT: u32 = 192;
    const BAYER: [[f32; 4]; 4] = [
        [0.0, 8.0, 2.0, 10.0],
        [12.0, 4.0, 14.0, 6.0],
        [3.0, 11.0, 1.0, 9.0],
        [15.0, 7.0, 13.0, 5.0],
    ];

    let mut rgba = Vec::with_capacity((WIDTH * HEIGHT * 4) as usize);
    for y in 0..HEIGHT {
        let vy = ((y as f32 + 0.5) / HEIGHT as f32) * 760.0;
        for x in 0..WIDTH {
            let vx = ((x as f32 + 0.5) / WIDTH as f32) * 1120.0;
            let (mut pr, mut pg, mut pb, mut a) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
            for glow in glows {
                let (rgb, ga) = glow.sample(vx, vy);
                let inv = 1.0 - ga;
                pr = rgb[0] * ga + pr * inv;
                pg = rgb[1] * ga + pg * inv;
                pb = rgb[2] * ga + pb * inv;
                a = ga + a * inv;
            }
            let (r, g, b) = if a > 0.0 {
                (pr / a, pg / a, pb / a)
            } else {
                (0.0, 0.0, 0.0)
            };
            let dither = (BAYER[(y & 3) as usize][(x & 3) as usize] - 7.5) / 16.0;
            let encode = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + dither).clamp(0.0, 255.0) as u8;
            rgba.extend_from_slice(&[encode(r), encode(g), encode(b), encode(a)]);
        }
    }
    image::Handle::from_rgba(WIDTH, HEIGHT, rgba)
}

fn window_backdrop(light: bool) -> Element<'static, Message> {
    static DARK: std::sync::LazyLock<image::Handle> =
        std::sync::LazyLock::new(|| rasterize_backdrop(DARK_GLOWS));
    static LIGHT: std::sync::LazyLock<image::Handle> =
        std::sync::LazyLock::new(|| rasterize_backdrop(LIGHT_GLOWS));
    let handle = if light { LIGHT.clone() } else { DARK.clone() };
    image(handle)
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
