pub(crate) mod control;
pub(crate) mod panel;
pub(crate) mod status_dot;

use std::borrow::Borrow;

use iced::{
    Border, Color, Element, Fill, Font, Length, Pixels, Point, Rectangle, Renderer, Shadow, Theme,
    Vector,
    animation::{Animation, Easing},
    color, font, mouse,
    overlay::menu,
    theme::Palette,
    time::Duration,
    widget::{button, canvas, container, pick_list, svg, text, text_editor, text_input},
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
    let mut style = painted(
        theme,
        status,
        Some(field),
        hover,
        pressed,
        TEXT.resolve(theme),
    );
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
        style.border.color = mix(
            BORDER.resolve(theme),
            accent,
            if light { 0.28 } else { 0.36 },
        );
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
    if matches!(kind, Icon::Plus) {
        return canvas(PlusGlyph { color }).width(size).height(size).into();
    }
    let body: &'static str = match kind {
        Icon::Plus => unreachable!(),
        Icon::Check => {
            r#"<path d="M20 6.5 9.5 17 4.5 12" stroke="white" fill="none" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::Server => {
            r#"<rect x="3" y="3" width="18" height="7" rx="2" stroke="white" fill="none" stroke-width="1.75"/><rect x="3" y="14" width="18" height="7" rx="2" stroke="white" fill="none" stroke-width="1.75"/><circle cx="7" cy="6.5" r="1.15" fill="white"/><circle cx="7" cy="17.5" r="1.15" fill="white"/><path d="M12.5 6.5h4.5M12.5 17.5h4.5" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round"/>"#
        }
        Icon::Tag => {
            r#"<path d="M12.586 2.586A2 2 0 0 0 11.172 2H4a2 2 0 0 0-2 2v7.172a2 2 0 0 0 .586 1.414l8.704 8.704a2.426 2.426 0 0 0 3.42 0l6.58-6.58a2.426 2.426 0 0 0 0-3.42z" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/><circle cx="7.5" cy="7.5" r="1.25" fill="white"/>"#
        }
        Icon::Star => {
            r#"<path d="M11.525 2.295a.53.53 0 0 1 .95 0l2.31 4.679a2.123 2.123 0 0 0 1.595 1.16l5.166.756a.53.53 0 0 1 .294.904l-3.736 3.638a2.123 2.123 0 0 0-.611 1.878l.882 5.14a.53.53 0 0 1-.771.56l-4.618-2.428a2.122 2.122 0 0 0-1.973 0L6.396 21.01a.53.53 0 0 1-.77-.56l.881-5.139a2.122 2.122 0 0 0-.611-1.879L2.16 9.795a.53.53 0 0 1 .294-.906l5.165-.755a2.122 2.122 0 0 0 1.597-1.16z" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::StarFilled => {
            r#"<path d="M11.525 2.295a.53.53 0 0 1 .95 0l2.31 4.679a2.123 2.123 0 0 0 1.595 1.16l5.166.756a.53.53 0 0 1 .294.904l-3.736 3.638a2.123 2.123 0 0 0-.611 1.878l.882 5.14a.53.53 0 0 1-.771.56l-4.618-2.428a2.122 2.122 0 0 0-1.973 0L6.396 21.01a.53.53 0 0 1-.77-.56l.881-5.139a2.122 2.122 0 0 0-.611-1.879L2.16 9.795a.53.53 0 0 1 .294-.906l5.165-.755a2.122 2.122 0 0 0 1.597-1.16z" fill="white" stroke="white" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::Clock => {
            r#"<circle cx="12" cy="12" r="9" stroke="white" fill="none" stroke-width="1.75"/><path d="M12 7v5l3.2 2" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::Offline => {
            r#"<circle cx="12" cy="12" r="9" stroke="white" fill="none" stroke-width="1.75"/><path d="m5.7 18.3 12.6-12.6" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round"/>"#
        }
        Icon::More => {
            r#"<circle cx="5.5" cy="12" r="1.5" fill="white"/><circle cx="12" cy="12" r="1.5" fill="white"/><circle cx="18.5" cy="12" r="1.5" fill="white"/>"#
        }
        Icon::Trash => {
            r#"<path d="M3.5 6h17M18.5 6v13a2 2 0 0 1-2 2h-9a2 2 0 0 1-2-2V6M8.5 6V4.2A1.7 1.7 0 0 1 10.2 2.5h3.6a1.7 1.7 0 0 1 1.7 1.7V6M10 10.5v6M14 10.5v6" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::Download => {
            r#"<path d="M12 3.5v11.5m-4-4 4 4 4-4M20.5 15v3.5a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2V15" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::ArrowDownToLine => {
            r#"<path d="M12 3.5v11.5m-4-4 4 4 4-4M5 20h14" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::Key => {
            r#"<path d="M2.586 17.414A2 2 0 0 0 2 18.828V21a1 1 0 0 0 1 1h3a1 1 0 0 0 1-1v-1a1 1 0 0 1 1-1h1a1 1 0 0 0 1-1v-1a1 1 0 0 1 1-1h.172a2 2 0 0 0 1.414-.586l.814-.814a6.5 6.5 0 1 0-4-4z" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/><circle cx="16.5" cy="7.5" r="1.15" fill="white"/>"#
        }
        Icon::Refresh => {
            r#"<path d="M3 12a9 9 0 0 1 15.36-6.36L21 8M21 3v5h-5M21 12a9 9 0 0 1-15.36 6.36L3 16M8 16H3v5" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::Sort => {
            r#"<path d="m20.5 15.5-3.5 3.5-3.5-3.5M17 19V5M3.5 8.5 7 5l3.5 3.5M7 5v14" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::List => {
            r#"<circle cx="4.5" cy="6" r="1.25" fill="white"/><circle cx="4.5" cy="12" r="1.25" fill="white"/><circle cx="4.5" cy="18" r="1.25" fill="white"/><path d="M9 6h11M9 12h11M9 18h11" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round"/>"#
        }
        Icon::Grid => {
            r#"<rect x="3.5" y="3.5" width="6.5" height="6.5" rx="1.6" stroke="white" fill="none" stroke-width="1.75"/><rect x="14" y="3.5" width="6.5" height="6.5" rx="1.6" stroke="white" fill="none" stroke-width="1.75"/><rect x="3.5" y="14" width="6.5" height="6.5" rx="1.6" stroke="white" fill="none" stroke-width="1.75"/><rect x="14" y="14" width="6.5" height="6.5" rx="1.6" stroke="white" fill="none" stroke-width="1.75"/>"#
        }
        Icon::Fold => {
            r#"<path d="m7.5 4.5 4.5 4.5 4.5-4.5m-9 15 4.5-4.5 4.5 4.5" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::Unfold => {
            r#"<path d="m7.5 9 4.5-4.5L16.5 9m-9 6 4.5 4.5 4.5-4.5" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::ChevronDown => {
            r#"<path d="m6 9 6 6 6-6" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::Search => {
            r#"<circle cx="10.8" cy="10.8" r="6.3" stroke="white" fill="none" stroke-width="1.75"/><path d="m15.3 15.3 5.2 5.2" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round"/>"#
        }
        Icon::Close => {
            r#"<path d="M6.5 6.5 17.5 17.5M17.5 6.5 6.5 17.5" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round"/>"#
        }
        Icon::WindowClose => {
            r#"<path d="M6.75 6.75l10.5 10.5M17.25 6.75 6.75 17.25" stroke="white" fill="none" stroke-width="1.5" stroke-linecap="round"/>"#
        }
        Icon::Terminal => {
            r#"<rect x="3" y="4" width="18" height="16" rx="2.5" stroke="white" fill="none" stroke-width="1.75"/><path d="m7.5 9.5 3 2.5-3 2.5m5.5 0h3.5" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::Folder => {
            r#"<path d="M3 18a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.8a2 2 0 0 1-1.6-.8l-.8-1.2A2 2 0 0 0 7.2 3.2H5A2 2 0 0 0 3 5.2z" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::FolderMove => {
            r#"<path d="M3 8.5V5.5a2 2 0 0 1 2-2h3.5l2 2H19a2 2 0 0 1 2 2V18a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-1.5M3 13h10.5m-3-3 3 3-3 3" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::Split => {
            r#"<rect x="3" y="4" width="18" height="16" rx="2.5" stroke="white" fill="none" stroke-width="1.75"/><path d="M12 4v16" stroke="white" fill="none" stroke-width="1.75"/>"#
        }
        Icon::Activity => {
            r#"<path d="M2.5 12h4.5l2.8-7.5 4.4 15 2.8-7.5h4.5" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::Pause => {
            r#"<rect x="6.5" y="5" width="3.5" height="14" rx="1" stroke="white" fill="none" stroke-width="1.75"/><rect x="14" y="5" width="3.5" height="14" rx="1" stroke="white" fill="none" stroke-width="1.75"/>"#
        }
        Icon::Play => {
            r#"<path d="M7 5.2a1 1 0 0 1 1.53-.85l10.5 6.8a1 1 0 0 1 0 1.7l-10.5 6.8A1 1 0 0 1 7 18.8z" stroke="white" fill="none" stroke-width="1.75" stroke-linejoin="round"/>"#
        }
        Icon::Pencil => {
            r#"<path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497zM15 5l4 4" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::Clipboard => {
            r#"<rect x="8.5" y="2.5" width="7" height="3.5" rx="1" stroke="white" fill="none" stroke-width="1.75"/><path d="M15.5 4H18a2 2 0 0 1 2 2v13a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2.5M8.5 11.5h7M8.5 15.5h5" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::Copy => {
            r#"<rect x="8.5" y="8.5" width="12.5" height="12.5" rx="2" stroke="white" fill="none" stroke-width="1.75"/><path d="M5 15.5H4.5a2 2 0 0 1-2-2v-9a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2V5" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round"/>"#
        }
        Icon::CopyPlus => {
            r#"<rect x="8.5" y="8.5" width="12.5" height="12.5" rx="2" stroke="white" fill="none" stroke-width="1.75"/><path d="M5 15.5H4.5a2 2 0 0 1-2-2v-9a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2V5M14.75 12v5.5M12 14.75h5.5" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round"/>"#
        }
        Icon::Code => {
            r#"<path d="m8 6-6 6 6 6m8-12 6 6-6 6m-2.5-13-3 14" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::Notebook => {
            r#"<rect x="5" y="3" width="15" height="18" rx="2" stroke="white" fill="none" stroke-width="1.75"/><path d="M2.5 7H5M2.5 12H5M2.5 17H5M9.5 8.5h6M9.5 12.5h6M9.5 16.5h4" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round"/>"#
        }
        Icon::Database => {
            r#"<ellipse cx="12" cy="5.5" rx="8" ry="3" stroke="white" fill="none" stroke-width="1.75"/><path d="M4 5.5v13c0 1.66 3.58 3 8 3s8-1.34 8-3v-13M4 12c0 1.66 3.58 3 8 3s8-1.34 8-3" stroke="white" fill="none" stroke-width="1.75"/>"#
        }
        Icon::Sparkles => {
            r#"<path d="M10 4l2.1 5.9L18 12l-5.9 2.1L10 20l-2.1-5.9L2 12l5.9-2.1zM19 3v6m-3-3h6m-3 10v4m-2-2h4" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::Tools => {
            r#"<path d="M12 3 3.5 7.5v9L12 21l8.5-4.5v-9zM3.5 7.5 12 12l8.5-4.5M12 12v9M8 5l8.5 4.5" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::Tasks => {
            r#"<path d="m3.5 6.5 2 2 3.5-3.5M12 6.5h8.5M3.5 12.5l2 2 3.5-3.5M12 12.5h8.5M4 18.5h4.5M12 18.5h8.5" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::Settings => {
            r#"<path d="M9.5 3h5l.6 2.1 2 .9 2-.8 2.5 4.3-1.5 1.5v2l1.5 1.5-2.5 4.3-2-.8-2 .9-.6 2.1h-5l-.6-2.1-2-.9-2 .8-2.5-4.3 1.5-1.5v-2L2.4 9.5l2.5-4.3 2 .8 2-.9z" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/><circle cx="12" cy="12" r="3" stroke="white" fill="none" stroke-width="1.75"/>"#
        }
        Icon::Sliders => {
            r#"<path d="M21 5h-7M10 5H3M21 12h-3M14 12H3M21 19h-9M8 19H3" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round"/><circle cx="12" cy="5" r="2" stroke="white" fill="none" stroke-width="1.75"/><circle cx="16" cy="12" r="2" stroke="white" fill="none" stroke-width="1.75"/><circle cx="10" cy="19" r="2" stroke="white" fill="none" stroke-width="1.75"/>"#
        }
        Icon::Keyboard => {
            r#"<rect x="2.5" y="5.5" width="19" height="13" rx="2" stroke="white" fill="none" stroke-width="1.75"/><path d="M6.5 9.5h.01M10 9.5h.01M14 9.5h.01M17.5 9.5h.01M8 14.5h8" stroke="white" fill="none" stroke-width="1.9" stroke-linecap="round"/>"#
        }
        Icon::Shield => {
            r#"<path d="M12 2.8 19 5.8v5.4c0 4.8-3.1 7.9-7 9.9-3.9-2-7-5.1-7-9.9V5.8zM9 12.2l2 2 4.2-4.2" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::Cloud => {
            r#"<path d="M7 18a4 4 0 0 1-.5-7.97A5.5 5.5 0 0 1 17.2 11a3.5 3.5 0 0 1-.2 7z" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::Link => {
            r#"<path d="M10 13a5 5 0 0 0 7.07 0l2.12-2.12a5 5 0 0 0-7.07-7.07L10.7 5.2M14 11a5 5 0 0 0-7.07 0L4.8 13.12a5 5 0 0 0 7.07 7.07l1.41-1.41" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::Info => {
            r#"<circle cx="12" cy="12" r="9" stroke="white" fill="none" stroke-width="1.75"/><path d="M12 11.5v5" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round"/><circle cx="12" cy="8" r="1.1" fill="white"/>"#
        }
        Icon::Chevron => {
            r#"<path d="m9 6 6 6-6 6" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::ChevronUp => {
            r#"<path d="m6 15 6-6 6 6" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::ChevronLeft => {
            r#"<path d="m15 6-6 6 6 6" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::Minimize => r#"<path fill="white" d="M6 13.5h12V15H6z"/>"#,
        // Align the frame to the 16px icon grid so its color stays crisp.
        Icon::Maximize => {
            r#"<path fill="white" fill-rule="evenodd" d="M6 6h12v12H6zM7.5 7.5v9h9v-9z"/>"#
        }
        Icon::Bulb => {
            r#"<path d="M9.5 17v-1.8a4.8 4.8 0 1 1 5 0V17zM10 20h4" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Icon::BulbLit => {
            r#"<path d="M9.5 17v-1.8a4.8 4.8 0 1 1 5 0V17zM10 20h4M12 1.5v1M5 4.5l.8.8m13.2-.8-.8.8M2 10h1.5m17 0H22M4.5 16l1-.7m13 0 1 .7M7.5 21.5l.6-1m7.8 0 .6 1" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
    };
    let markup =
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">{body}</svg>"#);
    svg(svg::Handle::from_memory(markup.into_bytes()))
        .width(size)
        .height(size)
        .style(move |theme, _| svg::Style {
            color: Some(color.resolve(theme)),
        })
        .into()
}

struct PlusGlyph {
    color: UiColor,
}

impl<M> canvas::Program<M> for PlusGlyph {
    type State = ();

    fn draw(
        &self,
        _: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let extent = bounds.width.min(bounds.height);
        let center = Point::new(bounds.width * 0.5, bounds.height * 0.5);
        let half_span = (extent * 0.3125).max(3.5);
        let stroke = canvas::Stroke::default()
            .with_color(self.color.resolve(theme))
            .with_width((extent * 0.115).clamp(1.6, 2.0))
            .with_line_cap(canvas::LineCap::Round);
        frame.stroke(
            &canvas::Path::line(
                Point::new(center.x, center.y - half_span),
                Point::new(center.x, center.y + half_span),
            ),
            stroke,
        );
        frame.stroke(
            &canvas::Path::line(
                Point::new(center.x - half_span, center.y),
                Point::new(center.x + half_span, center.y),
            ),
            stroke,
        );
        vec![frame.into_geometry()]
    }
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

pub(crate) fn system_icon<'a, M: 'a>(
    system: crate::system::ssh::HostSystem,
    tint: UiColor,
    size: u32,
) -> Element<'a, M> {
    use crate::system::ssh::HostSystem;
    let asset: &'static [u8] = match system {
        HostSystem::Unknown => return icon(Icon::Server, tint, size.saturating_sub(2)),
        HostSystem::Other => return icon(Icon::Terminal, tint, size.saturating_sub(2)),
        HostSystem::Linux => include_bytes!("business/hosts/view/icons/os/linux.svg"),
        HostSystem::Ubuntu => include_bytes!("business/hosts/view/icons/os/ubuntu.svg"),
        HostSystem::Debian => include_bytes!("business/hosts/view/icons/os/debian.svg"),
        HostSystem::Centos => include_bytes!("business/hosts/view/icons/os/centos.svg"),
        HostSystem::Fedora => include_bytes!("business/hosts/view/icons/os/fedora.svg"),
        HostSystem::Rhel => include_bytes!("business/hosts/view/icons/os/rhel.svg"),
        HostSystem::Rocky => include_bytes!("business/hosts/view/icons/os/rocky.svg"),
        HostSystem::AlmaLinux => include_bytes!("business/hosts/view/icons/os/alma.svg"),
        HostSystem::Arch => include_bytes!("business/hosts/view/icons/os/arch.svg"),
        HostSystem::Alpine => include_bytes!("business/hosts/view/icons/os/alpine.svg"),
        HostSystem::OpenSuse => include_bytes!("business/hosts/view/icons/os/opensuse.svg"),
        HostSystem::Kali => include_bytes!("business/hosts/view/icons/os/kali.svg"),
        HostSystem::Windows => include_bytes!("business/hosts/view/icons/os/windows.svg"),
        HostSystem::Macos => include_bytes!("business/hosts/view/icons/os/macos.svg"),
        HostSystem::FreeBsd => include_bytes!("business/hosts/view/icons/os/freebsd.svg"),
    };
    iced::widget::svg(iced::widget::svg::Handle::from_memory(asset))
        .width(size)
        .height(size)
        .style(move |theme, _| iced::widget::svg::Style {
            // macOS is monochrome; all distribution marks retain their original color.
            color: (system == HostSystem::Macos).then(|| TEXT.resolve(theme)),
        })
        .into()
}
