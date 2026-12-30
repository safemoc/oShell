pub(crate) mod control;
pub(crate) mod panel;
pub(crate) mod status_dot;

use std::borrow::Borrow;

use iced::{
    Border, Color, Element, Fill, Font, Length, Pixels, Shadow, Theme, Vector,
    animation::{Animation, Easing},
    color, font,
    overlay::menu,
    theme::Palette,
    time::Duration,
    widget::{button, container, pick_list, svg, text, text_editor, text_input},
};

use crate::config;

#[derive(Clone, Copy)]
pub(crate) struct UiColor {
    dark: Color,
    light: Color,
}

impl UiColor {
    pub(crate) const fn new(dark: Color, light: Color) -> Self {
        Self { dark, light }
    }

    fn for_mode(self, light: bool) -> Color {
        if light { self.light } else { self.dark }
    }

    pub(crate) fn resolve(self, theme: &Theme) -> Color {
        let light = is_light(theme);
        let accent = theme.palette().primary;
        // Compare both variants so static roles stay unchanged.
        if self.dark == ACCENT.dark && self.light == ACCENT.light {
            accent
        } else if self.dark == ACCENT_SURFACE.dark
            && self.light == ACCENT_SURFACE.light
            && (light || accent != ACCENT.for_mode(light))
        {
            mix(
                FIELD.resolve(theme),
                accent,
                if light { 0.11 } else { 0.25 },
            )
        } else {
            let base = self.for_mode(light);
            let canvas = CANVAS.for_mode(light);
            let toned = Color {
                a: 1.0,
                ..theme.palette().background
            };
            if toned != canvas
                && [
                    CANVAS,
                    SIDEBAR,
                    HOSTS_PANEL,
                    LARGE_PANEL,
                    TERMINAL_CANVAS,
                    TERMINAL_MONITOR_PANEL,
                    PANEL,
                    FIELD,
                    BORDER,
                ]
                .iter()
                .any(|role| role.dark == self.dark && role.light == self.light)
            {
                tone_surface(base, canvas, toned)
            } else {
                base
            }
        }
    }

    pub(crate) fn text_style(self) -> impl Fn(&Theme) -> text::Style {
        move |theme| text::Style {
            color: Some(self.resolve(theme)),
        }
    }
}

impl From<Color> for UiColor {
    fn from(color: Color) -> Self {
        Self::new(color, color)
    }
}

pub(crate) const CANVAS: UiColor = UiColor::new(color!(0x101726), color!(0xffffff));
pub(crate) const SIDEBAR: UiColor = UiColor::new(color!(0x141d30), color!(0xffffff));
const LARGE_PANEL_DARK: Color = color!(0x131b2e);
pub(crate) const HOSTS_PANEL: UiColor = UiColor::new(LARGE_PANEL_DARK, color!(0xffffff));
pub(crate) const TERMINAL_CANVAS: UiColor = UiColor::new(LARGE_PANEL_DARK, color!(0xffffff));
pub(crate) const LARGE_PANEL: UiColor = UiColor::new(LARGE_PANEL_DARK, color!(0xffffff));
pub(crate) const TERMINAL_MONITOR_PANEL: UiColor = UiColor::new(color!(0x162036), color!(0xf4f7fb));
pub(crate) const PANEL: UiColor = UiColor::new(color!(0x1b253b), color!(0xf8fafc));
pub(crate) const FIELD: UiColor = UiColor::new(color!(0x222e47), color!(0xffffff));
pub(crate) const BORDER: UiColor = UiColor::new(color!(0x2e3d59), color!(0xdce4ee));
pub(crate) const MUTED: UiColor = UiColor::new(color!(0x94a3b8), color!(0x475569));
pub(crate) const TEXT: UiColor = UiColor::new(color!(0xf1f5f9), color!(0x0f172a));
pub(crate) const ACCENT: UiColor = UiColor::new(color!(0x60a5fa), color!(0x2563eb));
pub(crate) const ACCENT_SURFACE: UiColor = UiColor::new(color!(0x1e3356), color!(0xe8f0fe));
pub(crate) const RED: UiColor = UiColor::new(color!(0xf87171), color!(0xdc2626));
pub(crate) const GOLD: UiColor = UiColor::new(color!(0xfbbf24), color!(0xb45309));
pub(crate) const SUCCESS: UiColor = UiColor::new(color!(0x34d399), color!(0x15803d));
pub(super) const CLOSE_HOVER: UiColor = UiColor::new(color!(0x7f2632), color!(0xfee2e2));
pub(crate) const ON_PRIMARY: Color = color!(0xffffff);
pub(crate) const SCRIM: UiColor = UiColor::new(
    Color {
        a: 0.73,
        ..color!(0x09090b)
    },
    Color {
        a: 0.48,
        ..color!(0x252d39)
    },
);
pub(super) fn is_light(theme: &Theme) -> bool {
    !theme.extended_palette().is_dark
}

pub(crate) fn sidebar_animation() -> Animation<bool> {
    Animation::new(false)
        .duration(Duration::from_millis(360))
        .easing(Easing::Custom(|progress| {
            // Unit step response of a critically damped spring.
            let response = |time: f32| 1.0 - (1.0 + time) * (-time).exp();
            response(progress * 7.0) / response(7.0)
        }))
}

fn mix(base: Color, tint: Color, amount: f32) -> Color {
    Color::from_rgb(
        base.r + (tint.r - base.r) * amount,
        base.g + (tint.g - base.g) * amount,
        base.b + (tint.b - base.b) * amount,
    )
}

fn luminance(color: Color) -> f32 {
    fn linear(channel: f32) -> f32 {
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
}

fn contrast(left: Color, right: Color) -> f32 {
    let (a, b) = (luminance(left), luminance(right));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn ensure_contrast(color: Color, against: Color, toward: Color, minimum: f32) -> Color {
    if contrast(color, against) >= minimum {
        return color;
    }
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..16 {
        let step = (low + high) / 2.0;
        if contrast(mix(color, toward, step), against) >= minimum {
            high = step;
        } else {
            low = step;
        }
    }
    mix(color, toward, high)
}

pub(crate) fn default_accent(tone: config::PaletteTone, light: bool) -> Color {
    match tone {
        config::PaletteTone::Fog => color!(0x176691),
        config::PaletteTone::Warm => color!(0x99502e),
        _ => ACCENT.for_mode(light),
    }
}

pub(crate) fn accent_swatch(accent: config::Accent) -> Color {
    Color::from_rgb8(accent.0, accent.1, accent.2)
}

fn tone_surface(base: Color, neutral: Color, toned: Color) -> Color {
    Color {
        a: base.a,
        ..Color::from_rgb(
            (base.r + toned.r - neutral.r).clamp(0.0, 1.0),
            (base.g + toned.g - neutral.g).clamp(0.0, 1.0),
            (base.b + toned.b - neutral.b).clamp(0.0, 1.0),
        )
    }
}

pub(crate) fn theme(appearance: config::Appearance) -> Theme {
    theme_with_panel_opacity(appearance, 100)
}

pub(super) fn theme_with_panel_opacity(appearance: config::Appearance, panel_opacity: u8) -> Theme {
    let light = appearance.tone.is_light().unwrap_or(appearance.light);
    let canvas = CANVAS.for_mode(light);
    let background = match appearance.tone {
        config::PaletteTone::Neutral => canvas,
        config::PaletteTone::Ocean => color!(0x172239),
        config::PaletteTone::Fog => color!(0xf1f7fd),
        config::PaletteTone::Warm => color!(0xfcfaf6),
    };
    let field = tone_surface(FIELD.for_mode(light), canvas, background);
    let primary = appearance.accent.map_or_else(
        || default_accent(appearance.tone, light),
        |accent| {
            let accent = accent_swatch(accent);
            let endpoint = if light { Color::BLACK } else { Color::WHITE };
            ensure_contrast(accent, field, endpoint, 4.6)
        },
    );
    Theme::custom(
        if light { "oShell Light" } else { "oShell Dark" },
        Palette {
            background: Color {
                a: f32::from(panel_opacity) / 100.0,
                ..background
            },
            text: TEXT.for_mode(light),
            primary,
            success: SUCCESS.for_mode(light),
            warning: GOLD.for_mode(light),
            danger: RED.for_mode(light),
        },
    )
}

pub(crate) fn input(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let mut style = text_input::default(theme, status);
    style.background = FIELD.resolve(theme).into();
    style.border = field_border(theme, matches!(status, text_input::Status::Focused { .. }));
    style.placeholder = MUTED.resolve(theme);
    style.value = TEXT.resolve(theme);
    style.selection = ACCENT_SURFACE.resolve(theme);
    style
}

pub(crate) const SPACE_XS: u16 = 4;
pub(crate) const SPACE_SM: u16 = 8;
pub(crate) const SPACE_MD: u16 = 12;
pub(crate) const SPACE_LG: u16 = 16;
pub(crate) const SPACE_XL: u16 = 24;

pub(crate) fn leading_icon<'a, Message: 'a>(symbol: Icon, tint: UiColor) -> Element<'a, Message> {
    container(icon(symbol, tint, 16))
        .center_y((type_size(Type::Body) * config::typography().line_height).max(16.0))
        .into()
}

#[derive(Clone, Copy)]
pub(crate) enum Type {
    Small,
    Body,
    Section,
    Title,
}
pub(crate) fn type_size(role: Type) -> f32 {
    config::typography().size
        * match role {
            Type::Small => 11.0 / 13.0,
            Type::Body => 1.0,
            Type::Section => 16.0 / 13.0,
            Type::Title => 20.0 / 13.0,
        }
}

fn field_border(theme: &Theme, focused: bool) -> Border {
    Border {
        color: if focused {
            ACCENT.resolve(theme)
        } else {
            BORDER.resolve(theme)
        },
        width: 1.0,
        radius: 8.0.into(),
    }
}

pub(crate) fn ui_editor<'a, Message: Clone + 'a>(
    content: &'a text_editor::Content,
) -> text_editor::TextEditor<'a, iced::advanced::text::highlighter::PlainText, Message> {
    text_editor(content)
        .font(config::typography().font())
        .size(type_size(Type::Body))
        .line_height(line_height())
        .padding(SPACE_SM)
        .style(|theme, status| text_editor::Style {
            background: FIELD.resolve(theme).into(),
            border: field_border(theme, matches!(status, text_editor::Status::Focused { .. })),
            value: TEXT.resolve(theme),
            placeholder: MUTED.resolve(theme),
            selection: ACCENT_SURFACE.resolve(theme),
        })
}

pub(crate) fn inline_input(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let mut look = input(theme, status);
    look.background = Color::TRANSPARENT.into();
    if !matches!(status, text_input::Status::Focused { .. }) {
        look.border.width = 0.0;
    }
    look
}

pub(crate) fn line_height() -> text::LineHeight {
    text::LineHeight::Relative(config::typography().line_height)
}

pub(crate) fn ui_text<'a>(value: impl Into<String>) -> text::Text<'a> {
    raw_text(crate::i18n::localize(&value.into()))
}

/// User data (host names, notes, commands, file names) must never be translated.
pub(crate) fn raw_text<'a>(value: impl Into<String>) -> text::Text<'a> {
    text(value.into())
        .font(config::typography().font())
        .line_height(line_height())
        .shaping(text::Shaping::Advanced)
}

pub(crate) fn raw_heading<'a>(value: impl Into<String>) -> text::Text<'a> {
    raw_text(value)
        .font(Font {
            weight: font::Weight::Semibold,
            ..config::typography().font()
        })
        .style(TEXT.text_style())
}

pub(crate) fn raw_caption<'a>(value: impl Into<String>) -> text::Text<'a> {
    raw_text(value).style(MUTED.text_style())
}

pub(crate) fn ui_input<'a, Message: Clone>(
    placeholder: &str,
    value: &str,
) -> text_input::TextInput<'a, Message> {
    let placeholder = crate::i18n::localize(placeholder);
    text_input(&placeholder, value)
        .font(config::typography().font())
        .line_height(line_height())
}

pub(crate) fn ui_pick_list<'a, T, Options, Message>(
    options: Options,
    selected: Option<T>,
    on_select: impl Fn(T) -> Message + 'a,
) -> pick_list::PickList<'a, T, Options, T, Message>
where
    T: ToString + PartialEq + Clone + 'a,
    Options: Borrow<[T]> + 'a,
    Message: Clone,
{
    let menu_height = if options.borrow().len() > 6 {
        Length::Fixed(218.0)
    } else {
        Length::Shrink
    };
    pick_list(options, selected, on_select)
        .width(Fill)
        .menu_height(menu_height)
        .padding([6, 9])
        .font(config::typography().font())
        .text_size(type_size(Type::Body))
        .text_line_height(line_height())
        .text_shaping(text::Shaping::Advanced)
        .handle(pick_list::Handle::Arrow {
            size: Some(Pixels(12.0)),
        })
        .style(picker_field)
        .menu_style(picker_menu)
}

fn picker_field(theme: &Theme, status: pick_list::Status) -> pick_list::Style {
    let (background, border, handle) = match status {
        pick_list::Status::Active => (PANEL, BORDER, MUTED),
        pick_list::Status::Hovered => (FIELD, BORDER, TEXT),
        pick_list::Status::Opened { .. } => (FIELD, ACCENT, ACCENT),
    };
    pick_list::Style {
        text_color: TEXT.resolve(theme),
        placeholder_color: MUTED.resolve(theme),
        handle_color: handle.resolve(theme),
        background: background.resolve(theme).into(),
        border: Border {
            color: border.resolve(theme),
            width: 1.0,
            radius: 8.0.into(),
        },
    }
}

fn picker_menu(theme: &Theme) -> menu::Style {
    menu::Style {
        background: PANEL.resolve(theme).into(),
        border: Border {
            color: BORDER.resolve(theme),
            width: 1.0,
            radius: 8.0.into(),
        },
        text_color: TEXT.resolve(theme),
        selected_text_color: TEXT.resolve(theme),
        selected_background: ACCENT_SURFACE.resolve(theme).into(),
        shadow: Shadow {
            color: Color::BLACK.scale_alpha(if is_light(theme) { 0.13 } else { 0.32 }),
            offset: Vector::new(0.0, 4.0),
            blur_radius: 12.0,
        },
    }
}

pub(crate) fn heading<'a>(value: impl Into<String>) -> text::Text<'a> {
    ui_text(value)
        .font(Font {
            weight: font::Weight::Semibold,
            ..config::typography().font()
        })
        .style(TEXT.text_style())
}

pub(crate) fn section_heading<'a>(value: impl Into<String>) -> text::Text<'a> {
    heading(value)
        .font(Font {
            weight: font::Weight::Bold,
            ..config::typography().font()
        })
        .style(MUTED.text_style())
}

pub(crate) fn caption<'a>(value: impl Into<String>) -> text::Text<'a> {
    ui_text(value).style(MUTED.text_style())
}

pub(crate) fn surface(theme: &Theme, color: impl Into<UiColor>, radius: u8) -> container::Style {
    container::Style::default()
        .background(color.into().resolve(theme))
        .border(Border {
            radius: f32::from(radius).into(),
            ..Border::default()
        })
}

pub(crate) fn card(theme: &Theme, color: UiColor, radius: u8) -> container::Style {
    container::Style {
        border: Border {
            color: BORDER.resolve(theme),
            width: 1.0,
            radius: f32::from(radius).into(),
        },
        ..surface(theme, color, radius)
    }
}

fn painted(
    theme: &Theme,
    status: button::Status,
    background: Option<Color>,
    hover: Color,
    pressed: Color,
    text_color: Color,
) -> button::Style {
    let background = match status {
        button::Status::Hovered => Some(hover),
        button::Status::Pressed => Some(pressed),
        _ => background,
    };
    let mut style = button::Style {
        background: background.map(Into::into),
        text_color,
        border: Border {
            radius: 8.0.into(),
            ..Border::default()
        },
        ..button::Style::default()
    };
    if status == button::Status::Disabled {
        style = style.with_background(BORDER.resolve(theme));
        style.text_color = MUTED.resolve(theme);
    }
    style
}

pub(crate) fn primary(theme: &Theme, status: button::Status) -> button::Style {
    let accent = ACCENT.resolve(theme);
    let (base, hover, pressed) = if accent == ACCENT.for_mode(is_light(theme)) {
        (color!(0x2563eb), color!(0x1d4ed8), color!(0x1e40af))
    } else {
        let base = ensure_contrast(accent, ON_PRIMARY, Color::BLACK, 4.6);
        (
            base,
            mix(base, Color::BLACK, 0.12),
            mix(base, Color::BLACK, 0.22),
        )
    };
    painted(theme, status, Some(base), hover, pressed, ON_PRIMARY)
}
pub(crate) fn secondary(theme: &Theme, status: button::Status) -> button::Style {
    let field = FIELD.resolve(theme);
    let border = BORDER.resolve(theme);
    let light = is_light(theme);
    let (hover, pressed) = if light {
        (mix(field, border, 0.42), mix(field, border, 0.72))
    } else {
        (mix(field, border, 0.55), mix(field, border, 0.85))
    };
    let mut style = painted(theme, status, Some(field), hover, pressed, TEXT.resolve(theme));
    if status != button::Status::Disabled {
        style.border.color = border;
        style.border.width = 1.0;
    }
    style
}
pub(crate) fn selected(theme: &Theme, status: button::Status) -> button::Style {
    let light = is_light(theme);
    let accent = ACCENT.resolve(theme);
    let base = ACCENT_SURFACE.resolve(theme);
    let hover = if !light && accent == ACCENT.for_mode(light) {
        color!(0x253e68)
    } else {
        mix(base, accent, 0.12)
    };
    let pressed = mix(hover, accent, 0.12);
    let mut style = painted(
        theme,
        status,
        Some(base),
        hover,
        pressed,
        if light {
            ensure_contrast(accent, hover, Color::BLACK, 4.5)
        } else {
            TEXT.resolve(theme)
        },
    );
    if status != button::Status::Disabled {
        style.border.color = mix(BORDER.resolve(theme), accent, if light { 0.28 } else { 0.36 });
        style.border.width = 1.0;
    }
    style
}
pub(crate) fn quiet(theme: &Theme, status: button::Status) -> button::Style {
    let light = is_light(theme);
    let hover = UiColor::new(color!(0x222e47), color!(0xe8eef6)).resolve(theme);
    let pressed = UiColor::new(color!(0x2b3a59), color!(0xdce5f2)).resolve(theme);
    let text_color = if matches!(status, button::Status::Hovered | button::Status::Pressed) {
        TEXT.resolve(theme)
    } else if light {
        MUTED.resolve(theme)
    } else {
        MUTED.resolve(theme)
    };
    painted(theme, status, None, hover, pressed, text_color)
}

#[derive(Clone, Copy)]
pub(crate) enum Icon {
    Plus,
    Check,
    Server,
    Tag,
    Star,
    StarFilled,
    Clock,
    Offline,
    More,
    Trash,
    Download,
    ArrowDownToLine,
    Key,
    Refresh,
    Sort,
    List,
    Grid,
    Fold,
    Unfold,
    ChevronDown,
    Search,
    Close,
    Terminal,
    Folder,
    FolderMove,
    Split,
    Activity,
    Pause,
    Play,
    Pencil,
    Clipboard,
    Copy,
    CopyPlus,
    Code,
    Notebook,
    Database,
    Sparkles,
    Tools,
    Tasks,
    Settings,
    Sliders,
    Keyboard,
    Shield,
    Cloud,
    Link,
    Info,
    Chevron,
    ChevronUp,
    ChevronLeft,
    Minimize,
    Maximize,
    WindowClose,
    Bulb,
    BulbLit,
}

pub(crate) fn icon<'a, M: 'a>(kind: Icon, color: impl Into<UiColor>, size: u32) -> Element<'a, M> {
    let color = color.into();
    let path = match kind {
        Icon::Plus => "M12 5v14M5 12h14",
        Icon::Check => "m5 12 4 4L19 6",
        Icon::Server => "M4 3h16v7H4zM4 14h16v7H4zM8 7h.01M8 18h.01M13 7h4M13 18h4",
        Icon::Tag => "M3 4h8l10 10-7 7L3 10zM7.5 8h.01",
        Icon::Star | Icon::StarFilled => {
            "m12 3 2.8 5.7 6.2.9-4.5 4.4 1.1 6.2-5.6-2.9-5.6 2.9 1.1-6.2L3 9.6l6.2-.9z"
        }
        Icon::Clock => "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0zM12 7v5l3 2",
        Icon::Offline => "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0zM6 18 18 6",
        Icon::More => "M5 12h.1M12 12h.1M19 12h.1",
        Icon::Trash => "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 10v7m4-7v7",
        Icon::Download => "M12 3v12m-4-4 4 4 4-4M4 15v5h16v-5",
        Icon::ArrowDownToLine => "M12 3v12m-4-4 4 4 4-4M5 20h14",
        Icon::Key => "M13 8a5 5 0 1 1-10 0 5 5 0 0 1 10 0zm-1 4 8 8m-2-2 3-3m-5 1 2-2",
        Icon::Refresh => "M20 4v5h-5M4 20v-5h5M20 9a8 8 0 0 0-14-3m-2 9a8 8 0 0 0 14 3",
        Icon::Sort => "M8 20V4m-4 4 4-4 4 4m4-4v16m-4-4 4 4 4-4",
        Icon::List => "M9 6h11M9 12h11M9 18h11M4 6h.1M4 12h.1M4 18h.1",
        Icon::Grid => "M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z",
        Icon::Fold => "m8 5 4 4 4-4m-8 14 4-4 4 4",
        Icon::Unfold => "m8 9 4-4 4 4m-8 6 4 4 4-4",
        Icon::ChevronDown => "m6 9 6 6 6-6",
        Icon::Search => "M15.5 15.5 21 21M17 10.5a6.5 6.5 0 1 1-13 0 6.5 6.5 0 0 1 13 0z",
        Icon::Close | Icon::WindowClose => "M6 6l12 12M18 6 6 18",
        Icon::Terminal => "M4 5h16v14H4zM8 9l3 3-3 3m6 0h3",
        Icon::Folder => {
            "M3 19V6a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v11a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1z"
        }
        Icon::FolderMove => "M3 8V6h6l2 2h10v12H3v-3m0-4h11m-3-3 3 3-3 3",
        Icon::Split => "M4 4h16v16H4zM12 4v16",
        Icon::Activity => "M2 12h5l3-8 4 16 3-8h5",
        Icon::Pause => "M9 5v14m6-14v14",
        Icon::Play => "m8 5 11 7-11 7z",
        Icon::Pencil => "m4 16-1 5 5-1L21 7l-4-4L4 16zm10-10 4 4M4 16l4 4",
        Icon::Clipboard => "M8 5H5v16h14V5h-3m-8-2h8v5H8zM8 12h8m-8 4h6",
        Icon::Copy => "M8 8h12v12H8zM16 4H4v12",
        Icon::CopyPlus => "M8 8h12v12H8zM16 4H4v12m7-2h6m-3-3v6",
        Icon::Code => "m8 6-6 6 6 6m8-12 6 6-6 6m-3-12-2 12",
        Icon::Notebook => {
            "M6 3h12a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6zm-3 4h5m-5 5h5m-5 5h5m3-8h5m-5 4h5"
        }
        Icon::Database => {
            "M20 6a8 3 0 1 1-16 0 8 3 0 1 1 16 0zM4 6v12a8 3 0 0 0 16 0V6M4 12a8 3 0 0 0 16 0"
        }
        Icon::Sparkles => {
            "M10 4l2.1 5.9L18 12l-5.9 2.1L10 20l-2.1-5.9L2 12l5.9-2.1zM19 3v6m-3-3h6m-3 10v4m-2-2h4"
        }
        Icon::Tools => {
            "M12 3 3.5 7.5v9L12 21l8.5-4.5v-9zM3.5 7.5 12 12l8.5-4.5M12 12v9M8 5l8.5 4.5"
        }
        Icon::Tasks => "m3 6 2 2 4-4m3 2h9M3 13h5m4 0h9M3 19h5m4 0h9",
        Icon::Settings => {
            "M9.5 3h5l.6 2.1 2 .9 2-.8 2.5 4.3-1.5 1.5v2l1.5 1.5-2.5 4.3-2-.8-2 .9-.6 2.1h-5l-.6-2.1-2-.9-2 .8-2.5-4.3 1.5-1.5v-2L2.4 9.5l2.5-4.3 2 .8 2-.9zM15 12a3 3 0 1 0-6 0 3 3 0 1 0 6 0z"
        }
        Icon::Sliders => "M4 6h4m4 0h8M4 12h10m4 0h2M4 18h2m4 0h10M8 4v4m6 2v4m-8 2v4",
        Icon::Keyboard => "M3 6h18v12H3zM7 10h.01m3.5 0h.01m3.5 0h.01m3.5 0h.01M7 14h.01m3.5 0h7",
        Icon::Shield => "M12 3l7 3v5c0 5-3 8-7 10-4-2-7-5-7-10V6zM9 12l2 2 4-4",
        Icon::Cloud => "M7 18a4 4 0 0 1 0-8 5 5 0 0 1 9.7 1.2A3.5 3.5 0 0 1 17 18z",
        Icon::Link => {
            "M10 13a5 5 0 0 0 7 0l2-2a5 5 0 0 0-7-7l-1 1M14 11a5 5 0 0 0-7 0l-2 2a5 5 0 0 0 7 7l1-1"
        }
        Icon::Info => "M20 12a8 8 0 1 1-16 0 8 8 0 0 1 16 0zM12 11v5m0-8h.01",
        Icon::Chevron => "m9 6 6 6-6 6",
        Icon::ChevronUp => "m6 15 6-6 6 6",
        Icon::ChevronLeft => "m15 6-6 6 6 6",
        Icon::Minimize => "M6 14h12",
        Icon::Maximize => "M6 6h12v12H6z",
        Icon::Bulb | Icon::BulbLit => "M9.5 17v-1.8a4.8 4.8 0 1 1 5 0V17zM10 20h4",
    };
    let rays = if matches!(kind, Icon::BulbLit) {
        "M12 1.5v1M5 4.5l.8.8m13.2-.8-.8.8M2 10h1.5m17 0H22M4.5 16l1-.7m13 0 1 .7M7.5 21.5l.6-1m7.8 0 .6 1"
    } else {
        ""
    };
    let markup = if matches!(kind, Icon::Plus) {
        // A filled cross avoids subpixel loss of one arm at small icon sizes.
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="white" d="M10.5 4h3v6.5H20v3h-6.5V20h-3v-6.5H4v-3h6.5z"/></svg>"#.to_owned()
    } else if matches!(kind, Icon::Maximize) {
        // Align the frame to the 16px icon grid so its color stays crisp.
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="white" fill-rule="evenodd" d="M6 6h12v12H6zM7.5 7.5v9h9v-9z"/></svg>"#.to_owned()
    } else if matches!(kind, Icon::Minimize) {
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="white" d="M6 13.5h12V15H6z"/></svg>"#.to_owned()
    } else if matches!(kind, Icon::WindowClose) {
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M6.75 6.75l10.5 10.5M17.25 6.75 6.75 17.25" stroke="white" fill="none" stroke-width="1.5" stroke-linecap="round"/></svg>"#.to_owned()
    } else if matches!(kind, Icon::StarFilled) {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="white" d="{path}"/></svg>"#
        )
    } else {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="{path}{rays}" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        )
    };
    svg(svg::Handle::from_memory(markup.into_bytes()))
        .width(size)
        .height(size)
        .style(move |theme, _| svg::Style {
            color: Some(color.resolve(theme)),
        })
        .into()
}

#[cfg(test)]
mod appearance_tests {
    use super::*;

    #[test]
    fn light_workspace_matches_monitor_background() {
        let light = theme(config::Appearance {
            light: true,
            tone: config::PaletteTone::Neutral,
            accent: None,
        });
        for role in [CANVAS, SIDEBAR, HOSTS_PANEL, TERMINAL_CANVAS, LARGE_PANEL] {
            assert_eq!(role.resolve(&light), Color::WHITE);
        }
    }

    #[test]
    fn light_presets_keep_controls_legible_on_tinted_surfaces() {
        for tone in [
            config::PaletteTone::Neutral,
            config::PaletteTone::Fog,
            config::PaletteTone::Warm,
        ] {
            let theme = theme(config::Appearance {
                light: true,
                tone,
                accent: None,
            });
            assert!(contrast(MUTED.resolve(&theme), SIDEBAR.resolve(&theme)) >= 4.5);
            assert!(contrast(ACCENT.resolve(&theme), FIELD.resolve(&theme)) >= 4.5);
            for status in [button::Status::Active, button::Status::Hovered] {
                let selected = selected(&theme, status);
                let Some(iced::Background::Color(fill)) = selected.background else {
                    panic!("selection needs a solid fill");
                };
                assert!(contrast(selected.text_color, fill) >= 4.5);
                assert_eq!(
                    secondary(&theme, status).border.color,
                    BORDER.resolve(&theme)
                );
            }
        }
    }

    #[test]
    fn picker_uses_rounded_themed_surfaces() {
        for theme in [Theme::Dark, Theme::Light] {
            let base = picker_field(&theme, pick_list::Status::Active);
            let opened = picker_field(&theme, pick_list::Status::Opened { is_hovered: false });
            let menu = picker_menu(&theme);
            assert_eq!(base.border.radius, 8.0.into());
            assert_eq!(menu.border.radius, base.border.radius);
            assert_eq!(base.background, menu.background);
            assert_ne!(base.border.color, opened.border.color);
            assert_ne!(menu.background, menu.selected_background);
        }
    }

    #[test]
    fn additional_themes_change_surfaces_without_overriding_custom_accents() {
        for tone in [
            config::PaletteTone::Ocean,
            config::PaletteTone::Fog,
            config::PaletteTone::Warm,
        ] {
            let light = tone.is_light().unwrap();
            let accent = Some(config::Accent(0, 128, 255));
            let themed = theme(config::Appearance {
                light,
                tone,
                accent,
            });
            let neutral = theme(config::Appearance {
                light,
                accent,
                ..config::Appearance::default()
            });
            assert_eq!(is_light(&themed), light);
            assert_ne!(PANEL.resolve(&themed), PANEL.resolve(&neutral));
            assert!(contrast(ACCENT.resolve(&themed), FIELD.resolve(&themed)) >= 4.5);
        }
    }

    #[test]
    fn custom_accents_are_readable_and_keep_theme_roles() {
        for light in [false, true] {
            for accent in [
                config::Accent(0, 0, 0),
                config::Accent(255, 255, 255),
                config::Accent(0, 128, 255),
            ] {
                let themed = theme(config::Appearance {
                    light,
                    accent: Some(accent),
                    ..config::Appearance::default()
                });
                assert_eq!(is_light(&themed), light);
                assert!(contrast(ACCENT.resolve(&themed), FIELD.resolve(&themed)) >= 4.5);
                let button = primary(&themed, button::Status::Active);
                let Some(iced::Background::Color(base)) = button.background else {
                    panic!("primary button needs a solid fill");
                };
                assert!(contrast(base, button.text_color) >= 4.5);
                assert_eq!(RED.for_mode(light), RED.resolve(&themed));
            }
        }
    }
}
